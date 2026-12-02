// SPDX-License-Identifier: MIT
// Copyright (c) 2026 Bubbles

//! The `--version` line: `name v1.2.3 build abcde (2026-11-28)`.

use crate::time;

/// The build part of a version line. A release is the number alone. Any other
/// build gets its day after it, in the viewer's own zone, since the number
/// alone doesn't say how old a copy is. No time, no day.
#[must_use]
pub fn build_label(build: &str, built_unix: Option<u64>, release: bool) -> String {
	build_label_with(build, built_unix, release, |secs| time::local_date(i64::try_from(secs).unwrap_or(i64::MAX)))
}

/// [`build_label`] with the day worked out by `date`, so a test can pin it.
pub fn build_label_with(build: &str, built_unix: Option<u64>, release: bool, date: impl Fn(u64) -> String) -> String {
	match built_unix {
		Some(secs) if !release => format!("{build} ({})", date(secs)),
		_ => build.to_string(),
	}
}

/// `name v<version> build <label>`. The build number goes last, so a script
/// reading the second field still gets the version. An empty `build` leaves
/// the build part out, day and all, and an empty `name` starts the line at the
/// `v`.
#[must_use]
pub fn version_line(name: &str, version: &str, build: &str, built_unix: Option<u64>, release: bool) -> String {
	let mut line = if name.is_empty() { format!("v{version}") } else { format!("{name} v{version}") };
	if !build.is_empty() {
		line.push_str(" build ");
		line.push_str(&build_label(build, built_unix, release));
	}
	line
}
