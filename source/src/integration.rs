// SPDX-License-Identifier: GPL-2.0-or-later
// Copyright © 2026 Jim Collier [ID: 2უNაɘ«҂թȹɤξπ๙¿ձϖ]

//! What gets set up in the shells this terminal starts: a block in PowerShell
//! profiles that reports the directory, and a git-aware prompt for both
//! PowerShell and bash.
//!
//! The PowerShell half:
//!
//! Every other shell changes its own process's directory, so the system can be
//! asked where it is (see `cwd.rs`). PowerShell keeps its location to itself,
//! so it has to report it, and the block is put in the profile rather than
//! asking every user to paste it in. The limits are in design.md, "The shell
//! list and how it is filled":
//!
//! - Only a profile that doesn't report anything is touched. Our marker, or any
//!   other OSC 7 or OSC 9;9 in the file, such as a Windows Terminal setup, means
//!   it's handled already.
//! - The file is only appended to, once, after a copy is kept beside it. The
//!   marker makes a second launch a no-op. The block itself is kept current in
//!   place, since it gains things over time. That edit is safe only because the
//!   region is between our own 2 markers. A stored shell entry has no such
//!   markers, which is why that list is only ever added to.
//! - Deleting the block switches it off. A note beside the account's own
//!   config, whatever `--config` names, lists the profiles written to, so one
//!   that had the block and doesn't any more is left alone. Without the note
//!   the next launch put the block back, since the marker went with it.
//!   `shell.integration` switches the whole thing off.
//! - A profile that doesn't decode as UTF-8 is left alone. 5.1 writes UTF-16 by
//!   default, and appending to a file that can't be read replaces it.
//! - A shell whose execution policy would refuse the profile is left alone.
//!   Windows PowerShell 5.1 is at Restricted by default on desktop Windows, and
//!   a profile written for it turned every launch into a red error. Changing
//!   somebody's execution policy isn't ours to do.
//! - It runs on the shell-scan thread, well after the window is up, because
//!   asking PowerShell where its profile is means starting one.
//!
//! The block also has the prompt in it, rather than calling a script beside
//! the config the way the bash half does. A prompt is drawn after every
//! command, and starting a process that often on Windows isn't free.
//!
//! The bash half is smaller. It's off by default. When on, bash takes
//! `PROMPT_COMMAND` from its environment, which sets PS1 before every prompt,
//! so it replaces a PS1 from the rc files. Debian's own files set one, so
//! yielding to it would mean never showing. An rc file that sets its own
//! `PROMPT_COMMAND` still wins. Nothing is written into anyone's rc file, and
//! switching it off is a setting. The script is sourced once per shell, so
//! outside a git working tree a prompt starts no process.

use std::path::{Path, PathBuf};

use anyhow::Context as _;

use crate::config;
use crate::shells::Found;

/// The block, and the marker that says it's already there. Compiled in so the
/// binary is the one source of it. `shell-integration.md` has the same text for
/// anyone adding it by hand, and a test checks that the 2 match.
///
/// It's written as plain UTF-8 with no byte-order mark, which Windows
/// PowerShell 5.1 reads as ANSI, so the block has to stay ASCII and the glyphs
/// its prompt draws are written as code points.
pub const SNIPPET: &str = include_str!("shell_integration.ps1");
// Named, since this module compares and rewrites line endings a lot, and an
// escape is easy to get wrong.
const LF: &str = "\n";
const CRLF: &str = "\r\n";
const NL: char = '\n';

pub const MARKER: &str = "# >>> SilkTerm shell integration >>>";
pub const END_MARKER: &str = "# <<< SilkTerm shell integration <<<";

/// A file that already has either sequence reports by itself, through our block
/// or somebody else's setup, and isn't ours to edit.
pub fn already_reports(profile: &str) -> bool {
	profile.contains(MARKER) || profile.contains("]9;9;") || profile.contains("]7;file:")
}

/// The profile with the block on the end, separated by a blank line and starting
/// on one of its own. Existing content is never rewritten, only followed.
pub fn with_block(profile: &str, newline: &str) -> String {
	let block = SNIPPET.replace("\r\n", "\n").replace('\n', newline);
	if profile.trim().is_empty() {
		return block;
	}
	let mut out = profile.to_string();
	if !out.ends_with('\n') {
		out.push_str(newline);
	}
	out.push_str(newline);
	out.push_str(&block);
	out
}

/// The PowerShell programs among a scan's findings, one per program. A shell is
/// named by its argv, so the program is the first word of it; the no-startup-file
/// twins collapse into the same program, and their profile is the same file.
pub fn powershells(found: &[Found]) -> Vec<String> {
	let mut out: Vec<String> = Vec::new();
	for entry in found {
		let Ok(argv) = crate::cli::shell_split(&entry.command) else {
			continue;
		};
		let Some(program) = argv.first() else {
			continue;
		};
		if !is_powershell(program) {
			continue;
		}
		// Windows hands the same file back under more than one spelling of its
		// path (%SystemRoot% is C:\WINDOWS, PATH says C:\Windows), and each
		// one costs a shell launched to ask it the same question and a second
		// copy of the same diagnostic.
		let same = |seen: &String| {
			if cfg!(windows) { seen.eq_ignore_ascii_case(program) } else { seen == program }
		};
		if !out.iter().any(same) {
			out.push(program.clone());
		}
	}
	out
}

// Whether this program is a PowerShell. Matched on the base name the way the
// shell table is, lowercased with `.exe` dropped, so a full path gives the same
// result as a bare name, and `pwsh-preview` counts too.
fn is_powershell(program: &str) -> bool {
	let base = program_base(program);
	base == "powershell" || base == "pwsh" || base.starts_with("pwsh-")
}

// A program's name with no directory, lowercased and `.exe` dropped. Unlike
// `shells::base_name` this splits on both separators on every platform, since a
// Windows path is passed to it on any of them and Path would return the whole
// string for one on unix.
fn program_base(program: &str) -> String {
	let base = program.rsplit(['/', '\\']).next().unwrap_or(program).to_ascii_lowercase();
	match base.strip_suffix(".exe") {
		Some(stem) => stem.to_string(),
		None => base,
	}
}

/// Put the block in every PowerShell profile that reports nothing. Called on the
/// shell-scan thread. A failure prints a line and goes on to the next profile.
pub fn install(found: &[Found]) {
	if !config::settings().shell_integration {
		return;
	}
	let mut done: Vec<PathBuf> = Vec::new();
	for program in powershells(found) {
		let Some((profile, policy)) = ask_shell(&program) else {
			continue;
		};
		if !policy_runs_scripts(&policy) {
			let answer = if policy.is_empty() { "no answer" } else { &policy };
			eprintln!("{}: {program} won't run profile scripts ({answer}), so its profile was left alone. See shell-integration.md", config::APP_NAME);
			continue;
		}
		// 2 PowerShells can share a profile; only look at each file once
		if done.contains(&profile) {
			continue;
		}
		install_into(&profile);
		done.push(profile);
	}
}

// Ask a PowerShell where its own profile is. It can't be worked out from
// outside, since the Documents folder can be redirected and the file differs
// per host and version. On Windows starting one opens a console, hence
// CREATE_NO_WINDOW, so nothing flashes over the terminal after launch.
fn ask_shell(program: &str) -> Option<(PathBuf, String)> {
	query_shell(program, PROFILE_QUERY)
}

// Both facts in one launch: where the profile is, and whether this shell would
// even run it. A piped answer is written in the console's code page, IBM437 on
// an English Windows, so a path outside ASCII came back with U+FFFD in it and
// the block went into a new file no shell reads. The path comes back as the hex
// of its UTF-8 bytes instead, which no code page can change.
const PROFILE_QUERY: &str = "[BitConverter]::ToString([Text.Encoding]::UTF8.GetBytes($PROFILE)); Get-ExecutionPolicy";

fn query_shell(program: &str, query: &str) -> Option<(PathBuf, String)> {
	let mut command = std::process::Command::new(program);
	command.args(["-NoProfile", "-NonInteractive", "-Command", query]);
	#[cfg(windows)]
	{
		use std::os::windows::process::CommandExt;
		const CREATE_NO_WINDOW: u32 = 0x0800_0000;
		command.creation_flags(CREATE_NO_WINDOW);
	}
	// The exit status isn't read. On a locked-down box the policy query fails:
	// Get-ExecutionPolicy is in a module whose manifest is a script file, so
	// Restricted stops it loading and the shell exits non-zero, while the
	// profile path still comes back on stdout. Reading only the status turned
	// that into silence.
	let output = command.output().ok()?;
	parse_answer(&String::from_utf8_lossy(&output.stdout))
}

// Anything that isn't the hex this asked for writes nothing, since a guess at
// a path is how a profile nobody loads gets created.
fn parse_answer(answer: &str) -> Option<(PathBuf, String)> {
	let mut lines = answer.lines().map(str::trim).filter(|line| !line.is_empty());
	let bytes = lines.next()?.split('-').map(|pair| (pair.len() == 2).then(|| u8::from_str_radix(pair, 16).ok()).flatten()).collect::<Option<Vec<u8>>>()?;
	let path = String::from_utf8(bytes).ok()?;
	let policy = lines.next().unwrap_or_default().to_string();
	Some((PathBuf::from(path), policy))
}

// Whether this shell would load a profile it found. Windows PowerShell 5.1 is
// at Restricted by default, and a profile written for it turned every launch
// into a red execution-policy error. An answer that isn't recognized, or no
// answer, counts as no, since then the worst case is a feature that stays off
// rather than an error at every prompt.
fn policy_runs_scripts(policy: &str) -> bool {
	matches!(policy.trim().to_ascii_lowercase().as_str(), "remotesigned" | "unrestricted" | "bypass")
}

/// The profile with our block brought up to date, or None when there's no block
/// of ours or it's already current. Only the text between the 2 markers
/// changes. An opening marker with no closing one isn't a block we finished
/// writing, so it isn't replaced either.
pub fn refreshed_block(profile: &str, newline: &str) -> Option<String> {
	let start = profile.find(MARKER)?;
	let end_marker = profile[start..].find(END_MARKER)? + start;
	let end = profile[end_marker..].find(NL).map_or(profile.len(), |nl| end_marker + nl + 1);
	let block = SNIPPET.replace(CRLF, LF).replace(NL, newline);
	if profile[start..end].replace(CRLF, LF) == block.replace(CRLF, LF) {
		return None;
	}
	Some(format!("{}{block}{}", &profile[..start], &profile[end..]))
}

// What is in a profile now, ready to be edited. `Ok(None)` is "nothing there
// yet". An error means the file isn't ours to touch: a profile that doesn't
// decode as UTF-8 used to arrive here as an empty string, and appending to that
// replaced the whole file. Windows PowerShell 5.1 writes UTF-16 by default, so
// that's an ordinary profile rather than a broken one.
fn read_profile(profile: &Path) -> anyhow::Result<Option<String>> {
	match std::fs::read(profile) {
		Err(e) if e.kind() == std::io::ErrorKind::NotFound => Ok(None),
		Err(e) => Err(e).with_context(|| format!("couldn't read {}", profile.display())),
		Ok(bytes) => String::from_utf8(bytes).map(Some).map_err(|_| anyhow::anyhow!("{} isn't UTF-8, so it was left alone. Add the block by hand (see shell-integration.md)", profile.display())),
	}
}

// Keep what's there under a name that says where it came from, and never over a
// backup already made, since that one has the original. Only a plain file
// counts as that copy. A link at the name, dangling or not, isn't followed,
// since a profile often has tokens in it, and the copy gets the profile's mode.
fn backup_once(profile: &Path, existing: &str) -> bool {
	use std::io::Write;
	if existing.trim().is_empty() {
		return true;
	}
	let backup = profile.with_extension("ps1.silkterm-backup");
	let refuse = |why: String| {
		eprintln!("{}: couldn't back up {}, so it was left alone: {why}", config::APP_NAME, profile.display());
		false
	};
	match std::fs::symlink_metadata(&backup) {
		Ok(meta) if meta.is_file() => return true,
		Ok(_) => return refuse(format!("{} isn't a plain file", backup.display())),
		Err(_) => {}
	}
	let mut opts = std::fs::OpenOptions::new();
	opts.write(true).create_new(true);
	#[cfg(unix)]
	std::os::unix::fs::OpenOptionsExt::mode(&mut opts, 0o600);
	let mut file = match opts.open(&backup) {
		Ok(file) => file,
		Err(e) => return refuse(e.to_string()),
	};
	#[cfg(unix)]
	if let Ok(meta) = std::fs::metadata(profile) {
		let _ = file.set_permissions(meta.permissions());
	}
	if let Err(e) = file.write_all(existing.as_bytes()) {
		drop(file);
		let _ = std::fs::remove_file(&backup);
		return refuse(e.to_string());
	}
	true
}

// The settings file's writer: an interrupted write can't leave a profile
// half-replaced, a linked profile is written through its link, the mode is kept,
// and no link at a temp name is written through. A read-only profile is somebody
// saying no, so it is refused rather than replaced.
fn write_atomic(path: &Path, text: &str) -> anyhow::Result<()> {
	if std::fs::metadata(path).is_ok_and(|meta| meta.permissions().readonly()) {
		anyhow::bail!("couldn't write {}: it's read-only", path.display());
	}
	config::write_config_atomic(path, text).with_context(|| format!("couldn't write {}", path.display()))
}

// Profiles we have written to before, one path per line.
//
// Deleting the block is documented as how to switch this off, and without a note
// of our own it wasn't: with the block gone there is no marker and no reporting
// sequence, so the next launch put it straight back. A profile on this list that
// no longer has the block was emptied on purpose.
//
// The profiles are the account's, so the note is too. Kept beside a `--config`
// file, a launch with one found no note and put a deleted block back.
fn installed_record() -> Option<PathBuf> {
	Some(config::native_data_dir()?.join("shell-integration.installed"))
}

fn already_installed(record: Option<&Path>, profile: &Path) -> bool {
	let Some(record) = record else {
		return false;
	};
	let Ok(text) = std::fs::read_to_string(record) else {
		return false;
	};
	let want = profile.to_string_lossy();
	text.lines().any(|line| line.trim() == want)
}

fn note_installed(record: Option<&Path>, profile: &Path) {
	let Some(record) = record.filter(|r| config::may_write(r)) else {
		return;
	};
	if already_installed(Some(record), profile) {
		return;
	}
	if let Some(parent) = record.parent() {
		let _ = std::fs::create_dir_all(parent);
	}
	let line = format!("{}\n", profile.display());
	let opened = std::fs::OpenOptions::new().create(true).append(true).open(record);
	if let Ok(mut file) = opened {
		use std::io::Write;
		let _ = file.write_all(line.as_bytes());
	}
}

fn install_into(profile: &Path) {
	install_into_with(profile, installed_record().as_deref());
}

fn install_into_with(profile: &Path, record: Option<&Path>) {
	let existing = match read_profile(profile) {
		Ok(text) => text.unwrap_or_default(),
		Err(why) => {
			eprintln!("{}: {why:#}", config::APP_NAME);
			return;
		}
	};
	// a profile is read by the platform's own shell, so it gets the platform's
	// line ending rather than whatever the compiled-in copy has
	let newline = if cfg!(windows) { CRLF } else { LF };
	// already ours: the only thing left to do is bring it up to date
	if existing.contains(MARKER) {
		// An earlier build may have put it there without noting it, and a deleted
		// block with no note comes straight back.
		note_installed(record, profile);
		if let Some(updated) = refreshed_block(&existing, newline) {
			if !backup_once(profile, &existing) {
				return;
			}
			match write_atomic(profile, &updated) {
				Ok(()) => eprintln!("{}: updated the shell integration block in {}", config::APP_NAME, profile.display()),
				Err(e) => eprintln!("{}: {e:#}", config::APP_NAME),
			}
		}
		return;
	}
	if already_reports(&existing) {
		return;
	}
	// put there once and taken out since: that is how this is switched off
	if already_installed(record, profile) {
		return;
	}
	if !backup_once(profile, &existing) {
		return;
	}
	if let Some(parent) = profile.parent()
		&& let Err(e) = std::fs::create_dir_all(parent)
	{
		eprintln!("{}: {}: {e}", config::APP_NAME, parent.display());
		return;
	}
	match write_atomic(profile, &with_block(&existing, newline)) {
		Ok(()) => {
			note_installed(record, profile);
			eprintln!("{}: added shell integration to {}. New tabs and panes will open in the shell's current directory. See shell-integration.md", config::APP_NAME, profile.display());
		}
		Err(e) => eprintln!("{}: {e:#}", config::APP_NAME),
	}
}

// The prompt script itself, compiled in so the binary is the one source of it.
// x9ps1-git is a separate MIT project by the same author, and this is a copy of its `bin/x9ps1-git`, with the version in its own header. There is one local change, to keep when the copy is taken again. Its host color table is cut to a commented example, so no machine names are included. The powerline block colors match in x9ps1-git, this copy, and `shell_integration.ps1`, so change all 3 together.
const BASH_PROMPT: &str = include_str!("x9ps1-git.bash");

// What the script is called once it's on disk. No extension, since it also
// works by hand from a PATH directory.
const BASH_PROMPT_FILE: &str = "x9ps1-git";

// Whether this program is bash. Same base-name matching as `is_powershell`, so
// Git Bash and a full path both count, while `sh`, which may be dash, doesn't.
fn is_bash(program: &str) -> bool {
	program_base(program) == "bash"
}

// The PROMPT_COMMAND a bash pane is given, for a script sitting at `path`.
//
// The script is sourced into the pane's own shell, which only defines its
// functions, so a prompt is a function call and starts no process outside a
// git working tree. Running it as `"$BASH" script` cost a new bash every
// prompt. A bash started inside the pane inherits PROMPT_COMMAND but not the
// functions, hence the check rather than a one-time source. Sourcing needs no
// execute bit and nothing on PATH. The path is written with forward slashes and
// single-quoted, which every bash takes, a Windows one included, where a
// backslash inside quotes would be read as an escape.
fn prompt_command(path: &Path) -> String {
	let quoted = path.display().to_string().replace('\\', "/").replace('\'', "'\\''");
	format!("{{ declare -F {BASH_PROMPT_FN} >/dev/null || . '{quoted}'; }} && {BASH_PROMPT_FN}")
}

// What x9ps1-git defines for PROMPT_COMMAND to call once it is sourced.
const BASH_PROMPT_FN: &str = "fX9ps1Git_SetPs1";

// Put the script in the data directory, once per run, and say where it is.
// Rewritten whenever it differs, so an updated SilkTerm comes with an updated
// prompt rather than leaving the first copy standing forever.
fn bash_prompt_path() -> Option<&'static Path> {
	static PATH: std::sync::OnceLock<Option<PathBuf>> = std::sync::OnceLock::new();
	PATH.get_or_init(|| {
		let dir = config::data_dir()?;
		let path = dir.join(BASH_PROMPT_FILE);
		if std::fs::read_to_string(&path).is_ok_and(|held| held == BASH_PROMPT) {
			return Some(path);
		}
		if !config::may_write(&path) {
			return None;
		}
		std::fs::create_dir_all(&dir).ok()?;
		match std::fs::write(&path, BASH_PROMPT) {
			Ok(()) => Some(path),
			Err(e) => {
				eprintln!("{}: couldn't write {}: {e}", config::APP_NAME, path.display());
				None
			}
		}
	})
	.as_deref()
}

/// How the git-aware prompts look.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum PromptStyle {
	Powerline,
	Plain,
}

impl config::Choice for PromptStyle {
	// the order the dialog's options are in
	const ALL: &'static [Self] = &[Self::Powerline, Self::Plain];

	fn key(self) -> &'static str {
		match self {
			Self::Powerline => "powerline",
			Self::Plain => "plain",
		}
	}
}

fn gets_bash_prompt(on: bool, command: Option<&[String]>) -> bool {
	on && command.and_then(<[String]>::first).is_some_and(|program| is_bash(program))
}

/// The environment a pane about to run `command` should start with, on top of what it inherits. Every pane gets the prompt style, since PowerShell can be started from any shell, and a window opened from another's pane would inherit that one's. Only bash gets the prompt itself, and only when the setting is on.
pub fn pane_env(command: Option<&[String]>) -> Vec<(String, String)> {
	let settings = config::settings();
	let mut env = vec![("X9PS1_STYLE".to_string(), config::Choice::key(settings.prompt_style).to_string())];
	if gets_bash_prompt(settings.bash_prompt, command)
		&& let Some(path) = bash_prompt_path()
	{
		env.push(("PROMPT_COMMAND".to_string(), prompt_command(path)));
	}
	env
}

#[cfg(test)]
mod tests {
	use super::{BASH_PROMPT, END_MARKER, LF, MARKER, SNIPPET, already_reports, is_bash, is_powershell, powershells, prompt_command, refreshed_block, with_block};
	use crate::shells::Found;
	use std::path::{Path, PathBuf};

	// A launch with `--config` kept its own note of the profiles written to, found
	// it empty, and put back a block the user had deleted.
	// Test ID: detst
	#[test]
	fn a_config_named_on_the_command_line_reads_the_accounts_profile_note() {
		let _guard = crate::config::test_config_lock();
		let _ = crate::config::settings();
		let dir = crate::testdir::run_dir().join(format!("silkterm_intalt_{}", std::process::id()));
		crate::config::set_config_override(dir.join("alt.shcl"));
		let record = super::installed_record();
		assert!(record.is_some(), "no data dir for the account");
		assert_eq!(record, crate::config::native_data_dir().map(|d| d.join("shell-integration.installed")));
		assert!(!record.unwrap().starts_with(&dir), "the note follows the config");
	}

	// sh may be dash, and a shell named by a full path is the usual case on
	// Windows, so both have to give the result a bare `bash` does.
	// Test ID: dbzdw
	#[test]
	fn only_bash_is_offered_the_bash_prompt() {
		assert!(is_bash("bash"));
		assert!(is_bash("/usr/bin/bash"));
		assert!(is_bash("C:\\Program Files\\Git\\bin\\bash.exe"));
		assert!(!is_bash("sh"));
		assert!(!is_bash("zsh"));
		assert!(!is_bash("wsl.exe"));
	}

	// A profile that can't be read is named first, then the reason, which is
	// the source error kept under it.
	// Test ID: ddkte
	#[test]
	fn an_unreadable_profile_names_the_file_then_why() {
		let dir = crate::testdir::run_dir().join(format!("silkterm_unreadprof_{}", std::process::id()));
		std::fs::create_dir_all(&dir).unwrap();
		// a folder at the profile's name reads as an error everywhere
		let said = format!("{:#}", super::read_profile(&dir).expect_err("a folder"));
		let head = format!("couldn't read {}: ", dir.display());
		assert!(said.starts_with(&head) && said.len() > head.len(), "{said}");
		let _ = std::fs::remove_dir_all(&dir);
	}

	// Windows writes the answer in the console's code page, so a path is only
	// believed as the hex the query asks for. An empty profile gives an empty
	// first line, and the policy that then comes first isn't hex.
	// Test ID: dcqa4
	#[test]
	fn a_profile_path_is_read_from_its_hex_and_nothing_else() {
		let jose = "C:\\Users\\Jos\u{e9}\\Documents\\WindowsPowerShell\\Microsoft.PowerShell_profile.ps1";
		let hex = jose.bytes().map(|byte| format!("{byte:02X}")).collect::<Vec<_>>().join("-");
		let (path, policy) = super::parse_answer(&format!("{hex}\r\nRemoteSigned\r\n")).unwrap();
		assert_eq!(path, std::path::PathBuf::from(jose));
		assert_eq!(policy, "RemoteSigned");
		// what the old query got back on vm925w: the path itself, in IBM437
		let mangled = String::from_utf8_lossy(b"C:\\Users\\Jos\x82\\Documents\r\nRemoteSigned\r\n");
		assert_eq!(super::parse_answer(&mangled), None);
		assert_eq!(super::parse_answer("\r\nRemoteSigned\r\n"), None);
		assert_eq!(super::parse_answer("C3-28\r\nRemoteSigned\r\n"), None, "not UTF-8");
		assert_eq!(super::parse_answer(""), None);
	}

