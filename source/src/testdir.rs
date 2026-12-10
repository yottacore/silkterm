// SPDX-License-Identifier: GPL-2.0-or-later
// Copyright © 2026 Jim Collier [ID: 2უNაɘ«҂թȹɤξπ๙¿ձϖ]

//! One folder per test run, `<HOST_TEMP>/silkterm/YYYYmmDD-HHMMSS_NNN` with a
//! `run.pid`, the way the pipeline makes its own, that every file a test writes
//! goes under. Without `HOST_TEMP` it's under the temp dir. A runner that sets
//! `SILKTERM_TEST_DIR` hands its own folder down instead, so a whole pipeline
//! run shares one. The scripts under cicd/tests follow the same contract in
//! _testdir.bash, .py and .ps1. A folder this process made is removed when the
//! run passes. When a test panicked it's kept for the pipeline's stale sweep,
//! unless there's nothing in it but its marks. One named by
//! `SILKTERM_TEST_DIR` is never removed.

use std::path::Path;

pub use toolkit::testdir::catch_expected_panic;

/// The run's test folder: made once per process, shared by every test in it.
pub fn run_dir() -> &'static Path {
	toolkit::testdir::run_dir(&toolkit::testdir::host_temp_base("silkterm"), "silkterm")
}

#[cfg(test)]
mod tests {
	use super::{catch_expected_panic, run_dir};
	use std::io::ErrorKind;
	use std::path::{Path, PathBuf};
	use toolkit::testdir::{Removal, make_run_folder, mark_owned, only_marks, remove_if_owned, run_failed};

	// The marks' names, which cicd's _testdir scripts use too. The toolkit
	// doesn't make its run.pid name pub.
	const OWNER_FILE: &str = ".test_silkterm_owner";
	const PID_FILE: &str = "run.pid";

	// The stamp the toolkit's run_dir names the folder with.
	fn local_stamp() -> String {
		toolkit::time::local_stamp(toolkit::time::unix_now())
	}

	// A clean base of the test's own under the run folder.
	fn base_for(what: &str) -> PathBuf {
		let base = run_dir().join(format!("silkterm_testdir_{what}_{}", std::process::id()));
		let _ = std::fs::remove_dir_all(&base);
		std::fs::create_dir_all(&base).unwrap();
		base
	}

	// Test ID: ddazr
	#[test]
	fn a_run_folder_is_made_fresh_under_the_temp_base() {
		let base = base_for("fresh");
		let got = make_run_folder(&base, "20260101-000000").unwrap();
		assert_eq!(got, base.join("20260101-000000_001"));
		assert!(got.is_dir());
		#[cfg(unix)]
		{
			use std::os::unix::fs::PermissionsExt;
			assert_eq!(std::fs::metadata(&got).unwrap().permissions().mode() & 0o777, 0o700);
		}
		std::fs::remove_dir_all(&base).unwrap();
	}

	// Test ID: ddazs
	#[test]
	fn a_run_folder_already_there_is_never_adopted() {
		let base = base_for("planted");
		let planted = base.join("20260101-000000_001");
		std::fs::create_dir(&planted).unwrap();
		std::fs::write(planted.join("marker"), "planted").unwrap();
		let target = base.join("elsewhere");
		std::fs::create_dir(&target).unwrap();
		let linked = base.join("20260101-000000_002");
		#[cfg(unix)]
		std::os::unix::fs::symlink(&target, &linked).unwrap();
		// A junction, since anyone can make one there and a symlink needs a privilege.
		#[cfg(windows)]
		{
			let made = std::process::Command::new("cmd").args(["/C", "mklink", "/J"]).arg(&linked).arg(&target).output().unwrap();
			assert!(made.status.success(), "{}", String::from_utf8_lossy(&made.stdout));
		}
		assert!(std::fs::symlink_metadata(&linked).is_ok(), "nothing planted at {}", linked.display());
		let got = make_run_folder(&base, "20260101-000000").unwrap();
		assert_eq!(got, base.join("20260101-000000_003"));
		let planted_entries: Vec<_> = std::fs::read_dir(&planted).unwrap().map(|entry| entry.unwrap().file_name()).collect();
		assert_eq!(planted_entries, ["marker"]);
		assert_eq!(std::fs::read_to_string(planted.join("marker")).unwrap(), "planted");
		assert_eq!(std::fs::read_dir(&target).unwrap().count(), 0);
		std::fs::remove_dir_all(&base).unwrap();
	}

