// SPDX-License-Identifier: MIT
// Copyright (c) 2026 Bubbles

//! Folders for tests to write in: one per run, and one per test, under a base
//! the caller picks. The box's rule is `<HOST_TEMP>/<project>/<stamp>_<NNN>`,
//! which [`host_temp_base`] and [`run_dir`] follow, and a sandbox that only
//! allows its own folder passes that folder as the base instead.
//!
//! Nothing is removed unless it can only be ours. [`safe_remove`] needs a name
//! [`Scratch`] gives, right under its base, with no link on the way, owned by
//! us and on the base's filesystem, which the removal never leaves. A run
//! folder is removed only with this process's owner mark in it.

use crate::time;
use std::cell::Cell;
use std::fs::{self, Metadata};
use std::io::{self, ErrorKind, Write as _};
use std::path::{Path, PathBuf};
use std::sync::OnceLock;
use std::sync::atomic::{AtomicBool, Ordering};
use std::time::Duration;

const PID_FILE: &str = "run.pid";

static PANICKED: AtomicBool = AtomicBool::new(false);
static OWNED: OnceLock<Owned> = OnceLock::new();
static RUN_DIR: OnceLock<PathBuf> = OnceLock::new();

thread_local! {
	static EXPECTING_PANIC: Cell<bool> = const { Cell::new(false) };
}

#[derive(Debug)]
struct Owned {
	dir: PathBuf,
	project: String,
	token: String,
}

/// What [`remove_if_owned`] did.
#[derive(Debug)]
pub enum Removal {
	/// It's gone.
	Removed,
	/// Left in place, and why.
	NotOurs(&'static str),
	/// Ours, but the removal failed.
	Failed(io::Error),
}

/// `<HOST_TEMP>/<project>`, or `<temp dir>/<project>` without `HOST_TEMP`.
/// When `TMPDIR` is a folder inside `<HOST_TEMP>/<project>`, it's this project's
/// own pipeline run folder by the box's rule, and that's the base instead, with
/// its links resolved. A `TMPDIR` anywhere else changes nothing.
#[must_use]
pub fn host_temp_base(project: &str) -> PathBuf {
	let base = crate::env::env_path("HOST_TEMP").unwrap_or_else(std::env::temp_dir).join(project);
	pipeline_run_folder(&base).unwrap_or(base)
}

// The pipeline's exit trap and stale sweep only look inside its run folder, so
// a test run folder nested there is cleaned up after a killed run too.
fn pipeline_run_folder(base: &Path) -> Option<PathBuf> {
	let tmp = fs::canonicalize(crate::env::env_path("TMPDIR")?).ok()?;
	let base = fs::canonicalize(base).ok()?;
	(tmp != base && tmp.starts_with(&base)).then_some(tmp)
}

/// The mark that says a run folder is this run's: `.test_<project>_owner`. The
/// project's scripts look for the same name.
#[must_use]
pub fn owner_file(project: &str) -> String {
	format!(".test_{project}_owner")
}

/// The variable a runner sets to hand its own run folder down, so a whole
/// pipeline run shares one: `<PROJECT>_TEST_DIR`, upper case with `-` as `_`.
#[must_use]
pub fn handed_down_var(project: &str) -> String {
	format!("{}_TEST_DIR", project.to_ascii_uppercase().replace('-', "_"))
}

/// The run's folder, `<base>/<YYYYmmDD-HHMMSS>_<NNN>` in local time, made on
/// first use and shared by every test in the process. When the runner hands a
/// folder down through [`handed_down_var`], that one is used as it is and never
/// removed. A folder made here is removed at exit when the run passed. After a
/// panic it's kept for the pipeline's stale sweep, unless only its marks are in
/// it.
///
/// # Panics
///
/// When the folder can't be made. A later call's `base` and `project` are
/// ignored, since there's one run folder per process.
pub fn run_dir(base: &Path, project: &str) -> &'static Path {
	RUN_DIR.get_or_init(|| {
		if let Some(given) = crate::env::env_path(&handed_down_var(project)) {
			fs::create_dir_all(&given).unwrap_or_else(|e| panic!("test run folder {}: {e}", given.display()));
			return given;
		}
		let dir = make_run_folder(base, &time::local_stamp(time::unix_now())).unwrap_or_else(|e| panic!("test run folder: {e}"));
		let token = mark_owned(&dir, project).unwrap_or_else(|e| panic!("test run folder {}: {e}", dir.display()));
		// cloned, so the exit handler never reads the path back from anywhere a
		// test could change
		let _ = OWNED.set(Owned { dir: dir.clone(), project: project.to_string(), token });
		// A failing test stops before its own cleanup, so its files are the record
		// of what it wrote. Any panic keeps the folder, except one a test catches
		// on purpose through catch_expected_panic.
		let previous = std::panic::take_hook();
		std::panic::set_hook(Box::new(move |info| {
			if !EXPECTING_PANIC.try_with(Cell::get).unwrap_or(false) {
				PANICKED.store(true, Ordering::Relaxed);
			}
			previous(info);
		}));
		register_exit();
		dir
	})
}

