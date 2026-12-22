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
// x9ps1-git is a separate MIT project by the same author, and this is a copy of its `bin/x9ps1-git`, with the version in its own header. There's one local change, to keep when the copy is taken again: its host color table is cut to a commented example, so no machine names are included.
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
			let runs = std::process::Command::new(program).args(["-NoProfile", "-NonInteractive", "-Command", "exit 0"]).output().is_ok_and(|out| out.status.success());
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
		use std::process::Command;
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
			let out = Command::new(program).args(args).current_dir(&repo).env("GIT_CONFIG_GLOBAL", "/dev/null").env("GIT_CONFIG_NOSYSTEM", "1").env_remove("GIT_DIR").env_remove("GIT_WORK_TREE").env_remove("GIT_INDEX_FILE").env_remove("X9PS1_STANDARD").env_remove("X9PS1_STYLE").output().unwrap_or_else(|e| panic!("run {program}: {e}"));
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

	// The git part used to need a remote named origin, and read its marks from
	// git's English status text, so it never showed a count.
	// Test ID: dcryy
	#[cfg(unix)]
	#[test]
	#[cfg_attr(miri, ignore = "Miri can't start a process")]
	fn the_prompt_shows_any_repository_and_how_far_it_is_from_upstream() {
		use std::path::Path;
		use std::process::Command;
		let Some(bash) = prompt_bash_or_skip() else {
			return;
		};
		let dir = crate::testdir::run_dir().join(format!("silkterm_x9ps1git_{}", std::process::id()));
		let _ = std::fs::remove_dir_all(&dir);
		std::fs::create_dir_all(&dir).expect("temp dir");
		let script = dir.join(super::BASH_PROMPT_FILE);
		std::fs::write(&script, BASH_PROMPT).expect("write script");

		let run = |cwd: &Path, program: &str, args: &[&str]| {
			let out = Command::new(program).args(args).current_dir(cwd).env("GIT_CONFIG_GLOBAL", "/dev/null").env("GIT_CONFIG_NOSYSTEM", "1").env("GIT_AUTHOR_NAME", "test").env("GIT_AUTHOR_EMAIL", "test@example.com").env("GIT_COMMITTER_NAME", "test").env("GIT_COMMITTER_EMAIL", "test@example.com").env_remove("GIT_DIR").env_remove("GIT_WORK_TREE").env_remove("GIT_INDEX_FILE").env_remove("X9PS1_STANDARD").env_remove("X9PS1_STYLE").output().unwrap_or_else(|e| panic!("run {program}: {e}"));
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
	// and nothing more; inside one it runs git twice. The old form started 5 and
	// 13. Counted as the difference between 2 prompts and 12, so the shell's own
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
		assert!(inside <= 20, "{inside} processes in 10 prompts inside a repository, want 2 a prompt");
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
			let out = std::process::Command::new(program).args(args).current_dir(cwd).env("GIT_CONFIG_GLOBAL", "/dev/null").env("GIT_CONFIG_NOSYSTEM", "1").env_remove("GIT_DIR").env_remove("GIT_WORK_TREE").env_remove("X9PS1_STANDARD").env("X9PS1_STYLE", style).env("LC_ALL", "C.UTF-8").env("PROMPT_COMMAND", prompt_command(&script)).output().expect("run a shell");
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
			assert!(inside.contains("[0;97;48;2;64;98;146m"), "{program}: the path block: {inside:?}");
			// each piece is `<codes>m<text>`, and an arrow's text color is the background before it, less 10
			let mut last = String::new();
			for piece in inside.split("\u{1b}[").filter(|piece| !piece.starts_with("0m")) {
				let (codes, text) = piece.split_once('m').unwrap_or_default();
				if text.starts_with('\u{e0b0}') {
					assert!(format!("{codes};").starts_with(&format!("0;{last};")), "{program}: {codes} after {last} in {inside:?}");
				} else if let Some(back) = codes.splitn(3, ';').nth(2) {
					let (first, rest) = back.split_at(back.find(';').unwrap_or(back.len()));
					last = format!("{}{rest}", first.parse::<i32>().unwrap() - 10);
				}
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

	fn a_pwsh() -> Option<&'static str> {
		["pwsh", "pwsh.exe"].into_iter().find(|program| std::process::Command::new(program).args(["-NoProfile", "-NonInteractive", "-Command", "exit 0"]).output().is_ok_and(|out| out.status.success()))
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
			let out = std::process::Command::new(pwsh).args(["-NoProfile", "-NonInteractive", "-Command", &script]).output().expect("run pwsh");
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
		use std::process::Command;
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
			let out = Command::new(program).args(args).current_dir(cwd).env("GIT_CONFIG_GLOBAL", if cfg!(windows) { "NUL" } else { "/dev/null" }).env("GIT_CONFIG_NOSYSTEM", "1").env("GIT_AUTHOR_NAME", "test").env("GIT_AUTHOR_EMAIL", "test@example.com").env("GIT_COMMITTER_NAME", "test").env("GIT_COMMITTER_EMAIL", "test@example.com").env_remove("GIT_DIR").env_remove("GIT_WORK_TREE").env_remove("GIT_INDEX_FILE").env_remove("X9PS1_STANDARD").env_remove("X9PS1_STYLE").output().unwrap_or_else(|e| panic!("run {program}: {e}"));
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
		let out = std::process::Command::new(pwsh).args(["-NoProfile", "-NonInteractive", "-Command", &script]).env("GIT_CONFIG_GLOBAL", if cfg!(windows) { "NUL" } else { "/dev/null" }).env("GIT_CONFIG_NOSYSTEM", "1").env_remove("GIT_DIR").env_remove("GIT_WORK_TREE").env_remove("X9PS1_STANDARD").env_remove("X9PS1_STYLE").output().expect("run pwsh");
		let shown = String::from_utf8_lossy(&out.stdout).into_owned();
		let (set_off, index_after) = (ran.exists(), std::fs::read(repo.join(".git/index")).expect("read index"));
		let _ = std::fs::remove_dir_all(&dir);

		assert!(shown.contains("trapped"), "no git part: {shown:?}");
		assert!(!set_off, "the prompt ran core.fsmonitor");
		assert_eq!(index, index_after, "the prompt wrote the index");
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
