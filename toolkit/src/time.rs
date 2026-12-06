// SPDX-License-Identifier: MIT
// Copyright (c) 2026 Bubbles

//! Calendar math and the local time zone, with no time crate and no libc. The
//! zone's offset comes from the C library on unix and from Windows itself, and
//! everything else is integer math on top of it, after Howard Hinnant's
//! `civil_from_days`. Anywhere else, and under Miri, local time is UTC.

use std::time::{SystemTime, UNIX_EPOCH};

/// A moment as calendar fields.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Civil {
	/// Proleptic Gregorian, so 0 is 1 BC.
	pub year: i64,
	/// 1 to 12.
	pub month: u32,
	/// 1 to 31.
	pub day: u32,
	/// 0 to 23.
	pub hour: u32,
	/// 0 to 59.
	pub minute: u32,
	/// 0 to 59. There are no leap seconds in unix time.
	pub second: u32,
}

impl Civil {
	/// The moment in UTC.
	#[must_use]
	pub fn utc(unix_secs: i64) -> Civil {
		let (year, month, day) = civil_from_days(unix_secs.div_euclid(86_400));
		let of_day = field(unix_secs.rem_euclid(86_400));
		Civil {
			year,
			month,
			day,
			hour: of_day / 3600,
			minute: of_day / 60 % 60,
			second: of_day % 60,
		}
	}

	/// The moment on the local wall clock, at the offset in force then, DST
	/// included.
	#[must_use]
	pub fn local(unix_secs: i64) -> Civil {
		Civil::utc(unix_secs.saturating_add(utc_offset_secs(unix_secs)))
	}

	/// `YYYY-mm-DD`.
	#[must_use]
	pub fn date(&self) -> String {
		format!("{:04}-{:02}-{:02}", self.year, self.month, self.day)
	}

	/// `YYYYmmDD-HHMMSS`, as backups, logs and test folders are named.
	#[must_use]
	pub fn stamp(&self) -> String {
		format!("{:04}{:02}{:02}-{:02}{:02}{:02}", self.year, self.month, self.day, self.hour, self.minute, self.second)
	}

	/// `YYYY-mm-DD HH:MM:SS`.
	#[must_use]
	pub fn date_time(&self) -> String {
		format!("{} {:02}:{:02}:{:02}", self.date(), self.hour, self.minute, self.second)
	}
}

/// Days since 1970-01-01 to (year, month, day). The era math makes the 400-year
/// leap cycle exact, so there's no table and no special case for February.
#[must_use]
pub fn civil_from_days(days: i64) -> (i64, u32, u32) {
	// re-based on 0000-03-01, so a leap day falls last in its year
	let shifted = days.saturating_add(719_468);
	let era = shifted.div_euclid(146_097);
	let day_of_era = shifted.rem_euclid(146_097);
	let year_of_era = (day_of_era - day_of_era / 1460 + day_of_era / 36_524 - day_of_era / 146_096) / 365;
	let day_of_year = day_of_era - (365 * year_of_era + year_of_era / 4 - year_of_era / 100);
	// 0 is March
	let month_index = (5 * day_of_year + 2) / 153;
	let day = field(day_of_year - (153 * month_index + 2) / 5 + 1);
	let month = field(if month_index < 10 { month_index + 3 } else { month_index - 9 });
	let year = year_of_era + era * 400 + i64::from(month <= 2);
	(year, month, day)
}

// Each caller's value is in range by the math above it, so the 0 is never seen.
fn field(n: i64) -> u32 {
	u32::try_from(n).unwrap_or(0)
}

/// Days from 1970-01-01 to a calendar date, the inverse of [`civil_from_days`].
#[must_use]
pub fn days_from_civil(year: i64, month: u32, day: u32) -> i64 {
	let year = if month <= 2 { year - 1 } else { year };
	let era = year.div_euclid(400);
	let year_of_era = year.rem_euclid(400);
	let month = i64::from(month);
	let month_index = if month > 2 { month - 3 } else { month + 9 };
	let day_of_year = (153 * month_index + 2) / 5 + i64::from(day) - 1;
	let day_of_era = year_of_era * 365 + year_of_era / 4 - year_of_era / 100 + day_of_year;
	era.saturating_mul(146_097).saturating_add(day_of_era - 719_468)
}

/// Now, as unix time. A clock set before 1970 reads as 0.
#[must_use]
pub fn unix_now() -> i64 {
	SystemTime::now().duration_since(UNIX_EPOCH).map_or(0, |since| i64::try_from(since.as_secs()).unwrap_or(i64::MAX))
}

/// `YYYY-mm-DD` in UTC.
#[must_use]
pub fn utc_date(unix_secs: i64) -> String {
	Civil::utc(unix_secs).date()
}

/// `YYYY-mm-DD` in the local zone of whoever is running this.
#[must_use]
pub fn local_date(unix_secs: i64) -> String {
	Civil::local(unix_secs).date()
}

/// `YYYYmmDD-HHMMSS` in UTC.
#[must_use]
pub fn utc_stamp(unix_secs: i64) -> String {
	Civil::utc(unix_secs).stamp()
}

