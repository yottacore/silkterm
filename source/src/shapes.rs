// SPDX-License-Identifier: GPL-2.0-or-later
// Copyright © 2026 Jim Collier [ID: 2უNაɘ«҂թȹɤξπ๙¿ձϖ]

//! What a double-click takes when the text under the pointer is a URL, a Windows
//! or posix path, or an scp target. Word selection cuts those in the wrong places,
//! such as at a space in a folder name, at a `:12` line number, or at a bracket in
//! a wiki URL. So a match here is taken whole, and outranks both the pair rule and
//! the word rule.
//!
//! Every path start is anchored: a drive letter, a UNC prefix, a leading slash, or
//! `~/`. That's what keeps prose out.

// How far past a space a path separator may sit and still read as part of the
// same path. A folder name runs to a few words; prose doesn't reach a slash
// that soon.
const SPACE_REACH: usize = 40;

// The longest run of characters after a dot that still reads as a file
// extension. Long enough for the ones people use, short enough that a sentence
// ending in a dot plus a word doesn't qualify.
const EXT_MAX: usize = 8;

/// The shape covering char `hit`, as a char range, or None when the text there
/// is plain text. `text` is one logical line's chars.
pub fn span_at(text: &[char], hit: usize) -> Option<(usize, usize)> {
	if hit >= text.len() {
		return None;
	}
	url_span(text, hit).or_else(|| path_span(text, hit))
}

/// Is the last char of `word` a sentence period after a path, file name, or bare host? Plain words keep theirs, and so do `..`, `foo/...`, `e.g.`, `Ph.D.`, and a regex's `\.`.
pub fn ends_in_sentence_period(word: &[char]) -> bool {
	let [body @ .., '.'] = word else {
		return false;
	};
	if matches!(body.last(), None | Some('.' | '\\')) || !body.iter().any(|c| c.is_alphanumeric()) {
		return false;
	}
	let abbreviated = |label: &[char]| label.len() <= 1 || matches!(label, [first, second] if first.is_uppercase() && second.is_alphabetic());
	let dotted = body.contains(&'.') && !body.split(|&c| c == '.').all(abbreviated);
	dotted || body.iter().any(|&c| is_sep(c))
}

fn url_span(text: &[char], hit: usize) -> Option<(usize, usize)> {
	crate::links::find_at(text, hit).map(|(start, end, _)| (start, end))
}

fn is_sep(c: char) -> bool {
	c == '\\' || c == '/'
}

// Characters a path may contain. Whitespace ends a run, and crossing one is
// decided separately. The rest left out are the ones Windows forbids in a name,
// plus the double quote a shell wraps a path in. Past ASCII, only letters, digits,
// and combining marks count. A prompt puts status marks, such as the git prompt's
// check and x, right after a path, so symbols, emoji, and box drawing stay out.
fn is_path_char(c: char) -> bool {
	if c.is_ascii() {
		return !c.is_ascii_whitespace() && !c.is_ascii_control() && !matches!(c, '"' | '<' | '>' | '|' | '*' | '?');
	}
	c.is_alphanumeric() || is_combining_mark(c)
}

// The combining blocks. The engine attaches these to the cell before, so a grid
// cell never holds one alone, and this is for text from anywhere else. Most marks
// in other scripts are alphabetic already.
fn is_combining_mark(c: char) -> bool {
	matches!(c,
		'\u{0300}'..='\u{036f}'
			| '\u{1ab0}'..='\u{1aff}'
			| '\u{1dc0}'..='\u{1dff}'
			| '\u{20d0}'..='\u{20ff}'
			| '\u{fe20}'..='\u{fe2f}')
}

// A path can't start mid-word: "xC:\a" isn't a drive path and "and/or" isn't an
// absolute one. The list is of what may sit in front of a path, since that's a
// short closed set, and everything else is part of a name.
fn boundary_before(text: &[char], start: usize) -> bool {
	match start.checked_sub(1).and_then(|i| text.get(i)) {
		Some(&c) => c.is_whitespace() || matches!(c, '"' | '\'' | '(' | '[' | '{' | '<' | '=' | ',' | ';' | '|' | '`'),
		None => true,
	}
}

// How a shape starts, and whether a file extension is allowed to end it.
struct Anchor {
	prefix: usize,
	ext_ends: bool,
}

// Does a path start exactly at `at`?
fn anchor(text: &[char], at: usize) -> Option<Anchor> {
	if !boundary_before(text, at) {
		return None;
	}
	let path = |prefix| Some(Anchor { prefix, ext_ends: true });
	let c = *text.get(at)?;
	// C:\ or C:/
	if c.is_ascii_alphabetic() && text.get(at + 1) == Some(&':') && text.get(at + 2).is_some_and(|&c| is_sep(c)) {
		return path(3);
	}
	// \\server\share
	if c == '\\' && text.get(at + 1) == Some(&'\\') && text.get(at + 2).is_some_and(|&c| !is_sep(c)) {
		return path(2);
	}
	// ~/ and ~\
	if c == '~' && text.get(at + 1).is_some_and(|&c| is_sep(c)) {
		return path(2);
	}
	// /usr/... - a lone slash isn't a path, so the next char has to include one
	if c == '/' && text.get(at + 1).is_some_and(|&c| is_path_char(c) && !is_sep(c)) {
		return path(1);
	}
	// git@github.com:owner/repo.git, and the userless spelling a git prompt shows.
	// The `.git` doesn't end it, since a prompt writes the branch after it as
	// `repo.git:dev`, and that whole field is what gets clicked.
	remote_len(text, at).map(|prefix| Anchor { prefix, ext_ends: false })
}