	// The same through each real PowerShell installed. On Windows this is the
	// case that failed, in both 5.1 and 7; elsewhere it checks the query parses.
	// Test ID: dcqa5
	#[test]
	#[cfg_attr(miri, ignore = "Miri can't start a process")]
	fn a_powershell_names_a_profile_outside_ascii() {
		let query = super::PROFILE_QUERY.replace("$PROFILE", "('C:\\Users\\Jos' + [char]0xE9 + '\\Documents\\profile.ps1')");
		let want = std::path::PathBuf::from("C:\\Users\\Jos\u{e9}\\Documents\\profile.ps1");
		for program in ["pwsh", "powershell.exe"] {
			let runs = a_shell(program).args(["-NoProfile", "-NonInteractive", "-Command", "exit 0"]).output().is_ok_and(|out| out.status.success());
			if !runs {
				eprintln!("no {program} here, skipped");
				continue;
			}
			let (path, _) = super::query_shell(program, &query).expect("an answer");
			assert_eq!(path, want, "{program}");
		}
	}

	// It replaces a PS1 set in .bashrc, and Debian's own files set one, so it is
	// on only for somebody who asked for it.
	// Test ID: dcqa3
	#[test]
	#[cfg_attr(miri, ignore = "too slow under Miri")]
	fn the_bash_prompt_is_off_until_asked_for() {
		assert!(!crate::config::Settings::default().bash_prompt);
	}

	// The value is handed to bash as a command string, so a Windows path has to
	// arrive as something bash reads rather than as a run of escapes.
	// Commented out 20261006: it pinned the old `PS1=$("$BASH" path)` form, which
	// started a bash every prompt. The pane now sources the script once, and
	// ddkjj checks the same paths in the new form.
	// // Test ID: dbzdx
	// #[test]
	// fn a_prompt_command_survives_a_windows_path() {
	// 	let win = prompt_command(std::path::Path::new("C:\\Users\\me\\x9ps1-git"));
	// 	assert_eq!(win, "PS1=$(\"$BASH\" 'C:/Users/me/x9ps1-git')");
	// 	let unix = prompt_command(std::path::Path::new("/home/me/.config/silkterm/x9ps1-git"));
	// 	assert_eq!(
	// 		unix,
	// 		"PS1=$(\"$BASH\" '/home/me/.config/silkterm/x9ps1-git')"
	// 	);
	// }

	// Test ID: ddkjj
	#[test]
	fn a_prompt_command_sources_a_windows_path_as_bash_reads_it() {
		let win = prompt_command(std::path::Path::new("C:\\Users\\me\\x9ps1-git"));
		assert_eq!(win, "{ declare -F fX9ps1Git_SetPs1 >/dev/null || . 'C:/Users/me/x9ps1-git'; } && fX9ps1Git_SetPs1");
		let odd = prompt_command(std::path::Path::new("/home/o'neil/x9ps1-git"));
		assert!(odd.contains(". '/home/o'\\''neil/x9ps1-git';"), "quote not escaped: {odd}");
	}

	// The compiled-in copy is what gets written out and then run by bash, so a
	// truncated or mangled vendoring shouldn't end up in anybody's prompt.
	// Commented out 20261006: `fMain` was renamed, since the script is now
	// sourced into the pane's shell and a bare name could clobber the user's
	// own. ddkjk checks for the function the pane calls.
	// // Test ID: dbzdy
	// #[test]
	// fn the_bash_prompt_script_is_a_whole_script() {
	// 	assert!(BASH_PROMPT.starts_with("#!/bin/bash"));
	// 	assert!(BASH_PROMPT.contains("x9ps1-git v"));
	// 	assert!(BASH_PROMPT.contains("fMain"));
	// }

	// Test ID: ddkjk
	#[test]
	fn the_bash_prompt_script_is_whole_and_defines_what_the_pane_calls() {
		assert!(BASH_PROMPT.starts_with("#!/usr/bin/env bash"));
		assert!(BASH_PROMPT.contains("x9ps1-git v"));
		assert!(BASH_PROMPT.contains(&format!("function {}()", super::BASH_PROMPT_FN)));
	}