	// Test ID: ddazt
	#[test]
	fn a_run_folder_gives_up_when_every_name_is_taken() {
		let base = base_for("taken");
		for counter in 1..=999 {
			std::fs::create_dir(base.join(format!("20260101-000000_{counter:03}"))).unwrap();
		}
		let got = make_run_folder(&base, "20260101-000000");
		let err = got.unwrap_err();
		assert_eq!(err.kind(), ErrorKind::AlreadyExists);
		assert!(err.to_string().contains("20260101-000000_999"), "{err}");
		// Commented out 20261101: a taken name counts up now, with no wait
		// between tries (2026103115564575).
		// assert!(
		// 	started.elapsed() >= Duration::from_millis(900),
		// 	"{:?}",
		// 	started.elapsed()
		// );
		std::fs::remove_dir_all(&base).unwrap();
	}

	// Commented out 20261201: toolkit::testdir::run_dir takes a handed-down folder inside itself, once a process, with no function to call.
	// // Test ID: ddazv
	// #[test]
	// fn a_run_folder_the_runner_gives_is_used() {
	// 	let base = base_for("given");
	// 	let given = base.join("a").join("b");
	// 	let got = make_run_dir(&base, Some(given.clone()), || -> String { unreachable!("no stamp when a folder is given") }).unwrap();
	// 	assert_eq!(got, given);
	// 	assert!(given.is_dir());
	// 	std::fs::remove_dir_all(&base).unwrap();
	// }

	fn clock_minute() -> String {
		#[cfg(unix)]
		let out = std::process::Command::new("date").arg("+%Y%m%d-%H%M").output().unwrap();
		#[cfg(windows)]
		let out = std::process::Command::new("powershell").args(["-NoProfile", "-Command", "Get-Date -Format yyyyMMdd-HHmm"]).output().unwrap();
		String::from_utf8(out.stdout).unwrap().trim().to_string()
	}

	// Test ID: ddazw
	#[test]
	#[cfg_attr(miri, ignore = "Miri can't start a process")]
	fn a_run_folder_is_stamped_in_local_time() {
		let stamp = local_stamp();
		assert_eq!(stamp.len(), 15, "{stamp}");
		for (at, character) in stamp.chars().enumerate() {
			if at == 8 {
				assert_eq!(character, '-', "{stamp}");
			} else {
				assert!(character.is_ascii_digit(), "{stamp}");
			}
		}
		// Asked twice in case the minute turns over between the 2 reads.
		for last_try in [false, true] {
			let ours = local_stamp();
			let clock = clock_minute();
			if ours[..13] == clock || last_try {
				assert_eq!(&ours[..13], clock);
				return;
			}
		}
	}

	// A marked run folder under a base of the test's own.
	fn marked_folder(what: &str) -> (PathBuf, PathBuf, String) {
		let base = base_for(what);
		let dir = make_run_folder(&base, "20260101-000000").unwrap();
		let token = mark_owned(&dir, "silkterm").unwrap();
		(base, dir, token)
	}

	// A junction on Windows, since anyone can make one there and a symlink needs
	// a privilege.
	fn link_folder(target: &Path, at: &Path) {
		#[cfg(unix)]
		std::os::unix::fs::symlink(target, at).unwrap();
		#[cfg(windows)]
		{
			let made = std::process::Command::new("cmd").args(["/C", "mklink", "/J"]).arg(at).arg(target).output().unwrap();
			assert!(made.status.success(), "{}", String::from_utf8_lossy(&made.stdout));
		}
	}

	// Test ID: deqts
	#[test]
	fn a_marked_run_folder_names_this_process_in_its_run_pid() {
		let (base, dir, _) = marked_folder("pid");
		assert_eq!(std::fs::read_to_string(dir.join(PID_FILE)).unwrap(), format!("{}\n", std::process::id()));
		std::fs::remove_dir_all(&base).unwrap();
	}

	// Test ID: dez6x
	#[test]
	fn a_run_folder_with_nothing_but_its_marks_has_nothing_to_keep() {
		let (base, dir, _) = marked_folder("marks");
		assert!(only_marks(&dir, "silkterm"));
		std::fs::write(dir.join("left.log"), "x").unwrap();
		assert!(!only_marks(&dir, "silkterm"));
		std::fs::remove_file(dir.join("left.log")).unwrap();
		std::fs::create_dir(dir.join("silkterm-x")).unwrap();
		assert!(!only_marks(&dir, "silkterm"));
		assert!(!only_marks(&base.join("not-there"), "silkterm"));
		std::fs::remove_dir_all(&base).unwrap();
	}