/// Whether a test has panicked since [`run_dir`] set its hook, other than inside
/// [`catch_expected_panic`]. When it has, the run folder is kept at exit.
#[must_use]
pub fn run_failed() -> bool {
	PANICKED.load(Ordering::Relaxed)
}

/// `catch_unwind` for a test that panics on purpose. The panic hook runs before
/// anything catches, so it can't tell a caught panic from a failed test, and a
/// bare `catch_unwind` keeps a passing run's folder.
///
/// # Errors
///
/// The panic's payload, as `catch_unwind` gives it.
pub fn catch_expected_panic<R>(body: impl FnOnce() -> R + std::panic::UnwindSafe) -> std::thread::Result<R> {
	let outer = EXPECTING_PANIC.replace(true);
	let caught = std::panic::catch_unwind(body);
	EXPECTING_PANIC.set(outer);
	caught
}

/// A new run folder, `<base>/<stamp>_<NNN>`, mode 0700 on unix. A taken name
/// counts up, so a folder or link planted at a name that's easy to guess is
/// never adopted.
///
/// # Errors
///
/// When `base` can't be made, every name to `_999` is taken, or the create fails.
pub fn make_run_folder(base: &Path, stamp: &str) -> io::Result<PathBuf> {
	fs::create_dir_all(base)?;
	#[cfg(unix)]
	let builder = {
		use std::os::unix::fs::DirBuilderExt as _;
		let mut builder = fs::DirBuilder::new();
		builder.mode(0o700);
		builder
	};
	#[cfg(not(unix))]
	let builder = fs::DirBuilder::new();
	let mut counter = 1;
	loop {
		let path = base.join(format!("{stamp}_{counter:03}"));
		match builder.create(&path) {
			Ok(()) => return Ok(path),
			Err(e) if e.kind() == ErrorKind::AlreadyExists && counter < 999 => counter += 1,
			Err(e) => return Err(io::Error::new(e.kind(), format!("{}: {e}", path.display()))),
		}
	}
}

/// Marks a run folder as this process's: the owner mark with a token, and
/// `run.pid`, which tells the pipeline's stale sweep whether the run is still
/// going. Returns the token.
///
/// # Errors
///
/// When either file can't be made, or is there already.
pub fn mark_owned(dir: &Path, project: &str) -> io::Result<String> {
	let nanos = std::time::SystemTime::now().duration_since(std::time::UNIX_EPOCH).unwrap_or_default().as_nanos();
	let pid = std::process::id();
	let token = format!("{pid}-{nanos}");
	writeln!(fs::File::create_new(dir.join(owner_file(project)))?, "{token}")?;
	writeln!(fs::File::create_new(dir.join(PID_FILE))?, "{pid}")?;
	Ok(token)
}