// How much of an scp target starting at `at` is prefix, through the colon after
// the host. None when it isn't one.
fn remote_len(text: &[char], at: usize) -> Option<usize> {
	let host = at + user_len(text, at).unwrap_or(0);
	let colon = host_end(text, host)?;
	// The first segment has to be absent or contain a letter, or `notes.txt:12/34`
	// reads as a remote.
	let mut i = colon + 1;
	while text.get(i).is_some_and(|&c| is_path_char(c) && !is_sep(c)) {
		i += 1;
	}
	let segment = &text[colon + 1..i];
	if !segment.is_empty() && !segment.iter().any(|c| c.is_alphabetic()) {
		return None;
	}
	// a separator with something after it - a host and a bare name isn't a target
	if !text.get(i).is_some_and(|&c| is_sep(c)) || !text.get(i + 1).is_some_and(|&c| is_path_char(c)) {
		return None;
	}
	Some(colon + 1 - at)
}

// Length of a `user@` prefix at `at`, if there is one.
fn user_len(text: &[char], at: usize) -> Option<usize> {
	let mut i = at;
	while text.get(i).is_some_and(|&c| c.is_ascii_alphanumeric() || matches!(c, '.' | '_' | '-')) {
		i += 1;
	}
	(i > at && text.get(i) == Some(&'@')).then_some(i + 1 - at)
}

// Where a dotted hostname starting at `at` meets its colon. At least 2 labels,
// and an alphabetic last one, so `e.g.:` and a bare `host:` aren't hostnames.
fn host_end(text: &[char], at: usize) -> Option<usize> {
	let mut i = at;
	let mut labels = 0;
	loop {
		let start = i;
		while text.get(i).is_some_and(|&c| c.is_ascii_alphanumeric() || c == '-') {
			i += 1;
		}
		if i == start {
			return None;
		}
		labels += 1;
		if text.get(i) == Some(&'.') {
			i += 1;
			continue;
		}
		let tld = i - start >= 2 && text[start..i].iter().all(char::is_ascii_alphabetic);
		return (labels >= 2 && tld && text.get(i) == Some(&':')).then_some(i);
	}
}

// The nearest path start at or before `hit` whose span still reaches `hit`.
fn path_span(text: &[char], hit: usize) -> Option<(usize, usize)> {
	(0..=hit).rev().find_map(|start| {
		let anchor = anchor(text, start)?;
		let end = path_end(text, start, &anchor);
		(end > hit && end > start + anchor.prefix).then_some((start, end))
	})
}

// Where the path starting at `start` ends. Runs of path characters, plus any space a folder name turns out to have in it, stopping at the file extension once there is one.
fn path_end(text: &[char], start: usize, anchor: &Anchor) -> usize {
	if let Some(close) = closing_quote(text, start) {
		let line_number = ends_at_extension(&text[start..close]).map(|cut| start + cut).filter(|&cut| anchor.ext_ends && text[cut] == ':');
		return line_number.unwrap_or_else(|| trim_tail(text, start, close));
	}
	let mut end = start + anchor.prefix;
	loop {
		while text.get(end).is_some_and(|&c| is_path_char(c)) {
			end += 1;
		}
		// A `:` after the extension is a line number, not part of the name.
		if anchor.ext_ends
			&& let Some(cut) = ends_at_extension(&text[start..end])
		{
			return start + cut;
		}
		if text.get(end) != Some(&' ') || !name_goes_on(text, start, end + 1) {
			break;
		}
		end += 1;
	}
	trim_tail(text, start, end)
}

fn is_quote(c: char) -> bool {
	matches!(c, '"' | '\'' | '`')
}

// The quote that closes the one right before `start`. The path is all of what's between them. None when the path isn't in quotes of its own, or something else starts first: another path, a gap, another quoted name, an option such as `-l`, or the message in `/bin/x: not found`.
fn closing_quote(text: &[char], start: usize) -> Option<usize> {
	let quote = text[start.checked_sub(1)?];
	if !is_quote(quote) {
		return None;
	}
	for (at, &c) in text.iter().enumerate().skip(start) {
		let before = text[at - 1];
		if c == quote {
			let letter_after = text.get(at + 1).is_some_and(|c| c.is_alphanumeric());
			if before != ' ' && !letter_after {
				return Some(at);
			}
			// `O'Brien` goes on, adn `Best of 'Queen'` opens another name
			if !(before.is_alphanumeric() && letter_after) {
				return None;
			}
		}
		let name = is_path_char(c) || (c == ' ' && !matches!(before, ' ' | ':'));
		let option = c == '-' && before == ' ' && text.get(at + 1).is_some_and(|&c| c == '-' || c.is_alphanumeric());
		if !name || option || (at > start && path_starts(text, at)) {
			return None;
		}
	}
	None
}

// Does another path start at `at`, inside this one? The `/` in `Best of 'Queen'/a` follows a closing quote, so it doesn't start one.
fn path_starts(text: &[char], at: usize) -> bool {
	let closed = is_quote(text[at - 1]) && text[at - 2].is_alphanumeric();
	!closed && anchor(text, at).is_some()
}