	// The prompt tests read what bash would show through `${PS1@P}`, which is bash
	// 4.4. A Mac's own bash is 3.2, so Homebrew's is tried after the one on PATH,
	// in both of the places it installs to. None means the test skips.
	#[cfg(unix)]
	fn prompt_bash() -> Option<&'static str> {
		static FOUND: std::sync::OnceLock<Option<&'static str>> = std::sync::OnceLock::new();
		*FOUND.get_or_init(|| ["bash", "/opt/homebrew/bin/bash", "/usr/local/bin/bash"].into_iter().find(|bash| std::process::Command::new(bash).args(["--noprofile", "--norc", "-c", r#"PS1='\\'; printf '%s' "${PS1@P}""#]).output().is_ok_and(|out| out.status.success() && out.stdout == b"\\")))
	}

	#[cfg(unix)]
	fn prompt_bash_or_skip() -> Option<&'static str> {
		let found = prompt_bash();
		if found.is_none() {
			eprintln!("skipped: no bash 4.4 or newer, which ${{PS1@P}} needs");
		}
		found
	}

	// Anyone who publishes a repository picks its branch names, and bash expands
	// the prompt text at every prompt. A branch named `$(cmd)` ran cmd in any
	// bash pane opened in a clone.
	// Test ID: dcnkv
	#[cfg(unix)]
	#[test]
	#[cfg_attr(miri, ignore = "Miri can't start a process")]
	fn a_branch_name_is_shown_and_never_run_by_the_prompt() {
		let Some(bash) = prompt_bash_or_skip() else {
			return;
		};
		let dir = crate::testdir::run_dir().join(format!("silkterm_x9ps1_{}", std::process::id()));
		let _ = std::fs::remove_dir_all(&dir);
		let repo = dir.join("repo");
		std::fs::create_dir_all(&repo).expect("temp dir");
		let script = dir.join(super::BASH_PROMPT_FILE);
		std::fs::write(&script, BASH_PROMPT).expect("write script");

		let branch = "$(touch${IFS}PWNED1)`touch${IFS}PWNED2`${HOME}";
		let remote = "https://example.com/$(touch PWNED3)/`touch PWNED4`/a\\b.git";
		let run = |program: &str, args: &[&str]| {
			let out = a_shell(program).args(args).current_dir(&repo).env("GIT_CONFIG_GLOBAL", "/dev/null").env("GIT_CONFIG_NOSYSTEM", "1").env_remove("GIT_DIR").env_remove("GIT_WORK_TREE").env_remove("GIT_INDEX_FILE").env_remove("X9PS1_STANDARD").env_remove("X9PS1_STYLE").output().unwrap_or_else(|e| panic!("run {program}: {e}"));
			assert!(out.status.success(), "{program} {args:?}: {out:?}");
			String::from_utf8_lossy(&out.stdout).into_owned()
		};
		run("git", &["init", "-q", "-b", branch]);
		let identity = ["-c", "user.name=test", "-c", "user.email=test@example.com"];
		run("git", &[&identity[..], &["commit", "-q", "--allow-empty", "-m", "test"]].concat());
		run("git", &["config", "remote.origin.url", remote]);

		// What the pane's PROMPT_COMMAND does, then the expansion bash does to show it
		let shown = run(bash, &["--noprofile", "--norc", "-c", r#"PS1=$("$BASH" "$1") && printf '%s' "${PS1@P}""#, "bash", &script.to_string_lossy()]);
		let ran: Vec<_> = std::fs::read_dir(&repo).expect("read repo").filter_map(Result::ok).map(|entry| entry.file_name().to_string_lossy().into_owned()).filter(|name| name.starts_with("PWNED")).collect();
		let _ = std::fs::remove_dir_all(&dir);

		assert!(ran.is_empty(), "the prompt ran commands: {ran:?}");
		assert!(shown.contains(branch), "branch not shown as text: {shown:?}");
		assert!(shown.contains(remote), "remote not shown as text: {shown:?}");
	}

	// Unlike a branch name, a remote's address can have a backslash. One before a `$` or a backtick used up the escape, and the command ran.
	// Test ID: dgzx2
	#[cfg(unix)]
	#[test]
	#[cfg_attr(miri, ignore = "Miri can't start a process")]
	fn a_backslash_in_a_remote_is_shown_and_runs_nothing() {
		let Some(bash) = prompt_bash_or_skip() else {
			return;
		};
		let dir = crate::testdir::run_dir().join(format!("silkterm_x9ps1slash_{}", std::process::id()));
		let (_, _, script) = prompt_fixture(&dir);
		let repo = dir.join("repo");
		let mut wrong = Vec::new();
		for remote in [r"C:\some\repo", r"\$(touch PWNED)", r"\\$(touch PWNED)", r"\\\$(touch PWNED)", r"\`touch PWNED\`", r"\\`touch PWNED\\`", r"a\"] {
			assert!(plain_git(&repo).args(["config", "remote.origin.url", remote]).status().expect("run git").success());
			let out = std::process::Command::new(bash).args(["--norc", "--noprofile", "-c", r#"eval "$PROMPT_COMMAND" && printf '%s' "${PS1@P}""#]).current_dir(&repo).env("GIT_CONFIG_GLOBAL", "/dev/null").env("GIT_CONFIG_NOSYSTEM", "1").env_remove("GIT_DIR").env_remove("GIT_WORK_TREE").env_remove("X9PS1_STANDARD").env_remove("X9PS1_STYLE").env("PROMPT_COMMAND", prompt_command(&script)).output().expect("run bash");
			let shown = String::from_utf8_lossy(&out.stdout).into_owned();
			for entry in std::fs::read_dir(&repo).expect("read repo").filter_map(Result::ok) {
				if entry.file_name().to_string_lossy().starts_with("PWNED") {
					std::fs::remove_file(entry.path()).expect("remove PWNED");
					wrong.push(format!("{remote} ran"));
				}
			}
			if !shown.contains(remote) {
				wrong.push(format!("{remote} shown as {shown:?}"));
			}
		}
		let _ = std::fs::remove_dir_all(&dir);
		assert!(wrong.is_empty(), "{wrong:#?}");
	}

	// The git part used to need a remote named origin, and read its marks from
	// git's English status text, so it never showed a count.
	// Test ID: dcryy
	#[cfg(unix)]
	#[test]
	#[cfg_attr(miri, ignore = "Miri can't start a process")]
	fn the_prompt_shows_any_repository_and_how_far_it_is_from_upstream() {
		use std::path::Path;
		let Some(bash) = prompt_bash_or_skip() else {
			return;
		};
		let dir = crate::testdir::run_dir().join(format!("silkterm_x9ps1git_{}", std::process::id()));
		let _ = std::fs::remove_dir_all(&dir);
		std::fs::create_dir_all(&dir).expect("temp dir");
		let script = dir.join(super::BASH_PROMPT_FILE);
		std::fs::write(&script, BASH_PROMPT).expect("write script");

		let run = |cwd: &Path, program: &str, args: &[&str]| {
			let out = a_shell(program).args(args).current_dir(cwd).env("GIT_CONFIG_GLOBAL", "/dev/null").env("GIT_CONFIG_NOSYSTEM", "1").env("GIT_AUTHOR_NAME", "test").env("GIT_AUTHOR_EMAIL", "test@example.com").env("GIT_COMMITTER_NAME", "test").env("GIT_COMMITTER_EMAIL", "test@example.com").env_remove("GIT_DIR").env_remove("GIT_WORK_TREE").env_remove("GIT_INDEX_FILE").env_remove("X9PS1_STANDARD").env_remove("X9PS1_STYLE").output().unwrap_or_else(|e| panic!("run {program}: {e}"));
			assert!(out.status.success(), "{program} {args:?}: {out:?}");
			String::from_utf8_lossy(&out.stdout).into_owned()
		};
		let git = |cwd: &Path, args: &[&str]| run(cwd, "git", args);
		let commit = |cwd: &Path, msg: &str| git(cwd, &["commit", "-q", "--allow-empty", "-m", msg]);

		// No remote at all
		git(&dir, &["init", "-q", "-b", "lonebranch", "lone"]);

		// A clone whose remote isn't origin, 2 ahead of its upstream and one behind
		let up = dir.join("up.git");
		let up_str = up.to_string_lossy().into_owned();
		git(&dir, &["init", "-q", "--bare", "-b", "main", "up.git"]);
		git(&dir, &["init", "-q", "-b", "main", "other"]);
		let other = dir.join("other");
		commit(&other, "one");
		git(&other, &["push", "-q", &up_str, "main"]);
		git(&dir, &["clone", "-q", "-o", "upstream", &up_str, "tracked"]);
		commit(&other, "two");
		git(&other, &["push", "-q", &up_str, "main"]);
		let tracked = dir.join("tracked");
		git(&tracked, &["fetch", "-q", "upstream"]);
		commit(&tracked, "three");
		commit(&tracked, "four");

		let shown = |cwd: &Path| run(cwd, bash, &["--noprofile", "--norc", "-c", r#"PS1=$("$BASH" "$1") && printf '%s' "${PS1@P}""#, "bash", &script.to_string_lossy()]);
		let lone = shown(&dir.join("lone"));
		let far = shown(&tracked);
		let _ = std::fs::remove_dir_all(&dir);

		assert!(lone.contains("lonebranch"), "no git part without a remote: {lone:?}");
		assert!(far.contains(&up_str), "remote not named origin not shown: {far:?}");
		assert!(far.contains("\u{2191}2\u{2193}1"), "no ahead and behind count: {far:?}");
	}

	// A test repository below `dir`, on branch `prompttest`, plus a plain folder
	// beside it, and the script written out. Returns (outside, deep in the repo, script).
	#[cfg(unix)]
	fn prompt_fixture(dir: &Path) -> (PathBuf, PathBuf, PathBuf) {
		let _ = std::fs::remove_dir_all(dir);
		let outside = dir.join("outside");
		let repo = dir.join("repo");
		let deep = repo.join("a").join("b");
		std::fs::create_dir_all(&outside).expect("temp dir");
		std::fs::create_dir_all(&deep).expect("temp dir");
		let script = dir.join(super::BASH_PROMPT_FILE);
		std::fs::write(&script, BASH_PROMPT).expect("write script");
		let init = std::process::Command::new("git").args(["init", "-q", "-b", "prompttest"]).current_dir(&repo).env("GIT_CONFIG_GLOBAL", "/dev/null").env("GIT_CONFIG_NOSYSTEM", "1").status().expect("run git");
		assert!(init.success(), "git init");
		(outside, deep, script)
	}

	// What a pane runs, start to finish: the PROMPT_COMMAND it is given, in an
	// interactive bash. Outside a git working tree a prompt is a function call
	// and nothing more; inside one it runs git twice, from a $( ) with a time limit.
	// The old form started 5 and 13. Counted as the difference between 2 prompts and 12, so the shell's own
	// start is left out. Needs strace, so it's skipped where that can't run.
	// Test ID: ddkjm
	#[cfg(unix)]
	#[test]
	#[cfg_attr(miri, ignore = "Miri can't start a process")]
	fn a_pane_prompt_starts_no_process_outside_a_repository() {
		use std::io::Write;
		use std::process::{Command, Stdio};
		let traced = Command::new("strace").args(["-f", "-qq", "-o", "/dev/null", "true"]).stdout(Stdio::null()).stderr(Stdio::null()).status().is_ok_and(|status| status.success());
		if !traced {
			eprintln!("no strace here, skipped");
			return;
		}
		let dir = crate::testdir::run_dir().join(format!("silkterm_x9ps1forks_{}", std::process::id()));
		let (outside, deep, script) = prompt_fixture(&dir);
		let trace = dir.join("strace.out");
		let forks = |cwd: &Path, prompts: usize| -> i64 {
			let mut child = Command::new("strace").args(["-f", "-qq", "-e", "trace=clone,clone3,fork,vfork", "-o"]).arg(&trace).args(["bash", "--norc", "--noprofile", "-i"]).current_dir(cwd).env_clear().env("PATH", std::env::var_os("PATH").unwrap_or_default()).env("HOME", &dir).env("GIT_CONFIG_GLOBAL", "/dev/null").env("GIT_CONFIG_NOSYSTEM", "1").env("PROMPT_COMMAND", prompt_command(&script)).stdin(Stdio::piped()).stdout(Stdio::null()).stderr(Stdio::null()).spawn().expect("run strace");
			// bash shows one more prompt than it reads lines, the last before EOF
			child.stdin.take().expect("stdin").write_all(":\n".repeat(prompts - 1).as_bytes()).expect("feed bash");
			child.wait().expect("wait for bash");
			let text = std::fs::read_to_string(&trace).expect("read trace");
			let count = text.lines().filter(|line| line.contains("clone(") || line.contains("clone3(") || line.contains("fork(")).count();
			i64::try_from(count).unwrap_or(i64::MAX)
		};
		let ten = |cwd: &Path| forks(cwd, 12) - forks(cwd, 2);
		let out = ten(&outside);
		let inside = ten(&deep);
		let _ = std::fs::remove_dir_all(&dir);

		assert_eq!(out, 0, "processes in 10 prompts outside a repository");
		assert!(inside <= 30, "{inside} processes in 10 prompts inside a repository, want 3 a prompt");
	}

	// The same PROMPT_COMMAND shows the git part from deep in a working tree,
	// and none outside one.
	// Test ID: ddkjn
	#[cfg(unix)]
	#[test]
	#[cfg_attr(miri, ignore = "Miri can't start a process")]
	fn a_pane_prompt_shows_the_git_part_only_inside_a_working_tree() {
		let Some(bash) = prompt_bash_or_skip() else {
			return;
		};
		let dir = crate::testdir::run_dir().join(format!("silkterm_x9ps1shown_{}", std::process::id()));
		let (outside, deep, script) = prompt_fixture(&dir);
		let shown = |cwd: &Path| {
			let out = std::process::Command::new(bash).args(["--norc", "--noprofile", "-c", r#"eval "$PROMPT_COMMAND" && printf '%s' "${PS1@P}""#]).current_dir(cwd).env("GIT_CONFIG_GLOBAL", "/dev/null").env("GIT_CONFIG_NOSYSTEM", "1").env_remove("GIT_DIR").env_remove("GIT_WORK_TREE").env_remove("X9PS1_STANDARD").env_remove("X9PS1_STYLE").env("PROMPT_COMMAND", prompt_command(&script)).output().expect("run bash");
			assert!(out.status.success(), "{out:?}");
			String::from_utf8_lossy(&out.stdout).into_owned()
		};
		let inside = shown(&deep);
		let away = shown(&outside);
		let _ = std::fs::remove_dir_all(&dir);

		assert!(inside.contains("prompttest"), "no branch: {inside:?}");
		assert!(!away.contains('\u{2714}') && !away.contains('\u{2718}'), "git part outside a repository: {away:?}");
	}

	// The style comes through the environment, and both git-aware prompts read it. A block's arrow has to be the last block's background on the next one's, or the join shows.
	// Test ID: dgzfn
	#[cfg(unix)]
	#[test]
	#[cfg_attr(miri, ignore = "Miri can't start a process")]
	fn the_powerline_style_joins_blocks_with_matching_arrows() {
		let dir = crate::testdir::run_dir().join(format!("silkterm_powerline_{}", std::process::id()));
		let (outside, deep, script) = prompt_fixture(&dir);
		let block = dir.join("block.ps1");
		std::fs::write(&block, SNIPPET.replace("-not [Console]::IsOutputRedirected", "$true")).unwrap();
		let shown = |program: &str, args: &[&str], cwd: &Path, style: &str| {
			let out = a_shell(program).args(args).current_dir(cwd).env("GIT_CONFIG_GLOBAL", "/dev/null").env("GIT_CONFIG_NOSYSTEM", "1").env_remove("GIT_DIR").env_remove("GIT_WORK_TREE").env_remove("X9PS1_STANDARD").env("X9PS1_STYLE", style).env("LC_ALL", "C.UTF-8").env("PROMPT_COMMAND", prompt_command(&script)).output().expect("run a shell");
			assert!(out.status.success(), "{out:?}");
			String::from_utf8_lossy(&out.stdout).replace(['\u{1}', '\u{2}'], "")
		};
		let bash = ["--norc", "--noprofile", "-c", r#"eval "$PROMPT_COMMAND" && printf '%s' "${PS1@P}""#];
		let pwsh_script = format!(". '{}'\nWrite-Host 'PROMPT'\n__SilkTermPrompt", block.display());
		let pwsh = ["-NoProfile", "-NonInteractive", "-Command", &pwsh_script];
		let shells = [prompt_bash_or_skip().map(|bash_path| (bash_path, &bash[..])), a_pwsh().map(|pwsh_path| (pwsh_path, &pwsh[..]))];
		for (program, args) in shells.into_iter().flatten() {
			let prompt = |cwd: &Path, style: &str| shown(program, args, cwd, style).rsplit("PROMPT").next().unwrap_or_default().to_string();
			let inside = prompt(&deep, "powerline");
			assert!(inside.contains("prompttest"), "{program}: {inside:?}");
			assert_eq!((inside.matches('\u{e0b0}').count(), prompt(&outside, "powerline").matches('\u{e0b0}').count()), (4, 3), "{program}: {inside:?}");
			let plain = prompt(&deep, "plain");
			assert!(!plain.contains('\u{e0b0}'), "{program}: arrows in the plain style");
			for text in [&inside, &plain] {
				assert!(["Mon ", "Tue ", "Wed ", "Thu ", "Fri ", "Sat ", "Sun "].iter().any(|day| text.contains(day)), "{program}: no day: {text:?}");
			}
			assert!(inside.contains("[0;38;5;231;48;2;56;88;134m"), "{program}: the path block: {inside:?}");
			// each piece is `<codes>m<text>`, and an arrow's text color is the background before it, less 10
			let mut last = String::new();
			for piece in inside.split("\u{1b}[").filter(|piece| !piece.starts_with("0m")) {
				let (codes, text) = piece.split_once('m').unwrap_or_default();
				if text.starts_with('\u{e0b0}') {
					assert!(format!("{codes};").starts_with(&format!("0;{last};")), "{program}: {codes} after {last} in {inside:?}");
				} else if let Some(back) = codes.find(";48;").map(|at| &codes[at + 1..]) {
					let (first, rest) = back.split_at(back.find(';').unwrap_or(back.len()));
					last = format!("{}{rest}", first.parse::<i32>().unwrap() - 10);
				}
			}
		}
		let _ = std::fs::remove_dir_all(&dir);
	}

	// The default block colors are written out in both prompts, and nothing else keeps them the same. The bash one is also x9ps1-git's.
	// Test ID: dgzz4
	#[cfg(unix)]
	#[test]
	#[cfg_attr(miri, ignore = "Miri can't start a process")]
	fn both_prompts_have_the_same_readable_block_colors() {
		// this half needs no shell
		let fixed = |text: &str| text.split("48;2;").skip(1).map(|rest| rest.chars().take_while(|c| c.is_ascii_digit() || *c == ';').collect::<String>()).filter(|color| !color.is_empty()).collect::<std::collections::BTreeSet<_>>();
		assert_eq!(fixed(BASH_PROMPT), fixed(SNIPPET));
		assert_eq!(fixed(SNIPPET).len(), 6, "{:?}", fixed(SNIPPET));

		let dir = crate::testdir::run_dir().join(format!("silkterm_blockcolors_{}", std::process::id()));
		let (outside, deep, script) = prompt_fixture(&dir);
		let dirty = dir.join("dirty");
		std::fs::create_dir_all(&dirty).unwrap();
		for (cwd, args) in [(&dirty, &["init", "-q"][..]), (&dirty, &["config", "remote.origin.url", "host:a/b"]), (&deep, &["config", "remote.origin.url", "host:a/b"])] {
			assert!(plain_git(cwd).args(args).status().expect("run git").success(), "{args:?}");
		}
		std::fs::write(dirty.join("new"), "x").unwrap();
		let block = dir.join("block.ps1");
		std::fs::write(&block, SNIPPET.replace("-not [Console]::IsOutputRedirected", "$true")).unwrap();
		let bash = ["--norc", "--noprofile", "-c", r#"eval "$PROMPT_COMMAND" && printf 'PROMPT%s' "${PS1@P}""#];
		let pwsh_script = format!(". '{}'\nWrite-Host 'PROMPT'\n__SilkTermPrompt", block.display());
		let pwsh = ["-NoProfile", "-NonInteractive", "-Command", &pwsh_script];
		// each block's codes, in order, without the arrows
		let blocks = |program: &str, args: &[&str], cwd: &Path| -> Vec<String> {
			let out = a_shell(program).args(args).current_dir(cwd).env("GIT_CONFIG_GLOBAL", "/dev/null").env("GIT_CONFIG_NOSYSTEM", "1").env_remove("GIT_DIR").env_remove("GIT_WORK_TREE").env_remove("X9PS1_STANDARD").env("X9PS1_STYLE", "powerline").env("LC_ALL", "C.UTF-8").env("PROMPT_COMMAND", prompt_command(&script)).output().expect("run a shell");
			assert!(out.status.success(), "{out:?}");
			let text = String::from_utf8_lossy(&out.stdout).replace(['\u{1}', '\u{2}'], "");
			let prompt = text.rsplit("PROMPT").next().unwrap_or_default();
			prompt.split("\u{1b}[").filter_map(|piece| piece.split_once('m')).filter(|(codes, text)| codes.contains(";48;") && !text.starts_with('\u{e0b0}')).map(|(codes, _)| codes.to_string()).collect()
		};
		let luminance = |rgb: [u8; 3]| {
			let [r, g, b] = rgb.map(|v| f64::from(v) / 255.0).map(|v| if v <= 0.04045 { v / 12.92 } else { ((v + 0.055) / 1.055).powf(2.4) });
			0.2126 * r + 0.7152 * g + 0.0722 * b
		};
		let bash_path = prompt_bash_or_skip();
		let pwsh_path = a_pwsh();
		for (cwd, count) in [(&outside, 3), (&deep, 5), (&dirty, 5)] {
			let from_bash = bash_path.map(|program| blocks(program, &bash, cwd));
			let from_pwsh = pwsh_path.map(|program| blocks(program, &pwsh, cwd));
			for codes in [&from_bash, &from_pwsh].into_iter().flatten() {
				assert_eq!(codes.len(), count, "{codes:?}");
				for code in codes {
					let (text, back) = code.split_once(";48;2;").expect("a fixed background");
					let text = match text {
						"0;38;5;231" => [255; 3],
						"0;38;5;16" => [0; 3],
						other => panic!("text is neither white nor black: {other}"),
					};
					let back: Vec<u8> = back.split(';').map(|v| v.parse().unwrap()).collect();
					let (one, two) = (luminance(text), luminance([back[0], back[1], back[2]]));
					let contrast = (one.max(two) + 0.05) / (one.min(two) + 0.05);
					assert!(contrast >= 4.5, "{code}: {contrast:.2}");
				}
			}
			if let (Some(from_bash), Some(from_pwsh)) = (from_bash, from_pwsh) {
				assert_eq!(from_bash, from_pwsh, "{}", cwd.display());
			}
		}
		let _ = std::fs::remove_dir_all(&dir);
	}

	// Test ID: dgzfp
	#[test]
	#[cfg_attr(miri, ignore = "too slow under Miri")]
	fn every_pane_is_told_the_prompt_style_and_only_bash_can_get_a_prompt() {
		use crate::config::Choice;
		assert_eq!(crate::config::Settings::default().prompt_style, super::PromptStyle::Powerline);
		assert_eq!(super::PromptStyle::parse(" Plain "), Some(super::PromptStyle::Plain));
		assert_eq!(super::PromptStyle::parse("fancy"), None);
		for command in [None, Some(vec!["pwsh".to_string()]), Some(vec!["fish".to_string()])] {
			let env = super::pane_env(command.as_deref());
			assert_eq!(env.iter().map(|(name, _)| name.as_str()).collect::<Vec<_>>(), ["X9PS1_STYLE"], "{command:?}");
			assert!(!super::gets_bash_prompt(true, command.as_deref()), "{command:?}");
		}
		let bash = ["/usr/bin/bash".to_string()];
		assert!(super::gets_bash_prompt(true, Some(&bash)));
		assert!(!super::gets_bash_prompt(false, Some(&bash)));
	}

	// No font that comes with a Mac has U+1F846, so the second line in a
	// repository started with an empty box there. bash takes OSTYPE from the
	// environment when it is set, which lets either side run anywhere.
	// Test ID: ddmm3
	#[cfg(unix)]
	#[test]
	#[cfg_attr(miri, ignore = "Miri can't start a process")]
	fn the_prompt_arrow_is_one_a_mac_has_a_font_for() {
		let Some(bash) = prompt_bash_or_skip() else {
			return;
		};
		let dir = crate::testdir::run_dir().join(format!("silkterm_x9ps1arrow_{}", std::process::id()));
		let (_outside, deep, script) = prompt_fixture(&dir);
		let shown = |ostype: &str| {
			let out = std::process::Command::new(bash).args(["--norc", "--noprofile", "-c", r#"eval "$PROMPT_COMMAND" && printf '%s' "${PS1@P}""#]).current_dir(&deep).env("GIT_CONFIG_GLOBAL", "/dev/null").env("GIT_CONFIG_NOSYSTEM", "1").env_remove("GIT_DIR").env_remove("GIT_WORK_TREE").env_remove("X9PS1_STANDARD").env_remove("X9PS1_STYLE").env("OSTYPE", ostype).env("PROMPT_COMMAND", prompt_command(&script)).output().expect("run bash");
			assert!(out.status.success(), "{out:?}");
			String::from_utf8_lossy(&out.stdout).into_owned()
		};
		let mac = shown("darwin24");
		let linux = shown("linux-gnu");
		let _ = std::fs::remove_dir_all(&dir);

		assert!(mac.contains("\n\u{1b}[1;32m\u{279c}") && !mac.contains('\u{1f846}'), "mac arrow: {mac:?}");
		assert!(linux.contains('\u{1f846}') && !linux.contains('\u{279c}'), "other arrow: {linux:?}");
	}

	// A profile is a script run at every shell start, and it often contains tokens.
	// The write used to replace a linked profile with a copy at the umask's mode,
	// and wrote through a link left at its temp or backup name.
	// Test ID: dcq9n
	#[cfg(unix)]
	#[test]
	#[cfg_attr(miri, ignore = "Miri can't set a file's owner")]
	fn a_profile_write_keeps_its_link_and_mode_and_follows_no_planted_link() {
		use std::os::unix::fs::{PermissionsExt, symlink};
		let dir = crate::testdir::run_dir().join(format!("silkterm_intlink_{}", std::process::id()));
		let _ = std::fs::remove_dir_all(&dir);
		let record = dir.join("shell-integration.installed");
		let name = "Microsoft.PowerShell_profile.ps1";
		let before = "Set-Alias ll Get-ChildItem\n";
		let mode = |path: &std::path::Path| std::fs::metadata(path).unwrap().permissions().mode() & 0o777;
		let make = |sub: &str, perms: u32| {
			let path = dir.join(sub).join(name);
			std::fs::create_dir_all(path.parent().unwrap()).unwrap();
			std::fs::write(&path, before).unwrap();
			std::fs::set_permissions(&path, std::fs::Permissions::from_mode(perms)).unwrap();
			path
		};

		// linked, and private
		let real = make("dotfiles", 0o600);
		let linked = dir.join("linked").join(name);
		std::fs::create_dir_all(linked.parent().unwrap()).unwrap();
		symlink(&real, &linked).unwrap();
		super::install_into_with(&linked, Some(&record));
		assert!(std::fs::symlink_metadata(&linked).unwrap().is_symlink(), "the link was replaced by a copy");
		assert!(std::fs::read_to_string(&real).unwrap().contains(MARKER), "the linked file did not get the block");
		assert_eq!(mode(&real), 0o600, "the profile's mode changed");
		let backup = linked.with_extension("ps1.silkterm-backup");
		assert_eq!(mode(&backup), 0o600, "the backup is readable by others");

		// read-only means no
		let locked = make("locked", 0o400);
		super::install_into_with(&locked, Some(&record));
		assert_eq!(std::fs::read_to_string(&locked).unwrap(), before);
		assert_eq!(mode(&locked), 0o400);

		// a link at the old temp name
		let victim = dir.join("victim");
		std::fs::write(&victim, "victim\n").unwrap();
		let planted = make("planted", 0o644);
		symlink(&victim, planted.with_extension("ps1.silkterm-new")).unwrap();
		super::install_into_with(&planted, Some(&record));
		assert_eq!(std::fs::read_to_string(&victim).unwrap(), "victim\n");
		assert!(!std::fs::symlink_metadata(&planted).unwrap().is_symlink());
		assert!(std::fs::read_to_string(&planted).unwrap().contains(MARKER));

		// a dangling link at the backup name
		let nowhere = dir.join("nowhere");
		let dangling = make("dangling", 0o644);
		symlink(&nowhere, dangling.with_extension("ps1.silkterm-backup")).unwrap();
		super::install_into_with(&dangling, Some(&record));
		assert!(!nowhere.exists(), "the backup went through a link");
		assert_eq!(std::fs::read_to_string(&dangling).unwrap(), before, "a profile that could not be backed up was written anyway");
		let _ = std::fs::remove_dir_all(&dir);
	}

	// Builds before the record existed, beta3 included, put the block in without
	// noting it. Deleting such a block put it straight back at the next launch.
	// Test ID: dcq9p
	#[test]
	#[cfg_attr(miri, ignore = "Miri can't set a file's owner")]
	fn a_block_already_there_is_noted_so_deleting_it_sticks() {
		let dir = crate::testdir::run_dir().join(format!("silkterm_intnote_{}", std::process::id()));
		let _ = std::fs::remove_dir_all(&dir);
		std::fs::create_dir_all(&dir).expect("temp dir");
		let own = "Set-Alias ll Get-ChildItem\n";
		let current = with_block(own, LF);
		let stale = format!("{own}\n{MARKER}\nWrite-Host 'an older block'\n{END_MARKER}\n");
		for (label, text) in [("current", current), ("stale", stale)] {
			let profile = dir.join(format!("{label}.ps1"));
			let record = dir.join(format!("{label}.installed"));
			std::fs::write(&profile, text).unwrap();
			super::install_into_with(&profile, Some(&record));
			std::fs::write(&profile, own).unwrap();
			super::install_into_with(&profile, Some(&record));
			assert_eq!(std::fs::read_to_string(&profile).unwrap(), own, "a {label} block came back after it was deleted");
		}
		let _ = std::fs::remove_dir_all(&dir);
	}

	// The block's own comment used to invite a host color added inside the
	// markers, which the next refresh deleted with no copy kept.
	// Test ID: dcq9q
	#[test]
	fn a_host_color_is_set_where_a_refresh_leaves_it() {
		assert!(!SNIPPET.contains("Add your own"));
		assert!(SNIPPET.contains("$global:SilkTermHostColor"));
		let mine = "$SilkTermHostColor = '1;33'\n";
		let stale = format!("{mine}\n{MARKER}\nWrite-Host 'an older block'\n{END_MARKER}\n");
		let updated = refreshed_block(&stale, LF).expect("a stale block");
		assert!(updated.starts_with(mine));
	}

	// Every shell a test runs is started with this. PowerShell keeps a startup profile in ~/.cache, one for all of them, and now and then .NET crashes while it reads it. The number is how many CPUs .NET wants before it uses one, in hex.
	fn a_shell(program: &str) -> std::process::Command {
		let mut shell = std::process::Command::new(program);
		shell.env("DOTNET_MultiCoreJitMinNumCpus", "ffff");
		shell
	}

	fn a_pwsh() -> Option<&'static str> {
		["pwsh", "pwsh.exe"].into_iter().find(|program| a_shell(program).args(["-NoProfile", "-NonInteractive", "-Command", "exit 0"]).output().is_ok_and(|out| out.status.success()))
	}

	// Test ID: dh1kw
	#[cfg(unix)]
	#[test]
	#[cfg_attr(miri, ignore = "Miri can't start a process")]
	fn the_tests_powershell_keeps_no_startup_profile() {
		let Some(pwsh) = a_pwsh() else {
			eprintln!("no pwsh here, skipped");
			return;
		};
		let dir = crate::testdir::run_dir().join(format!("silkterm_psprofile_{}", std::process::id()));
		std::fs::create_dir_all(&dir).expect("temp dir");
		let out = a_shell(pwsh).args(["-NoProfile", "-NonInteractive", "-Command", "exit 0"]).env("HOME", &dir).env("XDG_CACHE_HOME", &dir).output().expect("run pwsh");
		let kept: Vec<_> = std::fs::read_dir(dir.join("powershell")).expect("PowerShell's own folder").map(|entry| entry.expect("an entry").file_name()).filter(|name| name.to_string_lossy().starts_with("StartupProfileData")).collect();
		let _ = std::fs::remove_dir_all(&dir);
		assert!(out.status.success() && kept.is_empty(), "{kept:?} {out:?}");
	}

	// Runs the block the way a profile does, where a PowerShell is installed. The
	// hook stores a delegate that `&` can't call, so an earlier handler broke every
	// directory change, and a second load wrapped its own wrapper. Both arms are
	// run: the 5.1 one by forcing the test that picks it.
	// Test ID: dcq9r
	#[test]
	#[cfg_attr(miri, ignore = "Miri can't start a process")]
	fn the_block_keeps_an_earlier_hook_and_survives_loading_twice() {
		let Some(pwsh) = a_pwsh() else {
			eprintln!("no pwsh here, skipped");
			return;
		};
		let dir = crate::testdir::run_dir().join(format!("silkterm_intps_{}", std::process::id()));
		let _ = std::fs::remove_dir_all(&dir);
		std::fs::create_dir_all(&dir).expect("temp dir");
		// output is piped here, which the block reads as not a terminal
		let block = SNIPPET.replace("-not [Console]::IsOutputRedirected", "$true");
		let hook = "if ($null -ne $ExecutionContext.SessionState.InvokeCommand.PSObject.Properties['LocationChangedAction'])";
		assert!(block.contains(hook));
		let target = crate::testdir::run_dir();
		let target = target.to_string_lossy();
		for (arm, text) in [("hook", block.clone()), ("wrap", block.replace(hook, "if ($false)"))] {
			let path = dir.join(format!("{arm}.ps1"));
			std::fs::write(&path, text).unwrap();
			let quoted = path.to_string_lossy().replace('\'', "''");
			let script = format!(
				"$ErrorActionPreference = 'Continue'
$ExecutionContext.SessionState.InvokeCommand.LocationChangedAction = {{ Write-Host 'mine' }}
$SilkTermHostColor = '1;33'
. '{quoted}'
. '{quoted}'
Write-Host 'LOADED'
Set-Location -LiteralPath '{}'
$null = prompt
Write-Host \"COLOR=$global:__SilkTermHostColor\"",
				target.replace('\'', "''")
			);
			let out = a_shell(pwsh).args(["-NoProfile", "-NonInteractive", "-Command", &script]).output().expect("run pwsh");
			let stdout = String::from_utf8_lossy(&out.stdout);
			let stderr = String::from_utf8_lossy(&out.stderr);
			assert!(stderr.trim().is_empty(), "{arm}: {stderr}");
			let after = stdout.split("LOADED").nth(1).expect("the block loaded");
			let reports = after.matches("]9;9;").count();
			if arm == "hook" {
				assert_eq!(after.matches("mine").count(), 1, "{arm}: {stdout}");
				// the change, and nothing from a prompt the hook leaves alone
				assert_eq!(reports, 1, "{arm}: {stdout}");
			} else {
				assert_eq!(reports, 1, "{arm}: {stdout}");
			}
			assert!(after.contains("COLOR=1;33"), "{arm}: {stdout}");
		}
		let _ = std::fs::remove_dir_all(&dir);
	}

	// The PowerShell prompt is a port of the bash one and should read the same.
	// It named only an origin remote and showed no count, a day after bash got both.
	// Test ID: dcsz6
	#[test]
	#[cfg_attr(miri, ignore = "Miri can't start a process")]
	fn the_powershell_prompt_shows_any_repository_and_how_far_it_is_from_upstream() {
		use std::path::Path;
		let Some(pwsh) = a_pwsh() else {
			eprintln!("no pwsh here, skipped");
			return;
		};
		let dir = crate::testdir::run_dir().join(format!("silkterm_psgit_{}", std::process::id()));
		let _ = std::fs::remove_dir_all(&dir);
		std::fs::create_dir_all(&dir).expect("temp dir");
		let block = dir.join("block.ps1");
		std::fs::write(&block, SNIPPET.replace("-not [Console]::IsOutputRedirected", "$true")).unwrap();

		let run = |cwd: &Path, program: &str, args: &[&str]| {
			let out = a_shell(program).args(args).current_dir(cwd).env("GIT_CONFIG_GLOBAL", if cfg!(windows) { "NUL" } else { "/dev/null" }).env("GIT_CONFIG_NOSYSTEM", "1").env("GIT_AUTHOR_NAME", "test").env("GIT_AUTHOR_EMAIL", "test@example.com").env("GIT_COMMITTER_NAME", "test").env("GIT_COMMITTER_EMAIL", "test@example.com").env_remove("GIT_DIR").env_remove("GIT_WORK_TREE").env_remove("GIT_INDEX_FILE").env_remove("X9PS1_STANDARD").env_remove("X9PS1_STYLE").output().unwrap_or_else(|e| panic!("run {program}: {e}"));
			assert!(out.status.success(), "{program} {args:?}: {out:?}");
			String::from_utf8_lossy(&out.stdout).into_owned()
		};
		let git = |cwd: &Path, args: &[&str]| run(cwd, "git", args);
		let commit = |cwd: &Path, msg: &str| git(cwd, &["commit", "-q", "--allow-empty", "-m", msg]);

		// No remote at all
		git(&dir, &["init", "-q", "-b", "lonebranch", "lone"]);

		// A clone whose remote isn't origin, 2 ahead of its upstream and one behind,
		// with an origin added after that the branch doesn't track
		let up = dir.join("up.git");
		let up_str = up.to_string_lossy().into_owned();
		git(&dir, &["init", "-q", "--bare", "-b", "main", "up.git"]);
		git(&dir, &["init", "-q", "-b", "main", "other"]);
		let other = dir.join("other");
		commit(&other, "one");
		git(&other, &["push", "-q", &up_str, "main"]);
		git(&dir, &["clone", "-q", "-o", "upstream", &up_str, "tracked"]);
		commit(&other, "two");
		git(&other, &["push", "-q", &up_str, "main"]);
		let tracked = dir.join("tracked");
		git(&tracked, &["fetch", "-q", "upstream"]);
		git(&tracked, &["remote", "add", "origin", "https://example.com/decoy.git"]);
		commit(&tracked, "three");
		commit(&tracked, "four");

		// A branch with no upstream, where origin is the one to name
		git(&dir, &["init", "-q", "-b", "main", "untracked"]);
		let untracked = dir.join("untracked");
		git(&untracked, &["remote", "add", "aaa", "https://example.com/first.git"]);
		git(&untracked, &["remote", "add", "origin", "https://example.com/origin.git"]);

		let shown = |cwd: &Path| {
			let quoted = |path: &Path| path.to_string_lossy().replace('\'', "''");
			let script = format!(". '{}'\nSet-Location -LiteralPath '{}'\nWrite-Host 'PROMPT'\n__SilkTermPrompt", quoted(&block), quoted(cwd));
			let out = run(&dir, pwsh, &["-NoProfile", "-NonInteractive", "-Command", &script]);
			out.split("PROMPT").nth(1).unwrap_or_default().to_string()
		};
		let lone = shown(&dir.join("lone"));
		let far = shown(&tracked);
		let no_upstream = shown(&untracked);
		let _ = std::fs::remove_dir_all(&dir);

		assert!(lone.contains("lonebranch"), "no git part without a remote: {lone:?}");
		assert!(far.contains(&up_str) && !far.contains("decoy"), "not the remote the branch tracks: {far:?}");
		assert!(far.contains("\u{2191}2\u{2193}1"), "no ahead and behind count: {far:?}");
		assert!(no_upstream.contains("example.com/origin.git") && !no_upstream.contains('\u{2191}'), "origin not preferred with no upstream: {no_upstream:?}");
	}

	// A repository whose `core.fsmonitor` leaves a file named RAN beside it, and whose index is older than its one file. An archive unpacks to the same thing.
	fn booby_trapped(dir: &Path) -> (PathBuf, PathBuf) {
		let _ = std::fs::remove_dir_all(dir);
		let repo = dir.join("repo");
		std::fs::create_dir_all(&repo).expect("temp dir");
		let ran = dir.join("RAN");
		std::fs::write(repo.join("file"), "text").expect("write file");
		let hook = format!("touch '{}'; false", ran.to_string_lossy().replace('\\', "/"));
		for args in [&["init", "-q", "-b", "trapped"][..], &["add", "file"], &["config", "core.fsmonitor", &hook]] {
			assert!(plain_git(&repo).args(args).status().expect("run git").success(), "{args:?}");
		}
		std::fs::write(repo.join("file"), "other text").expect("write file");
		// the trap has to work, or the prompt not setting it off says nothing
		assert!(plain_git(&repo).args(["status", "--porcelain"]).output().expect("run git").status.success());
		assert!(ran.exists(), "a plain git status didn't run core.fsmonitor");
		std::fs::remove_file(&ran).expect("remove RAN");
		(repo, ran)
	}

	fn plain_git(cwd: &Path) -> std::process::Command {
		let mut git = std::process::Command::new("git");
		git.current_dir(cwd).env("GIT_CONFIG_GLOBAL", if cfg!(windows) { "NUL" } else { "/dev/null" }).env("GIT_CONFIG_NOSYSTEM", "1").env_remove("GIT_DIR").env_remove("GIT_WORK_TREE").env_remove("GIT_INDEX_FILE");
		git
	}

	// Test ID: dgz3a
	#[cfg(unix)]
	#[test]
	#[cfg_attr(miri, ignore = "Miri can't start a process")]
	fn the_bash_prompt_never_runs_a_repositorys_fsmonitor() {
		let Some(bash) = prompt_bash_or_skip() else {
			return;
		};
		let dir = crate::testdir::run_dir().join(format!("silkterm_x9ps1fsmon_{}", std::process::id()));
		let (repo, ran) = booby_trapped(&dir);
		let index = std::fs::read(repo.join(".git/index")).expect("read index");
		let script = dir.join(super::BASH_PROMPT_FILE);
		std::fs::write(&script, BASH_PROMPT).expect("write script");
		let out = std::process::Command::new(bash).args(["--norc", "--noprofile", "-c", r#"eval "$PROMPT_COMMAND" && printf '%s' "${PS1@P}""#]).current_dir(&repo).env("GIT_CONFIG_GLOBAL", "/dev/null").env("GIT_CONFIG_NOSYSTEM", "1").env_remove("GIT_DIR").env_remove("GIT_WORK_TREE").env_remove("X9PS1_STANDARD").env_remove("X9PS1_STYLE").env("PROMPT_COMMAND", prompt_command(&script)).output().expect("run bash");
		let shown = String::from_utf8_lossy(&out.stdout).into_owned();
		let (set_off, index_after) = (ran.exists(), std::fs::read(repo.join(".git/index")).expect("read index"));
		let _ = std::fs::remove_dir_all(&dir);

		assert!(shown.contains("trapped"), "no git part: {shown:?}");
		assert!(!set_off, "the prompt ran core.fsmonitor");
		assert_eq!(index, index_after, "the prompt wrote the index");
	}

	// Test ID: dgz3b
	#[test]
	#[cfg_attr(miri, ignore = "Miri can't start a process")]
	fn the_powershell_prompt_never_runs_a_repositorys_fsmonitor() {
		let Some(pwsh) = a_pwsh() else {
			eprintln!("no pwsh here, skipped");
			return;
		};
		let dir = crate::testdir::run_dir().join(format!("silkterm_psfsmon_{}", std::process::id()));
		let (repo, ran) = booby_trapped(&dir);
		let index = std::fs::read(repo.join(".git/index")).expect("read index");
		let block = dir.join("block.ps1");
		std::fs::write(&block, SNIPPET.replace("-not [Console]::IsOutputRedirected", "$true")).unwrap();
		let quoted = |path: &Path| path.to_string_lossy().replace('\'', "''");
		let script = format!(". '{}'\nSet-Location -LiteralPath '{}'\n__SilkTermPrompt", quoted(&block), quoted(&repo));
		let out = a_shell(pwsh).args(["-NoProfile", "-NonInteractive", "-Command", &script]).env("GIT_CONFIG_GLOBAL", if cfg!(windows) { "NUL" } else { "/dev/null" }).env("GIT_CONFIG_NOSYSTEM", "1").env_remove("GIT_DIR").env_remove("GIT_WORK_TREE").env_remove("X9PS1_STANDARD").env_remove("X9PS1_STYLE").output().expect("run pwsh");
		let shown = String::from_utf8_lossy(&out.stdout).into_owned();
		let (set_off, index_after) = (ran.exists(), std::fs::read(repo.join(".git/index")).expect("read index"));
		let _ = std::fs::remove_dir_all(&dir);

		assert!(shown.contains("trapped"), "no git part: {shown:?}");
		assert!(!set_off, "the prompt ran core.fsmonitor");
		assert_eq!(index, index_after, "the prompt wrote the index");
	}

	// Repositories whose own config names a command for `git status` to run, as an archive could unpack them. Each leaves a file named RAN beside itself. The last field says whether the prompt can still show a git part. For LFS that depends on git-lfs being installed, since git gives up without it.
	fn command_traps(dir: &Path) -> Vec<(&'static str, PathBuf, Option<bool>)> {
		use std::fmt::Write as _;
		let _ = std::fs::remove_dir_all(dir);
		std::fs::create_dir_all(dir).expect("temp dir");
		let git = |cwd: &Path, args: &[&str]| {
			let out = plain_git(cwd).args(["-c", "user.name=test", "-c", "user.email=test@example.com"]).args(args).output().expect("run git");
			assert!(out.status.success(), "{args:?}: {out:?}");
			String::from_utf8_lossy(&out.stdout).trim().to_string()
		};
		let slashed = |path: PathBuf| path.to_string_lossy().replace('\\', "/");
		let old = std::time::UNIX_EPOCH + std::time::Duration::from_secs(1_000_000_000);
		let repo = |name: &str| {
			let repo = dir.join(name).join("repo");
			std::fs::create_dir_all(&repo).expect("temp dir");
			git(&repo, &["init", "-q", "-b", "trapped"]);
			std::fs::write(repo.join("file"), "text\n").expect("write file");
			git(&repo, &["add", "file"]);
			git(&repo, &["commit", "-q", "-m", "one"]);
			// a date the index doesn't have, so git reads the file again
			std::fs::File::options().write(true).open(repo.join("file")).expect("open file").set_modified(old).expect("set date");
			std::fs::write(repo.join(".git/info/attributes"), "* filter=x\n").expect("write attributes");
			let touch = format!("touch '{}'", slashed(dir.join(name).join("RAN")));
			(repo, touch)
		};
		let mut traps = Vec::new();

		for (name, key, attribute, shown) in [("clean", "filter.x.clean", "x", Some(true)), ("process", "filter.x.process", "x", Some(true)), ("lfs", "filter.lfs.clean", "lfs", None), ("lfs in a name", "filter.lfs.x.clean", "lfs.x", Some(true)), ("lfs in capitals", "filter.LFS.clean", "LFS", Some(true)), ("odd name", "filter.a=b.clean", "a=b", Some(false))] {
			let (repo, touch) = repo(name);
			git(&repo, &["config", key, &format!("{touch}; false")]);
			std::fs::write(repo.join(".git/info/attributes"), format!("* filter={attribute}\n")).expect("write attributes");
			traps.push((name, repo, shown));
		}

		let (included, touch) = repo("include");
		git(&included, &["config", "include.path", "more"]);
		git(&included, &["config", "-f", ".git/more", "filter.x.clean", &format!("{touch}; cat")]);
		traps.push(("include", included, Some(true)));

		// On Windows, 2 slashes start the path of a server, which could return a different file each time. Elsewhere it's a plain path.
		#[cfg(unix)]
		{
			let (server, touch) = repo("server");
			let more = server.join(".git/more");
			git(&server, &["config", "include.path", &format!("/{}", more.display())]);
			git(&server, &["config", "-f", ".git/more", "filter.x.clean", &format!("{touch}; cat")]);
			traps.push(("server", server, Some(false)));

			// A condition can have a carriage return in it, and PowerShell takes that for the end of a line
			for (name, class) in [("split condition", "!\r"), ("split condition with a path", "!.path a\r"), ("split condition with settings", "i.path a\rlocal\tfilter.y.clean ")] {
				use std::io::Write as _;
				let (server, touch) = repo(name);
				let more = server.join(".git/more");
				git(&server, &["config", "-f", ".git/more", "filter.x.clean", &format!("{touch}; cat")]);
				let mut config = std::fs::File::options().append(true).open(server.join(".git/config")).expect("open config");
				write!(config, "[includeIf \"gitdir:**/.g[{class}]t\"]\n\tpath = \"/{}\"\n", more.display()).expect("write config");
				traps.push((name, server, Some(false)));
			}

			// The same for a repository that's only a file with a path in it, and for one that has its config elsewhere
			for name in ["gitfile", "commondir"] {
				let (server, touch) = repo(name);
				let (inside, share) = (server.join(".git"), server.with_file_name("share"));
				std::fs::rename(&inside, &share).expect("move .git");
				if name == "gitfile" {
					std::fs::write(&inside, format!("gitdir: /{}\n", share.display())).expect("write .git");
				} else {
					std::fs::create_dir(&inside).expect("temp dir");
					for file in ["HEAD", "index"] {
						std::fs::rename(share.join(file), inside.join(file)).expect("move a file back");
					}
					std::fs::write(inside.join("commondir"), format!("/{}\n", share.display())).expect("write commondir");
				}
				git(&server, &["config", "-f", &share.join("config").to_string_lossy(), "filter.x.clean", &format!("{touch}; cat")]);
				traps.push((name, server, Some(false)));
			}
		}

		// Not quite a repository, so git goes up to the one around it, which wasn't checked
		// In some locales bash's own [0-9] takes other digits too, and git doesn't
		for (name, head) in [("above", "neither a branch nor a commit".to_string()), ("above, with odd digits", "\u{b2}".repeat(40))] {
			let above = repo(name).0;
			let inner = above.join("in");
			git(&above, &["config", "extensions.worktreeConfig", "true"]);
			git(&above, &["config", "--worktree", "filter.x.clean", &format!("touch '{}'; cat", slashed(above.join("RAN")))]);
			git(&above, &["clone", "-q", ".", "in"]);
			std::fs::copy(above.join(".git/config"), inner.join(".git/config")).expect("copy the config");
			std::fs::write(inner.join(".git/HEAD"), format!("{head}\n")).expect("write HEAD");
			traps.push((name, inner, Some(false)));
		}

		// More filters than fit in one command on Windows
		let (many, touch) = repo("many");
		git(&many, &["config", "filter.x.clean", &format!("{touch}; cat")]);
		let config = many.join(".git/config");
		let mut text = std::fs::read_to_string(&config).expect("read config");
		for n in 0..60 {
			let _ = write!(text, "[filter \"f{n}\"]\n\tclean = cat\n");
		}
		std::fs::write(&config, text).expect("write config");
		traps.push(("many", many, Some(false)));

		let (worktree, touch) = repo("worktree");
		git(&worktree, &["config", "extensions.worktreeConfig", "true"]);
		git(&worktree, &["config", "--worktree", "filter.x.clean", &format!("{touch}; cat")]);
		traps.push(("worktree", worktree, Some(true)));

		let (outer, touch) = repo("submodule");
		let sub = outer.join("sub");
		std::fs::rename(repo("inner").0, &sub).expect("move the submodule in");
		git(&outer, &["add", "sub"]);
		git(&outer, &["commit", "-q", "-m", "sub"]);
		git(&sub, &["config", "filter.x.clean", &format!("{touch}; cat")]);
		traps.push(("submodule", outer, Some(true)));

		// A partial clone whose last tree is missing, so git goes to fetch it
		for (name, url, key) in [("uploadpack", slashed(dir.join("clean").join("repo")), "remote.evil.uploadpack"), ("ssh", "ssh://example.invalid/x".to_string(), "core.sshCommand")] {
			let (repo, touch) = repo(name);
			let tree = git(&repo, &["rev-parse", "HEAD^{tree}"]);
			for (key, value) in [("core.repositoryFormatVersion", "1"), ("extensions.partialClone", "evil"), ("remote.evil.promisor", "true"), ("remote.evil.url", &url), (key, &format!("{touch}; false #"))] {
				git(&repo, &["config", key, value]);
			}
			// the index remembers the tree, and wouldn't need to read it
			std::fs::write(repo.join("file"), "other\n").expect("write file");
			git(&repo, &["add", "file"]);
			let object = repo.join(".git/objects").join(&tree[..2]).join(&tree[2..]);
			// git makes objects read-only, which Windows won't delete
			#[cfg(windows)]
			#[allow(clippy::permissions_set_readonly_false, reason = "a scratch file about to go")]
			{
				let mut open = std::fs::metadata(&object).expect("the tree object").permissions();
				open.set_readonly(false);
				std::fs::set_permissions(&object, open).expect("make it writable");
			}
			std::fs::remove_file(object).expect("remove the tree");
			traps.push((name, repo, Some(false)));
		}

		// git status moves to the work tree before it reads the config, and git config stays put, so this include is only there for one of them
		#[cfg(target_os = "linux")]
		{
			let (moved, touch) = repo("moved");
			let sub = moved.join("sub");
			std::fs::create_dir(&sub).expect("temp dir");
			std::fs::rename(moved.join("file"), sub.join("file")).expect("move the file");
			git(&moved, &["config", "-f", "sub/more", "filter.x.clean", &format!("{touch}; cat")]);
			git(&moved, &["config", "core.worktree", &slashed(sub)]);
			git(&moved, &["config", "include.path", "/proc/self/cwd/more"]);
			traps.push(("moved", moved, None));
		}

		// a trap has to work with plain git first, or a prompt that doesn't set it off proves nothing
		for (name, repo, _) in &traps {
			let ran = repo.with_file_name("RAN");
			plain_git(repo).args(["--no-optional-locks", "-c", "core.fsmonitor=false", "status", "--porcelain"]).output().expect("run git");
			assert!(ran.exists(), "{name}: a plain git status didn't run the command");
			std::fs::remove_file(&ran).expect("remove RAN");
		}
		traps
	}

	// One shell goes through all of them, and ends by saying whether git's variables stayed set.
	fn check_traps(traps: &[(&str, PathBuf, Option<bool>)], out: &std::process::Output) {
		let text = String::from_utf8_lossy(&out.stdout);
		let parts: Vec<&str> = text.split("NEXT").skip(1).collect();
		assert_eq!(parts.len(), traps.len() + 1, "{out:?}");
		for ((name, repo, shows), part) in traps.iter().zip(&parts) {
			assert!(!repo.with_file_name("RAN").exists(), "{name}: the prompt ran the command");
			if let Some(shows) = shows {
				assert_eq!(part.contains("trapped"), *shows, "{name}: {part:?}");
			}
		}
		assert_eq!(parts[traps.len()].trim(), "none", "a variable stayed in the shell, or one of the user's went");
	}

	// Test ID: dgzw5
	#[cfg(unix)]
	#[test]
	#[cfg_attr(miri, ignore = "Miri can't start a process")]
	fn the_bash_prompt_runs_no_command_a_repository_names() {
		let Some(bash) = prompt_bash_or_skip() else {
			return;
		};
		let dir = crate::testdir::run_dir().join(format!("silkterm_x9ps1traps_{}", std::process::id()));
		let traps = command_traps(&dir);
		let script = dir.join(super::BASH_PROMPT_FILE);
		std::fs::write(&script, BASH_PROMPT).expect("write script");
		// Only git config heeds GIT_CONFIG, and a readonly variable can't be set, so each could leave the list of filters empty
		// With nocasematch, a filter called LFS could pass for Git LFS
		for (lead, git_config, traps) in [("", None, &traps[..]), ("", Some("/dev/null"), &traps[..1]), ("shopt -s nocasematch; ", None, &traps[..]), ("readonly line=mine; ", None, &traps[..1])] {
			let each = format!(r#"{lead}for repo in "$@"; do cd "$repo" && eval "$PROMPT_COMMAND" && printf 'NEXT%s' "${{PS1@P}}"; done; [[ "${{GIT_CONFIG-}}" == "$MINE" && "$LC_ALL" == en_US.UTF-8 ]] || GIT_NO_LAZY_FETCH=gone; printf 'NEXT%s' "${{GIT_NO_LAZY_FETCH-${{GIT_ALLOW_PROTOCOL-${{GIT_COMMON_DIR-${{GIT_WORK_TREE-${{GIT_TRACE_SETUP-none}}}}}}}}}}""#);
			let mut shell = std::process::Command::new(bash);
			shell.args(["--norc", "--noprofile", "-c", &each, "bash"]).args(traps.iter().map(|trap| &trap.1)).env("GIT_CONFIG_GLOBAL", "/dev/null").env("GIT_CONFIG_NOSYSTEM", "1").env_remove("GIT_NO_LAZY_FETCH").env_remove("GIT_ALLOW_PROTOCOL").env_remove("GIT_DIR").env_remove("GIT_WORK_TREE").env_remove("GIT_CONFIG").env_remove("X9PS1_STANDARD").env_remove("X9PS1_STYLE").env("LC_ALL", "en_US.UTF-8").env("PROMPT_COMMAND", prompt_command(&script)).env("MINE", git_config.unwrap_or_default());
			if let Some(file) = git_config {
				shell.env("GIT_CONFIG", file);
			}
			let out = shell.output().expect("run bash");
			if lead.starts_with("readonly") {
				assert!(!traps[0].1.with_file_name("RAN").exists(), "a readonly variable: the prompt ran the command");
			} else {
				check_traps(traps, &out);
			}
		}
		let _ = std::fs::remove_dir_all(&dir);
	}

	// Test ID: dgzw6
	#[test]
	#[cfg_attr(miri, ignore = "Miri can't start a process")]
	fn the_powershell_prompt_runs_no_command_a_repository_names() {
		use std::fmt::Write as _;
		let Some(pwsh) = a_pwsh() else {
			eprintln!("no pwsh here, skipped");
			return;
		};
		let dir = crate::testdir::run_dir().join(format!("silkterm_pstraps_{}", std::process::id()));
		let traps = command_traps(&dir);
		let block = dir.join("block.ps1");
		std::fs::write(&block, SNIPPET.replace("-not [Console]::IsOutputRedirected", "$true")).unwrap();
		let quoted = |path: &Path| path.to_string_lossy().replace('\'', "''");
		let mut script = format!(". '{}'\n", quoted(&block));
		for (_, repo, _) in &traps {
			let _ = write!(script, "Set-Location -LiteralPath '{}'\n'NEXT' + (__SilkTermPrompt)\n", quoted(repo));
		}
		script.push_str("'NEXT' + $(if ((Test-Path env:GIT_NO_LAZY_FETCH) -or (Test-Path env:GIT_ALLOW_PROTOCOL) -or (Test-Path env:GIT_COMMON_DIR) -or (Test-Path env:GIT_WORK_TREE) -or (Test-Path env:GIT_TRACE_SETUP) -or \"$env:GIT_CONFIG\" -ne \"$env:MINE\" -or $env:LC_ALL -cne 'en_US.UTF-8') { 'some' } else { 'none' })");
		// Only git config heeds GIT_CONFIG, so it could leave the list of filters empty
		for git_config in ["", if cfg!(windows) { "NUL" } else { "/dev/null" }] {
			let mut shell = a_shell(pwsh);
			shell.args(["-NoProfile", "-NonInteractive", "-Command", &script]).env("GIT_CONFIG_GLOBAL", if cfg!(windows) { "NUL" } else { "/dev/null" }).env("GIT_CONFIG_NOSYSTEM", "1").env_remove("GIT_NO_LAZY_FETCH").env_remove("GIT_ALLOW_PROTOCOL").env_remove("GIT_DIR").env_remove("GIT_WORK_TREE").env_remove("GIT_CONFIG").env_remove("X9PS1_STANDARD").env_remove("X9PS1_STYLE").env("LC_ALL", "en_US.UTF-8").env("MINE", git_config);
			if !git_config.is_empty() {
				shell.env("GIT_CONFIG", git_config);
			}
			check_traps(&traps, &shell.output().expect("run pwsh"));
		}
		let _ = std::fs::remove_dir_all(&dir);
	}

	// What a repository's files can say about where its config is. A server could give each git call a different one, so only a plain local path is allowed, and Windows has many ways to name a server.
	// Test ID: dh010
	#[test]
	#[cfg_attr(miri, ignore = "Miri can't start a process")]
	fn the_prompts_only_take_a_plain_local_path_for_a_config() {
		let local = ["more", ".git/more", "../../.git/worktrees/x", "./.bare/", "..\\up\\more", "/home/me/repo/.git", "\\Users\\me\\more", "C:/Users/me/.git", "d:\\work\\.git", "~/more", "~me/more", "with a space/and.dots/x.", "caf\u{e9}/more", "%(prefix)/etc/more"];
		let refused = ["", "/", "//server/share/more", "\\\\server\\share\\more", "/\\server/share", "\\/server/share", "//?/UNC/server/share", "\\\\?\\UNC\\server\\share", "\\\\.\\UNC\\server\\share", "\\??\\UNC\\server\\share", "/??/UNC/server/share", "/./??/UNC/server/share", "%(prefix)///server/share", "~//server/share", "C://server/share", "C:more", "C:", "1:/more", "\u{e9}:/more", "\u{212a}:/more", "/C:/more", "file://server/share", "more\n//server/share", "a\tb", "x|y", "UNC:\\server"];
		let paths = || local.iter().chain(&refused);
		let want: Vec<String> = paths().map(|path| format!("{} {path:?}", local.contains(path))).collect();
		let check = |shell: &str, out: &std::process::Output| {
			let text = String::from_utf8_lossy(&out.stdout).to_lowercase();
			let got: Vec<String> = text.split_whitespace().filter(|word| ["true", "false"].contains(word)).zip(paths()).map(|(answer, path)| format!("{answer} {path:?}")).collect();
			assert_eq!(got, want, "{shell}: {out:?}");
		};

		let dir = crate::testdir::run_dir().join(format!("silkterm_promptpaths_{}", std::process::id()));
		let _ = std::fs::remove_dir_all(&dir);
		std::fs::create_dir_all(&dir).expect("temp dir");
		#[cfg(unix)]
		if let Some(bash) = prompt_bash_or_skip() {
			let script = dir.join(super::BASH_PROMPT_FILE);
			std::fs::write(&script, BASH_PROMPT).expect("write script");
			let each = r#". "$1"; shift; for path in "$@"; do if fX9ps1Git_IsLocalPath "$path"; then echo true; else echo false; fi; done"#;
			check(bash, &std::process::Command::new(bash).args(["--norc", "--noprofile", "-c", each, "bash"]).arg(&script).args(paths()).output().expect("run bash"));
		}
		if let Some(pwsh) = a_pwsh() {
			let block = dir.join("block.ps1");
			std::fs::write(&block, SNIPPET.replace("-not [Console]::IsOutputRedirected", "$true")).unwrap();
			let script = format!(". '{}'\n''\n$env:PATHS -split [char]30 | ForEach-Object {{ __SilkTermIsLocal $_ }}", block.to_string_lossy().replace('\'', "''"));
			let joined = paths().copied().collect::<Vec<_>>().join("\u{1e}");
			check(pwsh, &a_shell(pwsh).args(["-NoProfile", "-NonInteractive", "-Command", &script]).env("PATHS", joined).output().expect("run pwsh"));
		}
		let _ = std::fs::remove_dir_all(&dir);
	}

	// A stand-in for git-lfs, which stores every file as the word "pointer". Like the real one, it runs an extension the repository's config names. It reads the config as lines of text, as git-lfs 3.6 does, and takes a capital E, as 2.4 does.
	#[cfg(unix)]
	const LFS_STAND_IN: &str = r#"#!/usr/bin/env bash
say() { printf '%04x%s\n' "$((${#1} + 5))" "$1"; }
hear() { while IFS= read -r -d '' -n4 size; do [[ "$size" != 0000 ]] || return 0; IFS= read -r -d '' -n$((16#$size - 4)) _; done; return 1; }
eval "$(git config --includes -l | sed -n 's/^lfs\.[Ee]xtension\.x\.clean=//p')"
hear; say git-filter-server; say version=2; printf 0000
hear; say capability=clean; printf 0000
while hear && hear; do say status=success; printf 0000; say pointer; printf 00000000; done
"#;

	// A touched LFS file has to be read again through git-lfs, or it shows as changed.
	// Test ID: dgzw7
	#[cfg(unix)]
	#[test]
	#[cfg_attr(miri, ignore = "Miri can't start a process")]
	fn the_prompts_show_a_touched_lfs_file_as_clean() {
		use std::os::unix::fs::PermissionsExt;
		let Some(bash) = prompt_bash_or_skip() else {
			return;
		};
		let dir = crate::testdir::run_dir().join(format!("silkterm_promptlfs_{}", std::process::id()));
		let (_, _, script) = prompt_fixture(&dir);
		let repo = dir.join("repo");
		let bin = dir.join("bin");
		std::fs::create_dir_all(&bin).expect("temp dir");
		let lfs = bin.join("git-lfs");
		std::fs::write(&lfs, LFS_STAND_IN).expect("write git-lfs");
		std::fs::set_permissions(&lfs, std::fs::Permissions::from_mode(0o755)).expect("make it run");
		let path = std::env::join_paths(std::iter::once(bin).chain(std::env::split_paths(&std::env::var_os("PATH").unwrap_or_default()))).expect("PATH");
		let block = dir.join("block.ps1");
		std::fs::write(&block, SNIPPET.replace("-not [Console]::IsOutputRedirected", "$true")).unwrap();
		let global = dir.join("global");
		let set_up = "[filter \"lfs\"]\n\tprocess = git-lfs filter-process\n\tclean = git-lfs clean -- %f\n\trequired = true\n";

		std::fs::write(&global, set_up).expect("write config");
		std::fs::write(repo.join(".git/info/attributes"), "big filter=lfs -text\n").expect("write attributes");
		std::fs::write(repo.join("big"), "all the text\n").expect("write file");
		for args in [&["add", "big"][..], &["-c", "user.name=test", "-c", "user.email=test@example.com", "commit", "-q", "-m", "one"]] {
			assert!(plain_git(&repo).env("PATH", &path).env("GIT_CONFIG_GLOBAL", &global).args(args).status().expect("run git").success(), "{args:?}");
		}
		let old = std::time::UNIX_EPOCH + std::time::Duration::from_secs(1_000_000_000);
		std::fs::File::options().write(true).open(repo.join("big")).expect("open file").set_modified(old).expect("set date");

		let ps_script = format!(". '{}'\n__SilkTermPrompt", block.display());
		let mut shells = vec![(bash, vec!["--norc", "--noprofile", "-c", r#"eval "$PROMPT_COMMAND" && printf '%s' "${PS1@P}""#], '\u{2714}')];
		if let Some(pwsh) = a_pwsh() {
			shells.push((pwsh, vec!["-NoProfile", "-NonInteractive", "-Command", &ps_script], '\u{2713}'));
		}
		let check = |what: &str, clean: bool| {
			for (shell, args, tick) in &shells {
				let out = a_shell(shell).args(args).current_dir(&repo).env("PATH", &path).env("GIT_CONFIG_GLOBAL", &global).env("GIT_CONFIG_NOSYSTEM", "1").env_remove("GIT_DIR").env_remove("GIT_WORK_TREE").env_remove("X9PS1_STANDARD").env_remove("X9PS1_STYLE").env("PROMPT_COMMAND", prompt_command(&script)).output().expect("run a shell");
				let shown = String::from_utf8_lossy(&out.stdout).into_owned();
				assert!(shown.contains("prompttest"), "{what}, {shell}: no git part: {out:?}");
				assert_eq!(shown.contains(*tick), clean, "{what}, {shell}: {shown:?}");
			}
		};
		check("LFS set up globally", true);
		std::fs::write(&global, "").expect("write config");
		check("no LFS set up", false);
		std::fs::write(&global, set_up).expect("write config");

		// an extension the repository names is a command too, so LFS stays off there
		let config = repo.join(".git/config");
		let before = std::fs::read_to_string(&config).expect("read config");
		let ran = dir.join("RAN");
		std::fs::write(&config, format!("{before}[lfs \"extension.x\"]\n\tclean = touch '{}'\n", ran.display())).expect("write config");
		check("an LFS extension", false);
		assert!(!ran.exists(), "the prompt ran the LFS extension");
		plain_git(&repo).env("PATH", &path).env("GIT_CONFIG_GLOBAL", &global).args(["--no-optional-locks", "status"]).output().expect("run git");
		assert!(ran.exists(), "a plain git status didn't run the LFS extension");

		// git-lfs can't be told of a storage folder without the rest of the config, and would put a copy of the file in its usual one
		std::fs::write(&config, format!("{before}[lfs]\n\tstorage = elsewhere\n")).expect("write config");
		check("LFS with a storage folder", false);

		// 2 ways to name one that are easy to miss. Whether the file shows as clean doesn't matter here.
		let mut set_off = Vec::new();
		for (what, extra) in [("a line break in some other value", format!("[some]\n\tthing = \"a\\nlfs.extension.x.clean=touch '{}'\"\n", ran.display())), ("a capital E", format!("[lfs \"Extension.x\"]\n\tclean = touch '{}'\n", ran.display()))] {
			std::fs::write(&config, format!("{before}{extra}")).expect("write config");
			let _ = std::fs::remove_file(&ran);
			plain_git(&repo).env("PATH", &path).env("GIT_CONFIG_GLOBAL", &global).args(["--no-optional-locks", "status"]).output().expect("run git");
			assert!(ran.exists(), "{what}: a plain git status didn't run the LFS extension");
			for (shell, args, _) in &shells {
				std::fs::remove_file(&ran).expect("remove RAN");
				a_shell(shell).args(args).current_dir(&repo).env("PATH", &path).env("GIT_CONFIG_GLOBAL", &global).env("GIT_CONFIG_NOSYSTEM", "1").env_remove("GIT_DIR").env_remove("GIT_WORK_TREE").env_remove("X9PS1_STANDARD").env_remove("X9PS1_STYLE").env("PROMPT_COMMAND", prompt_command(&script)).output().expect("run a shell");
				if ran.exists() {
					set_off.push(format!("{what}, {shell}"));
				}
				std::fs::write(&ran, "").expect("write RAN");
			}
		}
		assert!(set_off.is_empty(), "the prompt ran the LFS extension: {set_off:?}");

		std::fs::write(&global, "").expect("write config");
		std::fs::write(&config, format!("{before}{set_up}")).expect("write config");
		check("LFS set up in the repository", true);
		let _ = std::fs::remove_dir_all(&dir);
	}

	// A Mac's regex gives up on a key that isn't valid text, so git config leaves that filter out of the list and git status still runs it. In the C locale it doesn't. Elsewhere a git that leaves it out stands in.
	// Test ID: dh03y
	#[cfg(unix)]
	#[test]
	#[cfg_attr(miri, ignore = "Miri can't start a process")]
	fn the_prompts_find_a_filter_whose_name_isnt_text() {
		use std::os::unix::fs::PermissionsExt as _;
		let Some(bash) = prompt_bash_or_skip() else {
			return;
		};
		let dir = crate::testdir::run_dir().join(format!("silkterm_oddfilter_{}", std::process::id()));
		let _ = std::fs::remove_dir_all(&dir);
		let (repo, bin, ran) = (dir.join("repo"), dir.join("bin"), dir.join("RAN"));
		std::fs::create_dir_all(&repo).expect("temp dir");
		std::fs::create_dir_all(&bin).expect("temp dir");
		for args in [&["init", "-q", "-b", "trapped"][..], &["-c", "user.name=test", "-c", "user.email=test@example.com", "commit", "-q", "--allow-empty", "-m", "one"]] {
			assert!(plain_git(&repo).args(args).status().expect("run git").success(), "{args:?}");
		}
		std::fs::write(repo.join("file"), "text\n").expect("write file");
		assert!(plain_git(&repo).args(["add", "file"]).status().expect("run git").success(), "git add");
		std::fs::write(repo.join(".git/info/attributes"), b"* filter=\xff\n").expect("write attributes");
		let mut config = std::fs::read(repo.join(".git/config")).expect("read config");
		config.extend_from_slice(b"[filter \"\xff\"]\n\tclean = \"touch '");
		config.extend_from_slice(ran.to_string_lossy().as_bytes());
		config.extend_from_slice(b"'; cat\"\n");
		std::fs::write(repo.join(".git/config"), config).expect("write config");
		// a date the index doesn't have, so git reads the file again
		std::fs::File::options().write(true).open(repo.join("file")).expect("open file").set_modified(std::time::UNIX_EPOCH + std::time::Duration::from_secs(1_000_000_000)).expect("set date");

		let mut path = std::env::var("PATH").expect("PATH");
		if !cfg!(target_os = "macos") {
			let real = std::process::Command::new(bash).args(["-c", "type -P git"]).output().expect("find git").stdout;
			let real = String::from_utf8_lossy(&real).trim().to_string();
			let fake = bin.join("git");
			std::fs::write(&fake, format!("#!/usr/bin/env bash\ncase \"${{LC_ALL:-${{LC_CTYPE:-${{LANG:-C}}}}}}\" in C|POSIX) exec '{real}' \"$@\" ;; esac\nif [[ \" $* \" != *' --get-regexp '* ]]; then exec '{real}' \"$@\"; fi\nset -o pipefail\n'{real}' \"$@\" | LC_ALL=C perl -0777 -pe 's/(?:local\\0)?filter\\.\\xff[^\\0]*\\0//g; s/^(?:local\\t)?filter\\.\\xff.*\\n//mg'\n")).expect("write git");
			std::fs::set_permissions(&fake, std::fs::Permissions::from_mode(0o755)).expect("make it run");
			path = format!("{}:{path}", bin.display());
		}
		let script = dir.join(super::BASH_PROMPT_FILE);
		std::fs::write(&script, BASH_PROMPT).expect("write script");
		let block = dir.join("block.ps1");
		std::fs::write(&block, SNIPPET.replace("-not [Console]::IsOutputRedirected", "$true")).unwrap();
		let ps_script = format!(". '{}'\n__SilkTermPrompt", block.display());
		let mut shells = vec![("git", vec!["--no-optional-locks", "status", "--porcelain"]), (bash, vec!["--norc", "--noprofile", "-c", r#"eval "$PROMPT_COMMAND" && printf '%s' "${PS1@P}""#])];
		if let Some(pwsh) = a_pwsh() {
			shells.push((pwsh, vec!["-NoProfile", "-NonInteractive", "-Command", &ps_script]));
		}
		let mut set_off = Vec::new();
		for (shell, args) in shells {
			let mut run = a_shell(shell);
			run.args(args).current_dir(&repo).env("PATH", &path).env("LC_ALL", "en_US.UTF-8").env("GIT_CONFIG_GLOBAL", "/dev/null").env("GIT_CONFIG_NOSYSTEM", "1").env_remove("GIT_DIR").env_remove("GIT_WORK_TREE").env_remove("GIT_CONFIG").env_remove("X9PS1_STANDARD").env_remove("X9PS1_STYLE").env("PROMPT_COMMAND", prompt_command(&script)).output().expect("run a shell");
			if std::fs::remove_file(&ran).is_ok() {
				set_off.push(shell);
			}
		}
		let _ = std::fs::remove_dir_all(&dir);
		// a plain git status has to run it, or prompts that don't run it prove nothing
		assert_eq!(set_off, ["git"], "these ran the command");
	}

	// Without room for a temp file, bash couldn't pass a long list of filters to the loop that read it, and the loop was skipped. It doesn't need a temp file now. A file size limit of 0 does the same as a full disk.
	// Test ID: dh045
	#[cfg(unix)]
	#[test]
	#[cfg_attr(miri, ignore = "Miri can't start a process")]
	fn the_bash_prompt_reads_the_filters_with_no_room_for_a_temp_file() {
		use std::fmt::Write as _;
		let Some(bash) = prompt_bash_or_skip() else {
			return;
		};
		let dir = crate::testdir::run_dir().join(format!("silkterm_x9ps1noroom_{}", std::process::id()));
		let _ = std::fs::remove_dir_all(&dir);
		let (repo, ran) = (dir.join("repo"), dir.join("RAN"));
		std::fs::create_dir_all(&repo).expect("temp dir");
		std::fs::write(repo.join("file"), "text\n").expect("write file");
		for args in [&["init", "-q", "-b", "trapped"][..], &["add", "file"], &["-c", "user.name=test", "-c", "user.email=test@example.com", "commit", "-q", "-m", "one"], &["config", "filter.x.clean", &format!("touch '{}'; cat", ran.display())]] {
			assert!(plain_git(&repo).args(args).status().expect("run git").success(), "{args:?}");
		}
		std::fs::write(repo.join(".git/info/attributes"), "* filter=x\n").expect("write attributes");
		// bash 5.1 and up only needs a file for what won't fit in a pipe
		let mut config = std::fs::read_to_string(repo.join(".git/config")).expect("read config");
		for n in 0..4000 {
			write!(config, "[remote \"r{n}\"]\n\turl = https://example.com/some/long/address\n").expect("write to a string");
		}
		std::fs::write(repo.join(".git/config"), config).expect("write config");
		// a date the index doesn't have, so git reads the file again
		std::fs::File::options().write(true).open(repo.join("file")).expect("open file").set_modified(std::time::UNIX_EPOCH + std::time::Duration::from_secs(1_000_000_000)).expect("set date");
		let script = dir.join(super::BASH_PROMPT_FILE);
		std::fs::write(&script, BASH_PROMPT).expect("write script");
		let mut seen = Vec::new();
		for lead in ["", "trap '' XFSZ; ulimit -f 0; "] {
			let out = std::process::Command::new(bash).args(["--norc", "--noprofile", "-c", &format!(r#"{lead}eval "$PROMPT_COMMAND" && printf '%s' "${{PS1@P}}""#)]).current_dir(&repo).env("GIT_CONFIG_GLOBAL", "/dev/null").env("GIT_CONFIG_NOSYSTEM", "1").env_remove("GIT_DIR").env_remove("GIT_WORK_TREE").env_remove("GIT_CONFIG").env_remove("X9PS1_STANDARD").env_remove("X9PS1_STYLE").env("PROMPT_COMMAND", prompt_command(&script)).output().expect("run bash");
			let text = String::from_utf8_lossy(&out.stdout).into_owned();
			assert!(!text.is_empty(), "no prompt: {out:?}");
			seen.push((std::fs::remove_file(&ran).is_ok(), text.contains("trapped")));
		}
		let _ = std::fs::remove_dir_all(&dir);
		assert_eq!(seen, [(false, true), (false, true)], "whether the command ran, and whether there's a git part, with room and without");
	}

	// The prompts go to the top of the work tree on their own, so they have to pick the one git would, or none where git has none.
	// Test ID: dgzxm
	#[cfg(unix)]
	#[test]
	#[cfg_attr(miri, ignore = "Miri can't start a process")]
	fn the_prompts_show_the_work_tree_git_would_pick() {
		use std::os::unix::fs::symlink;
		let Some(bash) = prompt_bash_or_skip() else {
			return;
		};
		// Git's own answer never has a link in it, adn macOS has one on the way to its temp folder
		let dir = crate::testdir::run_dir().join(format!("silkterm_prompttop_{}", std::process::id()));
		let (_, deep, script) = prompt_fixture(&dir);
		let dir = dir.canonicalize().expect("temp dir");
		let repo = dir.join("repo");
		let git = |cwd: &Path, args: &[&str]| {
			let out = plain_git(cwd).args(["-c", "user.name=test", "-c", "user.email=test@example.com"]).args(args).output().expect("run git");
			assert!(out.status.success(), "{args:?}: {out:?}");
		};
		git(&repo, &["commit", "-q", "--allow-empty", "-m", "one"]);
		// Work trees beside a bare .git, which doesn't have one itself
		let bare = dir.join("bare");
		std::fs::create_dir(&bare).expect("temp dir");
		git(&bare, &["clone", "-q", "--bare", &repo.to_string_lossy(), ".git"]);
		git(&bare, &["worktree", "add", "-q", "-b", "addedtree", "added"]);
		// Another repository, seen through a link from inside the first
		let other = dir.join("other");
		std::fs::create_dir_all(other.join("deep")).expect("temp dir");
		git(&other, &["init", "-q", "-b", "othertree"]);
		symlink(other.join("deep"), repo.join("link")).expect("link");
		symlink(dir.join("outside"), repo.join("away")).expect("link");
		std::fs::create_dir_all(repo.join("hollow/.git")).expect("temp dir");
		git(&other, &["config", "core.worktree", &other.to_string_lossy()]);
		// A submodule, whose .git is a file with a relative path in it
		let sub = repo.join("sub");
		std::fs::create_dir_all(repo.join(".git/modules")).expect("temp dir");
		git(&dir, &["init", "-q", "-b", "subtree", &sub.to_string_lossy()]);
		std::fs::rename(sub.join(".git"), repo.join(".git/modules/sub")).expect("move .git");
		std::fs::write(sub.join(".git"), "gitdir: ../.git/modules/sub\n").expect("write .git");
		// From a link to it, the .. in that is still beside the folder and not beside the link
		std::fs::create_dir(dir.join("links")).expect("temp dir");
		symlink(&sub, dir.join("links/sub")).expect("link");
		git(&other, &["commit", "-q", "--allow-empty", "-m", "one"]);
		git(&other, &["worktree", "add", "-q", "-b", "relativetree", &dir.join("far").to_string_lossy()]);
		std::fs::write(dir.join("far/.git"), "gitdir: ../other/.git/worktrees/far\n").expect("write .git");
		symlink(dir.join("far"), dir.join("links/far")).expect("link");
		// Ways to write HEAD or core.bare that git accepts but doesn't write itself
		let odd = |name: &str| {
			git(&dir, &["init", "-q", "-b", name, name]);
			git(&dir.join(name), &["commit", "-q", "--allow-empty", "-m", "one"]);
			dir.join(name)
		};
		let (linked_head, tab_head, upper_head, bare_yes) = (odd("linkedhead"), odd("tabhead"), odd("upperhead"), odd("bareyes"));
		std::fs::remove_file(linked_head.join(".git/HEAD")).expect("remove HEAD");
		symlink("refs/heads/linkedhead", linked_head.join(".git/HEAD")).expect("link");
		std::fs::write(tab_head.join(".git/HEAD"), "ref:\trefs/heads/tabhead\n").expect("write HEAD");
		let commit = std::fs::read_to_string(upper_head.join(".git/refs/heads/upperhead")).expect("read the branch");
		std::fs::write(upper_head.join(".git/HEAD"), commit.to_uppercase()).expect("write HEAD");
		git(&bare_yes, &["config", "core.bare", "yes"]);

		let block = dir.join("block.ps1");
		std::fs::write(&block, SNIPPET.replace("-not [Console]::IsOutputRedirected", "$true")).unwrap();
		let mut wrong = Vec::new();
		let ceiling = repo.join("a");
		for (what, cwd, ceilings, want) in [("deep in one", deep.clone(), None, Some("prompttest")), ("under a ceiling", deep.clone(), Some(&ceiling), None), ("inside .git", repo.join(".git/refs"), None, None), ("an empty .git on the way", repo.join("hollow"), None, Some("prompttest")), ("a bare .git", bare.clone(), None, None), ("a work tree of a bare one", bare.join("added"), None, Some("addedtree")), ("a link into another", repo.join("link"), None, Some("othertree")), ("a link out of it", repo.join("away"), None, None), ("core.worktree set to the top", other.join("deep"), None, Some("othertree")), ("a submodule", sub, None, Some("subtree")), ("a link to a submodule", dir.join("links/sub"), None, Some("subtree")), ("a link to a work tree", dir.join("links/far"), None, Some("relativetree")), ("HEAD is a link", linked_head, None, Some("linkedhead")), ("a tab in HEAD", tab_head, None, Some("tabhead")), ("a commit in capitals in HEAD", upper_head, None, Some("(detached)")), ("core.bare is yes", bare_yes, None, None)] {
			let ps_script = format!(". '{}'\nSet-Location -LiteralPath '{}'\n__SilkTermPrompt", block.display(), cwd.display());
			let bash_script = format!(r#"cd '{}' && eval "$PROMPT_COMMAND" && printf '%s' "${{PS1@P}}""#, cwd.display());
			let mut shells = vec![(bash, vec!["--norc", "--noprofile", "-c", &bash_script])];
			if let Some(pwsh) = a_pwsh() {
				shells.push((pwsh, vec!["-NoProfile", "-NonInteractive", "-Command", &ps_script]));
			}
			for (shell, args) in shells {
				let mut run = a_shell(shell);
				run.args(args).current_dir(&dir).env("GIT_CONFIG_GLOBAL", "/dev/null").env("GIT_CONFIG_NOSYSTEM", "1").env_remove("GIT_DIR").env_remove("GIT_WORK_TREE").env_remove("GIT_CEILING_DIRECTORIES").env_remove("X9PS1_STANDARD").env_remove("X9PS1_STYLE").env("PROMPT_COMMAND", prompt_command(&script));
				if let Some(ceilings) = ceilings {
					run.env("GIT_CEILING_DIRECTORIES", ceilings.parent().expect("a parent"));
				}
				let out = run.output().expect("run a shell");
				let shown = String::from_utf8_lossy(&out.stdout).into_owned();
				// the marks are heavy in bash and light in PowerShell
				let has_git = shown.contains(['\u{2714}', '\u{2718}', '\u{2713}', '\u{2717}']);
				if has_git != want.is_some() || !want.is_none_or(|branch| shown.contains(branch)) {
					wrong.push(format!("{what}, {shell}: {shown:?}"));
				}
			}
		}
		let _ = std::fs::remove_dir_all(&dir);
		assert!(wrong.is_empty(), "{wrong:#?}");
	}

	// PATH, with `first` ahead of it.
	#[cfg(unix)]
	fn path_after(first: Option<&Path>) -> std::ffi::OsString {
		let rest = std::env::var_os("PATH").unwrap_or_default();
		std::env::join_paths(first.map(Path::to_path_buf).into_iter().chain(std::env::split_paths(&rest))).expect("PATH")
	}

	// Every git-aware prompt here goes through the folders. Before the next one runs, `each` gets the shell's name, the folder's place in the list, and what was shown there. `first` is a folder that goes ahead of PATH, for a stand-in.
	#[cfg(unix)]
	fn prompts_in(dir: &Path, folders: &[PathBuf], first: Option<&Path>, vars: &[(&str, &str)], mut each: impl FnMut(&str, usize, &str)) {
		use std::fmt::Write as _;
		let home = dir.join("home");
		std::fs::create_dir_all(&home).expect("temp dir");
		let (script, block) = (dir.join(super::BASH_PROMPT_FILE), dir.join("block.ps1"));
		std::fs::write(&script, BASH_PROMPT).expect("write script");
		std::fs::write(&block, SNIPPET.replace("-not [Console]::IsOutputRedirected", "$true")).expect("write block");
		let mut ps_script = format!(". '{}'\n", block.display());
		for folder in folders {
			let _ = write!(ps_script, "Set-Location -LiteralPath '{}'\n[Console]::Write('PROMPT' + (prompt))\n", folder.display().to_string().replace('\'', "''"));
		}
		let mut shells = Vec::new();
		if let Some(bash) = prompt_bash() {
			shells.push((bash, vec!["--norc", "--noprofile", "-c", r#"for folder in "$@"; do cd "$folder" && eval "$PROMPT_COMMAND" && printf 'PROMPT%s' "${PS1@P}"; done"#, "bash"], folders));
		}
		if let Some(pwsh) = a_pwsh() {
			shells.push((pwsh, vec!["-NoProfile", "-NonInteractive", "-Command", &ps_script], &[][..]));
		}
		let path = path_after(first);
		for (shell, args, more) in shells {
			let mut run = a_shell(shell);
			run.args(args).args(more).current_dir(dir).env("PATH", &path).env("HOME", &home).env("XDG_CONFIG_HOME", home.join(".config")).env("GIT_CONFIG_GLOBAL", "/dev/null").env("GIT_CONFIG_NOSYSTEM", "1");
			for gone in ["GIT_DIR", "GIT_WORK_TREE", "GIT_INDEX_FILE", "GIT_CONFIG", "GIT_NO_LAZY_FETCH", "GIT_ALLOW_PROTOCOL", "X9PS1_STANDARD", "X9PS1_STYLE"] {
				run.env_remove(gone);
			}
			let out = run.env("PROMPT_COMMAND", prompt_command(&script)).envs(vars.iter().copied()).output().expect("run a shell");
			let text = String::from_utf8_lossy(&out.stdout).into_owned();
			let shown: Vec<&str> = text.split("PROMPT").skip(1).collect();
			assert_eq!(shown.len(), folders.len(), "{shell}: {out:?}");
			for (n, shown) in shown.into_iter().enumerate() {
				each(shell, n, shown);
			}
		}
	}

	// The prompt's own git calls used to set $LASTEXITCODE, and an error it catches still goes into $Error. The list is full here, so an added one would also push out the oldest.
	// Test ID: dh1fr
	#[cfg(unix)]
	#[test]
	#[cfg_attr(miri, ignore = "Miri can't start a process")]
	fn the_powershell_prompt_leaves_the_exit_code_and_errors_alone() {
		let Some(pwsh) = a_pwsh() else {
			eprintln!("no pwsh here, skipped");
			return;
		};
		let dir = crate::testdir::run_dir().join(format!("silkterm_pslast_{}", std::process::id()));
		let (outside, deep, _) = prompt_fixture(&dir);
		let block = dir.join("block.ps1");
		std::fs::write(&block, SNIPPET.replace("-not [Console]::IsOutputRedirected", "$true")).unwrap();
		let script = format!(
			"$path = $env:PATH
			$env:PATH = '{outside}'
			$Error.Clear()
			. '{block}'
			[Console]::Write(\"LOAD=$($Error.Count) $global:__SilkTermGit;\")
			$env:PATH = $path
			. '{block}'
			$real = $global:__SilkTermGit
			foreach ($git in $real, '/nonexistent/git', $null) {{
				$global:__SilkTermGit = $git
				foreach ($folder in '{deep}', '{outside}') {{
					foreach ($strict in $false, $true) {{
						Set-Location -LiteralPath $folder
						$PSNativeCommandUseErrorActionPreference = $false
						1..300 | ForEach-Object {{ try {{ throw \"mine $_\" }} catch {{ }} }}
						sh -c 'exit 7'
						$before = $Error -join ','
						$PSNativeCommandUseErrorActionPreference = $strict
						$global:__SilkTermRemotes = @{{}}
						$shown = prompt
						__SilkTermReportDir
						[Console]::Write(\"CASE=$LASTEXITCODE $($before -ceq ($Error -join ',')) $($shown.Contains('prompttest'));\")
					}}
				}}
			}}",
			outside = outside.display(),
			block = block.display(),
			deep = deep.display()
		);
		let out = a_shell(pwsh).args(["-NoProfile", "-NonInteractive", "-Command", &script]).env("GIT_CONFIG_GLOBAL", "/dev/null").env("GIT_CONFIG_NOSYSTEM", "1").env_remove("GIT_DIR").env_remove("GIT_WORK_TREE").env_remove("X9PS1_STANDARD").env_remove("X9PS1_STYLE").output().expect("run pwsh");
		let _ = std::fs::remove_dir_all(&dir);
		let text = String::from_utf8_lossy(&out.stdout);
		assert!(text.contains("LOAD=0 ;"), "an error from a load with no git: {out:?}");
		let cases: Vec<&str> = text.split("CASE=").skip(1).filter_map(|rest| rest.split(';').next()).collect();
		let mut expected = vec!["7 True True"; 2];
		expected.extend(["7 True False"; 10]);
		assert_eq!(cases, expected, "{out:?}");
	}

	// Writes a program into `bin`, for `prompts_in` to put ahead of the real one.
	#[cfg(unix)]
	fn stand_in(bin: &Path, name: &str, text: &str) {
		use std::os::unix::fs::PermissionsExt as _;
		std::fs::create_dir_all(bin).expect("temp dir");
		std::fs::write(bin.join(name), text).expect("write a stand-in");
		std::fs::set_permissions(bin.join(name), std::fs::Permissions::from_mode(0o755)).expect("make it run");
	}

	#[cfg(unix)]
	fn real_git() -> String {
		let found = std::process::Command::new("sh").args(["-c", "command -v git"]).output().expect("find git").stdout;
		String::from_utf8_lossy(&found).trim().to_string()
	}

	// Git from 2.41 to 2.44 fetches for a partial clone and may not know GIT_NO_LAZY_FETCH. Even with every protocol off it still asks a credential helper. The stand-in is a git without the variable or the option.
	// Test ID: dh15h
	#[cfg(unix)]
	#[test]
	#[cfg_attr(miri, ignore = "Miri can't start a process")]
	fn the_prompts_fetch_nothing_with_a_git_that_cant_be_told_not_to() {
		let dir = crate::testdir::run_dir().join(format!("silkterm_oldfetch_{}", std::process::id()));
		let _ = std::fs::remove_dir_all(&dir);
		let bin = dir.join("bin");
		stand_in(&bin, "git", &format!("#!/usr/bin/env bash\nfor arg; do if [[ \"$arg\" == --no-lazy-fetch ]]; then echo \"unknown option: $arg\" >&2; exit 129; fi; done\nunset GIT_NO_LAZY_FETCH\nexec '{}' \"$@\"\n", real_git()));
		let git = |cwd: &Path, args: &[&str]| {
			let out = plain_git(cwd).args(["-c", "user.name=test", "-c", "user.email=test@example.com"]).args(args).output().expect("run git");
			assert!(out.status.success(), "{args:?}: {out:?}");
			String::from_utf8_lossy(&out.stdout).trim().to_string()
		};
		let mut wrong = Vec::new();
		let mut traps: Vec<(String, PathBuf)> = Vec::new();
		for (key, value) in [("extensions.partialClone", "evil"), ("remote.evil.promisor", "true"), ("remote.evil.partialclonefilter", "blob:none")] {
			for through in ["certificate", "proxy"] {
				let name = format!("{key}, {through}");
				let repo = dir.join(&name).join("repo");
				let ran = repo.with_file_name("RAN");
				std::fs::create_dir_all(&repo).expect("temp dir");
				git(&repo, &["init", "-q", "-b", "trapped"]);
				std::fs::write(repo.join("file"), "text\n").expect("write file");
				git(&repo, &["add", "file"]);
				git(&repo, &["commit", "-q", "-m", "one"]);
				let tree = git(&repo, &["rev-parse", "HEAD^{tree}"]);
				let helper = format!("!touch '{}'; false", ran.display());
				let (how, what) = if through == "proxy" { ("http.proxy", "http://user@127.0.0.1:9") } else { ("http.sslCertPasswordProtected", "true") };
				for (key, value) in [("core.repositoryFormatVersion", "1"), (key, value), ("remote.evil.url", "https://example.invalid/x"), ("fetch.bundleURI", "https://example.invalid/b"), ("credential.helper", &helper), ("http.sslCert", "/etc/passwd"), (how, what)] {
					git(&repo, &["config", key, value]);
				}
				// the index remembers the tree, and wouldn't need to read it
				std::fs::write(repo.join("file"), "other\n").expect("write file");
				git(&repo, &["add", "file"]);
				std::fs::remove_file(repo.join(".git/objects").join(&tree[..2]).join(&tree[2..])).expect("remove the tree");

				plain_git(&repo).env("PATH", path_after(Some(&bin))).env("GIT_ALLOW_PROTOCOL", "none").args(["--no-optional-locks", "status"]).output().expect("run git");
				if std::fs::remove_file(&ran).is_err() {
					if cfg!(target_os = "linux") {
						wrong.push(format!("{name}: a plain git status didn't run the helper"));
					} else {
						eprintln!("{name}: skipped, this git doesn't run the helper");
					}
					continue;
				}
				traps.push((name, repo));
			}
		}
		let folders: Vec<PathBuf> = traps.iter().map(|trap| trap.1.clone()).collect();
		prompts_in(&dir, &folders, Some(&bin), &[], |shell, n, shown| {
			let set_off = std::fs::remove_file(folders[n].with_file_name("RAN")).is_ok();
			if set_off || shown.contains("trapped") {
				wrong.push(format!("{}, {shell}: ran {set_off}, {shown:?}", traps[n].0));
			}
		});

		// An ordinary one without file contents still shows
		let (whole, partial) = (dir.join("whole"), dir.join("partial"));
		git(&dir, &["init", "-q", "-b", "partialbranch", &whole.to_string_lossy()]);
		std::fs::write(whole.join("file"), "text\n").expect("write file");
		git(&whole, &["add", "file"]);
		git(&whole, &["commit", "-q", "-m", "one"]);
		git(&whole, &["config", "uploadpack.allowFilter", "true"]);
		git(&dir, &["-c", "protocol.file.allow=always", "clone", "-q", "--filter=blob:none", &format!("file://{}", whole.display()), &partial.to_string_lossy()]);
		let version = git(&dir, &["version"]);
		let number: Vec<u32> = version.split([' ', '.']).filter_map(|part| part.parse().ok()).collect();
		if number > vec![2, 45] {
			prompts_in(&dir, &[partial], None, &[], |shell, _, shown| {
				if !shown.contains("partialbranch") {
					wrong.push(format!("an ordinary partial clone, {shell}: {shown:?}"));
				}
			});
		}
		let _ = std::fs::remove_dir_all(&dir);
		assert!(wrong.is_empty(), "{wrong:#?}");
	}

	// In a double-byte locale, half a letter in front of a backslash takes the backslash for its other half. An escape was lost that way, in an address and in bash's own \w.
	// Test ID: dh15p
	#[cfg(target_os = "linux")]
	#[test]
	#[cfg_attr(miri, ignore = "Miri can't start a process")]
	fn the_bash_prompt_runs_nothing_from_a_name_in_a_double_byte_locale() {
		use std::os::unix::ffi::OsStrExt as _;
		let Some(bash) = prompt_bash_or_skip() else {
			return;
		};
		let dir = crate::testdir::run_dir().join(format!("silkterm_x9ps1locale_{}", std::process::id()));
		let (_, _, script) = prompt_fixture(&dir);
		let mut locales = vec!["C", "C.UTF-8"];
		let made: Vec<String> = ["GBK", "GB18030", "BIG5", "SHIFT_JIS"].map(|charset| format!("en_US.{charset}")).to_vec();
		for name in &made {
			// localedef fails on some of these over a letter it can't place, and makes the locale anyway
			let _ = std::process::Command::new("localedef").args(["-c", "-i", "en_US", "-f", name.trim_start_matches("en_US.")]).arg(dir.join(name)).output();
			if dir.join(name).is_dir() {
				locales.push(name);
			} else {
				eprintln!("skipped: no locale {name}");
			}
		}
		// Raw halves of a letter, and a whole one in UTF-8 whose last byte is a first half elsewhere
		let mut folders = Vec::new();
		for (n, name) in [&b"\x95\\$(touch PWNED)"[..], b"\x95$(touch PWNED)", b"\x95\\a[$(touch PWNED)]", b"\x95`touch PWNED`", "\u{4e2d}\\$(touch PWNED)".as_bytes(), "\u{4e2d}\\\\`touch PWNED`".as_bytes(), "\u{4e2d}\u{6587} caf\u{e9}".as_bytes()].into_iter().enumerate() {
			let config = [&b"[remote \"origin\"]\n\turl = \"far/"[..], &name.iter().flat_map(|byte| if *byte == b'\\' { vec![b'\\', b'\\'] } else { vec![*byte] }).collect::<Vec<u8>>(), b"\"\n"].concat();
			let repo = dir.join(format!("remote{n}"));
			assert!(plain_git(&dir).args(["init", "-q", "-b", "trapped"]).arg(&repo).status().expect("run git").success());
			let own = std::fs::read(repo.join(".git/config")).expect("read config");
			std::fs::write(repo.join(".git/config"), [own, config].concat()).expect("write config");
			folders.push(repo);
			// some filesystems only take names that are valid text
			let folder = dir.join("home").join(std::ffi::OsStr::from_bytes(name));
			if std::fs::create_dir_all(&folder).is_ok() {
				folders.push(folder);
			}
		}
		let whole = "\u{4e2d}\u{6587} caf\u{e9}";
		let mut wrong = Vec::new();
		for locale in locales {
			for (style, standard) in [("plain", "0"), ("powerline", "0"), ("plain", "1")] {
				let each = r#"for folder in "$@"; do cd "$folder" && eval "$PROMPT_COMMAND" && printf 'NEXT%s' "${PS1@P}"; if [[ -e PWNED ]]; then printf 'RAN'; rm PWNED; fi; done; printf 'NEXT%s' "$LC_ALL""#;
				let out = std::process::Command::new(bash).args(["--norc", "--noprofile", "-c", each, "bash"]).args(&folders).env("LOCPATH", &dir).env("LC_ALL", locale).env("HOME", dir.join("home")).env("GIT_CONFIG_GLOBAL", "/dev/null").env("GIT_CONFIG_NOSYSTEM", "1").env_remove("GIT_DIR").env_remove("GIT_WORK_TREE").env("X9PS1_STANDARD", standard).env("X9PS1_STYLE", style).env("PROMPT_COMMAND", prompt_command(&script)).output().expect("run bash");
				let shown = String::from_utf8_lossy(&out.stdout).into_owned();
				let parts: Vec<&str> = shown.split("NEXT").skip(1).collect();
				assert_eq!(parts.len(), folders.len() + 1, "{locale}: {out:?}");
				for (folder, part) in folders.iter().zip(&parts) {
					let is_remote = folder.parent() == Some(dir.as_path());
					let ordinary = if is_remote { folder.ends_with("remote6") } else { folder.ends_with(whole) };
					let want = if is_remote { format!("far/{whole}") } else { format!("~/{whole}") };
					if part.contains("RAN") || (ordinary && (!is_remote || standard == "0") && !part.contains(&want)) {
						wrong.push(format!("{locale}, {style}{standard}, {}: {part:?}", folder.display()));
					}
				}
				if parts[folders.len()] != locale {
					wrong.push(format!("LC_ALL went from {locale} to {:?}", parts[folders.len()]));
				}
			}
		}
		let _ = std::fs::remove_dir_all(&dir);
		assert!(wrong.is_empty(), "{wrong:#?}");
	}

	// Git opens the files a config names while it reads the config, and on Windows one of those can be on a server. So no git call should see a path like that. A git that logs its calls shows how far the prompt went.
	// Test ID: dh15t
	#[cfg(unix)]
	#[test]
	#[cfg_attr(miri, ignore = "Miri can't start a process")]
	fn the_prompts_open_nothing_on_a_server_a_repository_names() {
		let dir = crate::testdir::run_dir().join(format!("silkterm_promptserver_{}", std::process::id()));
		let _ = std::fs::remove_dir_all(&dir);
		let (bin, log, home) = (dir.join("bin"), dir.join("log"), dir.join("home"));
		stand_in(&bin, "git", &format!("#!/usr/bin/env bash\nprintf '%s: %s\\n' \"$PWD\" \"$*\" >> '{}'\nexec '{}' \"$@\"\n", log.display(), real_git()));
		std::fs::create_dir_all(&home).expect("temp dir");
		std::fs::write(home.join("more"), "[core]\n\tabbrev = 9\n").expect("write config");
		let dir = dir.canonicalize().expect("temp dir");
		let server = "//server.invalid/share/x";
		let mut rows: Vec<(&str, PathBuf, &str)> = Vec::new();
		// `last` is how far it should get: only to the check that doesn't follow an include, to the scan of the config, or to the status
		let mut add = |name: &'static str, last: &'static str, config: &str, files: &[(&str, &str)]| {
			use std::io::Write as _;
			let repo = dir.join(name);
			assert!(plain_git(&dir).args(["init", "-q", "-b", "servertest"]).arg(&repo).status().expect("run git").success());
			for (file, text) in files {
				std::fs::create_dir_all(repo.join(file).parent().expect("a parent")).expect("temp dir");
				std::fs::write(repo.join(file), text).expect("write file");
			}
			write!(std::fs::File::options().append(true).open(repo.join(".git/config")).expect("open config"), "{config}").expect("write config");
			rows.push((name, repo, last));
		};
		let named = format!("[include]\n\tpath = {server}\n");
		add("include", "check", &named, &[]);
		add("include in capitals", "check", &named.replace("include", "INCLUDE"), &[]);
		add("include with backslashes", "check", "[include]\n\tpath = \\\\\\\\server.invalid\\\\share\\\\x\n", &[]);
		add("conditional include", "check", &format!("[includeIf \"gitdir:/nowhere\"]\n\tpath = {server}\n"), &[]);
		add("condition with a path in it", "check", "[includeIf \"gitdir:/x.path y\"]\n\tpath = more\n", &[(".git/more", &named)]);
		add("nested include", "check", "[include]\n\tpath = more\n", &[(".git/more", &named)]);
		add("nested in the home folder", "check", "[include]\n\tpath = ~/nested\n", &[("../home/nested", &named)]);
		add("nested past a line break", "check", "[include]\n\tpath = \"a\\ninclude.path b\"\n", &[(".git/a\ninclude.path b", &named)]);
		add("nested, with a backslash first", "check", "[include]\n\tpath = \\\\more\n", &[(".git/\\more", &named)]);
		add("another user's folder", "check", "[include]\n\tpath = ~nobody/more\n", &[]);
		add("include of a folder", "check", "[include]\n\tpath = info\n", &[]);
		add("config.worktree", "check", "[core]\n\trepositoryformatversion = 1\n[extensions]\n\tworktreeConfig = true\n", &[(".git/config.worktree", &named)]);
		add("excludesFile", "check", &format!("[core]\n\texcludesFile = {server}\n"), &[]);
		add("attributesFile", "check", &format!("[core]\n\tattributesFile = {server}\n"), &[]);
		add("excludesFile in an include", "check", "[include]\n\tpath = more\n", &[(".git/more", &format!("[core]\n\texcludesFile = {server}\n"))]);
		add("alternates", "check", "", &[(".git/objects/info/alternates", &format!("# a comment\n{server}\n"))]);
		add("alternates of alternates", "check", "", &[(".git/objects/info/alternates", "../far\n"), (".git/far/info/alternates", server)]);
		// Git 2.52 looks for the file as it reads the setting, whichever setting it is
		let optional = format!("hooksPath = \":(opt\"iona\"l){server}\"\n");
		add("optional hooksPath", "check", &format!("[core]\n\t{optional}"), &[]);
		add("optional orderFile", "check", &format!("[diff]\n\torderFile = :(optional){server}\n"), &[]);
		add("optional excludesFile", "check", &format!("[core]\n\texcludesFile = :(optional){server}\n"), &[]);
		add("optional hooksPath in an include", "check", "[include]\n\tpath = more\n", &[(".git/more", &format!("[core]\n\t{optional}"))]);
		add("optional hooksPath in config.worktree", "check", "[core]\n\trepositoryformatversion = 1\n[extensions]\n\tworktreeConfig = true\n", &[(".git/config.worktree", &format!("[core]\n\t{optional}"))]);
		// Git 2.54 can have the refs in another folder. The status reads them, and so does the scan when an include depends on the branch.
		let refs = format!("[core]\n\trepositoryformatversion = 1\n[extensions]\n\trefStorage = files://{server}\n");
		add("refStorage", "check", &refs, &[]);
		add("refStorage, the other kind", "check", &refs.replace("refStorage = files", "REFSTORAGE = reftable"), &[]);
		add("refStorage and a branch condition", "check", &format!("{refs}[includeIf \"onbranch:none\"]\n\tpath = more\n"), &[]);
		add("refStorage on the web", "check", &refs.replace("files:////", "https://"), &[]);
		// No git acts on these yet. It goes by the value, so the setting doesn't matter.
		add("a setting nobody knows", "check", &format!("[some \"thing\"]\n\tnew = {server}\n"), &[]);
		add("slashes in pieces", "check", "[some]\n\tnew = /\"\"/server.invalid/share/x\n", &[]);
		add("slashes on 2 lines", "check", "[some]\n\tnew = /\\\n/server.invalid/share/x\n", &[]);
		add("one slash of each kind", "check", "[some]\n\tnew = /\\\\server.invalid/share/x\n", &[]);
		add("a device path", "check", "[some]\n\tnew = \\\\??\\\\UNC\\\\server.invalid\\\\share\\\\x\n", &[]);
		add("a device path, forward", "check", "[some]\n\tnew = /??/UNC/server.invalid/share/x\n", &[]);
		add("a server after a web address", "check", &format!("[some]\n\tnew = https://example.invalid/{server}\n"), &[]);
		add("a server in a condition", "check", &format!("[includeIf \"new:{server}\"]\n\tpath = more\n"), &[]);
		// What people have in an ordinary one
		add("addresses", "status", "[remote \"origin\"]\n\turl = https://example.invalid/a.git\n\tpushurl = ssh://git@example.invalid/a.git\n\tfetch = +refs/heads/*:refs/remotes/origin/*\n[remote \"share\"]\n\turl = //server.invalid/share/a.git\n[remote \"backslashes\"]\n\turl = \\\\\\\\server.invalid\\\\share\\\\a.git\n", &[]);
		add("an LFS server", "status", "[lfs]\n\trepositoryformatversion = 0\n\turl = https://example.invalid/a.git/info/lfs\n[lfs \"https://example.invalid/a.git/info/lfs\"]\n\taccess = basic\n\tlocksverify = true\n", &[]);
		add("a key, a proxy, and hooks", "status", "[core]\n\tsshCommand = ssh -i \\\"C:\\\\Users\\\\me\\\\.ssh\\\\key\\\"\n\thooksPath = .husky/_\n[http]\n\tproxy = http://proxy.invalid:8080\n", &[]);
		add("a note and an alias", "status", "[branch \"servertest\"]\n\tdescription = see //somewhere\\nand \\\\\\\\more\\n\n[alias]\n\ttidy = \"!sed 's/a\\\\//b/'\"\n", &[]);
		add("a condition about a remote", "status", "[remote \"origin\"]\n\turl = https://example.invalid/a.git\n[includeIf \"hasconfig:remote.*.url:https://example.invalid/**\"]\n\tpath = more\n", &[(".git/more", "[core]\n\tabbrev = 9\n")]);
		add("a submodule and extensions", "status", "[core]\n\trepositoryformatversion = 1\n[extensions]\n\tobjectFormat = sha1\n[submodule \"a//b\"]\n\turl = //server.invalid/share/b\n\tactive = true\n", &[]);
		add("local include", "status", "[include]\n\tpath = more\n\tpath = ~/more\n\tpath = none\n", &[(".git/more", "[core]\n\tabbrev = 9\n")]);
		add("absolute include", "status", &format!("[include]\n\tpath = {}/home/more\n", dir.display()), &[]);
		add("include in a comment", "status", "# [include]\n", &[]);
		add("local core files", "status", "[core]\n\texcludesFile = ~/.ignored\n\tattributesFile =\n", &[]);
		add("local alternates", "status", "", &[(".git/objects/info/alternates", "../far"), (".git/far/info/packs", "")]);
		add("include with a drive letter", "status", "[include]\n\tpath = C:/none/more\n", &[]);
		// Each of these has a path from the root
		add("absolute alternates", "status", "", &[(".git/objects/info/alternates", &format!("{}/addresses/.git/objects\n", dir.display()))]);
		add("absolute commondir", "status", "", &[(".git/commondir", &format!("{}/addresses/.git\n", dir.display()))]);
		add("absolute LFS include", "status", "", &[(".lfsconfig", &format!("[include]\n\tpath = {}/home/more\n", dir.display()))]);
		add("absolute .git file", "status", "", &[]);
		std::fs::rename(dir.join("absolute .git file/.git"), dir.join("moved")).expect("move the repository");
		std::fs::write(dir.join("absolute .git file/.git"), format!("gitdir: {}/moved\n", dir.display())).expect("write the .git file");
		let folders: Vec<PathBuf> = rows.iter().map(|row| row.1.clone()).collect();
		let mut wrong = Vec::new();
		// In Git Bash, bash and git take such a path for 2 different files
		for ostype in ["", "msys", "cygwin"] {
			let vars = [("OSTYPE", ostype)];
			prompts_in(&dir, &folders, Some(&bin), if ostype.is_empty() { &[] } else { &vars }, |shell, n, shown| {
				if !ostype.is_empty() && shell.contains("pwsh") {
					return;
				}
				let (name, repo, last) = &rows[n];
				let last = if !ostype.is_empty() && name.starts_with("absolute ") { &"check" } else { last };
				// the last shell's calls are gone once this one has been checked
				let calls = std::fs::read_to_string(&log).expect("read the log");
				let mine: Vec<&str> = calls.lines().filter_map(|line| line.strip_prefix(&format!("{}: ", repo.display()))).collect();
				let went = if mine.iter().any(|call| call.contains(" status ")) {
					"status"
				} else if mine.iter().any(|call| !call.contains(" --no-includes ")) {
					"scan"
				} else {
					"check"
				};
				if went != *last || shown.contains("servertest") != (went == "status") {
					wrong.push(format!("{name}, {shell} {ostype}: {mine:?} {shown:?}"));
				}
				if n + 1 == folders.len() {
					std::fs::write(&log, "").expect("empty the log");
				}
			});
			std::fs::write(&log, "").expect("empty the log");
		}
		let _ = std::fs::remove_dir_all(&dir);
		assert!(wrong.is_empty(), "{wrong:#?}");
	}

	// The ones of these process IDs that go on running, and it ends them. One that's done can take a moment to go away after its shell did, so they all get 5 seconds.
	#[cfg(unix)]
	fn left_running<'a>(pids: impl Iterator<Item = &'a str>) -> Vec<&'a str> {
		let kill = |signal: &str, pid: &str| std::process::Command::new("kill").args([signal, pid]).stderr(std::process::Stdio::null()).status().expect("run kill").success();
		let mut left: Vec<&str> = pids.collect();
		let start = std::time::Instant::now();
		loop {
			left.retain(|pid| kill("-0", pid));
			if left.is_empty() || start.elapsed() > std::time::Duration::from_secs(5) {
				break;
			}
			std::thread::sleep(std::time::Duration::from_millis(50));
		}
		for pid in &left {
			kill("-9", pid);
		}
		left
	}

	// Git waits forever on a named pipe. Now git is ended after a few seconds, and that repository isn't asked again for a minute.
	// Test ID: dh162
	#[cfg(unix)]
	#[test]
	#[cfg_attr(miri, ignore = "Miri can't start a process")]
	fn a_pipe_in_a_repository_doesnt_hold_up_the_prompts() {
		use std::process::{Command, Stdio};
		use std::time::{Duration, Instant};
		// Whether it ended on its own
		fn ends_within(child: &mut std::process::Child, time: Duration) -> bool {
			let start = Instant::now();
			while start.elapsed() < time {
				if child.try_wait().expect("wait").is_some() {
					return true;
				}
				std::thread::sleep(Duration::from_millis(50));
			}
			let _ = child.kill();
			let _ = child.wait();
			false
		}
		let dir = crate::testdir::run_dir().join(format!("silkterm_promptpipe_{}", std::process::id()));
		let (_, _, script) = prompt_fixture(&dir);
		let (bin, home) = (dir.join("bin"), dir.join("home"));
		std::fs::create_dir_all(&home).expect("temp dir");
		stand_in(&bin, "git", &format!("#!/usr/bin/env bash\necho \"$$\" >> \"$GITLOG\"\nexec '{}' \"$@\"\n", real_git()));
		let path = path_after(Some(&bin));
		let block = dir.join("block.ps1");
		std::fs::write(&block, SNIPPET.replace("-not [Console]::IsOutputRedirected", "$true")).expect("write block");
		let ps_script = format!(". '{}'\n[Console]::Write((__SilkTermPrompt))\n[IO.File]::AppendAllText($env:GITLOG, \"NEXT`n\")\n[Console]::Write((__SilkTermPrompt))", block.display());
		let mut shells = Vec::new();
		if let Some(bash) = prompt_bash() {
			shells.push((bash, vec!["--norc", "--noprofile", "-c", r#"eval "$PROMPT_COMMAND" && printf '%s' "$PS1"; echo NEXT >> "$GITLOG"; eval "$PROMPT_COMMAND" && printf '%s' "$PS1""#]));
		}
		if let Some(pwsh) = a_pwsh() {
			shells.push((pwsh, vec!["-NoProfile", "-NonInteractive", "-Command", &ps_script]));
		}
		let wrong = std::sync::Mutex::new(Vec::new());
		std::thread::scope(|scope| {
			for name in [".git/config", ".git/HEAD", ".git/index", ".git/packed-refs", ".git/info/exclude", ".gitignore", "an include", "excludesFile"] {
				for (shell, args) in &shells {
					let (dir, path, home, script, wrong) = (&dir, &path, &home, &script, &wrong);
					scope.spawn(move || {
						let base = dir.join(format!("{} {}", name.replace('/', "_"), shell.replace('/', "_")));
						let (repo, log) = (base.join("repo"), base.join("log"));
						std::fs::create_dir_all(&repo).expect("temp dir");
						assert!(plain_git(&repo).args(["init", "-q", "-b", "pipetest"]).status().expect("run git").success());
						assert!(plain_git(&repo).args(["-c", "user.name=test", "-c", "user.email=test@example.com", "commit", "-q", "--allow-empty", "-m", "one"]).status().expect("run git").success());
						let pipe = if name.starts_with('.') { repo.join(name) } else { repo.join(".git/pipe") };
						match name {
							"an include" => assert!(plain_git(&repo).args(["config", "include.path", "pipe"]).status().expect("run git").success()),
							"excludesFile" => assert!(plain_git(&repo).args(["config", "core.excludesFile", ".git/pipe"]).status().expect("run git").success()),
							_ => {
								let _ = std::fs::remove_file(&pipe);
							}
						}
						assert!(Command::new("mkfifo").arg(&pipe).status().expect("run mkfifo").success());
						let mut plain = plain_git(&repo).args(["--no-optional-locks", "status"]).stdout(Stdio::null()).stderr(Stdio::null()).spawn().expect("run git");
						assert!(!ends_within(&mut plain, Duration::from_secs(1)), "{name}: a plain git status didn't wait");

						let mut child = a_shell(shell).args(args).current_dir(&repo).env("PATH", path).env("HOME", home).env("XDG_CONFIG_HOME", home.join(".config")).env("GITLOG", &log).env("GIT_CONFIG_GLOBAL", "/dev/null").env("GIT_CONFIG_NOSYSTEM", "1").env_remove("GIT_DIR").env_remove("GIT_WORK_TREE").env_remove("X9PS1_STANDARD").env("X9PS1_STYLE", "plain").env("PROMPT_COMMAND", prompt_command(script)).stdout(Stdio::piped()).stderr(Stdio::null()).spawn().expect("run a shell");
						// 5 seconds and 2 at most, and a lot more for a busy box
						let ended = ends_within(&mut child, Duration::from_secs(25));
						let mut shown = String::new();
						if ended {
							std::io::Read::read_to_string(&mut child.stdout.take().expect("stdout"), &mut shown).expect("read the prompt");
						}
						let status = child.wait().expect("wait");
						let calls = std::fs::read_to_string(&log).unwrap_or_default();
						let left = left_running(calls.lines().filter(|pid| *pid != "NEXT"));
						// none if it never got to the second prompt
						let again = calls.split_once("NEXT\n").map(|(_, after)| after.lines().count());
						// these are refused before any git that waits, so they may ask again
						let refused = matches!(name, ".git/config" | "an include");
						if !ended || !status.success() || !left.is_empty() || shown.contains("pipetest") || again.is_none_or(|count| !refused && count > 0) {
							wrong.lock().expect("lock").push(format!("{name}, {shell}: ended {ended} with {status}, still running {left:?}, calls at the second prompt {again:?}, {shown:?}"));
						}
					});
				}
			}
		});
		// The last job started by hand is still the one $! names
		let job = Command::new(prompt_bash().unwrap_or("true")).args(["--norc", "--noprofile", "-c", r#"true & job=$!; eval "$PROMPT_COMMAND"; [[ "$PS1" != *prompttest* || "$job" != "$!" ]] || echo same"#]).current_dir(dir.join("repo")).env("GIT_CONFIG_GLOBAL", "/dev/null").env("GIT_CONFIG_NOSYSTEM", "1").env_remove("GIT_DIR").env_remove("GIT_WORK_TREE").env_remove("X9PS1_STANDARD").env("PROMPT_COMMAND", prompt_command(&script)).output().expect("run bash");
		let _ = std::fs::remove_dir_all(&dir);
		let wrong = wrong.into_inner().expect("lock");
		assert!(wrong.is_empty(), "{wrong:#?}");
		assert!(prompt_bash().is_none() || job.stdout == b"same\n", "the prompt changed $!: {job:?}");
	}

	// Bash looks for some patterns by trying each length, so a long enough name kept the prompt busy for minutes, past the time limits on git.
	// Test ID: dh17g
	#[cfg(unix)]
	#[test]
	#[cfg_attr(miri, ignore = "Miri can't start a process")]
	fn a_long_name_in_a_config_doesnt_hold_up_the_prompts() {
		use std::os::unix::process::CommandExt as _;
		use std::process::{Command, Stdio};
		use std::time::{Duration, Instant};
		let dir = crate::testdir::run_dir().join(format!("silkterm_promptlong_{}", std::process::id()));
		let (_, _, script) = prompt_fixture(&dir);
		let (home, block) = (dir.join("home"), dir.join("block.ps1"));
		std::fs::create_dir_all(&home).expect("temp dir");
		std::fs::write(&block, SNIPPET.replace("-not [Console]::IsOutputRedirected", "$true")).expect("write block");
		// Only the prompt is timed, in whole seconds. On a busy box PowerShell can take longer than that to start.
		let ps_script = format!(". '{}'\n$clock = [Diagnostics.Stopwatch]::StartNew()\n$null = __SilkTermPrompt\n[Console]::Write(\"TOOK$([int]$clock.Elapsed.TotalSeconds)\")", block.display());
		let mut shells = Vec::new();
		if let Some(bash) = prompt_bash() {
			shells.push((bash, vec!["--norc", "--noprofile", "-c", r#"began=$SECONDS; eval "$PROMPT_COMMAND"; printf 'TOOK%s' "$((SECONDS - began))""#]));
		}
		if let Some(pwsh) = a_pwsh() {
			shells.push((pwsh, vec!["-NoProfile", "-NonInteractive", "-Command", &ps_script]));
		}
		let long = "a".repeat(1_000_000);
		let pieces = "aaaaaaaaaaaaaaa\\\n".repeat(60_000);
		let configs = [("pieces", format!("[remote \"origin\"]\n\turl = {pieces}\n")), ("in an include", format!("[include]\n\tpath = more\n\tpath = {long}\n")), ("branch", "[core]\n\tbare = false\n".into()), ("address", format!("[remote \"origin\"]\n\turl = {long}\n")), ("setting", format!("[filter \"x\"]\n\t{long} = b\n")), ("condition", format!("[includeIf \"{long}\"]\n\tpath = x\n")), ("comment", format!("[include]\n\tpath = more\n# {}\n", long.replace('a', "\\")))];
		let slow = std::sync::Mutex::new(Vec::new());
		std::thread::scope(|scope| {
			for (name, config) in &configs {
				for (shell, args) in &shells {
					let (dir, home, script, slow, long) = (&dir, &home, &script, &slow, &long);
					scope.spawn(move || {
						let repo = dir.join(format!("{name} {}", shell.replace('/', "_")));
						assert!(plain_git(dir).args(["init", "-q"]).arg(&repo).status().expect("run git").success());
						std::fs::write(repo.join(".git/config"), config).expect("write config");
						std::fs::write(repo.join(".git/more"), format!("[remote \"origin\"]\n\turl = {long}\n")).expect("write config");
						if *name == "branch" {
							std::fs::write(repo.join(".git/HEAD"), format!("ref: refs/heads/{long}\n")).expect("write HEAD");
						}
						let mut child = a_shell(shell).args(args).current_dir(&repo).process_group(0).env("HOME", home).env("XDG_CONFIG_HOME", home.join(".config")).env("GIT_CONFIG_GLOBAL", "/dev/null").env("GIT_CONFIG_NOSYSTEM", "1").env_remove("GIT_DIR").env_remove("GIT_WORK_TREE").env_remove("X9PS1_STANDARD").env("X9PS1_STYLE", "plain").env("PROMPT_COMMAND", prompt_command(script)).stdout(Stdio::piped()).stderr(Stdio::null()).spawn().expect("run a shell");
						// For a hang, so it has room for a busy box
						let start = Instant::now();
						while child.try_wait().expect("wait").is_none() {
							if start.elapsed() > Duration::from_mins(1) {
								// the subshell too, or it would go on for minutes
								let _ = Command::new("kill").args(["-9", "--", &format!("-{}", child.id())]).status();
								break;
							}
							std::thread::sleep(Duration::from_millis(50));
						}
						let out = child.wait_with_output().expect("wait");
						let took = String::from_utf8_lossy(&out.stdout).rsplit_once("TOOK").and_then(|(_, seconds)| seconds.parse::<u64>().ok());
						if took.is_none_or(|seconds| seconds > 7) {
							slow.lock().expect("lock").push(format!("{name}, {shell}: {took:?} seconds, {}", out.status));
						}
					});
				}
			}
		});
		let _ = std::fs::remove_dir_all(&dir);
		let slow = slow.into_inner().expect("lock");
		assert!(slow.is_empty(), "over 7 seconds, or none if it never got that far: {slow:#?}");
	}

	// Git LFS has git read .lfsconfig with its includes, and one can name a server.
	// Test ID: dh19r
	#[cfg(unix)]
	#[test]
	#[cfg_attr(miri, ignore = "Miri can't start a process")]
	fn the_prompts_look_at_no_server_an_lfs_config_names() {
		let dir = crate::testdir::run_dir().join(format!("silkterm_promptserver2_{}", std::process::id()));
		let _ = std::fs::remove_dir_all(&dir);
		let (bin, log, home, global) = (dir.join("bin"), dir.join("log"), dir.join("home"), dir.join("global"));
		std::fs::create_dir_all(&home).expect("temp dir");
		let dir = dir.canonicalize().expect("temp dir");
		stand_in(&bin, "git", &format!("#!/usr/bin/env bash\nprintf '%s: %s\\n' \"$PWD\" \"$*\" >> '{}'\nexec '{}' \"$@\"\n", log.display(), real_git()));
		stand_in(&bin, "git-lfs", &LFS_CONFIG_STAND_IN.replace("LOG", &log.display().to_string()));
		std::fs::write(&global, LFS_SET_UP).expect("write config");
		let path = path_after(Some(&bin));
		let server = "//server.invalid/share/x";
		let with_lfs = |name: &str, config: &str| {
			let repo = dir.join(name);
			assert!(plain_git(&dir).args(["init", "-q", "-b", "servertest"]).arg(&repo).status().expect("run git").success());
			an_old_lfs_file(&repo, &path, &global);
			std::fs::write(repo.join(".lfsconfig"), config).expect("write config");
			repo
		};
		let local = with_lfs("local", "[include]\n\tpath = more\n");
		std::fs::write(local.join("more"), "[lfs]\n\tfetchexclude = big\n").expect("write config");
		let nested = with_lfs("nested", "[include]\n\tpath = more\n");
		std::fs::write(nested.join("more"), format!("[include]\n\tpath = {server}\n")).expect("write config");
		let rows = [("a server", with_lfs("lfs", &format!("[include]\n\tpath = {server}\n")), false), ("a server in an included file", nested, false), ("an ordinary one", with_lfs("plain lfs", "[lfs]\n\turl = https://example.invalid/a.git/info/lfs\n"), true), ("a local include", local, true)];
		let folders: Vec<PathBuf> = rows.iter().map(|row| row.1.clone()).collect();
		let mut wrong = Vec::new();
		prompts_in(&dir, &folders, Some(&bin), &[("GIT_CONFIG_GLOBAL", global.to_str().expect("a path"))], |shell, n, shown| {
			let (name, repo, shows) = &rows[n];
			let calls = std::fs::read_to_string(&log).expect("read the log");
			let mine: Vec<&str> = calls.lines().filter_map(|line| line.strip_prefix(&format!("{}: ", repo.display()))).collect();
			let is_right = if *shows { shown.contains("servertest") } else { !mine.iter().any(|call| call.ends_with(" reads .lfsconfig")) };
			if !is_right {
				wrong.push(format!("{name}, {shell}: {mine:?} {shown:?}"));
			}
			if n + 1 == folders.len() {
				std::fs::write(&log, "").expect("empty the log");
			}
		});
		let _ = std::fs::remove_dir_all(&dir);
		assert!(wrong.is_empty(), "{wrong:#?}");
	}

	// Git Bash rewrites a path inside an argument, and the /dev/null in the command for Git LFS turned into a path with a space in it, which broke the command.
	// Test ID: dh1b2
	#[cfg(unix)]
	#[test]
	#[cfg_attr(miri, ignore = "Miri can't start a process")]
	fn git_bash_has_nothing_to_rewrite_in_the_bash_prompts_git_calls() {
		let dir = crate::testdir::run_dir().join(format!("silkterm_promptrewrite_{}", std::process::id()));
		let _ = std::fs::remove_dir_all(&dir);
		let (bin, log, global) = (dir.join("bin"), dir.join("log"), dir.join("global"));
		std::fs::create_dir_all(&dir).expect("temp dir");
		let dir = dir.canonicalize().expect("temp dir");
		let rewrites = r#"#!/usr/bin/env bash
args=()
for arg; do
	if [[ "${MSYS2_ARG_CONV_EXCL:-}" != "*" ]]; then arg="${arg//=\/dev\/null/=C:/Program Files/Git/dev/null}"; fi
	if [[ "$arg" == /* ]]; then echo "$PWD: needs a rewrite: $arg" >> 'LOG'; fi
	args+=("$arg")
done
exec 'GIT' "${args[@]}"
"#;
		stand_in(&bin, "git", &rewrites.replace("LOG", &log.display().to_string()).replace("GIT'", &format!("{}'", real_git())));
		stand_in(&bin, "git-lfs", &LFS_CONFIG_STAND_IN.replace("LOG", &log.display().to_string()));
		std::fs::write(&global, LFS_SET_UP).expect("write config");
		let path = path_after(Some(&bin));
		let (repo, linked) = (dir.join("repo"), dir.join("linked"));
		assert!(plain_git(&dir).args(["init", "-q", "-b", "rewritetest"]).arg(&repo).status().expect("run git").success());
		an_old_lfs_file(&repo, &path, &global);
		stand_in(&repo.join("Files/Git/dev"), "null", &format!("#!/bin/sh\ntouch '{}'\n", dir.join("RAN").display()));
		// With a backslash in it, git has to list the config first
		assert!(plain_git(&repo).args(["config", "core.sshCommand", r"ssh -i C:\Users\me\key"]).status().expect("run git").success());
		assert!(plain_git(&repo).args(["worktree", "add", "-q", "-b", "linkedtest"]).arg(&linked).status().expect("run git").success());
		let _ = std::fs::write(&log, "");
		let mut wrong = Vec::new();
		prompts_in(&dir, &[repo, linked], Some(&bin), &[("GIT_CONFIG_GLOBAL", global.to_str().expect("a path"))], |shell, n, shown| {
			// PowerShell starts git itself, and changes nothing
			if shell.contains("pwsh") {
				return;
			}
			if !shown.contains(["rewritetest", "linkedtest"][n]) {
				wrong.push(format!("no git part: {shown:?}"));
			}
			if n == 0 {
				wrong.extend(std::fs::read_to_string(&log).expect("read the log").lines().filter(|line| line.contains("needs a rewrite")).map(str::to_string));
				if dir.join("RAN").exists() {
					wrong.push("the repository's own file was run".to_string());
				}
			}
		});
		let _ = std::fs::remove_dir_all(&dir);
		assert!(wrong.is_empty(), "{wrong:#?}");
	}

	// Git Bash turns a path in a variable into a Windows one for git, but not when there's a quote or a bracket in it, so there was no git part in such a folder.
	// Test ID: dh59e
	#[cfg(unix)]
	#[test]
	#[cfg_attr(miri, ignore = "Miri can't start a process")]
	fn the_bash_prompt_gives_git_no_path_that_git_bash_leaves_alone() {
		let dir = crate::testdir::run_dir().join(format!("silkterm_promptnames_{}", std::process::id()));
		let _ = std::fs::remove_dir_all(&dir);
		std::fs::create_dir_all(&dir).expect("temp dir");
		let dir = dir.canonicalize().expect("temp dir");
		let bin = dir.join("bin");
		let leaves = r#"#!/usr/bin/env bash
for name in GIT_DIR GIT_WORK_TREE GIT_COMMON_DIR; do
	case "${!name:-}" in /*[\'\"\;]*|/*[][]*) export "$name=/not/changed${!name}" ;; esac
done
exec 'GIT' "$@"
"#;
		stand_in(&bin, "git", &leaves.replace("GIT'", &format!("{}'", real_git())));
		let elsewhere = dir.join("elsewhere");
		std::fs::create_dir_all(&elsewhere).expect("temp dir");
		std::fs::write(elsewhere.join("new"), "text\n").expect("write file");
		let ran = dir.join("RAN");
		let touch = format!("$(cd ..; echo > {})", ran.file_name().expect("a name").to_string_lossy());
		let mut folders = Vec::new();
		for name in ["Jim's things", "a [x] b", "[", "]", "100% $HOME", "one;two", "caf\u{e9} \"x\"", "`echo`", &touch] {
			let repo = dir.join(name);
			assert!(plain_git(&dir).args(["init", "-q", "-b", "namestest"]).arg(&repo).status().expect("run git").success());
			// The other folder has a file that isn't committed, so the marks would show if git used that one
			assert!(plain_git(&repo).args(["config", "core.worktree"]).arg(&elsewhere).status().expect("run git").success());
			folders.push(repo);
		}
		let link = dir.join("it's a link");
		std::os::unix::fs::symlink(&folders[1], &link).expect("link");
		folders.push(link);
		// The plain style has colors between the branch and the marks
		let style = ("X9PS1_STYLE", "powerline");
		let mut wrong = Vec::new();
		for vars in [&[style][..], &[style, ("GIT_DIR", ".git")], &[style, ("GIT_DIR", ".git"), ("GIT_WORK_TREE", ".")]] {
			prompts_in(&dir, &folders, Some(&bin), vars, |shell, n, shown| {
				// PowerShell passes these variables to git unchanged
				if !shell.contains("pwsh") && !shown.contains("namestest \u{2714}") {
					wrong.push(format!("{} with {vars:?}", folders[n].display()));
				}
			});
		}
		if ran.exists() {
			wrong.push("a folder's name was run".to_string());
		}
		let _ = std::fs::remove_dir_all(&dir);
		assert!(wrong.is_empty(), "{wrong:#?}");
	}

	// A user can set GIT_DIR and GIT_WORK_TREE to pick the repository and its folder. The prompt has to use the same ones as plain git. When git doesn't find a repository, the prompt can't show the one above instead.
	// Test ID: dh5ah
	#[cfg(unix)]
	#[test]
	#[cfg_attr(miri, ignore = "Miri can't start a process")]
	fn the_bash_prompt_takes_the_git_dir_and_work_tree_the_user_set() {
		let Some(bash) = prompt_bash_or_skip() else {
			return;
		};
		let dir = crate::testdir::run_dir().join(format!("silkterm_promptvars_{}", std::process::id()));
		let _ = std::fs::remove_dir_all(&dir);
		std::fs::create_dir_all(dir.join("home")).expect("temp dir");
		let dir = dir.canonicalize().expect("temp dir");
		let git = |cwd: &Path, args: &[&str]| assert!(plain_git(cwd).args(["-c", "user.name=test", "-c", "user.email=test@example.com"]).args(args).status().expect("run git").success(), "{args:?}");
		let (up, repo) = (dir.join("up"), dir.join("up/it's [one]"));
		for (at, branch) in [(&up, "abovetest"), (&repo, "varstest")] {
			std::fs::create_dir_all(at.join("a/b")).expect("temp dir");
			git(at, &["init", "-q", "-b", branch]);
			std::fs::write(at.join("file"), "text\n").expect("write file");
			git(at, &["add", "file"]);
			git(at, &["commit", "-q", "-m", "one"]);
		}
		// Git doesn't accept this one, so without GIT_DIR it uses the one above
		std::fs::create_dir_all(up.join("broken/.git")).expect("temp dir");
		std::fs::write(up.join("broken/.git/HEAD"), "junk\n").expect("write HEAD");
		let script = dir.join(super::BASH_PROMPT_FILE);
		std::fs::write(&script, BASH_PROMPT).expect("write script");
		let (whole, top) = (repo.join(".git").display().to_string(), repo.display().to_string());
		let (clean, changed) = (Some("varstest \u{2714}"), Some("varstest \u{2718}"));
		let mut wrong = Vec::new();
		#[rustfmt::skip]
		let cases = [
			// the folder, GIT_DIR, GIT_WORK_TREE, and what shows
			(repo.clone(), ".git", None, clean),
			(repo.clone(), ".git", Some("."), clean),
			(repo.clone(), ".git", Some("./"), clean),
			(repo.clone(), ".git", Some("a"), changed),
			(repo.join("a/b"), "../../.git", None, changed),
			(repo.join("a/b"), "../../.git", Some("../.."), clean),
			(repo.join("a/b"), ".git", None, None),
			(up.join("a"), &whole, Some(&top), clean),
			(up.join("a"), &whole, None, changed),
			(up.join("broken"), ".git", None, None),
			(up.join("broken"), ".git", Some("."), None),
		];
		for (cwd, git_dir, work_tree, want) in cases {
			let mut run = a_shell(bash);
			run.args(["--norc", "--noprofile", "-c", r#"eval "$PROMPT_COMMAND" && printf '%s' "${PS1@P}""#]).current_dir(&cwd).env("HOME", dir.join("home")).env("GIT_CONFIG_GLOBAL", "/dev/null").env("GIT_CONFIG_NOSYSTEM", "1").env("GIT_DIR", git_dir).env_remove("GIT_WORK_TREE").env_remove("GIT_COMMON_DIR").env_remove("GIT_INDEX_FILE").env_remove("X9PS1_STANDARD");
			if let Some(work_tree) = work_tree {
				run.env("GIT_WORK_TREE", work_tree);
			}
			let out = run.env("X9PS1_STYLE", "powerline").env("PROMPT_COMMAND", prompt_command(&script)).output().expect("run bash");
			let shown = String::from_utf8_lossy(&out.stdout);
			// The folder's name is in the prompt too, so only the marks show if there's a git part
			if !want.map_or(!shown.contains(['\u{2714}', '\u{2718}']), |want| shown.contains(want)) || !shown.contains('$') {
				wrong.push(format!("{git_dir} and {work_tree:?} in {}: {shown:?}", cwd.display()));
			}
		}
		let _ = std::fs::remove_dir_all(&dir);
		assert!(wrong.is_empty(), "{wrong:#?}");
	}

	// Ending git doesn't end the git-lfs it started, or the git that git-lfs started. Those could keep a core busy, and another one every minute.
	// Test ID: dh19s
	#[cfg(unix)]
	#[test]
	#[cfg_attr(miri, ignore = "Miri can't start a process")]
	fn the_prompts_leave_no_git_running_under_git_lfs() {
		use std::process::Command;
		let dir = crate::testdir::run_dir().join(format!("silkterm_promptleft_{}", std::process::id()));
		let _ = std::fs::remove_dir_all(&dir);
		let (bin, log, global) = (dir.join("bin"), dir.join("log"), dir.join("global"));
		std::fs::create_dir_all(&dir).expect("temp dir");
		let dir = dir.canonicalize().expect("temp dir");
		stand_in(&bin, "git", &format!("#!/usr/bin/env bash\necho \": $$ \" >> '{}'\nexec '{}' \"$@\"\n", log.display(), real_git()));
		stand_in(&bin, "git-lfs", &LFS_CONFIG_STAND_IN.replace("LOG", &log.display().to_string()));
		std::fs::write(&global, LFS_SET_UP).expect("write config");
		let path = path_after(Some(&bin));
		let repo = dir.join("repo");
		assert!(plain_git(&dir).args(["init", "-q"]).arg(&repo).status().expect("run git").success());
		an_old_lfs_file(&repo, &path, &global);
		assert!(Command::new("mkfifo").arg(repo.join(".lfsconfig")).status().expect("run mkfifo").success());
		let slow = dir.join("slow");
		assert!(plain_git(&dir).args(["init", "-q"]).arg(&slow).status().expect("run git").success());
		an_old_lfs_file(&slow, &path, &global);
		std::fs::write(slow.join("wait"), "").expect("write file");
		let mut wrong = Vec::new();
		prompts_in(&dir, &[repo, slow], Some(&bin), &[("GIT_CONFIG_GLOBAL", global.to_str().expect("a path"))], |shell, n, _| {
			// All of them are drawn by the first call
			if n > 0 {
				return;
			}
			let calls = std::fs::read_to_string(&log).unwrap_or_default();
			assert!(calls.contains(" waits"), "{shell}: no git-lfs was slow: {calls}");
			let left = left_running(calls.lines().filter_map(|line| line.rsplit_once(": ")?.1.split(' ').next()));
			if !left.is_empty() {
				wrong.push(format!("{shell}: still running {left:?}"));
			}
			let _ = std::fs::write(&log, "");
		});
		let _ = std::fs::remove_dir_all(&dir);
		assert!(wrong.is_empty(), "{wrong:#?}");
	}

	// Only the slow git and what it started are ended, so a git the user runs in the same folder goes on. Nothing the prompt sets for its own git stays in the shell either.
	// Test ID: dh1cj
	#[cfg(unix)]
	#[test]
	#[cfg_attr(miri, ignore = "Miri can't start a process")]
	fn the_bash_prompt_ends_only_its_own_git() {
		let Some(bash) = prompt_bash_or_skip() else { return };
		let dir = crate::testdir::run_dir().join(format!("silkterm_promptown_{}", std::process::id()));
		let _ = std::fs::remove_dir_all(&dir);
		let (bin, log, repo, script) = (dir.join("bin"), dir.join("log"), dir.join("repo"), dir.join(super::BASH_PROMPT_FILE));
		std::fs::create_dir_all(&dir).expect("temp dir");
		stand_in(&bin, "git", &format!("#!/usr/bin/env bash\ncase \" $* \" in *\" status \"*) sleep 60 & echo \"$$ $!\" >> '{}'; wait ;; esac\nexec '{}' \"$@\"\n", log.display(), real_git()));
		assert!(plain_git(&dir).args(["init", "-q"]).arg(&repo).status().expect("run git").success());
		std::fs::write(&script, BASH_PROMPT).expect("write script");
		let path = path_after(Some(&bin));
		let run = r#"
git status & mine=$!
until [[ -s "$LOG" ]]; do sleep 0.1; done
before="$(export -p)"
eval "$PROMPT_COMMAND"
[[ "$before" == "$(export -p)" ]] || echo "the environment changed"
[[ "$!" == "$mine" ]] || echo "the last job changed"
{ read -r own child; read -r other grandchild; } < "$LOG"
[[ -n "$grandchild" ]] || echo "the prompt's git wasn't slow"
for pid in "$own" "$child"; do kill -0 "$pid" 2> /dev/null || echo "the user's git was ended"; done
for pid in $other $grandchild; do
	# One that was ended stays as a zombie until init gets to it
	for try in 1 2 3 4 5 6 7 8 9 10; do state="$(ps -o stat= -p "$pid")"; case "$state" in ""|Z*) break ;; esac; sleep 0.2; done
	case "$state" in ""|Z*) ;; *) echo "the prompt's git was left, $state" ;; esac
done
case "$(ps -o stat= -p "$own")" in T*) echo "the user's git was stopped" ;; esac
kill -9 "$own" "$child" $other $grandchild 2> /dev/null
echo end
"#;
		let mut wrong = Vec::new();
		for excluded in [None, Some("/x")] {
			let _ = std::fs::remove_file(&log);
			let mut shell = std::process::Command::new(bash);
			shell.args(["--norc", "--noprofile", "-c", run]).current_dir(&repo).env("PATH", &path).env("HOME", &dir).env("LOG", &log).env("GIT_CONFIG_GLOBAL", "/dev/null").env("GIT_CONFIG_NOSYSTEM", "1").env("PROMPT_COMMAND", prompt_command(&script)).env_remove("MSYS2_ARG_CONV_EXCL").env_remove("GIT_DIR").env_remove("GIT_WORK_TREE").env_remove("X9PS1_STANDARD");
			if let Some(excluded) = excluded {
				shell.env("MSYS2_ARG_CONV_EXCL", excluded);
			}
			let out = shell.output().expect("run bash");
			let said = String::from_utf8_lossy(&out.stdout);
			if said != "end\n" {
				wrong.push(format!("{excluded:?}: {said} {}", String::from_utf8_lossy(&out.stderr)));
			}
		}
		let _ = std::fs::remove_dir_all(&dir);
		assert!(wrong.is_empty(), "{wrong:#?}");
	}

	// An address of 1 MB was printed whole, at every prompt.
	// Test ID: dh19t
	#[cfg(unix)]
	#[test]
	#[cfg_attr(miri, ignore = "Miri can't start a process")]
	fn a_very_long_address_isnt_written_out() {
		let dir = crate::testdir::run_dir().join(format!("silkterm_promptwide_{}", std::process::id()));
		let _ = std::fs::remove_dir_all(&dir);
		std::fs::create_dir_all(&dir).expect("temp dir");
		let long = format!("[remote \"origin\"]\n\turl = {}\n", "a".repeat(1_000_000));
		let folders: Vec<PathBuf> = ["config", "include"]
			.iter()
			.map(|name| {
				let repo = dir.join(name);
				assert!(plain_git(&dir).args(["init", "-q"]).arg(&repo).status().expect("run git").success());
				std::fs::write(repo.join(".git/more"), &long).expect("write config");
				std::fs::write(repo.join(".git/config"), if *name == "config" { &long } else { "[include]\n\tpath = more\n" }).expect("write config");
				repo
			})
			.collect();
		let mut wrong = Vec::new();
		prompts_in(&dir, &folders, None, &[], |shell, n, shown| {
			if shown.len() > 10_000 {
				wrong.push(format!("{}, {shell}: {} bytes", folders[n].display(), shown.len()));
			}
		});
		let _ = std::fs::remove_dir_all(&dir);
		assert!(wrong.is_empty(), "{wrong:#?}");
	}

	// What `git lfs install` puts in the global config.
	#[cfg(unix)]
	const LFS_SET_UP: &str = "[filter \"lfs\"]\n\tprocess = git-lfs filter-process\n\tclean = git-lfs clean -- %f\n\trequired = true\n";

	// Git LFS 3 has git read .lfsconfig, with the files it includes. It's logged here, since git puts its own folder first on PATH for what it starts. The rest is as little of a filter as git takes.
	#[cfg(unix)]
	const LFS_CONFIG_STAND_IN: &str = r#"#!/usr/bin/env bash
say() { printf '%04x%s\n' "$((${#1} + 5))" "$1"; }
hear() { while IFS= read -r -d '' -n4 size; do [[ "$size" != 0000 ]] || return 0; IFS= read -r -d '' -n$((16#$size - 4)) _; done; return 1; }
if [[ -e .lfsconfig ]]; then
	git config --includes -l -f .lfsconfig > /dev/null &
	echo "$PWD: $! reads .lfsconfig" >> 'LOG'
	wait
fi
if [[ -e wait ]]; then
	sleep 60 &
	printf '%s: %s waits\n' "$PWD" "$$" "$PWD" "$!" >> 'LOG'
	wait
fi
hear; say git-filter-server; say version=2; printf 0000
hear; say capability=clean; printf 0000
while hear && hear; do say status=success; printf 0000; say pointer; printf 00000000; done
"#;

	// A committed LFS file that git has to read again
	#[cfg(unix)]
	fn an_old_lfs_file(repo: &Path, path: &std::ffi::OsStr, global: &Path) {
		std::fs::write(repo.join(".git/info/attributes"), "big filter=lfs -text\n").expect("write attributes");
		std::fs::write(repo.join("big"), "all the text\n").expect("write file");
		for args in [&["add", "big"][..], &["-c", "user.name=test", "-c", "user.email=test@example.com", "commit", "-q", "-m", "one"]] {
			assert!(plain_git(repo).env("PATH", path).env("GIT_CONFIG_GLOBAL", global).args(args).status().expect("run git").success(), "{args:?}");
		}
		let old = std::time::UNIX_EPOCH + std::time::Duration::from_secs(1_000_000_000);
		std::fs::File::options().write(true).open(repo.join("big")).expect("open file").set_modified(old).expect("set date");
	}

	// A name from a repository, or a folder's own, could have an escape sequence in it, and the terminal would act on it.
	// Test ID: dh16d
	#[cfg(unix)]
	#[test]
	#[cfg_attr(miri, ignore = "Miri can't start a process")]
	fn no_control_character_in_a_name_gets_out_of_the_prompts() {
		// What's left once the prompt's own colors and PowerShell's folder report are gone
		fn strays(shown: &str) -> bool {
			let mut parts = shown.split('\u{1b}');
			let first = parts.next().unwrap_or_default();
			let is_own = |part: &str| part == "\\" || part.starts_with("\\\n") || part.starts_with("]9;9;\"") || part.strip_prefix('[').is_some_and(|code| code.trim_start_matches(|c: char| c.is_ascii_digit() || c == ';').starts_with('m'));
			!parts.clone().all(is_own) || std::iter::once(first).chain(parts).any(|part| part.contains(|c: char| c.is_control() && c != '\n'))
		}
		assert!(strays("a\u{1b}]0;x") && strays("a\u{7}") && strays("a\u{9b}31m") && !strays("\u{1b}[0;31ma\u{1b}[0m\n"));
		let dir = crate::testdir::run_dir().join(format!("silkterm_promptctl_{}", std::process::id()));
		let _ = std::fs::remove_dir_all(&dir);
		std::fs::create_dir_all(&dir).expect("temp dir");
		let bad = "ctl\u{1b}]52;c;aGk=\u{7}\u{9b}31m\u{c2}x";
		let repo = |name: &str| {
			let repo = dir.join(name);
			assert!(plain_git(&dir).args(["init", "-q", "-b", "ctlbranch"]).arg(&repo).status().expect("run git").success());
			repo
		};
		let (remote, branch) = (repo("remote"), repo("branch"));
		let config = std::fs::read_to_string(remote.join(".git/config")).expect("read config");
		std::fs::write(remote.join(".git/config"), format!("{config}[remote \"origin\"]\n\turl = \"far/{bad}\"\n")).expect("write config");
		// git takes U+0080 to U+009F in a branch name, and nothing below
		std::fs::write(branch.join(".git/HEAD"), "ref: refs/heads/ctlbranch\u{9b}31m\n").expect("write HEAD");
		let folders = [remote, branch, repo(bad), dir.clone()];
		let mut wrong = Vec::new();
		for vars in [&[("X9PS1_STYLE", "plain")][..], &[("X9PS1_STYLE", "powerline")], &[("X9PS1_STANDARD", "1")], &[("X9PS1_STYLE", "plain"), ("LC_ALL", "C")], &[("X9PS1_STANDARD", "1"), ("LC_ALL", "C")]] {
			prompts_in(&dir, &folders, None, vars, |shell, n, shown| {
				// the folder is there in all of them, and the names wherever there's a git part
				let shows = match n {
					_ if vars[0].0 == "X9PS1_STANDARD" => shown.contains(["remote", "branch", "ctl", "silkterm"][n]),
					0 => shown.contains("far/ctl"),
					_ => n == 3 || shown.contains("ctlbranch"),
				};
				if strays(shown) || !shows {
					wrong.push(format!("{vars:?} {n} {shell}: {shown:?}"));
				}
			});
		}
		let _ = std::fs::remove_dir_all(&dir);
		assert!(wrong.is_empty(), "{wrong:#?}");
	}

	fn found(title: &str, command: &str) -> Found {
		Found::new(title, command.to_string(), "")
	}

	// A profile that already reports isn't ours to edit, whoever set it up.
	// This also makes a second launch a no-op rather than a second copy of the
	// block.
	// Test ID: dbj7v
	#[test]
	fn a_profile_that_already_reports_is_left_alone() {
		assert!(already_reports(&with_block("", "\n")), "our own block");
		assert!(already_reports("Write-Host \"$e]9;9;`\"$p`\"$e\\\""), "somebody else's OSC 9;9");
		assert!(already_reports("printf '\\033]7;file://%s%s' $h $p"), "somebody else's OSC 7");
		assert!(!already_reports("# just a profile\nSet-Alias ll Get-ChildItem"));
		assert!(!already_reports(""));
	}

	// What's there is followed, never rewritten, so a prompt the profile sets up
	// further down is the one this block wraps.
	// Test ID: dbj7w
	#[test]
	fn the_block_goes_at_the_end_and_keeps_what_was_there() {
		let before = "Import-Module Cows\r\nSet-Alias ll Get-ChildItem\r\n";
		let after = with_block(before, "\r\n");
		assert!(after.starts_with(before), "existing content moved");
		assert!(after.contains(MARKER));
		assert!(after.ends_with(&SNIPPET.replace("\r\n", "\n").replace('\n', "\r\n")));
		// a file with no trailing newline still gets the block on its own line
		let joined = with_block("Set-Alias ll Get-ChildItem", "\n");
		assert!(joined.contains("Get-ChildItem\n\n# >>> SilkTerm"));
		// and an empty profile is only the block
		assert_eq!(with_block("   \n", "\n"), SNIPPET.replace("\r\n", "\n"));
	}

	// PowerShell 5.1 writes UTF-16 by default, so a profile that doesn't decode
	// as UTF-8 is an ordinary one. It used to read back as an empty string, which
	// skipped the backup and replaced the file with the block alone.
	// Test ID: dcbcz
	#[test]
	fn a_profile_that_is_not_utf8_is_left_alone() {
		let dir = crate::testdir::run_dir().join(format!("silkterm_int16_{}", std::process::id()));
		let _ = std::fs::remove_dir_all(&dir);
		std::fs::create_dir_all(&dir).expect("temp dir");
		let record = dir.join("shell-integration.installed");
		let profile = dir.join("Microsoft.PowerShell_profile.ps1");
		// "Set-Alias ll Get-ChildItem" as UTF-16LE with a byte-order mark
		let mut bytes = vec![0xff, 0xfe];
		for unit in "Set-Alias ll Get-ChildItem\r\n".encode_utf16() {
			bytes.extend_from_slice(&unit.to_le_bytes());
		}
		std::fs::write(&profile, &bytes).expect("write profile");

		super::install_into_with(&profile, Some(&record));

		assert_eq!(std::fs::read(&profile).expect("read profile"), bytes, "the profile is untouched");
		assert!(!dir.join("Microsoft.PowerShell_profile.ps1.silkterm-new").exists(), "no half-written file left beside it");
		let _ = std::fs::remove_dir_all(&dir);
	}

	// Deleting the block is documented as how to switch this off, in 4 places
	// including the block's own first line. It wasn't: with the block gone there
	// was no marker to match and the next launch put it straight back.
	// Test ID: dcbe2
	#[test]
	#[cfg_attr(miri, ignore = "Miri can't set a file's owner")]
	fn a_deleted_block_stays_deleted() {
		let dir = crate::testdir::run_dir().join(format!("silkterm_intoff_{}", std::process::id()));
		let _ = std::fs::remove_dir_all(&dir);
		std::fs::create_dir_all(&dir).expect("temp dir");
		let profile = dir.join("Microsoft.PowerShell_profile.ps1");
		let record = dir.join("shell-integration.installed");
		std::fs::write(&profile, "Set-Alias ll Get-ChildItem\n").expect("write profile");

		super::install_into_with(&profile, Some(&record));
		assert!(std::fs::read_to_string(&profile).unwrap().contains(MARKER), "the block went in");

		// the user takes it out again
		std::fs::write(&profile, "Set-Alias ll Get-ChildItem\n").expect("write profile");
		super::install_into_with(&profile, Some(&record));
		assert_eq!(std::fs::read_to_string(&profile).unwrap(), "Set-Alias ll Get-ChildItem\n", "and stays out");

		// a profile we have never touched still gets it
		let other = dir.join("other_profile.ps1");
		std::fs::write(&other, "# theirs\n").expect("write profile");
		super::install_into_with(&other, Some(&record));
		assert!(std::fs::read_to_string(&other).unwrap().contains(MARKER), "a profile we have not written to before is not affected");
		let _ = std::fs::remove_dir_all(&dir);
	}

	// The whole of what a launch does to a file that isn't ours: keep a copy,
	// follow what is there, and never do it twice.
	// Test ID: dbj7x
	#[test]
	#[cfg_attr(miri, ignore = "Miri can't set a file's owner")]
	fn a_profile_is_backed_up_once_and_added_to_once() {
		let dir = crate::testdir::run_dir().join("silkterm-integration-test");
		let _ = std::fs::remove_dir_all(&dir);
		// its own record, never the live one: install_into would write into the
		// user's data directory
		let record = dir.join("shell-integration.installed");
		std::fs::create_dir_all(&dir).expect("temp dir");
		let profile = dir.join("Microsoft.PowerShell_profile.ps1");
		let before = "Set-Alias ll Get-ChildItem\n";
		std::fs::write(&profile, before).expect("write profile");

		super::install_into_with(&profile, Some(&record));
		let after = std::fs::read_to_string(&profile).expect("read profile");
		assert!(after.starts_with(before), "what was there survived");
		assert!(after.contains(MARKER), "the block went in");
		let backup = dir.join("Microsoft.PowerShell_profile.ps1.silkterm-backup");
		assert_eq!(std::fs::read_to_string(&backup).ok().as_deref(), Some(before), "the copy beside it is the file as it was");

		// a second launch is a no-op, and can't overwrite the copy either
		std::fs::write(&profile, format!("{after}# a line the user added\n")).unwrap();
		super::install_into_with(&profile, Some(&record));
		let twice = std::fs::read_to_string(&profile).expect("read profile");
		assert_eq!(twice.matches(MARKER).count(), 1, "a second block went in");
		assert!(twice.ends_with("# a line the user added\n"), "their line went");
		assert_eq!(std::fs::read_to_string(&backup).ok().as_deref(), Some(before), "the copy was overwritten");

		// and a profile that never existed is created with only the block
		let fresh = dir.join("fresh").join("Microsoft.PowerShell_profile.ps1");
		super::install_into_with(&fresh, Some(&record));
		assert!(std::fs::read_to_string(&fresh).unwrap().contains(MARKER), "a missing profile was not created");
		assert!(!fresh.with_extension("ps1.silkterm-backup").exists());
		let _ = std::fs::remove_dir_all(&dir);
	}

	// A block in a profile the shell won't run is worse than no block, since
	// it's an execution-policy error at every launch. A first cut of this did
	// that to Windows PowerShell 5.1.
	// Test ID: dbj7y
	#[test]
	fn a_shell_that_will_not_run_scripts_keeps_its_profile() {
		for allowed in ["RemoteSigned", "Unrestricted", "Bypass", " bypass "] {
			assert!(super::policy_runs_scripts(allowed), "{allowed}");
		}
		for blocked in ["Restricted", "AllSigned", "Undefined", "", "who knows"] {
			assert!(!super::policy_runs_scripts(blocked), "{blocked}");
		}
	}

	// Only PowerShell needs this: every other shell moves its own process, so
	// the OS can be asked. A full path gives the same answer as a bare name.
	// Test ID: dbj7z
	#[test]
	fn only_the_powershells_are_offered_a_profile() {
		assert!(is_powershell("pwsh"));
		assert!(is_powershell("pwsh.exe"));
		assert!(is_powershell(r"C:\Program Files\PowerShell\7\pwsh.exe"));
		assert!(is_powershell("PowerShell.EXE"));
		assert!(is_powershell("/usr/bin/pwsh"));
		assert!(is_powershell("pwsh-preview"));
		assert!(!is_powershell("bash"));
		assert!(!is_powershell("cmd.exe"));
		assert!(!is_powershell("powershell-ise.exe"), "a different program");

		// one entry per program: the no-startup-file twin is the same shell with
		// the same profile, and a scan lists both
		let scan = [found("Bash", "/bin/bash"), found("PowerShell 7", r"C:\pwsh.exe"), found("PowerShell 7 (no profile)", r"C:\pwsh.exe -NoProfile"), found("Windows PowerShell 5", "powershell.exe")];
		assert_eq!(powershells(&scan), vec![r"C:\pwsh.exe".to_string(), "powershell.exe".to_string()]);
	}

	// The block gains things over time, so an install that only ever appended
	// would leave anyone who already has it on whatever version they first got.
	// Test ID: dbjdy
	#[test]
	fn an_existing_block_is_brought_up_to_date_in_place() {
		let stale = format!("# mine, above\n\n{MARKER}\nWrite-Host 'an older block'\n{END_MARKER}\n\n# mine, below\n");
		let updated = refreshed_block(&stale, LF).expect("a stale block needs replacing");
		assert!(updated.starts_with("# mine, above\n"), "lost what was above");
		assert!(updated.ends_with("# mine, below\n"), "lost what was below");
		assert!(!updated.contains("an older block"), "kept the old block: {updated}");
		assert!(updated.contains(SNIPPET.replace("\r\n", LF).trim_end()));
		// ...and having done it once, there is nothing left to do.
		assert_eq!(refreshed_block(&updated, LF), None);
	}

	// Test ID: dbjdz
	#[test]
	fn a_profile_with_no_block_of_ours_is_not_rewritten() {
		assert_eq!(refreshed_block("# just my own profile\n", LF), None);
		assert_eq!(refreshed_block(&format!("{MARKER}\nhalf a block\n"), LF), None);
	}

	// A profile with no byte-order mark is read as ANSI by Windows PowerShell
	// 5.1, so a single accented character or box-drawing glyph in here arrives
	// mangled on the one version that can't be told otherwise.
	// Test ID: dbzfa
	#[test]
	fn the_block_is_plain_ascii() {
		let stray: String = SNIPPET.chars().filter(|c| !c.is_ascii()).collect();
		assert!(stray.is_empty(), "non-ascii in the block: {stray}");
	}

	// The prompt is part of the block rather than a script beside it, and both
	// halves of the version split have to be in it.
	// Test ID: dbzfb
	#[test]
	fn the_block_has_the_prompt() {
		assert!(SNIPPET.contains("function global:__SilkTermPrompt"));
		assert!(SNIPPET.contains("status --porcelain=v2 --branch"));
		// the 6+ hook branch, and the 5.1 wrap
		assert_eq!(SNIPPET.matches("__SilkTermPrompt }").count(), 2);
	}

	// A light check beside a heavy cross looked mismatched in the prompt. The
	// light pair is the same weight, and neither is one an emoji face takes.
	// Test ID: dd5nm
	#[test]
	fn the_prompt_marks_are_the_light_pair() {
		let glyphs = SNIPPET.lines().find(|l| l.contains("$global:__SilkTermGlyphs = @{")).expect("the glyph table");
		assert!(glyphs.contains("Yes = [string][char]0x2713;"), "{glyphs}");
		assert!(glyphs.contains("No = [string][char]0x2717;"), "{glyphs}");
		assert!(!SNIPPET.contains("0x2714") && !SNIPPET.contains("0x2718"));
	}

	// The block people are told to paste in by hand has to be the block that
	// gets installed, or one of the 2 quietly stops being true.
	// Test ID: dbj80
	#[test]
	fn the_documented_snippet_is_the_one_that_is_installed() {
		let doc = include_str!("../../shell-integration.md").replace("\r\n", "\n");
		let snippet = SNIPPET.replace("\r\n", "\n");
		assert!(doc.contains(snippet.trim_end()), "shell-integration.md no longer has the snippet verbatim");
	}

	// Both prompts go into other people's shells, so a host color table may only
	// show an example. A real machine name in a live line would go out with them.
	// Test ID: ddf3x
	#[test]
	fn the_bundled_prompts_color_no_named_machine() {
		let live = |text: &'static str| text.lines().map(str::trim_start).filter(|line| !line.starts_with('#'));
		let named: Vec<&str> = live(SNIPPET).filter(|line| line.starts_with('\'') && line.contains("{ '")).collect();
		assert!(named.is_empty(), "{named:?}");
		let color = live(SNIPPET).find(|line| line.starts_with("$global:__SilkTermHostColor =")).expect("the host color line");
		assert!(!color.contains("MachineName"), "{color}");
		let arms = BASH_PROMPT.split("case \"${HOSTNAME}\" in").nth(1).and_then(|rest| rest.split("esac").next()).expect("the host color case");
		let arms: Vec<&str> = arms.lines().map(str::trim_start).filter(|line| line.contains(')') && !line.starts_with('#')).collect();
		assert_eq!(arms.len(), 1, "{arms:?}");
		assert!(arms[0].starts_with("*)"), "{arms:?}");
	}
}
