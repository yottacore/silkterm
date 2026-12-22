// SPDX-License-Identifier: GPL-2.0-or-later
// Copyright © 2026 Jim Collier [ID: 2უNაɘ«҂թȹɤξπ๙¿ձϖ]

//! Caret arithmetic for the program's one-line text boxes, and the line of text
//! that a tab being renamed and the Find field both edit. The Settings fields
//! use the arithmetic alone. Offsets are bytes, always on a character boundary.

use crate::clipboard::Clipboard;
use crate::input;
use crate::settings_ui::EditCmd;
use std::time::Instant;
use winit::keyboard::{Key, NamedKey};

pub fn prev_boundary(s: &str, i: usize) -> usize {
	let mut j = i.min(s.len());
	while j > 0 {
		j -= 1;
		if s.is_char_boundary(j) {
			return j;
		}
	}
	0
}
pub fn next_boundary(s: &str, i: usize) -> usize {
	let mut j = i;
	while j < s.len() {
		j += 1;
		if s.is_char_boundary(j) {
			return j;
		}
	}
	s.len()
}
// Word motion (Ctrl+Left/Right, Ctrl+Backspace/Delete, double-click): a word is
// a run of alphanumerics/underscore; everything else is a separator.
fn is_word_char(c: char) -> bool {
	c.is_alphanumeric() || c == '_'
}
pub fn word_left(s: &str, i: usize) -> usize {
	let mut j = i.min(s.len());
	// skip separators, then the word itself
	while j > 0 {
		let p = prev_boundary(s, j);
		if s[p..].chars().next().is_some_and(is_word_char) {
			break;
		}
		j = p;
	}
	while j > 0 {
		let p = prev_boundary(s, j);
		if !s[p..].chars().next().is_some_and(is_word_char) {
			break;
		}
		j = p;
	}
	j
}
pub fn word_right(s: &str, i: usize) -> usize {
	let mut j = i.min(s.len());
	while j < s.len() && !s[j..].chars().next().is_some_and(is_word_char) {
		j = next_boundary(s, j);
	}
	while j < s.len() && s[j..].chars().next().is_some_and(is_word_char) {
		j = next_boundary(s, j);
	}
	j
}
/// Byte range of the word (or separator run) under byte index `i` (double-click).
pub fn word_at(s: &str, i: usize) -> (usize, usize) {
	if s.is_empty() {
		return (0, 0);
	}
	let i = if i >= s.len() { prev_boundary(s, s.len()) } else { i };
	let wordy = s[i..].chars().next().is_some_and(is_word_char);
	let mut a = i;
	while a > 0 {
		let p = prev_boundary(s, a);
		if s[p..].chars().next().is_some_and(is_word_char) != wordy {
			break;
		}
		a = p;
	}
	let mut b = next_boundary(s, i);
	while b < s.len() && s[b..].chars().next().is_some_and(is_word_char) == wordy {
		b = next_boundary(s, b);
	}
	(a, b)
}
/// Pasted text for a box one line high: a line break or tab becomes a space and
/// any other control character is dropped.
pub fn one_line(text: &str) -> String {
	text.replace("\r\n", " ")
		.chars()
		.filter_map(|c| match c {
			'\n' | '\r' | '\t' => Some(' '),
			c if c.is_control() => None,
			c => Some(c),
		})
		.collect()
}
/// Byte index of the caret nearest a click at `rel_x` px into the text (0 = the
/// field's left text edge). Walks char boundaries, picking the one whose measured
/// prefix width is closest to the click.
pub fn caret_from_click(text: &str, rel_x: f32, measure: &mut impl FnMut(&str) -> f32) -> usize {
	if rel_x <= 0.0 {
		return 0;
	}
	let (mut best_caret, mut best_dist) = (0usize, f32::MAX);
	let mut i = 0;
	loop {
		let dist = (measure(&text[..i]) - rel_x).abs();
		if dist < best_dist {
			best_dist = dist;
			best_caret = i;
		}
		if i >= text.len() {
			return best_caret;
		}
		i = next_boundary(text, i);
	}
}

/// How far an arrow or an erase key goes from the caret: one character,
/// one word, or all the way to that end.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Reach {
	Char,
	Word,
	End,
}

impl Reach {
	pub fn new(word: bool, line: bool) -> Reach {
		if line {
			Reach::End
		} else if word {
			Reach::Word
		} else {
			Reach::Char
		}
	}
}

