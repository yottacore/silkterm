// SPDX-License-Identifier: MIT
// Copyright (c) 2026 Bubbles

// The build number: whole minutes since 2000 began, in lower-case Crockford
// base 32. It stays 5 characters until 2063, sorts in build order, and decodes
// back to the minute it names. A copy's file date can't stand in for it, since
// every tool stamps that differently.
//
// build.rs include!s this file inside a module of its own, so it has no `use`
// lines and leans on nothing else in the crate. Keep it that way.

/// Crockford's digits, lower case. No i, l, o or u, so a number copied out of a
/// bug report can't be read back as another one.
pub const CROCKFORD_LOWER: &[u8; 32] = b"0123456789abcdefghjkmnpqrstvwxyz";

/// 2000-01-01T00:00:00Z, as unix time.
pub const EPOCH_2000_UNIX: u64 = 946_684_800;

/// `value` in lower-case Crockford base 32, with no padding.
#[must_use]
pub fn crockford32(value: u64) -> String {
	if value == 0 {
		return "0".to_string();
	}
	let mut digits = Vec::new();
	let mut left = value;
	while left > 0 {
		digits.push(char::from(CROCKFORD_LOWER[(left % 32) as usize]));
		left /= 32;
	}
	digits.iter().rev().collect()
}

/// The number `text` is written as, or None for an empty one, a character outside the
/// alphabet (upper case included, since nothing here writes it), or one too big
/// for a u64.
#[must_use]
pub fn crockford32_decode(text: &str) -> Option<u64> {
	if text.is_empty() {
		return None;
	}
	text.bytes().try_fold(0u64, |sum, byte| {
		let digit = CROCKFORD_LOWER.iter().position(|&c| c == byte)?;
		sum.checked_mul(32)?.checked_add(digit as u64)
	})
}

/// Whether `text` could be a build number handed in by cicd: alphabet digits
/// only. Empty counts, for a build that has none.
#[must_use]
pub fn is_build_number(text: &str) -> bool {
	text.bytes().all(|byte| CROCKFORD_LOWER.contains(&byte))
}

/// Whole minutes from 2000 to `unix_secs`. A part of a minute doesn't count,
/// so the number only goes up, and a clock before 2000 gives 0 rather than
/// wrapping.
#[must_use]
pub fn build_minutes(unix_secs: u64) -> u64 {
	unix_secs.saturating_sub(EPOCH_2000_UNIX) / 60
}

/// The build number for a moment.
#[must_use]
pub fn build_number(unix_secs: u64) -> String {
	crockford32(build_minutes(unix_secs))
}

/// The unix time a build number's minute starts at.
#[must_use]
pub fn minutes_to_unix(minutes: u64) -> u64 {
	minutes.saturating_mul(60).saturating_add(EPOCH_2000_UNIX)
}

/// Now, as unix time. A clock set before 1970 reads as 0, which comes out the
/// far end as build number "0" rather than a failed build.
#[must_use]
pub fn clock_unix() -> u64 {
	std::time::SystemTime::now().duration_since(std::time::UNIX_EPOCH).map_or(0, |since| since.as_secs())
}

/// An environment variable as a whole number, such as `SOURCE_DATE_EPOCH` or a
/// pinned minute count. Unset, empty and not a number are all None.
#[must_use]
pub fn env_u64(name: &str) -> Option<u64> {
	std::env::var(name).ok()?.trim().parse().ok()
}

/// When the commit at HEAD was made, for the repo `dir` is in. None outside
/// git, or with no git to ask.
#[must_use]
pub fn head_commit_unix(dir: &std::path::Path) -> Option<u64> {
	git_output(dir, &["log", "-1", "--format=%ct", "HEAD"])?.parse().ok()
}

/// Whether `paths` under `dir` are as HEAD has them, so the commit's time
/// names what's being built. None when git can't say.
#[must_use]
pub fn tree_is_clean(dir: &std::path::Path, paths: &[&str]) -> Option<bool> {
	let mut args = vec!["--no-optional-locks", "status", "--porcelain", "--"];
	args.extend_from_slice(paths);
	Some(git_output(dir, &args)?.is_empty())
}

/// Prints the `cargo:rerun-if-changed` lines that make cargo run build.rs again
/// after a commit or a checkout.
pub fn rerun_on_head(dir: &std::path::Path) {
	for path in head_watch_paths(dir) {
		println!("cargo:rerun-if-changed={}", path.display());
	}
}

/// What `rerun_on_head` watches for HEAD, packed-refs, and the branch's loose
/// ref. The paths come from git, so a worktree works.
#[must_use]
pub fn head_watch_paths(dir: &std::path::Path) -> Vec<std::path::PathBuf> {
	let Some(top) = git_output(dir, &["rev-parse", "--path-format=absolute", "--git-common-dir"]).map(std::path::PathBuf::from) else {
		return Vec::new();
	};
	let branch = git_output(dir, &["symbolic-ref", "-q", "HEAD"]);
	// Cargo reruns build.rs on every build while a watched path is missing, and
	// packed-refs or a loose ref often is. So a missing one is watched through
	// the nearest folder above it, but never the git dir, which cargo would scan
	// in full.
	["HEAD", "packed-refs"]
		.into_iter()
		.chain(branch.as_deref())
		.filter_map(|name| git_path(dir, name))
		.filter_map(|path| std::path::Path::new(&path).ancestors().take_while(|p| p.starts_with(&top) && *p != top).find(|p| p.exists()).map(std::path::Path::to_path_buf))
		.collect()
}

fn git_path(dir: &std::path::Path, name: &str) -> Option<String> {
	git_output(dir, &["rev-parse", "--path-format=absolute", "--git-path", name])
}

fn git_output(dir: &std::path::Path, args: &[&str]) -> Option<String> {
	let out = std::process::Command::new("git").args(args).current_dir(dir).output().ok()?;
	out.status.success().then(|| String::from_utf8_lossy(&out.stdout).trim().to_string())
}
