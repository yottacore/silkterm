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
//!
//! A folder is held open from its checks to its removal, and on unix it's walked by descriptor, so a link swapped in after the checks is never followed.

use crate::time;
use held::Held;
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
	static BEFORE_REMOVAL: Cell<Option<fn(&Path)>> = const { Cell::new(None) };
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

/// For a test that changes a folder between its checks and its removal: [`remove_if_owned`] and [`safe_remove`] call `seam` with the folder's path on this thread once the checks pass. `None` takes it out.
#[doc(hidden)]
pub fn before_removal(seam: Option<fn(&Path)>) {
	BEFORE_REMOVAL.set(seam);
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
	let folder = match Held::open(dir, &meta) {
		Ok(folder) => folder,
		Err(e) if e.kind() == ErrorKind::NotFound => return Removal::NotOurs("it is gone"),
		Err(e) => return Removal::Failed(e),
	};
	let text = match folder.read_file(&owner_file(project)) {
		Ok(text) => text,
		Err(e) if e.kind() == ErrorKind::NotFound => return Removal::NotOurs("no owner mark"),
		Err(_) => return Removal::NotOurs("owner mark unreadable"),
	};
	if text.lines().next().map(str::trim) != Some(token) {
		return Removal::NotOurs("another run's owner mark");
	}
	if let Some(seam) = BEFORE_REMOVAL.get() {
		seam(dir);
	}
	match folder.remove() {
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
	let folder = Held::open(dir, &meta)?;
	if let Some(seam) = BEFORE_REMOVAL.get() {
		seam(dir);
	}
	folder.remove()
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

// A folder held open from its checks to its removal, read and emptied through its own descriptor. A link swapped in after the checks is never opened, and a folder on another filesystem is left (2026120908410009).
#[cfg(all(unix, not(miri)))]
mod held {
	use std::ffi::{CStr, CString, OsStr};
	use std::fs::{self, File, Metadata};
	use std::io::{self, ErrorKind, Read as _};
	use std::os::fd::{AsRawFd as _, FromRawFd as _, IntoRawFd as _, OwnedFd};
	use std::os::unix::ffi::OsStrExt as _;
	use std::os::unix::fs::{MetadataExt as _, OpenOptionsExt as _, PermissionsExt as _};
	use std::path::Path;

	pub(super) struct Held {
		parent: File,
		name: CString,
		dir: File,
	}

	impl Held {
		/// `meta` is what the checks read by path, and the folder opened has to be that one.
		pub(super) fn open(path: &Path, meta: &Metadata) -> io::Result<Held> {
			let (Some(parent), Some(name)) = (path.parent(), path.file_name()) else {
				return Err(io::Error::other(format!("not removed, {} has no parent", path.display())));
			};
			let parent = if parent.as_os_str().is_empty() { Path::new(".") } else { parent };
			let parent = fs::OpenOptions::new().read(true).custom_flags(libc::O_DIRECTORY).open(parent)?;
			let name = c_name(name)?;
			let dir = open_dir_at(&parent, &name)?;
			let now = dir.metadata()?;
			if now.dev() != meta.dev() || now.ino() != meta.ino() {
				return Err(io::Error::other(format!("not removed, {} changed while it was checked", path.display())));
			}
			Ok(Held { parent, name, dir })
		}

		/// A regular file right in the folder. `NotFound` for a link or anything else at the name.
		pub(super) fn read_file(&self, name: &str) -> io::Result<String> {
			let name = c_name(OsStr::new(name))?;
			// O_NONBLOCK so a fifo at the name can't hang the open
			// SAFETY: the folder's descriptor is open for as long as self, and name is a NUL-terminated string.
			let fd = unsafe { libc::openat(self.dir.as_raw_fd(), name.as_ptr(), libc::O_RDONLY | libc::O_NOFOLLOW | libc::O_NONBLOCK | libc::O_CLOEXEC) };
			let mut file = match owned(fd) {
				Ok(fd) => File::from(fd),
				Err(e) if e.raw_os_error() == Some(libc::ELOOP) => return Err(io::Error::new(ErrorKind::NotFound, "a link")),
				Err(e) => return Err(e),
			};
			if !file.metadata()?.is_file() {
				return Err(io::Error::new(ErrorKind::NotFound, "not a file"));
			}
			let mut text = String::new();
			file.read_to_string(&mut text)?;
			Ok(text)
		}

		pub(super) fn remove(self) -> io::Result<()> {
			let device = self.dir.metadata()?.dev();
			empty(&self.dir, device)?;
			// Whatever is at the name now has to be an empty folder for this to take it.
			unlink_at(&self.parent, &self.name, libc::AT_REMOVEDIR)
		}
	}

	fn empty(dir: &File, device: u64) -> io::Result<()> {
		let meta = dir.metadata()?;
		if meta.dev() != device {
			return Err(io::Error::other("not removed, a folder in it is on another filesystem"));
		}
		// a test can leave a folder it made read-only
		if meta.mode() & 0o700 != 0o700 {
			dir.set_permissions(fs::Permissions::from_mode(0o700))?;
		}
		for name in names(dir)? {
			match open_dir_at(dir, &name) {
				Ok(inner) => {
					empty(&inner, device)?;
					unlink_at(dir, &name, libc::AT_REMOVEDIR)?;
				}
				Err(e) if matches!(e.raw_os_error(), Some(libc::ENOTDIR | libc::ELOOP)) => unlink_at(dir, &name, 0)?,
				Err(e) => return Err(e),
			}
		}
		Ok(())
	}

	// A folder its owner can't read is made readable first, without following a link at the name. Where the C library can't do that (glibc before 2.32), the folder is left.
	fn open_dir_at(parent: &File, name: &CStr) -> io::Result<File> {
		let open = || {
			// SAFETY: parent is an open descriptor, and name is a NUL-terminated string.
			owned(unsafe { libc::openat(parent.as_raw_fd(), name.as_ptr(), libc::O_RDONLY | libc::O_DIRECTORY | libc::O_NOFOLLOW | libc::O_CLOEXEC) }).map(File::from)
		};
		match open() {
			Err(e) if e.kind() == ErrorKind::PermissionDenied => {
				// SAFETY: as above.
				if unsafe { libc::fchmodat(parent.as_raw_fd(), name.as_ptr(), 0o700, libc::AT_SYMLINK_NOFOLLOW) } != 0 {
					return Err(e);
				}
				open()
			}
			opened => opened,
		}
	}

	// Read through a descriptor of its own on the same folder, so the listing can't come from whatever is at the path now. A read error ends the list early, and the folder's removal then fails as not empty.
	fn names(dir: &File) -> io::Result<Vec<CString>> {
		let here = open_dir_at(dir, c".")?;
		// SAFETY: here is an open folder descriptor, and fdopendir takes it over only when it succeeds.
		let stream = unsafe { libc::fdopendir(here.as_raw_fd()) };
		if stream.is_null() {
			return Err(io::Error::last_os_error());
		}
		let _ = here.into_raw_fd();
		let mut names = Vec::new();
		loop {
			// SAFETY: stream is open until the closedir below.
			let entry = unsafe { libc::readdir(stream) };
			if entry.is_null() {
				break;
			}
			// SAFETY: readdir's entry stays valid until the next readdir on the stream, and d_name is NUL-terminated.
			let name = unsafe { CStr::from_ptr((*entry).d_name.as_ptr()) };
			if name != c"." && name != c".." {
				names.push(name.to_owned());
			}
		}
		// SAFETY: stream came from fdopendir and isn't used again.
		unsafe { libc::closedir(stream) };
		Ok(names)
	}

	fn unlink_at(dir: &File, name: &CStr, flags: libc::c_int) -> io::Result<()> {
		// SAFETY: dir is an open descriptor, and name is a NUL-terminated string.
		if unsafe { libc::unlinkat(dir.as_raw_fd(), name.as_ptr(), flags) } == 0 { Ok(()) } else { Err(io::Error::last_os_error()) }
	}

	fn owned(fd: libc::c_int) -> io::Result<OwnedFd> {
		if fd < 0 {
			return Err(io::Error::last_os_error());
		}
		// SAFETY: a descriptor openat just returned, owned by nothing else.
		Ok(unsafe { OwnedFd::from_raw_fd(fd) })
	}

	fn c_name(name: &OsStr) -> io::Result<CString> {
		CString::new(name.as_bytes()).map_err(|_| io::Error::new(ErrorKind::InvalidInput, "a NUL in a name"))
	}
}

// std's remove_dir_all works through handles on Windows and opens a junction as itself, so one swapped in is removed as a link. Under Miri it goes by path, which only tests reach.
#[cfg(any(not(unix), miri))]
mod held {
	use std::fs::{self, Metadata};
	use std::io::{self, ErrorKind};
	use std::path::{Path, PathBuf};

	pub(super) struct Held(PathBuf);

	impl Held {
		#[allow(clippy::unnecessary_wraps, reason = "matches the unix one")]
		pub(super) fn open(path: &Path, _meta: &Metadata) -> io::Result<Held> {
			Ok(Held(path.to_path_buf()))
		}

		pub(super) fn read_file(&self, name: &str) -> io::Result<String> {
			let path = self.0.join(name);
			if !fs::symlink_metadata(&path)?.is_file() {
				return Err(io::Error::new(ErrorKind::NotFound, "not a file"));
			}
			fs::read_to_string(path)
		}

		pub(super) fn remove(self) -> io::Result<()> {
			fs::remove_dir_all(&self.0)
		}
	}
}