/// Whether there's nothing in a run folder but its marks, so a failed run left
/// nothing there worth a look.
#[must_use]
pub fn only_marks(dir: &Path, project: &str) -> bool {
	let owner = owner_file(project);
	fs::read_dir(dir).is_ok_and(|entries| entries.into_iter().all(|entry| entry.is_ok_and(|entry| entry.file_name() == owner.as_str() || entry.file_name() == PID_FILE)))
}

/// Removes a run folder only when it's a real folder holding this token's owner
/// mark. A link inside it is removed as a link and never followed.
pub fn remove_if_owned(dir: &Path, project: &str, token: &str) -> Removal {
	let Ok(meta) = fs::symlink_metadata(dir) else {
		return Removal::NotOurs("it is gone");
	};
	if is_link(&meta) {
		return Removal::NotOurs("it is a link");
	}
	if !meta.is_dir() {
		return Removal::NotOurs("not a folder");
	}
	let marker = dir.join(owner_file(project));
	if !fs::symlink_metadata(&marker).is_ok_and(|meta| meta.is_file()) {
		return Removal::NotOurs("no owner mark");
	}
	let Ok(text) = fs::read_to_string(&marker) else {
		return Removal::NotOurs("owner mark unreadable");
	};
	if text.lines().next().map(str::trim) != Some(token) {
		return Removal::NotOurs("another run's owner mark");
	}
	match remove_tree(dir, &meta, device(&meta)) {
		Ok(()) => Removal::Removed,
		Err(e) => Removal::Failed(e),
	}
}

#[cfg(not(miri))]
fn register_exit() {
	unsafe extern "C" {
		fn atexit(callback: extern "C" fn()) -> std::ffi::c_int;
	}
	// The test harness has no end-of-run hook. A pass returns from main, and the
	// C runtime's exit runs this. A failed registration only leaves the folder.
	// SAFETY: atexit only stores the function pointer, and remove_at_exit can't
	// unwind.
	let _ = unsafe { atexit(remove_at_exit) };
}

// Miri can't call atexit, and can't make the folder in the first place without
// leaving its isolation.
#[cfg(miri)]
fn register_exit() {}

// Never panic here: a panic in an extern "C" function aborts.
#[cfg_attr(miri, allow(dead_code, reason = "nothing registers it under Miri"))]
extern "C" fn remove_at_exit() {
	let Some(owned) = OWNED.get() else {
		return;
	};
	let mut stderr = io::stderr();
	if PANICKED.load(Ordering::Relaxed) && !only_marks(&owned.dir, &owned.project) {
		let _ = writeln!(stderr, "test files kept in {}", owned.dir.display());
		return;
	}
	match remove_if_owned(&owned.dir, &owned.project, &owned.token) {
		Removal::Removed => {}
		Removal::NotOurs(reason) => {
			let _ = writeln!(stderr, "test run folder: left {} in place: {reason}", owned.dir.display());
		}
		Removal::Failed(e) => {
			let _ = writeln!(stderr, "test run folder: could not remove {}: {e}", owned.dir.display());
		}
	}
}

/// A test's own folder, `<base>/<prefix><tag>_<pid>`, removed when it drops, by
/// a panic too.
#[derive(Debug)]
pub struct Scratch {
	dir: PathBuf,
	base: PathBuf,
	prefix: String,
}

impl Scratch {
	/// Makes an empty one. `base` is made if it's missing, and a link there is
	/// refused. `prefix` names the project and kind, such as
	/// `test_tukfs-hash_unit_`. `tag` is a-z, 0-9, `_` and `-`, and 2 tests never
	/// share one. A folder left at the name by an earlier run with the same pid
	/// is removed first.
	///
	/// # Errors
	///
	/// A bad prefix or tag, a base that's a link, or a failed create.
	pub fn new(base: &Path, prefix: &str, tag: &str) -> io::Result<Scratch> {
		if !prefix_ok(prefix) || !tag_ok(tag) {
			return Err(io::Error::new(ErrorKind::InvalidInput, format!("bad scratch name: {prefix}{tag}")));
		}
		let base = real_base(base)?;
		let dir = base.join(format!("{prefix}{tag}_{}", std::process::id()));
		if fs::symlink_metadata(&dir).is_ok() {
			safe_remove(&dir, &base, prefix)?;
		}
		fs::create_dir(&dir)?;
		Ok(Scratch { dir, base, prefix: prefix.to_string() })
	}