pub fn reach_left(s: &str, i: usize, reach: Reach) -> usize {
	match reach {
		Reach::Char => prev_boundary(s, i),
		Reach::Word => word_left(s, i),
		Reach::End => 0,
	}
}

pub fn reach_right(s: &str, i: usize, reach: Reach) -> usize {
	match reach {
		Reach::Char => next_boundary(s, i),
		Reach::Word => word_right(s, i),
		Reach::End => s.len(),
	}
}

/// One line of text being typed, in a tab's name or the Find field. `caret` and
/// `anchor` are byte offsets into `text`; equal means no selection. It edits the
/// way a Settings text box does, from the same keys and the same caret
/// arithmetic.
#[derive(Debug, Default)]
pub struct LineEdit {
	pub text: String,
	pub caret: usize,
	pub anchor: usize,
	/// a press in the box is held, so moving drags the selection
	pub dragging: bool,
	/// the last press on the box and how many came in a row: 2 take a word,
	/// 3 the whole text
	pub clicks: Option<(Instant, u32)>,
}

impl LineEdit {
	/// All of it selected, so the first thing typed replaces it.
	pub fn new(text: String) -> LineEdit {
		LineEdit { caret: text.len(), text, ..LineEdit::default() }
	}

	pub fn range(&self) -> (usize, usize) {
		(self.caret.min(self.anchor), self.caret.max(self.anchor))
	}

	pub fn selected(&self) -> Option<&str> {
		let (from, to) = self.range();
		(from != to).then(|| &self.text[from..to])
	}

	pub fn select_all(&mut self) {
		self.anchor = 0;
		self.caret = self.text.len();
	}

	/// Replace the selection (or insert at the caret) and leave the caret after it.
	pub fn insert(&mut self, typed: &str) {
		let (from, to) = self.range();
		self.text.replace_range(from..to, typed);
		self.caret = from + typed.len();
		self.anchor = self.caret;
	}

	pub fn paste(&mut self, text: &str) {
		self.insert(&one_line(text));
	}

	/// Backspace (back = true) or Delete, as far as `reach`. With a selection,
	/// either clears it.
	pub fn erase(&mut self, back: bool, reach: Reach) {
		let (mut from, mut to) = self.range();
		if from == to {
			if back {
				from = reach_left(&self.text, self.caret, reach);
			} else {
				to = reach_right(&self.text, self.caret, reach);
			}
		}
		self.text.replace_range(from..to, "");
		self.caret = from;
		self.anchor = from;
	}

	/// Move the caret and either drag the selection with it or drop it. A plain
	/// step out of a selection stops on that side of it.
	pub fn move_caret(&mut self, to: Caret, select: bool) {
		let (from, end) = self.range();
		let collapse = !select && from != end;
		self.caret = match to {
			Caret::Left(reach) if collapse && reach != Reach::End => from,
			Caret::Right(reach) if collapse && reach != Reach::End => end,
			Caret::Left(reach) => reach_left(&self.text, self.caret, reach),
			Caret::Right(reach) => reach_right(&self.text, self.caret, reach),
		};
		if !select {
			self.anchor = self.caret;
		}
	}

	/// A press in the box at byte offset `at`. Shift extends the selection there;
	/// otherwise one press places the caret, 2 take the word, and 3 the whole
	/// text.
	pub fn press(&mut self, at: usize, now: Instant, extend: bool) {
		let clicks = match self.clicks {
			Some((when, n)) if now.duration_since(when) < input::MULTI_CLICK => n + 1,
			_ => 1,
		};
		self.clicks = Some((now, clicks));
		if extend {
			self.caret = at;
			self.dragging = true;
			return;
		}
		match clicks {
			1 => {
				self.caret = at;
				self.anchor = at;
				self.dragging = true;
			}
			2 => {
				(self.anchor, self.caret) = word_at(&self.text, at);
			}
			_ => self.select_all(),
		}
	}

	/// Cut, Copy, Paste, Delete, or Select all.
	pub fn run(&mut self, cmd: EditCmd, clip: &mut Clipboard) {
		match cmd {
			EditCmd::Copy | EditCmd::Cut => {
				if let Some(text) = self.selected() {
					clip.set_clipboard(text.to_string());
					if cmd == EditCmd::Cut {
						self.erase(true, Reach::Char);
					}
				}
			}
			EditCmd::Paste => {
				if let Some(text) = clip.get_clipboard() {
					self.paste(&text);
				}
			}
			EditCmd::Delete => {
				if self.selected().is_some() {
					self.erase(true, Reach::Char);
				}
			}
			EditCmd::SelectAll => self.select_all(),
		}
	}