// Is the space before `from` inside a folder name of the path at `start`, rather than after the path? It is when a separator comes up soon that belongs to the same name, and not to a path of its own or to the next sentence.
fn name_goes_on(text: &[char], start: usize, from: usize) -> bool {
	if !text.get(from).is_some_and(|&c| is_path_char(c)) {
		return false;
	}
	let Some(sep) = text.iter().skip(from).take(SPACE_REACH).take_while(|c| !c.is_control()).position(|&c| is_sep(c)).map(|i| from + i) else {
		return false;
	};
	let ahead = &text[from..sep];
	if own_start(ahead) || (from..=sep).any(|at| path_starts(text, at)) {
		return false;
	}
	let before = &text[start..from - 1];
	// `cat /etc/hosts` in backticks closed here
	if before.ends_with(&['`']) && before.iter().filter(|&&c| c == '`').count() % 2 == 1 {
		return false;
	}
	let name = before.len() - trailing_dots(before);
	if name == before.len() {
		return true;
	}
	// `Dr. Dre/a` is a name, and `docs. Then try src/a` is 2 sentences. A backslash is rare in prose, so it can be further off. `..` and `...` aren't names.
	!is_sep(before[name - 1]) && (text[sep] == '\\' || !ahead.contains(&' '))
}

// Does the word at the end of `ahead`, right before a separator, start a path that `anchor` doesn't know? `./x`, `../x`, `$HOME/x`, `nas:/x`, `https://x`, or a lone slash.
fn own_start(ahead: &[char]) -> bool {
	let word = ahead.rsplit(|c| c.is_whitespace()).next().unwrap_or_default();
	matches!(word, [] | ['.'] | ['.', '.'] | ['$', ..] | [.., ':'])
}

fn trailing_dots(run: &[char]) -> usize {
	run.iter().rev().take_while(|&&c| c == '.').count()
}

// Where the name ends if this run already has a file extension, as an offset into the run. Only the last segment counts, and it depends on what comes after the extension. Another dot means a second part (`a.tar.gz`), and `name_resumes` has what else can be inside a name. Anything else means the name ended and the `:120:5` after it is somebody's line number.
fn ends_at_extension(run: &[char]) -> Option<usize> {
	let name = run.iter().rposition(|&c| is_sep(c))? + 1;
	let mut i = name + 1;
	while i < run.len() {
		let mut end = if run[i] == '.' { word_end(run, i + 1) } else { i };
		if end <= i + 1 || end - i - 1 > EXT_MAX {
			i += 1;
			continue;
		}
		while let Some(further) = name_resumes(run, name, end) {
			end = further;
		}
		if run.get(end) != Some(&'.') {
			return Some(end);
		}
		i = end;
	}
	None
}

// The end of the letters and digits from `at`.
fn word_end(run: &[char], at: usize) -> usize {
	at + run[at..].iter().take_while(|&&c| c.is_alphanumeric() || is_combining_mark(c)).count()
}

// Is the word that ends at `at` only a part of the name, as the version is in `pkg_1.2.3_amd64.deb`? Gives where the next part ends. A `,` or `:` never joins 2 parts, since lists and line numbers use them.
fn name_resumes(run: &[char], name: usize, at: usize) -> Option<usize> {
	let word_at = |i: usize| i < run.len() && word_end(run, i) > i;
	let dotted_at = |i: usize| run.get(i) == Some(&'.') && word_at(i + 1);
	let past_marks = |i: usize| i + run[i..].iter().take_while(|&&c| matches!(c, '_' | '-' | '+' | '~' | '@' | '=' | '%')).count();
	let next = past_marks(at);
	if next > at {
		// a stack trace writes an offset as `libc.so.6+0x29f74`
		if is_grep_context(run, at) || run[at..].starts_with(&['+', '0', 'x']) {
			return None;
		}
		if word_at(next) {
			return Some(word_end(run, next));
		}
		// `notes.txt~` is an editor's backup
		return if dotted_at(next) || run[at..next] == ['~'] { Some(next) } else { bracketed(run, next) };
	}
	let c = *run.get(at)?;
	if let Some(opener) = opener_of(c) {
		let count = |mark| run[name..at].iter().filter(|&&x| x == mark).count();
		return (count(opener) > count(c)).then(|| word_end(run, at + 1));
	}
	// `app-1.2(1).zip` is a second download, and `main.cs(12)` a line number
	bracketed(run, at).filter(|&end| dotted_at(end) || (past_marks(end) > end && word_at(past_marks(end))))
}

// `grep -C` writes the lines around a match as `main.rs-12-text`, and `git grep -p` a function's as `main.rs=12=text`. A number after a number doesn't count, as in `app-1.2-3-beta`, and neither do a date's 8 digits or the names Python gives its modules, as in `x.cpython-313-x86_64.so`.
fn is_grep_context(run: &[char], at: usize) -> bool {
	let mark = run[at];
	let digits = run[at + 1..].iter().take_while(|c| c.is_ascii_digit()).count();
	let close = at + 1 + digits;
	if !matches!(mark, '-' | '=') || !(1..8).contains(&digits) || run.get(close) != Some(&mark) {
		return false;
	}
	if word_end(run, close + 1) == close + 1 {
		return true;
	}
	let start = at - run[..at].iter().rev().take_while(|c| c.is_alphanumeric()).count();
	let word = &run[start..at];
	run[start - 1] == '.' && word.iter().any(|c| c.is_alphabetic()) && !word.iter().copied().eq("cpython".chars())
}