	// Test ID: dde3p
	#[test]
	fn a_marked_run_folder_is_removed() {
		let (base, dir, token) = marked_folder("removed");
		std::fs::create_dir_all(dir.join("a").join("b")).unwrap();
		std::fs::write(dir.join("a").join("b").join("file"), "x").unwrap();
		let read_only = dir.join("a").join("read-only");
		std::fs::write(&read_only, "x").unwrap();
		let mut permissions = std::fs::metadata(&read_only).unwrap().permissions();
		permissions.set_readonly(true);
		std::fs::set_permissions(&read_only, permissions).unwrap();
		let got = remove_if_owned(&dir, "silkterm", &token);
		assert!(matches!(got, Removal::Removed), "{got:?}");
		assert!(std::fs::symlink_metadata(&dir).is_err());
		std::fs::remove_dir_all(&base).unwrap();
	}

	// Test ID: dde3q
	#[test]
	fn a_run_folder_without_this_runs_mark_is_left() {
		let (base, dir, token) = marked_folder("unmarked");
		std::fs::write(dir.join("file"), "x").unwrap();
		std::fs::remove_file(dir.join(OWNER_FILE)).unwrap();
		let got = remove_if_owned(&dir, "silkterm", &token);
		assert!(matches!(got, Removal::NotOurs(_)), "{got:?}");
		assert!(dir.join("file").is_file());
		std::fs::write(dir.join(OWNER_FILE), "1-2\n").unwrap();
		let got = remove_if_owned(&dir, "silkterm", &token);
		assert!(matches!(got, Removal::NotOurs(_)), "{got:?}");
		assert!(dir.join("file").is_file());
		std::fs::remove_dir_all(&base).unwrap();
	}

	// Test ID: dde3r
	#[test]
	#[cfg_attr(miri, ignore = "Miri can't copy a file")]
	fn a_link_in_place_of_the_run_folder_is_left() {
		let (base, dir, token) = marked_folder("swapped");
		let target = base.join("elsewhere");
		std::fs::create_dir(&target).unwrap();
		std::fs::copy(dir.join(OWNER_FILE), target.join(OWNER_FILE)).unwrap();
		std::fs::write(target.join("file"), "x").unwrap();
		std::fs::remove_dir_all(&dir).unwrap();
		link_folder(&target, &dir);
		let got = remove_if_owned(&dir, "silkterm", &token);
		assert!(matches!(got, Removal::NotOurs(_)), "{got:?}");
		assert!(target.join("file").is_file());
		assert!(target.join(OWNER_FILE).is_file());
		std::fs::remove_dir_all(&base).unwrap();
	}

	// Test ID: dde3s
	#[test]
	fn a_link_inside_the_run_folder_is_not_followed() {
		let (base, dir, token) = marked_folder("inner_link");
		let outside = base.join("outside");
		std::fs::create_dir(&outside).unwrap();
		std::fs::write(outside.join("file"), "x").unwrap();
		link_folder(&outside, &dir.join("link"));
		let got = remove_if_owned(&dir, "silkterm", &token);
		assert!(matches!(got, Removal::Removed), "{got:?}");
		assert!(outside.join("file").is_file());
		std::fs::remove_dir_all(&base).unwrap();
	}

	// Test ID: dgdgp
	#[test]
	#[cfg(unix)]
	#[cfg_attr(miri, ignore = "under Miri the removal goes by path, with no mode change")]
	fn a_run_folder_with_folders_a_test_locked_is_removed() {
		use std::os::unix::fs::PermissionsExt as _;
		let (base, dir, token) = marked_folder("locked");
		for (name, mode) in [("no_write", 0o555), ("no_read", 0o311), ("nothing", 0o000)] {
			let inner = dir.join(name);
			std::fs::create_dir(&inner).unwrap();
			std::fs::write(inner.join("file"), "x").unwrap();
			std::fs::set_permissions(&inner, std::fs::Permissions::from_mode(mode)).unwrap();
		}
		std::fs::set_permissions(&dir, std::fs::Permissions::from_mode(0o500)).unwrap();
		let got = remove_if_owned(&dir, "silkterm", &token);
		assert!(matches!(got, Removal::Removed), "{got:?}");
		assert!(std::fs::symlink_metadata(&dir).is_err());
		std::fs::remove_dir_all(&base).unwrap();
	}