	/// The folder.
	#[must_use]
	pub fn path(&self) -> &Path {
		&self.dir
	}
}

impl std::ops::Deref for Scratch {
	type Target = Path;
	fn deref(&self) -> &Path {
		&self.dir
	}
}

impl AsRef<Path> for Scratch {
	fn as_ref(&self) -> &Path {
		&self.dir
	}
}

impl Drop for Scratch {
	fn drop(&mut self) {
		if let Err(e) = safe_remove(&self.dir, &self.base, &self.prefix) {
			let _ = writeln!(io::stderr(), "left {}: {e}", self.dir.display());
		}
	}
}

/// Removes what killed runs left under `base`: folders [`Scratch`] named with
/// `prefix`, older than `stale`, whose process is gone. Without /proc there's
/// no telling whether a pid is gone, so nothing is removed. Once a process is
/// plenty, so a caller keeps it behind a `Once`.
pub fn sweep(base: &Path, prefix: &str, stale: Duration) {
	let Ok(base) = fs::canonicalize(base) else {
		return;
	};
	let Ok(list) = fs::read_dir(&base) else {
		return;
	};
	if !Path::new("/proc/self").exists() {
		return;
	}
	for entry in list.flatten() {
		let Some(pid) = entry.file_name().to_str().and_then(|name| pid_of(name, prefix)) else {
			continue;
		};
		if pid == std::process::id() || Path::new("/proc").join(pid.to_string()).exists() {
			continue;
		}
		let path = entry.path();
		let old = fs::symlink_metadata(&path).and_then(|meta| meta.modified()).ok().and_then(|at| at.elapsed().ok()).is_some_and(|age| age > stale);
		if old && let Err(e) = safe_remove(&path, &base, prefix) {
			let _ = writeln!(io::stderr(), "left {}: {e}", path.display());
		}
	}
}

/// `remove_dir_all`, but only on what can only be a [`Scratch`] folder: named
/// `<prefix><tag>_<pid>` right under `base`, a real folder with no link on the
/// way, and on unix owned by us and on base's filesystem, which the removal
/// never leaves. A read-only folder a test left inside is made writable first.
///
/// # Errors
///
/// A refusal, with the reason, or the first removal that failed.
pub fn safe_remove(dir: &Path, base: &Path, prefix: &str) -> io::Result<()> {
	let refuse = |why: &str| Err(io::Error::other(format!("not removed, {why}")));
	let named = dir.file_name().and_then(|name| name.to_str()).is_some_and(|name| pid_of(name, prefix).is_some());
	if !named || dir.parent() != Some(base) {
		return refuse("not a scratch folder");
	}
	let meta = fs::symlink_metadata(dir)?;
	if is_link(&meta) || !meta.is_dir() {
		return refuse("a link or not a folder");
	}
	if fs::canonicalize(dir)? != dir {
		return refuse("a link on the way");
	}
	if !owned_by_us(&meta) {
		return refuse("not ours");
	}
	remove_tree(dir, &meta, device(&meta))
}

// The base as itself, with no link in it, so a scratch path under it
// canonicalizes to the same path.
fn real_base(base: &Path) -> io::Result<PathBuf> {
	match fs::create_dir(base) {
		Err(e) if e.kind() != ErrorKind::AlreadyExists => return Err(e),
		_ => {}
	}
	let real = fs::canonicalize(base)?;
	let meta = fs::symlink_metadata(&real)?;
	if is_link(&fs::symlink_metadata(base)?) || !meta.is_dir() {
		return Err(io::Error::other(format!("{} is a link or not a folder", base.display())));
	}
	Ok(real)
}