// The end of a `(...)`, `[...]`, or `{...}` that starts at `at`.
fn bracketed(run: &[char], at: usize) -> Option<usize> {
	let opener = *run.get(at).filter(|c| matches!(c, '(' | '[' | '{'))?;
	let close = run[at..].iter().position(|&c| opener_of(c) == Some(opener))?;
	(close > 1).then_some(at + close + 1)
}

fn opener_of(closer: char) -> Option<char> {
	match closer {
		')' => Some('('),
		']' => Some('['),
		'}' => Some('{'),
		_ => None,
	}
}

// A path loses the sentence punctuation at its end, as a URL does, and the closing bracket or quote of a pair it's inside.
fn trim_tail(text: &[char], start: usize, mut end: usize) -> usize {
	while end > start {
		let c = text[end - 1];
		if c == '.' {
			// `/a/..` is the parent folder, and `/a/...` is an ellipsis
			let dots = trailing_dots(&text[start..end]);
			if dots == 2 && end - start > 2 && is_sep(text[end - 3]) {
				break;
			}
			end -= dots;
			continue;
		}
		if matches!(c, ',' | ';' | ':' | '!' | '?') {
			end -= 1;
			continue;
		}
		let opener = match c {
			'\'' | '`' => c,
			_ => match opener_of(c) {
				Some(opener) => opener,
				None => break,
			},
		};
		let body = &text[start..end - 1];
		let opened = body.iter().filter(|&&x| x == opener).count();
		let closed = body.iter().filter(|&&x| x == c).count();
		if opener == c {
			if opened % 2 == 1 {
				break; // the path opened this quote itself
			}
		} else if opened > closed {
			break;
		}
		end -= 1;
	}
	end
}

#[cfg(test)]
mod tests {
	use super::*;

	fn at(line: &str, needle: &str) -> Option<String> {
		let text: Vec<char> = line.chars().collect();
		let hit = line.find(needle).expect("needle not in line");
		let hit = line[..hit].chars().count();
		span_at(&text, hit).map(|(s, e)| text[s..e].iter().collect())
	}

	// Test ID: dbsy1
	#[test]
	fn a_drive_path_keeps_its_drive_letter() {
		assert_eq!(at("open C:\\Users\\jim\\notes.txt now", "jim").as_deref(), Some("C:\\Users\\jim\\notes.txt"));
		assert_eq!(at("C:/Users/jim/notes.txt", "Users").as_deref(), Some("C:/Users/jim/notes.txt"));
	}

	// The case word selection can't do at all: the space ends the word, so a
	// double-click used to give back "Files\app.exe".
	// Test ID: dbsy2
	#[test]
	fn a_folder_name_may_have_spaces_in_it() {
		assert_eq!(at("path C:\\Program Files\\app.exe end", "app").as_deref(), Some("C:\\Program Files\\app.exe"));
		assert_eq!(at("C:\\Program Files (x86)\\App\\a.exe more", "App").as_deref(), Some("C:\\Program Files (x86)\\App\\a.exe"));
	}

	// What ends a file name after a dotted word, such as a version or an extension, and what's still part of it.
	// Test ID: dh1g9
	#[test]
	#[cfg_attr(miri, ignore = "too slow under Miri")]
	fn a_version_number_does_not_end_a_file_name() {
		// M stands for each mark that can join 2 parts of a name
		#[rustfmt::skip]
		let whole = [
			"pkg_1.2.3Mamd64.deb", "app-1.2Mbeta", "app-1.2M3", "archive.tar.gzMold", "python3.11Mconfig", "a.comM.svg", "app-1.2M(x64).exe", "app-1.2M[x64].exe", "app-1.2MMbeta",
			"foo-1.2.3+dfsg-1.tar.xz", "6.12.113+deb13-amd64", "epoch=3-loss=0.12-step=100.ckpt",
			"x.cpython-313-x86_64-linux-gnu.so", "grub.cfg.bak-20261012-175623", "app-1.2-3-beta", "app-1.2-beta-3-x64.zip",
			"notes.txt~", "app-1.2-beta~", "app-1.2(1).zip", "app-1.2(1)-x64.zip", "film.2010[1080p].mkv", "app(1.2)", "app(1.2).zip", "app(v1.2)beta", "cafe-1.2-cafe\u{301}.txt", "a.cafe\u{301}",
			// these were whole before too
			"notes.txt", "backup.tar.gz", "app-1.2", ".bashrc", "hosts", "my-app_2", ".config-old",
		];
		// what follows a name, and isn't in it
		#[rustfmt::skip]
		let after = [
			"", ":12", ":12:5", ": error", ",", ", ok", ",3", ",b.txt", ";", ";1", ".", ". Then", ")", "):", "]", "}", "!", "#L12", "&", "'", "'s", "`", "(12)", "(12,3): error", "[12]:", "-", "_", "+", "=", "%", "@", "--", "->", "=>/x",
			"-12-", "=12=", "-12-\tlet x", "-12-  let x", "-12-}", " and more", " /tmp/x", "\t12", "\"", "|", "*",
		];
		let mut wrong = Vec::new();
		let mut check = |line: String, want: &str| {
			let got = at(&line, "srv");
			if got.as_deref() != Some(want) {
				wrong.push((line, got));
			}
		};
		for name in whole {
			let marks: &[&str] = if name.contains('M') { &["_", "-", "+", "~", "@", "=", "%"] } else { &[""] };
			for mark in marks {
				let path = format!("/srv/{}", name.replace('M', mark));
				for tail in after {
					// without a dot in the name, nothing says where it ends
					let dotted = path[6..].contains('.');
					let more_marks = path.trim_end_matches(|c: char| c.is_ascii_digit()).ends_with(['~', '-', '=']) && tail.starts_with(['_', '-', '+', '=', '%', '@']);
					if (dotted && !more_marks) || matches!(tail, "" | " and more" | " /tmp/x") {
						check(format!("{path}{tail}"), &path);
					}
				}
				check(format!("'{path}'"), &path);
				check(format!("({path})"), &path);
			}
		}
		// where the name ends for some other reason
		for (line, want) in [
			("/srv/main.rs-12-let x", "/srv/main.rs"),
			("/srv/main.rs=12=fn x()", "/srv/main.rs"),
			("/srv/utf8.rs-12-let x", "/srv/utf8.rs"),
			("/srv/run.ps1-111-function fRun {", "/srv/run.ps1"),
			("/srv/libxml2.m4-61-dnl", "/srv/libxml2.m4"),
			("/srv/test1.ps1-12-function x", "/srv/test1.ps1"),
			("/srv/app-1.2-x/main.rs-12-let x", "/srv/app-1.2-x/main.rs"),
			// a name, but it reads as line 1 of an `.arch1` file
			("/srv/linux-6.6.8.arch1-1-x86_64.pkg.tar.zst", "/srv/linux-6.6.8.arch1"),
			("(/srv/libc.so.6+0x29f74)", "/srv/libc.so.6"),
			("'/srv/app-1.2-beta.zip:12'", "/srv/app-1.2-beta.zip"),
			("/srv/app-1.2-beta src/x", "/srv/app-1.2-beta"),
			("/srv/app-1.2-beta dir/a.txt", "/srv/app-1.2-beta"),
			("/srv/app-1.2 beta/a.txt", "/srv/app-1.2"),
			("/srv/my dir/app-1.2-beta.zip:3", "/srv/my dir/app-1.2-beta.zip"),
			("C:\\srv\\app-1.2-setup.exe,3", "C:\\srv\\app-1.2-setup.exe"),
			("nas.local:/srv/app-1.2-x.git:dev", "nas.local:/srv/app-1.2-x.git:dev"),
			("/srv/app-1.2_(x64", "/srv/app-1.2"),
			("/srv/app-1.2()", "/srv/app-1.2"),
			// reads as line 3 of a man page or a numbered log
			("/srv/app-1.2-3- text", "/srv/app-1.2"),
		] {
			check(line.to_string(), want);
		}
		assert!(wrong.is_empty(), "{} wrong: {:#?}", wrong.len(), &wrong[..wrong.len().min(40)]);
	}