	// Moves the folder away and puts a link to the base's "elsewhere" at its name, as another user who owns the base could between the checks and the removal.
	fn swap_for_link(dir: &Path) {
		let base = dir.parent().unwrap();
		std::fs::rename(dir, base.join("moved")).unwrap();
		link_folder(&base.join("elsewhere"), dir);
	}

	// A base with a folder that holds a file, for swap_for_link to point at.
	fn elsewhere(base: &Path) -> PathBuf {
		let target = base.join("elsewhere");
		std::fs::create_dir(&target).unwrap();
		std::fs::write(target.join("file"), "x").unwrap();
		target
	}

	// Test ID: dgdgm
	#[test]
	fn a_run_folder_swapped_for_a_link_after_its_checks_is_not_followed() {
		let (base, dir, token) = marked_folder("late_swap");
		std::fs::write(dir.join("ours"), "x").unwrap();
		let target = elsewhere(&base);
		toolkit::testdir::before_removal(Some(swap_for_link));
		let got = remove_if_owned(&dir, "silkterm", &token);
		toolkit::testdir::before_removal(None);
		assert!(target.join("file").is_file(), "the link's target was emptied: {got:?}");
		std::fs::remove_dir_all(&base).unwrap();
	}

	// Test ID: dgdgn
	#[test]
	fn a_scratch_folder_swapped_for_a_link_after_its_checks_is_not_followed() {
		let base = base_for("scratch_swap");
		let target = elsewhere(&base);
		let scratch = toolkit::testdir::Scratch::new(&base, "silkterm_swap_", "late").unwrap();
		std::fs::write(scratch.join("ours"), "x").unwrap();
		toolkit::testdir::before_removal(Some(swap_for_link));
		drop(scratch);
		toolkit::testdir::before_removal(None);
		assert!(target.join("file").is_file(), "the link's target was emptied");
		std::fs::remove_dir_all(&base).unwrap();
	}

	// Started on its own by cicd/tests/testdir/run.bash, which checks the folder
	// is kept and named. Does nothing in a normal run.
	// Test ID: dde3t
	#[test]
	fn a_run_that_fails_keeps_its_folder() {
		if std::env::var_os("SILKTERM_TEST_FAIL_ON_PURPOSE").is_none() {
			return;
		}
		std::fs::write(run_dir().join("kept"), "kept").unwrap();
		panic!("failed on purpose");
	}

	// A real panic elsewhere at the same moment fails this too, but that run
	// has failed anyway.
	// Test ID: ddgzm
	#[test]
	fn a_panic_a_test_expects_does_not_keep_the_folder() {
		run_dir();
		if run_failed() {
			return;
		}
		let caught = catch_expected_panic(|| panic!("expected"));
		assert!(caught.is_err());
		assert!(!run_failed(), "a caught panic marked the run as failed");
		// Commented out 20261201: EXPECTING_PANIC is private to toolkit::testdir.
		// assert!(!EXPECTING_PANIC.get());
	}

	// Every panic a passing test makes on purpose goes through
	// catch_expected_panic. fuzz.rs catches only to name the seed, then fails.
	// Test ID: ddgzn
	#[test]
	#[cfg_attr(miri, ignore = "too slow under Miri")]
	fn no_test_catches_a_panic_behind_the_run_folders_back() {
		let src = Path::new(env!("CARGO_MANIFEST_DIR")).join("src");
		let mut offenders = Vec::new();
		let mut scanned = 0;
		let mut folders = vec![src.clone()];
		while let Some(folder) = folders.pop() {
			for entry in std::fs::read_dir(&folder).unwrap() {
				let path = entry.unwrap().path();
				if path.is_dir() {
					folders.push(path);
					continue;
				}
				let shown = path.strip_prefix(&src).unwrap().display().to_string();
				if path.extension().is_none_or(|ext| ext != "rs") || shown == "testdir.rs" || shown == "fuzz.rs" {
					continue;
				}
				let text = std::fs::read_to_string(&path).unwrap();
				scanned += 1;
				for (at, line) in text.lines().enumerate() {
					if line.contains("catch_unwind") || line.contains("should_panic") {
						offenders.push(format!("{shown}:{}: {}", at + 1, line.trim()));
					}
				}
			}
		}
		// A walk that found nothing would pass.
		assert!(scanned > 10, "only {scanned} source files under {}", src.display());
		assert!(offenders.is_empty(), "use testdir::catch_expected_panic:\n{}", offenders.join("\n"));
	}
}