	pub fn drag_to(&mut self, at: usize) {
		if self.dragging {
			self.caret = at;
		}
	}
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Caret {
	Left(Reach),
	Right(Reach),
}

/// What a key does to a line being typed.
#[derive(Debug, PartialEq, Eq)]
pub enum LineKey {
	Commit,
	Cancel,
	Menu,
	Edit(EditCmd),
	Type(String),
	Erase { back: bool, reach: Reach },
	Move { to: Caret, select: bool },
}

/// Reads a key as a Settings text box does (`input::edit_keys`): Ctrl for the
/// shortcuts and the words, or on a Mac Command for the shortcuts and either
/// end, and Option for the words.
pub fn line_key(key: &Key, keys: input::EditKeys, selected: bool) -> Option<LineKey> {
	let reach = Reach::new(keys.word, keys.line);
	let types = keys.types && !keys.alt;
	Some(match key {
		// Tab commits too, in a box with no other field to move to
		Key::Named(NamedKey::Enter | NamedKey::Tab) => LineKey::Commit,
		Key::Named(NamedKey::Escape) => LineKey::Cancel,
		Key::Named(NamedKey::ContextMenu) => LineKey::Menu,
		Key::Named(NamedKey::F10) if keys.shift => LineKey::Menu,
		Key::Named(NamedKey::Backspace) => LineKey::Erase { back: true, reach },
		Key::Named(NamedKey::Delete) if keys.shift && selected => LineKey::Edit(EditCmd::Cut),
		Key::Named(NamedKey::Delete) => LineKey::Erase { back: false, reach: Reach::new(keys.word, false) },
		Key::Named(NamedKey::Insert) if keys.shift => LineKey::Edit(EditCmd::Paste),
		Key::Named(NamedKey::Insert) if keys.shortcut => LineKey::Edit(EditCmd::Copy),
		Key::Named(NamedKey::ArrowLeft) => LineKey::Move { to: Caret::Left(reach), select: keys.shift },
		Key::Named(NamedKey::ArrowRight) => LineKey::Move { to: Caret::Right(reach), select: keys.shift },
		Key::Named(NamedKey::Home) => LineKey::Move { to: Caret::Left(Reach::End), select: keys.shift },
		Key::Named(NamedKey::End) => LineKey::Move { to: Caret::Right(Reach::End), select: keys.shift },
		Key::Named(NamedKey::Space) if types => LineKey::Type(" ".into()),
		Key::Character(typed) if keys.shortcut => LineKey::Edit(match typed.to_ascii_lowercase().as_str() {
			"a" => EditCmd::SelectAll,
			"c" => EditCmd::Copy,
			"x" => EditCmd::Cut,
			"v" => EditCmd::Paste,
			_ => return None,
		}),
		Key::Character(typed) if types => LineKey::Type(typed.to_string()),
		_ => return None,
	})
}

#[cfg(test)]
mod tests {
	use super::*;
	use std::time::Duration;

	// Test ID: d9c82
	#[test]
	fn caret_from_click_picks_nearest() {
		let mut m = |s: &str| s.chars().count() as f32; // 1 unit per ascii char
		assert_eq!(caret_from_click("hello", -5.0, &mut m), 0);
		assert_eq!(caret_from_click("hello", 0.0, &mut m), 0);
		assert_eq!(caret_from_click("hello", 2.4, &mut m), 2);
		assert_eq!(caret_from_click("hello", 100.0, &mut m), 5);
	}

	// Test ID: da103
	#[test]
	fn word_motion_and_word_at() {
		let s = "foo bar_baz/qux.png";
		assert_eq!(word_left(s, 7), 4); // inside bar_baz -> its start
		assert_eq!(word_left(s, 4), 0); // at bar_baz -> foo start
		assert_eq!(word_right(s, 0), 3); // foo end
		assert_eq!(word_right(s, 3), 11); // past the space, bar_baz end
		assert_eq!(word_at(s, 5), (4, 11)); // bar_baz
		assert_eq!(word_at(s, 3), (3, 4)); // the separator run
		assert_eq!(word_at("", 0), (0, 0));
		assert_eq!(word_at(s, s.len()), (16, 19)); // clamps to last word (png)
	}