	// Prose after a path isn't part of it, since there's no separator in it.
	// Test ID: dbsy3
	#[test]
	fn a_space_with_no_separator_after_it_ends_the_path() {
		assert_eq!(at("/home/u/Documents and more words", "Documents").as_deref(), Some("/home/u/Documents"));
		assert_eq!(at("see /etc/hosts for details", "etc").as_deref(), Some("/etc/hosts"));
	}

	// Test ID: dbsy4
	#[test]
	fn a_line_number_after_the_extension_is_not_part_of_the_name() {
		assert_eq!(at("/src/app/main.rs:120:5", "main").as_deref(), Some("/src/app/main.rs"));
		assert_eq!(at("/tmp/x/backup.tar.gz done", "backup").as_deref(), Some("/tmp/x/backup.tar.gz"));
	}

	// Test ID: dbsy5
	#[test]
	fn a_url_wins_over_everything_else() {
		assert_eq!(at("see https://example.com/a?b=c fine", "example").as_deref(), Some("https://example.com/a?b=c"));
		assert_eq!(at("https://en.wikipedia.org/wiki/Foo_(bar)", "wiki").as_deref(), Some("https://en.wikipedia.org/wiki/Foo_(bar)"));
		assert_eq!(at("file:///C:/Users/jim/a.txt", "Users").as_deref(), Some("file:///C:/Users/jim/a.txt"));
	}

	// Test ID: dbsy6
	#[test]
	fn a_unc_path_and_a_home_path_are_shapes_too() {
		assert_eq!(at("\\\\server\\share\\file.txt", "share").as_deref(), Some("\\\\server\\share\\file.txt"));
		assert_eq!(at("~/bin/tool.sh", "bin").as_deref(), Some("~/bin/tool.sh"));
	}

	// Test ID: dbsy7
	#[test]
	fn ordinary_text_is_left_to_the_word_rules() {
		assert_eq!(at("this and/or that", "and"), None);
		assert_eq!(at("a ratio of 3/4 here", "ratio"), None);
		assert_eq!(at("no shapes at all", "shapes"), None);
		assert_eq!(at("xC:\\notapath here", "notapath"), None);
	}

	// Test ID: dbsy8
	#[test]
	fn a_quoted_or_bracketed_path_sheds_the_wrapper() {
		assert_eq!(at("'/home/u/a b/c.txt'", "home").as_deref(), Some("/home/u/a b/c.txt"));
		assert_eq!(at("(/home/u/notes.md), yes", "notes").as_deref(), Some("/home/u/notes.md"));
	}