/// `YYYYmmDD-HHMMSS` in the local zone.
#[must_use]
pub fn local_stamp(unix_secs: i64) -> String {
	Civil::local(unix_secs).stamp()
}

// No real zone is more than 14 hours out; anything past this is a broken answer.
const MAX_OFFSET: i64 = 26 * 3600;

/// How far the local zone is ahead of UTC at that moment, in seconds, or 0 when
/// that can't be told.
#[must_use]
pub fn utc_offset_secs(unix_secs: i64) -> i64 {
	zone_offset(unix_secs).filter(|offset| offset.abs() <= MAX_OFFSET).unwrap_or(0)
}

#[cfg(all(unix, target_pointer_width = "64", not(miri)))]
static READ_ZONE: std::sync::Once = std::sync::Once::new();

/// Reads `TZ` again, for a test that changed it. Otherwise the zone is read once
/// a process, at the first local time. Call it on the thread that set `TZ`,
/// after setting it. Where local time doesn't come from the C library, such as
/// on Windows or under Miri, it does nothing.
pub fn reread_time_zone() {
	#[cfg(all(unix, target_pointer_width = "64", not(miri)))]
	{
		unsafe extern "C" {
			fn tzset();
		}
		// SAFETY: tzset takes nothing. It reads TZ, which only the calling test
		// changes, and the C library locks its zone state against localtime_r on
		// other threads.
		unsafe { tzset() };
	}
}

#[cfg(all(unix, target_pointer_width = "64", not(miri)))]
fn zone_offset(unix_secs: i64) -> Option<i64> {
	// The 9 POSIX fields, then tm_gmtoff and tm_zone, which glibc, musl, macOS
	// and the BSDs all have, in this order. Every 64-bit unix has a 64-bit
	// time_t and long.
	#[repr(C)]
	#[allow(dead_code, reason = "the C library's layout; only some fields are read")]
	struct Tm {
		sec: i32,
		min: i32,
		hour: i32,
		mday: i32,
		mon: i32,
		year: i32,
		wday: i32,
		yday: i32,
		isdst: i32,
		gmtoff: i64,
		zone: *const std::ffi::c_char,
	}
	unsafe extern "C" {
		fn localtime_r(time: *const i64, out: *mut Tm) -> *mut Tm;
	}
	// tzset reads TZ through getenv, which races a test that sets TZ while other
	// threads make stamps, so it runs once a process unless a test asks again.
	READ_ZONE.call_once(reread_time_zone);
	let mut tm = Tm {
		sec: 0,
		min: 0,
		hour: 0,
		mday: 0,
		mon: 0,
		year: 0,
		wday: 0,
		yday: 0,
		isdst: 0,
		gmtoff: 0,
		zone: std::ptr::null(),
	};
	// SAFETY: localtime_r reads the one time it's handed and writes only into tm,
	// a live local with the C library's layout.
	let filled = unsafe { !localtime_r(&raw const unix_secs, &raw mut tm).is_null() };
	// a field out of range means the layout guess was wrong
	(filled && (0..=11).contains(&tm.mon) && (1..=31).contains(&tm.mday)).then_some(tm.gmtoff)
}

#[cfg(all(windows, not(miri)))]
fn zone_offset(unix_secs: i64) -> Option<i64> {
	#[repr(C)]
	#[derive(Default)]
	#[allow(dead_code, reason = "SYSTEMTIME's layout; only some fields are read")]
	struct SystemTime {
		year: u16,
		month: u16,
		day_of_week: u16,
		day: u16,
		hour: u16,
		minute: u16,
		second: u16,
		milliseconds: u16,
	}
	#[link(name = "kernel32")]
	unsafe extern "system" {
		fn SystemTimeToTzSpecificLocalTime(zone: *const std::ffi::c_void, utc: *const SystemTime, local: *mut SystemTime) -> i32;
	}
	let at = Civil::utc(unix_secs);
	// SYSTEMTIME starts at 1601
	let year = u16::try_from(at.year).ok().filter(|year| *year >= 1601)?;
	let word = |n: u32| u16::try_from(n).ok();
	let utc = SystemTime {
		year,
		month: word(at.month)?,
		day: word(at.day)?,
		hour: word(at.hour)?,
		minute: word(at.minute)?,
		second: word(at.second)?,
		..SystemTime::default()
	};
	let mut local = SystemTime::default();
	// SAFETY: a null zone means the one in force. Both structs are SYSTEMTIME's
	// 8 WORDs, and the call writes only into local.
	if unsafe { SystemTimeToTzSpecificLocalTime(std::ptr::null(), &raw const utc, &raw mut local) } == 0 {
		return None;
	}
	let wall = days_from_civil(i64::from(local.year), u32::from(local.month), u32::from(local.day)) * 86_400 + i64::from(local.hour) * 3600 + i64::from(local.minute) * 60 + i64::from(local.second);
	Some(wall - unix_secs)
}

#[cfg(not(any(all(unix, target_pointer_width = "64", not(miri)), all(windows, not(miri)))))]
fn zone_offset(_unix_secs: i64) -> Option<i64> {
	None
}
