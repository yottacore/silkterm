// SPDX-License-Identifier: MIT
// Copyright (c) 2026 Bubbles

//! Replacing a whole file, so a crash or a full disk mid-write leaves the old
//! one rather than half the new one.

use std::ffi::OsString;
use std::fs::{self, File};
use std::io::{self, ErrorKind, Write};
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicU64, Ordering};

// 2 threads, or a run and a leftover from one with the same pid, never share a
// temp name.
static WRITES: AtomicU64 = AtomicU64::new(0);
const TEMP_TRIES: u32 = 64;

/// Writes `bytes` beside `path` and renames it over, so a reader sees the old
/// file or the new one and never part of one. The data is synced before the
/// rename, so a crash can't publish an empty file. An existing file's mode is
/// kept. A link at `path` is replaced by the file, not written through; a
/// config that may be a link goes through shcl's `write_file_atomic` instead.
/// The folder has to be there already.
///
/// # Errors
///
/// The first failure, after the temp file is removed.
pub fn replace_file(path: &Path, bytes: &[u8]) -> io::Result<()> {
	replace(path, bytes, true)
}

/// [`replace_file`] without the sync, for a cache that checks what it reads,
/// where a sync costs more than a lost write to a power cut.
///
/// # Errors
///
/// As [`replace_file`].
pub fn replace_file_unsynced(path: &Path, bytes: &[u8]) -> io::Result<()> {
	replace(path, bytes, false)
}

/// Removes the temp files [`replace_file`] left in `dir` when its process died between the write and the rename, once they're older than `age`. Each write takes a new temp name, so nothing else reuses or clears them. A temp file younger than `age` may be a write still going. Links and folders are left alone.
pub fn sweep_stale(dir: &Path, age: std::time::Duration) {
	let Ok(entries) = fs::read_dir(dir) else {
		return;
	};
	let now = std::time::SystemTime::now();
	for entry in entries.flatten() {
		if !entry.file_name().to_str().is_some_and(is_temp_name) {
			continue;
		}
		let Ok(meta) = entry.metadata() else {
			continue;
		};
		let stale = meta.modified().ok().and_then(|at| now.duration_since(at).ok()).is_some_and(|old| old >= age);
		if meta.is_file() && stale {
			let _ = fs::remove_file(entry.path());
		}
	}
}

// The `.<name>.<pid>-<n>.tmp` that create_temp makes.
fn is_temp_name(name: &str) -> bool {
	let digits = |s: &str| !s.is_empty() && s.bytes().all(|b| b.is_ascii_digit());
	name.strip_suffix(".tmp")
		.and_then(|stem| stem.strip_prefix('.'))
		.and_then(|rest| rest.rsplit_once('.'))
		.is_some_and(|(file, tag)| !file.is_empty() && tag.split_once('-').is_some_and(|(pid, n)| digits(pid) && digits(n)))
}

fn replace(path: &Path, bytes: &[u8], sync: bool) -> io::Result<()> {
	let Some(name) = path.file_name() else {
		return Err(io::Error::new(ErrorKind::InvalidInput, format!("{} names no file", path.display())));
	};
	let dir = path.parent().filter(|dir| !dir.as_os_str().is_empty()).unwrap_or(Path::new("."));
	let (temp, file) = create_temp(dir, name)?;
	fill(file, path, bytes, sync).and_then(|()| fs::rename(&temp, path)).inspect_err(|_| {
		// the write's error is the one to give
		let _ = fs::remove_file(&temp);
	})
}

// create_new, so a link or file planted at the name is never written through.
fn create_temp(dir: &Path, name: &std::ffi::OsStr) -> io::Result<(PathBuf, File)> {
	let mut last = None;
	for _ in 0..TEMP_TRIES {
		let mut temp_name = OsString::from(".");
		temp_name.push(name);
		temp_name.push(format!(".{}-{}.tmp", std::process::id(), WRITES.fetch_add(1, Ordering::Relaxed)));
		let temp = dir.join(temp_name);
		match File::create_new(&temp) {
			Ok(file) => return Ok((temp, file)),
			Err(e) if e.kind() == ErrorKind::AlreadyExists => last = Some(e),
			Err(e) => return Err(e),
		}
	}
	Err(last.unwrap_or_else(|| io::Error::from(ErrorKind::AlreadyExists)))
}

fn fill(mut file: File, path: &Path, bytes: &[u8], sync: bool) -> io::Result<()> {
	file.write_all(bytes)?;
	if sync {
		file.sync_all()?;
	}
	keep_mode(&file, path)
}

// Without it a 600 file comes back at whatever the umask allows.
#[cfg(unix)]
fn keep_mode(file: &File, path: &Path) -> io::Result<()> {
	match fs::metadata(path) {
		Ok(meta) => file.set_permissions(meta.permissions()),
		Err(e) if e.kind() == ErrorKind::NotFound => Ok(()),
		Err(e) => Err(e),
	}
}

// Elsewhere the mode is only a read-only flag, which the rename can't keep anyway.
#[cfg(not(unix))]
#[allow(clippy::unnecessary_wraps, reason = "matches the unix one")]
fn keep_mode(_file: &File, _path: &Path) -> io::Result<()> {
	Ok(())
}