	// Test ID: dde0r
	#[test]
	fn each_reach_stops_where_its_keys_say() {
		let s = "naïve foo";
		assert_eq!(reach_right(s, 2, Reach::Char), 4, "the two-byte i");
		assert_eq!(reach_left(s, 4, Reach::Char), 2);
		assert_eq!(reach_right(s, 0, Reach::Word), 6);
		assert_eq!(reach_left(s, s.len(), Reach::Word), 7);
		assert_eq!(reach_left(s, 5, Reach::End), 0);
		assert_eq!(reach_right(s, 0, Reach::End), s.len());
		assert_eq!(Reach::new(true, true), Reach::End);
		assert_eq!(Reach::new(true, false), Reach::Word);
		assert_eq!(Reach::new(false, false), Reach::Char);
	}

	// A tab title is renamed by byte offset over text that might not be ASCII, so
	// every move and every erase has to fall on a character boundary or the
	// string operations panic.
	// Test ID: dbz70
	#[test]
	fn renaming_a_tab_stays_on_character_boundaries() {
		let mut edit = LineEdit::new("naïve".to_string());
		edit.caret = 0;
		// past the 2-byte i-with-diaeresis and back
		for _ in 0..3 {
			edit.move_caret(Caret::Right(Reach::Char), false);
		}
		assert_eq!(edit.caret, 4);
		edit.move_caret(Caret::Left(Reach::Char), false);
		assert_eq!(edit.caret, 2);

		// a selection dragged with Shift, then typed over
		edit.move_caret(Caret::Right(Reach::End), true);
		assert_eq!(edit.range(), (2, 6));
		edit.insert("p");
		assert_eq!(edit.text, "nap");
		assert_eq!(edit.caret, 3);

		// backspace over the whole thing leaves it empty rather than underflowing
		for _ in 0..5 {
			edit.erase(true, Reach::Char);
		}
		assert_eq!(edit.text, "");
		assert_eq!(edit.caret, 0);

		// delete at the end has nothing to take
		edit.erase(false, Reach::Char);
		assert_eq!(edit.text, "");
	}

	// A tab rename reads keys as a Settings text box does: Ctrl for the
	// shortcuts and the words elsewhere, and on a Mac Command for the shortcuts
	// and either end, Option for the words. Option plus a letter types on a Mac.
	// Test ID: dde0s
	#[test]
	fn a_tab_rename_takes_the_text_box_keys() {
		use crate::input::edit_keys;
		use winit::keyboard::{Key, ModifiersState as M, NamedKey};
		let pc = |mods| edit_keys(mods, false);
		let mac = |mods| edit_keys(mods, true);
		let ch = |c: &str| Key::Character(c.into());
		let named = Key::Named;
		let edit = |cmd| Some(LineKey::Edit(cmd));
		for (letter, cmd) in [("a", EditCmd::SelectAll), ("c", EditCmd::Copy), ("x", EditCmd::Cut), ("v", EditCmd::Paste)] {
			assert_eq!(line_key(&ch(letter), pc(M::CONTROL), false), edit(cmd));
			assert_eq!(line_key(&ch(letter), mac(M::SUPER), false), edit(cmd));
			assert_eq!(line_key(&ch(letter), mac(M::CONTROL), false), None);
		}
		assert_eq!(line_key(&ch("V"), pc(M::CONTROL | M::SHIFT), false), edit(EditCmd::Paste));
		assert_eq!(line_key(&ch("k"), pc(M::CONTROL), false), None);
		assert_eq!(line_key(&named(NamedKey::Insert), pc(M::SHIFT), false), edit(EditCmd::Paste));
		assert_eq!(line_key(&named(NamedKey::Insert), pc(M::CONTROL), false), edit(EditCmd::Copy));
		assert_eq!(line_key(&named(NamedKey::Delete), pc(M::SHIFT), true), edit(EditCmd::Cut));
		assert_eq!(line_key(&named(NamedKey::Delete), pc(M::SHIFT), false), Some(LineKey::Erase { back: false, reach: Reach::Char }));
		let moves = |mods, key| line_key(&named(key), mods, false);
		let to = |to, select| Some(LineKey::Move { to, select });
		assert_eq!(moves(pc(M::CONTROL), NamedKey::ArrowLeft), to(Caret::Left(Reach::Word), false));
		assert_eq!(moves(pc(M::CONTROL | M::SHIFT), NamedKey::ArrowRight), to(Caret::Right(Reach::Word), true));
		assert_eq!(moves(mac(M::ALT), NamedKey::ArrowLeft), to(Caret::Left(Reach::Word), false));
		assert_eq!(moves(mac(M::SUPER), NamedKey::ArrowRight), to(Caret::Right(Reach::End), false));
		assert_eq!(moves(pc(M::SHIFT), NamedKey::Home), to(Caret::Left(Reach::End), true));
		let erase = |back, reach| Some(LineKey::Erase { back, reach });
		assert_eq!(moves(pc(M::CONTROL), NamedKey::Backspace), erase(true, Reach::Word));
		assert_eq!(moves(mac(M::ALT), NamedKey::Backspace), erase(true, Reach::Word));
		assert_eq!(moves(mac(M::SUPER), NamedKey::Backspace), erase(true, Reach::End));
		assert_eq!(moves(mac(M::ALT), NamedKey::Delete), erase(false, Reach::Word));
		assert_eq!(moves(pc(M::empty()), NamedKey::ContextMenu), Some(LineKey::Menu));
		assert_eq!(moves(pc(M::SHIFT), NamedKey::F10), Some(LineKey::Menu));
		assert_eq!(moves(pc(M::empty()), NamedKey::F10), None);
		let typed = |s: &str| Some(LineKey::Type(s.into()));
		assert_eq!(line_key(&ch("q"), pc(M::empty()), false), typed("q"));
		assert_eq!(line_key(&ch("o"), pc(M::ALT), false), None);
		assert_eq!(line_key(&ch("\u{f8}"), mac(M::ALT), false), typed("\u{f8}"));
		assert_eq!(line_key(&ch("{"), mac(M::ALT), false), typed("{"));
		assert_eq!(line_key(&ch("t"), mac(M::SUPER), false), None);
		assert_eq!(moves(pc(M::SHIFT), NamedKey::Space), typed(" "));
		assert_eq!(moves(pc(M::empty()), NamedKey::Enter), Some(LineKey::Commit));
		assert_eq!(moves(pc(M::empty()), NamedKey::Tab), Some(LineKey::Commit));
		assert_eq!(moves(pc(M::empty()), NamedKey::Escape), Some(LineKey::Cancel));
	}