	// A git prompt puts the remote in brackets beside its status marks, and the
	// pair rule would otherwise hand back the marks with it.
	// Test ID: dc2cz
	#[test]
	fn a_git_remote_is_a_shape() {
		assert_eq!(at("[ github.com:jim-collier/silkterm.git:dev X ]", "collier").as_deref(), Some("github.com:jim-collier/silkterm.git:dev"));
		// clicking the branch has to give the same run, or it falls through to the
		// pair rule and comes back with the status marks
		assert_eq!(at("[ github.com:jim-collier/silkterm.git:dev X ]", "dev").as_deref(), Some("github.com:jim-collier/silkterm.git:dev"));
		assert_eq!(at("origin git@github.com:jim-collier/silkterm.git (fetch)", "silkterm").as_deref(), Some("git@github.com:jim-collier/silkterm.git"));
		assert_eq!(at("scp jim@nas.local:/srv/data/a.txt .", "srv").as_deref(), Some("jim@nas.local:/srv/data/a.txt"));
	}

	// Test ID: dc2d0
	#[test]
	fn a_colon_after_a_word_is_not_a_remote() {
		assert_eq!(at("see notes.txt:12/34 there", "notes"), None);
		assert_eq!(at("build:release/x here", "release"), None);
		assert_eq!(at("e.g.:foo/bar", "foo"), None);
		assert_eq!(at("host.com:noslash here", "noslash"), None);
	}

	// Test ID: de1a3
	#[test]
	fn a_path_may_have_letters_from_any_script() {
		assert_eq!(at("ls /home/jürgen/Документы/отчёт.txt now", "Документы").as_deref(), Some("/home/jürgen/Документы/отчёт.txt"));
		assert_eq!(at("cd ~/文档/2026年 ok", "文档").as_deref(), Some("~/文档/2026年"));
		assert_eq!(at("C:\\Users\\José\\Música\\canción.mp3", "Música").as_deref(), Some("C:\\Users\\José\\Música\\canción.mp3"));
		// a decomposed accent, as a macOS file name has it
		assert_eq!(at("/tmp/cafe\u{301}/menu", "menu").as_deref(), Some("/tmp/cafe\u{301}/menu"));
		// the extension and the remote's first segment count letters past ASCII too
		assert_eq!(at("/tmp/x/файл.тхт:12:5", "файл").as_deref(), Some("/tmp/x/файл.тхт"));
		assert_eq!(at("nas.example:Проекты/silk.git x", "silk").as_deref(), Some("nas.example:Проекты/silk.git"));
	}

	// A prompt writes its status marks right after the path, sometimes with no
	// space between.
	// Test ID: de1a4
	#[test]
	fn symbols_after_a_path_are_left_out() {
		assert_eq!(at("[ github.com:jim-collier/silkterm.git:dev✘✔ ]", "dev").as_deref(), Some("github.com:jim-collier/silkterm.git:dev"));
		assert_eq!(at("[ github.com:jim-collier/silkterm.git:dev ✘✔ ↑2 ]", "collier").as_deref(), Some("github.com:jim-collier/silkterm.git:dev"));
		assert_eq!(at("/srv/data→/tmp", "data").as_deref(), Some("/srv/data"));
		assert_eq!(at("│ /home/u/src│", "src").as_deref(), Some("/home/u/src"));
		assert_eq!(at("/home/u/notes😀 done", "notes").as_deref(), Some("/home/u/notes"));
	}

	// Test ID: dgysq
	#[test]
	fn a_sentence_period_after_a_path_is_left_out() {
		assert_eq!(at("It's in /etc/hosts.", "hosts").as_deref(), Some("/etc/hosts"));
		assert_eq!(at("See /home/u/docs. The rest is in /srv/data.", "docs").as_deref(), Some("/home/u/docs"));
		assert_eq!(at("See /home/u/notes.txt. Then try src/main.rs", "notes").as_deref(), Some("/home/u/notes.txt"));
		assert_eq!(at("Open C:\\docs. Then open C:\\work\\b.", "docs").as_deref(), Some("C:\\docs"));
		assert_eq!(at("C:\\Acme Inc. Tools\\a.exe", "Tools").as_deref(), Some("C:\\Acme Inc. Tools\\a.exe"));
		assert_eq!(at("Clone git@github.com:jim/silk.git.", "silk").as_deref(), Some("git@github.com:jim/silk.git"));
	}

	// Test ID: dgyt2
	#[test]
	fn a_folder_name_with_a_period_before_a_space_stays_whole() {
		for click in ["music", "Dre", "2001"] {
			assert_eq!(at("/music/Dr. Dre/2001/a.mp3", click).as_deref(), Some("/music/Dr. Dre/2001/a.mp3"), "a click on {click}");
		}
		assert_eq!(at("cd '/srv/St. John/a'", "John").as_deref(), Some("/srv/St. John/a"));
		assert_eq!(at("C:/Acme Inc. Tools/a.exe", "Tools").as_deref(), Some("C:/Acme Inc. Tools/a.exe"));
	}

	// Quotes around the path say where it ends, so a period inside them isn't a sentence's. ls and the shells quote a name with a space in it.
	// Test ID: dgytg
	#[test]
	fn a_quoted_path_stays_whole_past_a_period_in_a_folder_name() {
		for path in ["/srv/St. John Smith/a", "/srv/1. Getting started/a.md", "~/Wait... What Now/a", "C:/Acme Inc. Tools and Toys/a.exe"] {
			for line in [format!("'{path}'"), format!("\"{path}\""), format!("ls: cannot access '{path}': No such file"), format!("cp '{path}' /tmp/x")] {
				for click in [2, path.len() - 1] {
					let hit = line.find(path).unwrap() + click;
					let text: Vec<char> = line.chars().collect();
					let got = span_at(&text, hit).map(|(s, e)| text[s..e].iter().collect::<String>());
					assert_eq!(got.as_deref(), Some(path), "click {click} in {line}");
				}
			}
		}
	}