fn prefix_ok(prefix: &str) -> bool {
	!prefix.is_empty() && !prefix.contains(['/', '\\']) && prefix != "." && prefix != ".."
}

fn tag_ok(tag: &str) -> bool {
	!tag.is_empty() && tag.bytes().all(|b| b.is_ascii_lowercase() || b.is_ascii_digit() || b == b'_' || b == b'-')
}

// The pid in a name Scratch gives, or None for any other name.
fn pid_of(name: &str, prefix: &str) -> Option<u32> {
	let (tag, pid) = name.strip_prefix(prefix)?.rsplit_once('_')?;
	let digits = !pid.is_empty() && !pid.starts_with('0') && pid.bytes().all(|b| b.is_ascii_digit());
	if !tag_ok(tag) || !digits {
		return None;
	}
	pid.parse().ok()
}

fn remove_tree(dir: &Path, meta: &Metadata, root_device: u64) -> io::Result<()> {
	if device(meta) != root_device {
		return Err(io::Error::other(format!("not removed, {} is on another filesystem", dir.display())));
	}
	make_listable(dir, meta)?;
	for entry in fs::read_dir(dir)? {
		let path = entry?.path();
		let inner = fs::symlink_metadata(&path)?;
		if inner.is_dir() && !is_link(&inner) {
			remove_tree(&path, &inner, root_device)?;
		} else if let Err(e) = fs::remove_file(&path) {
			// a link to a folder on Windows is removed as a folder
			if !(cfg!(windows) && is_link(&inner)) {
				return Err(e);
			}
			fs::remove_dir(&path)?;
		}
	}
	fs::remove_dir(dir)
}

fn is_link(meta: &Metadata) -> bool {
	#[cfg(windows)]
	{
		use std::os::windows::fs::MetadataExt as _;
		// FILE_ATTRIBUTE_REPARSE_POINT, which junctions have too
		if meta.file_attributes() & 0x400 != 0 {
			return true;
		}
	}
	meta.file_type().is_symlink()
}

#[cfg(unix)]
fn device(meta: &Metadata) -> u64 {
	use std::os::unix::fs::MetadataExt as _;
	meta.dev()
}

// Windows has no stable device number, so the same-filesystem check is unix only.
#[cfg(not(unix))]
fn device(_meta: &Metadata) -> u64 {
	0
}

// A test can leave a folder it made read-only.
#[cfg(unix)]
fn make_listable(dir: &Path, meta: &Metadata) -> io::Result<()> {
	use std::os::unix::fs::PermissionsExt as _;
	if meta.permissions().mode() & 0o700 != 0o700 {
		fs::set_permissions(dir, fs::Permissions::from_mode(0o700))?;
	}
	Ok(())
}

#[cfg(not(unix))]
#[allow(clippy::unnecessary_wraps, reason = "matches the unix one")]
fn make_listable(_dir: &Path, _meta: &Metadata) -> io::Result<()> {
	Ok(())
}

#[cfg(unix)]
fn owned_by_us(meta: &Metadata) -> bool {
	use std::os::unix::fs::MetadataExt as _;
	meta.uid() == effective_uid()
}

#[cfg(all(unix, not(miri)))]
fn effective_uid() -> u32 {
	unsafe extern "C" {
		fn geteuid() -> u32;
	}
	// SAFETY: geteuid takes nothing and can't fail.
	unsafe { geteuid() }
}

// Miri's geteuid makes one up, so a folder made under Miri with its isolation
// off would never read as ours. /proc/self is owned by the real one.
#[cfg(all(unix, miri))]
fn effective_uid() -> u32 {
	use std::os::unix::fs::MetadataExt as _;
	fs::metadata("/proc/self").map_or(u32::MAX, |meta| meta.uid())
}

#[cfg(not(unix))]
fn owned_by_us(_meta: &Metadata) -> bool {
	true
}