	// The name edits as a Settings box does: one press places the caret, 2
	// take a word, 3 the whole name, Shift extends, and a held press drags.
	// A paste is one line.
	// Test ID: dde0t
	#[test]
	fn a_tab_rename_edits_like_a_text_box() {
		let start = Instant::now();
		let at = |ms| start + Duration::from_millis(ms);
		let mut edit = LineEdit::new("build server.log".to_string());
		assert_eq!(edit.selected(), Some("build server.log"), "opens selected");
		edit.press(3, at(0), false);
		assert_eq!((edit.caret, edit.selected()), (3, None));
		edit.drag_to(12);
		assert_eq!(edit.selected(), Some("ld server"));
		edit.dragging = false;
		edit.drag_to(1);
		assert_eq!(edit.caret, 12, "no drag once the button is up");
		edit.press(8, at(100), false);
		assert_eq!(edit.selected(), Some("server"), "a double-click takes the word");
		edit.press(8, at(200), false);
		assert_eq!(edit.selected(), Some("build server.log"), "a third takes it all");
		edit.press(5, at(1000), false);
		edit.press(12, at(2000), true);
		assert_eq!(edit.selected(), Some(" server"), "Shift extends");
		assert!(edit.dragging);

		// a plain step out of a selection stops at its edge
		edit.move_caret(Caret::Left(Reach::Char), false);
		assert_eq!((edit.caret, edit.selected()), (5, None));
		edit.move_caret(Caret::Right(Reach::Word), true);
		assert_eq!(edit.selected(), Some(" server"));
		edit.move_caret(Caret::Right(Reach::Word), false);
		assert_eq!((edit.caret, edit.selected()), (12, None));
		edit.erase(true, Reach::Word);
		assert_eq!(edit.text, "build .log");
		edit.erase(false, Reach::End);
		assert_eq!(edit.text, "build ");

		edit.paste("one\r\ntwo\tthree\u{1b}[0m\n");
		assert_eq!(edit.text, "build one two three[0m ");
		edit.select_all();
		edit.paste("x");
		assert_eq!((edit.text.as_str(), edit.caret), ("x", 1));
	}
}