	// Quotes and backticks right around a path say where it ends.
	// Test ID: dgztz
	#[test]
	fn a_path_in_its_own_quotes_is_all_of_what_is_in_them() {
		#[rustfmt::skip]
		let cases = [
			// Q stands for each of the 3 marks
			("see Q/srv/St. John Smith/aQ", "srv", "/srv/St. John Smith/a"),
			("Q/srv/St. John Smith/aQ", "Smith", "/srv/St. John Smith/a"),
			("cannot access Q/srv/my dirQ: No such file", "srv", "/srv/my dir"),
			("cp Q/srv/my dirQ /tmp/x", "srv", "/srv/my dir"),
			("cp Q/srv/my dir/Q src/x", "srv", "/srv/my dir/"),
			("bQ/srv/my dirQ", "srv", "/srv/my dir"),
			("Q/srv/O'Brien/my docsQ", "srv", "/srv/O'Brien/my docs"),
			("Q/srv/Big $ales/aQ", "srv", "/srv/Big $ales/a"),
			("Q/srv/v1.2 beta/app-1.2-x.zipQ", "srv", "/srv/v1.2 beta/app-1.2-x.zip"),
			("Q/music/Best of 'Abba'/aQ", "music", "/music/Best of 'Abba'/a"),
			("Q/srv/'odd' name/aQ", "srv", "/srv/'odd' name/a"),
			("Qnas.local:/srv/St. John Smith/aQ", "srv", "nas.local:/srv/St. John Smith/a"),
			("QC:\\Program Files\\Acme Inc. Big ToolsQ", "Acme", "C:\\Program Files\\Acme Inc. Big Tools"),
			// less a line number and the punctuation
			("Q/src/main.rs:12:5Q", "src", "/src/main.rs"),
			("Q/etc/hosts.Q", "hosts", "/etc/hosts"),
			("Q/home/u/...Q", "home", "/home/u/"),
			("Q~/x/..Q", "x", "~/x/.."),
			("(Q/etc/hostsQ), Q/etc/passwdQ.", "hosts", "/etc/hosts"),
			// another path in the same quotes is still another path
			("Q/etc/hosts /tmp/xQ", "hosts", "/etc/hosts"),
			("Q/etc/hosts and /etc/passwdQ", "hosts", "/etc/hosts"),
			("Q/etc/hosts and /etc/passwdQ", "passwd", "/etc/passwd"),
			// and a command with options is a command
			("Q/bin/bash --norc -iQ", "bash", "/bin/bash"),
			("Q/srv/A - B/c dQ", "srv", "/srv/A - B/c d"),
			// an error message about the path isn't part of it
			("Q/bin/x: not foundQ", "bin", "/bin/x"),
			("Q/srv/Notes: 2026/aQ", "srv", "/srv/Notes: 2026/a"),
			// not in quotes of its own, or they don't close
			("see Qcat /etc/hostsQ now", "hosts", "/etc/hosts"),
			("Q/srv/unclosed name", "srv", "/srv/unclosed"),
			("Q/srv/a  bQ", "srv", "/srv/a"),
			("Q/srv/a* bQ", "srv", "/srv/a"),
			("QxQ/srv/a and QbQ", "srv", "/srv/a"),
			("QxQ/srv/a and Q/bQ", "srv", "/srv/a"),
		];
		let mut wrong = Vec::new();
		for mark in ["'", "\"", "`"] {
			for (line, click, want) in cases {
				let line = line.replace('Q', mark);
				let got = at(&line, click);
				if got.as_deref() != Some(want) {
					wrong.push((line, got));
				}
			}
		}
		// markdown, where more prose with a slash in it follows
		for line in ["`cat /etc/hosts` then try `a/b`", "`/etc/hosts` then try `a/b`"] {
			assert_eq!(at(line, "hosts").as_deref(), Some("/etc/hosts"), "{line}");
		}
		assert!(wrong.is_empty(), "{wrong:#?}");
	}

	// Where a path ends: at a space, unless the separator after it belongs to the same name, and less the punctuation around it.
	// Test ID: dgyt6
	#[test]
	fn a_path_ends_where_the_next_thing_starts() {
		#[rustfmt::skip]
		let cases = [
			// the next path, URL, or lone slash isn't part of this one
			("cp /etc/hosts /tmp/x", "hosts", Some("/etc/hosts")),
			("cp /etc/hosts /tmp/x", "tmp", Some("/tmp/x")),
			("/etc/hosts and /etc/passwd", "hosts", Some("/etc/hosts")),
			("/etc/hosts and /etc/passwd", "and", None),
			("cp /etc/hosts ~/x", "hosts", Some("/etc/hosts")),
			("cp /etc/hosts ./x", "hosts", Some("/etc/hosts")),
			("cp /etc/hosts ../x", "hosts", Some("/etc/hosts")),
			("cp /etc/hosts $HOME/x", "hosts", Some("/etc/hosts")),
			("scp /etc/hosts nas:/srv/x", "hosts", Some("/etc/hosts")),
			("scp /etc/hosts jim@nas.local:srv/x", "hosts", Some("/etc/hosts")),
			("/srv/site is https://example.com/a", "site", Some("/srv/site")),
			("/dev/sda1 on / type ext4", "sda1", Some("/dev/sda1")),
			("copy C:\\work\\a D:\\b", "work", Some("C:\\work\\a")),
			// a name with spaces in it
			("C:\\Program Files\\My App\\a.exe D:\\b", "App", Some("C:\\Program Files\\My App\\a.exe")),
			("/srv/Bed and Breakfast/a", "srv", Some("/srv/Bed and Breakfast/a")),
			("/music/J.R.R. Tolkien/a", "music", Some("/music/J.R.R. Tolkien/a")),
			("/music/Wait... What/a", "music", Some("/music/Wait... What/a")),
			("/music/Best of 'Queen'/a", "music", Some("/music/Best of 'Queen'/a")),
			("/etc/hosts or '/etc/passwd'", "hosts", Some("/etc/hosts")),
			// the path's own quotes are still open
			("cp \"/srv/my dir\" /tmp/x", "srv", Some("/srv/my dir")),
			("cp '/srv/my dir' /tmp/x", "srv", Some("/srv/my dir")),
			("cp \"/srv/St. John\" /tmp/x", "srv", Some("/srv/St. John")),
			("diff '/etc/hosts' '/etc/passwd'", "hosts", Some("/etc/hosts")),
			// a period, then the next sentence
			("See /srv/docs. Then try src/main.rs", "docs", Some("/srv/docs")),
			("See /srv/docs. /srv/data is next", "docs", Some("/srv/docs")),
			// 2 dots are the parent folder, and more are an ellipsis
			("see /home/u/... for", "home", Some("/home/u/")),
			("see /home/u/... src/x", "home", Some("/home/u/")),
			("see /home/u/...., ok", "home", Some("/home/u/")),
			("ls /home/u/.. src/x", "home", Some("/home/u/..")),
			("C:\\work\\... etc", "work", Some("C:\\work\\")),
		];
		let wrong: Vec<_> = cases.iter().filter(|&&(line, click, want)| at(line, click).as_deref() != want).map(|&(line, click, _)| (line, at(line, click))).collect();
		assert!(wrong.is_empty(), "{wrong:#?}");
	}

	// Test ID: dgysr
	#[test]
	fn a_parent_folder_at_the_end_of_a_path_stays() {
		assert_eq!(at("cd /home/u/..", "home").as_deref(), Some("/home/u/.."));
		assert_eq!(at("(cd ~/..), ok", "~").as_deref(), Some("~/.."));
		assert_eq!(at("/usr/lo... more", "usr").as_deref(), Some("/usr/lo"));
	}

	// Test ID: dgyss
	#[test]
	fn only_a_word_like_a_path_or_a_host_has_a_sentence_period() {
		let ends = |s: &str| ends_in_sentence_period(&s.chars().collect::<Vec<_>>());
		for word in ["src/main.rs.", "notes.txt.", ".bashrc.", "main.c.", "./run.", "../up.", "src/main.rs:12.", "www.example.com/a.", "example.com.", "a\\b.txt.", "файл.txt.", "A.md.", "X.Org.", "V1.2.", "src/Ph.D."] {
			assert!(ends(word), "{word}");
		}
		for word in ["", ".", "..", "...", "./", "./.", "../..", "foo/...", "notes.txt...", "done.", "e.g.", "U.S.", "Ph.D.", "B.Sc.", "1.2.", "example\\.", "notes.txt"] {
			assert!(!ends(word), "{word}");
		}
	}

	// Test ID: dbsy9
	#[test]
	fn a_click_past_the_end_of_the_row_finds_nothing() {
		let text: Vec<char> = "/etc/hosts".chars().collect();
		assert_eq!(span_at(&text, 99), None);
	}

	// The span comes straight back as indexes into the row it was given, and the
	// row is whatever a program printed. A span that runs past the end of it
	// would be read out of bounds by the caller.
	mod fuzz {
		use super::super::span_at;
		use crate::fuzz;

		#[rustfmt::skip]
		const PIECES: [&str; 32] = [
			"/home/u", "C:\\Users", "\\\\srv\\share", "http://x.example", "1.2.3.4",
			"a@b.example", "12:34:56", "2026-09-09", "0x1f", "#ff8800", "1e9",
			"github.com:jim/x.git:dev", "..", ".", "/", "\\", ":", "-", "_",
			" ", "'", "\"", "`", "(", ")", "\u{4e2d}", "\u{1f600}",
			"pkg_1.2.3", "-12-", "~", "+", "=",
		];

		// Test ID: dcdjf
		#[test]
		#[cfg_attr(miri, ignore = "too slow under Miri")]
		fn a_shape_span_never_runs_past_the_row_it_was_found_in() {
			let corpus = fuzz::corpus("shapes");
			fuzz::soak("shapes", |seed| {
				let mut rng = fuzz::Rng::new(seed);
				let case = fuzz::input(&mut rng, &corpus, |rng| {
					let mut line = String::new();
					for _ in 0..rng.below(20) {
						if rng.chance(5) {
							line.push_str(&fuzz::text(rng));
						} else {
							line.push_str(rng.pick(&PIECES));
						}
					}
					line.into_bytes()
				});
				let row: Vec<char> = String::from_utf8_lossy(&case).chars().collect();
				for hit in 0..row.len() {
					// The end is exclusive here, where the pair rule beside it in
					// pane.rs returns inclusive. The caller takes end - 1.
					let Some((a, b)) = span_at(&row, hit) else {
						continue;
					};
					assert!((a..b).contains(&hit), "{hit} is outside {a}..{b}");
					assert!(b <= row.len(), "{a}..{b} runs past a row of {}", row.len());
				}
			});
		}
	}
}
