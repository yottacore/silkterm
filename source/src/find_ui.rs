// SPDX-License-Identifier: GPL-2.0-or-later
// Copyright © 2026 Jim Collier [ID: 2უNაɘ«҂թȹɤξπ๙¿ձϖ]

//! What the Find dialog shows and what its keys and clicks do. `dialog.rs` has
//! the window, and `app/find.rs` runs the searches.

use std::time::Instant;

use winit::keyboard::{Key, ModifiersState, NamedKey};

use crate::clipboard::Clipboard;
use crate::dialog::{DialogAction, check_box, check_box_size, ring};
use crate::find::{BadQuery, Query};
use crate::gfx::RectInstance;
use crate::input;
use crate::pane::Rect;
use crate::settings_ui::{self, EditCmd, quad};
use crate::text::{TextCtx, ui_attrs};
use crate::textedit::{LineEdit, LineKey, caret_from_click, line_key};

// Geometry, DIP (see config::dip).
const PAD: f32 = 20.0;
const FIELD_W: f32 = 280.0;
const FIELD_PAD: f32 = 6.0;
const LABEL_GAP: f32 = 10.0;
const ROW_GAP: f32 = 8.0;
const BTN_PAD_X: f32 = 16.0;
const BTN_PAD_Y: f32 = 8.0;
const BTN_MIN_W: f32 = 88.0;
const BTN_GAP: f32 = 10.0;

const LABEL: &str = "Search for";

/// How a search ended, for the status line.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Outcome {
	Found,
	Nothing { back: bool, wrap: bool },
	Bad(BadQuery),
}

impl Outcome {
	fn words(self) -> &'static str {
		match self {
			Outcome::Found => "",
			Outcome::Nothing { wrap: true, .. } => "No match",
			Outcome::Nothing { back: true, .. } => "No earlier match",
			Outcome::Nothing { back: false, .. } => "No later match",
			Outcome::Bad(BadQuery::Unreadable) => "Not a valid expression",
			Outcome::Bad(BadQuery::TooBig) => "The expression is too large",
		}
	}
}

/// The parts of the dialog, in Tab order.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum Part {
	Field,
	Case,
	Regex,
	Word,
	Wrap,
	Close,
	Previous,
	Next,
}

const WALK: [Part; 8] = [Part::Field, Part::Case, Part::Regex, Part::Word, Part::Wrap, Part::Close, Part::Previous, Part::Next];

impl Part {
	fn caption(self) -> &'static str {
		match self {
			Part::Field => "",
			Part::Case => "Case sensitive",
			Part::Regex => "Match as regular expression",
			Part::Word => "Match entire word only",
			Part::Wrap => "Wrap around",
			Part::Close => "Close",
			Part::Previous => "Previous",
			Part::Next => "Next",
		}
	}

	fn is_button(self) -> bool {
		matches!(self, Part::Close | Part::Previous | Part::Next)
	}
}

// Where everything goes, in physical pixels from the window's corner.
#[derive(Debug, Clone)]
struct Layout {
	label: Rect,
	parts: [Rect; WALK.len()],
	status: Rect,
	size: (f32, f32),
}

impl Layout {
	fn new(text: &mut TextCtx) -> Self {
		let attrs = ui_attrs();
		let line_h = text.ui_line_h;
		let pad = text.dip(PAD);
		let gap = text.dip(ROW_GAP);
		let field_h = (line_h + 2.0 * text.dip(FIELD_PAD)).max(crate::text::ui_band_floor(line_h)).ceil();
		let label = Rect { x: pad, y: pad, w: text.measure_ui_text(LABEL, &attrs).ceil(), h: field_h };
		let field = Rect { x: label.x + label.w + text.dip(LABEL_GAP).round(), y: pad, w: text.ui_text_dip(FIELD_W).round(), h: field_h };
		let mut parts = [field; WALK.len()];
		let mut y = pad + field_h + gap * 1.5;
		for (i, part) in WALK.iter().enumerate().filter(|(_, p)| !p.is_button() && **p != Part::Field) {
			// the box and its label are one target, as a toggle's are in Settings
			let w = check_box_size(line_h) + text.dip(ROW_GAP) + text.measure_ui_text(part.caption(), &attrs);
			parts[i] = Rect { x: field.x, y: y.round(), w: w.ceil(), h: line_h };
			y += line_h + gap;
		}
		// Kept when there's nothing to say, so the buttons never move
		let status = Rect { x: field.x, y: y.round(), w: field.w, h: line_h };
		y += line_h + gap * 1.5;

		let btn_h = (line_h + 2.0 * text.dip(BTN_PAD_Y)).max(crate::text::ui_band_floor(line_h)).ceil();
		let btn_gap = text.dip(BTN_GAP).round();
		let widths: Vec<f32> = WALK.iter().filter(|p| p.is_button()).map(|p| (text.measure_ui_text(p.caption(), &attrs) + 2.0 * text.dip(BTN_PAD_X)).max(text.dip(BTN_MIN_W)).ceil()).collect();
		let run = widths.iter().sum::<f32>() + btn_gap * (widths.len() - 1) as f32;
		let right = (field.x + field.w).max(pad + run);
		let mut x = right - run;
		let first = WALK.len() - widths.len();
		for (rect, w) in parts[first..].iter_mut().zip(widths) {
			*rect = Rect { x, y: y.round(), w, h: btn_h };
			x += w + btn_gap;
		}
		Self { label, parts, status, size: (right + pad, y.round() + btn_h + pad) }
	}
}

/// One piece of text to draw, centered on its capitals in `band`.
#[derive(Debug)]
pub struct Said<'a> {
	pub text: &'a str,
	pub x: f32,
	pub band: Rect,
	pub color: [u8; 3],
	pub clip: Option<Rect>,
}

#[derive(Debug)]
pub struct FindUi {
	line: LineEdit,
	// its `text` is stale; `line` has the current one
	options: Query,
	focus: Part,
	status: &'static str,
	// how far the field's text is scrolled, so the caret stays in it
	view: f32,
	lay: Layout,
}

impl FindUi {
	pub fn new(text: &mut TextCtx, query: &Query) -> Self {
		let mut ui = Self { line: LineEdit::new(query.text.clone()), options: query.clone(), focus: Part::Field, status: "", view: 0.0, lay: Layout::new(text) };
		ui.show_caret(text);
		ui
	}

	pub fn size(&self) -> (f32, f32) {
		self.lay.size
	}

	/// Lay it out again for a new display scale.
	pub fn rescale(&mut self, text: &mut TextCtx) {
		self.lay = Layout::new(text);
		self.show_caret(text);
	}

	pub fn query(&self) -> Query {
		Query { text: self.line.text.clone(), ..self.options.clone() }
	}

	/// Asked for again while it's open: back to the field, ready to type over.
	pub fn start_over(&mut self) {
		self.focus = Part::Field;
		self.line.select_all();
	}

	pub fn say(&mut self, outcome: Outcome) {
		self.status = outcome.words();
	}

	fn grayed(&self, part: Part) -> bool {
		matches!(part, Part::Previous | Part::Next) && self.line.text.is_empty()
	}

	fn checked(&self, part: Part) -> bool {
		match part {
			Part::Case => self.options.case,
			Part::Regex => self.options.regex,
			Part::Word => self.options.word,
			Part::Wrap => self.options.wrap,
			_ => false,
		}
	}

	fn walk(&mut self, back: bool) {
		let n = WALK.len();
		let mut at = WALK.iter().position(|p| *p == self.focus).unwrap_or(0);
		loop {
			at = if back { at + n - 1 } else { at + 1 } % n;
			if !self.grayed(WALK[at]) {
				break;
			}
		}
		self.focus = WALK[at];
	}

	// A click on a part, or Space on the one with the focus.
	fn act(&mut self, part: Part) -> Option<DialogAction> {
		if self.grayed(part) {
			return None;
		}
		self.focus = part;
		let option = match part {
			Part::Case => &mut self.options.case,
			Part::Regex => &mut self.options.regex,
			Part::Word => &mut self.options.word,
			Part::Wrap => &mut self.options.wrap,
			Part::Field => return None,
			Part::Close => return Some(DialogAction::Close),
			Part::Previous => return Some(DialogAction::Find { back: true }),
			Part::Next => return Some(DialogAction::Find { back: false }),
		};
		*option = !*option;
		self.status = "";
		None
	}

	pub fn key(&mut self, key: &Key, mods: ModifiersState, clip: Option<&mut Clipboard>, text: &mut TextCtx) -> Option<DialogAction> {
		let act = self.pressed(key, input::edit_keys(mods, cfg!(target_os = "macos")), clip);
		self.show_caret(text);
		act
	}

	fn pressed(&mut self, key: &Key, keys: input::EditKeys, clip: Option<&mut Clipboard>) -> Option<DialogAction> {
		let in_field = self.focus == Part::Field;
		match key {
			Key::Named(NamedKey::Escape) => return Some(DialogAction::Close),
			Key::Named(NamedKey::Tab | NamedKey::ArrowDown) => {
				self.walk(keys.shift && matches!(key, Key::Named(NamedKey::Tab)));
				return None;
			}
			Key::Named(NamedKey::ArrowUp) => {
				self.walk(true);
				return None;
			}
			// the default button, unless the keyboard is on another one
			Key::Named(NamedKey::Enter) if self.focus.is_button() => return self.act(self.focus),
			Key::Named(NamedKey::Enter) => return (!self.grayed(Part::Previous)).then_some(DialogAction::Find { back: true }),
			Key::Named(NamedKey::Space) if !in_field => return self.act(self.focus),
			_ if !in_field => return None,
			_ => {}
		}
		match line_key(key, keys, self.line.selected().is_some())? {
			LineKey::Edit(cmd) => self.edit(cmd, clip),
			LineKey::Type(typed) => self.change(|line| line.insert(&typed)),
			LineKey::Erase { back, reach } => self.change(|line| line.erase(back, reach)),
			LineKey::Move { to, select } => self.line.move_caret(to, select),
			LineKey::Commit | LineKey::Cancel | LineKey::Menu => {}
		}
		None
	}

	fn change(&mut self, edit: impl FnOnce(&mut LineEdit)) {
		edit(&mut self.line);
		self.status = "";
	}

	fn edit(&mut self, cmd: EditCmd, clip: Option<&mut Clipboard>) {
		if let Some(clip) = clip {
			self.change(|line| line.run(cmd, clip));
		}
	}

	/// Copy or Paste from the macOS menu bar, which goes to the field wherever
	/// the focus is.
	pub fn menu_edit(&mut self, cmd: EditCmd, clip: &mut Clipboard, text: &mut TextCtx) {
		self.focus = Part::Field;
		self.edit(cmd, Some(clip));
		self.show_caret(text);
	}

	fn part_at(&self, x: f32, y: f32) -> Option<Part> {
		WALK.into_iter().zip(&self.lay.parts).find(|(_, r)| r.contains(x, y)).map(|(part, _)| part)
	}

	fn rect(&self, part: Part) -> Rect {
		self.lay.parts[WALK.iter().position(|p| *p == part).unwrap_or(0)]
	}

	fn offset_at(&self, x: f32, text: &mut TextCtx) -> usize {
		let attrs = ui_attrs();
		let from = self.rect(Part::Field).x + text.dip(FIELD_PAD) - self.view;
		caret_from_click(&self.line.text, x - from, &mut |s| text.measure_ui_text(s, &attrs))
	}

	pub fn press(&mut self, (x, y): (f32, f32), extend: bool, text: &mut TextCtx) -> Option<DialogAction> {
		let part = self.part_at(x, y)?;
		if part == Part::Field {
			let at = self.offset_at(x, text);
			self.line.press(at, Instant::now(), extend);
			self.show_caret(text);
		}
		self.act(part)
	}

	pub fn release(&mut self) {
		self.line.dragging = false;
	}

	/// True when what the dialog shows changed: a button lit, or a selection
	/// dragged.
	pub fn moved(&mut self, from: (f32, f32), to: (f32, f32), text: &mut TextCtx) -> bool {
		if self.line.dragging {
			let at = self.offset_at(to.0, text);
			self.line.drag_to(at);
			self.show_caret(text);
			return true;
		}
		self.lit(from) != self.lit(to)
	}

	fn lit(&self, (x, y): (f32, f32)) -> Option<Part> {
		self.part_at(x, y).filter(|part| part.is_button() && !self.grayed(*part))
	}

	fn show_caret(&mut self, text: &mut TextCtx) {
		let attrs = ui_attrs();
		let room = self.rect(Part::Field).w - 2.0 * text.dip(FIELD_PAD);
		let caret = text.measure_ui_text(&self.line.text[..self.line.caret], &attrs);
		let whole = text.measure_ui_text(&self.line.text, &attrs);
		self.view = self.view.clamp((caret - room).max(0.0), caret).min((whole - room).max(0.0));
	}

	pub fn quads(&self, mouse: (f32, f32), text: &mut TextCtx, out: &mut Vec<RectInstance>) {
		let b = text.dip(1.0);
		let field = self.rect(Part::Field);
		out.push(quad(field.x - b, field.y - b, field.w + 2.0 * b, field.h + 2.0 * b, settings_ui::dialog_border()));
		out.push(quad(field.x, field.y, field.w, field.h, settings_ui::dialog_field()));
		if self.focus == Part::Field {
			let attrs = ui_attrs();
			let left = field.x + text.dip(FIELD_PAD) - self.view;
			let mut edge = |at: usize| (left + text.measure_ui_text(&self.line.text[..at], &attrs)).clamp(field.x, field.x + field.w);
			let (from, to) = self.line.range();
			let (sel_from, sel_to, caret) = (edge(from), edge(to), edge(self.line.caret));
			let (top, h) = (field.y + 2.0 * b, field.h - 4.0 * b);
			if sel_to > sel_from {
				out.push(quad(sel_from, top, sel_to - sel_from, h, settings_ui::dialog_selection()));
			}
			let caret_w = (1.5 * b).max(1.0);
			out.push(quad(caret.min(field.x + field.w - caret_w), top, caret_w, h, settings_ui::dialog_focus()));
		}
		let lit = self.lit(mouse);
		for (part, r) in WALK.into_iter().zip(self.lay.parts) {
			if part.is_button() {
				let fill = if lit == Some(part) { settings_ui::dialog_btn_hl() } else { settings_ui::dialog_btn() };
				let edge = if part == Part::Previous && !self.grayed(part) { settings_ui::dialog_btn_hl() } else { settings_ui::dialog_border() };
				out.push(quad(r.x - b, r.y - b, r.w + 2.0 * b, r.h + 2.0 * b, edge));
				out.push(quad(r.x, r.y, r.w, r.h, fill));
			} else if part != Part::Field {
				check_box(r, self.checked(part), b, out);
			}
			if part == self.focus {
				let off = if part.is_button() || part == Part::Field { b } else { text.dip(4.0) };
				ring(out, Rect { x: r.x - off, y: r.y - off, w: r.w + 2.0 * off, h: r.h + 2.0 * off }, text.dip(2.0), settings_ui::dialog_focus());
			}
		}
	}

	pub fn said(&self, text: &mut TextCtx) -> Vec<Said<'_>> {
		let attrs = ui_attrs();
		let (fg, dim) = (settings_ui::dialog_text(), settings_ui::dialog_dim());
		let field = self.rect(Part::Field);
		let pad = text.dip(FIELD_PAD);
		let mut out = vec![Said { text: LABEL, x: self.lay.label.x, band: self.lay.label, color: fg, clip: None }, Said { text: &self.line.text, x: field.x + pad - self.view, band: field, color: fg, clip: Some(field) }, Said { text: self.status, x: self.lay.status.x, band: self.lay.status, color: fg, clip: None }];
		for (part, r) in WALK.into_iter().zip(self.lay.parts).skip(1) {
			let caption = part.caption();
			let x = if part.is_button() { r.x + (r.w - text.measure_ui_text(caption, &attrs)) / 2.0 } else { r.x + check_box_size(text.ui_line_h) + text.dip(ROW_GAP) };
			out.push(Said { text: caption, x, band: r, color: if self.grayed(part) { dim } else { fg }, clip: None });
		}
		// an empty line has nothing to shape
		out.retain(|said| !said.text.is_empty());
		out
	}
}

#[cfg(test)]
mod tests {
	use super::*;
	use crate::input::EditKeys;

	const TYPING: EditKeys = EditKeys { alt: false, shift: false, shortcut: false, word: false, line: false, types: true };

	fn ui(query: &Query) -> (FindUi, TextCtx) {
		let mut text = TextCtx::new_cpu(1.0);
		(FindUi::new(&mut text, query), text)
	}

	fn named(ui: &mut FindUi, key: NamedKey) -> Option<DialogAction> {
		ui.pressed(&Key::Named(key), TYPING, None)
	}

	fn typed(ui: &mut FindUi, keys: &str) {
		for ch in keys.chars() {
			let key = if ch == ' ' { Key::Named(NamedKey::Space) } else { Key::Character(ch.to_string().into()) };
			assert_eq!(ui.pressed(&key, TYPING, None), None);
		}
	}

	const OLDER: Option<DialogAction> = Some(DialogAction::Find { back: true });
	const NEWER: Option<DialogAction> = Some(DialogAction::Find { back: false });

	// Enter goes up from the field and from an option, and on a button presses
	// that button. Previous and Next wait for something to look for.
	// Test ID: dgyn6
	#[test]
	#[cfg_attr(miri, ignore = "too slow under Miri")]
	fn enter_finds_the_older_match_unless_a_button_has_the_focus() {
		let (mut ui, _) = ui(&Query::default());
		assert_eq!(named(&mut ui, NamedKey::Enter), None, "nothing to look for");
		assert_eq!(ui.act(Part::Previous), None);
		assert_eq!(ui.act(Part::Next), None);
		typed(&mut ui, "two words");
		assert_eq!(ui.query().text, "two words");
		assert_eq!(named(&mut ui, NamedKey::Enter), OLDER);
		for (walked, want) in [(Part::Case, OLDER), (Part::Regex, OLDER), (Part::Word, OLDER), (Part::Wrap, OLDER), (Part::Close, Some(DialogAction::Close)), (Part::Previous, OLDER), (Part::Next, NEWER), (Part::Field, OLDER)] {
			named(&mut ui, NamedKey::Tab);
			assert_eq!(ui.focus, walked);
			assert_eq!(named(&mut ui, NamedKey::Enter), want, "{walked:?}");
		}
		assert_eq!(named(&mut ui, NamedKey::Escape), Some(DialogAction::Close));
	}

	// Tab passes over the 2 buttons while they're gray, either way round.
	// Test ID: dgyn7
	#[test]
	#[cfg_attr(miri, ignore = "too slow under Miri")]
	fn a_gray_button_is_no_tab_stop() {
		let (mut ui, _) = ui(&Query::default());
		named(&mut ui, NamedKey::ArrowUp);
		assert_eq!(ui.focus, Part::Close);
		named(&mut ui, NamedKey::Tab);
		assert_eq!(ui.focus, Part::Field);
	}

	// Space turns an option on or off, a click does too, and both reach the query.
	// Test ID: dgyn8
	#[test]
	#[cfg_attr(miri, ignore = "too slow under Miri")]
	fn each_box_sets_its_own_option() {
		let (mut ui, mut text) = ui(&plain("x"));
		let all = |q: Query| (q.case, q.regex, q.word, q.wrap);
		assert_eq!(all(ui.query()), (false, false, false, true));
		let expect = [(true, false, false, true), (true, true, false, true), (true, true, true, true), (true, true, true, false)];
		for want in expect {
			named(&mut ui, NamedKey::Tab);
			assert_eq!(named(&mut ui, NamedKey::Space), None);
			assert_eq!(all(ui.query()), want);
		}
		for part in [Part::Case, Part::Regex, Part::Word, Part::Wrap] {
			let r = ui.rect(part);
			assert_eq!(ui.press((r.x + r.w - 2.0, r.y + 2.0), false, &mut text), None, "the label counts too");
		}
		assert_eq!(all(ui.query()), (false, false, false, true));
		assert_eq!(ui.query().text, "x", "typing nothing");
	}

	fn plain(text: &str) -> Query {
		Query { text: text.into(), ..Query::default() }
	}

	// What went wrong stays up until something changes.
	// Test ID: dgyn9
	#[test]
	#[cfg_attr(miri, ignore = "too slow under Miri")]
	fn the_status_says_why_and_goes_with_an_edit() {
		let (mut ui, mut text) = ui(&plain("x"));
		let nothing = |back, wrap| Outcome::Nothing { back, wrap };
		for (outcome, words) in [(nothing(true, true), "No match"), (nothing(true, false), "No earlier match"), (nothing(false, false), "No later match"), (Outcome::Bad(BadQuery::Unreadable), "Not a valid expression"), (Outcome::Bad(BadQuery::TooBig), "The expression is too large")] {
			ui.say(outcome);
			assert!(ui.said(&mut text).iter().any(|said| said.text == words), "{words}");
		}
		named(&mut ui, NamedKey::ArrowLeft);
		assert_ne!(ui.status, "", "moving the caret changes nothing");
		typed(&mut ui, "y");
		assert_eq!(ui.status, "");
		ui.say(nothing(true, true));
		ui.act(Part::Case);
		assert_eq!(ui.status, "");
		ui.say(nothing(true, true));
		ui.say(Outcome::Found);
		assert_eq!(ui.status, "");
	}

	// Everything fits the window and nothing overlaps, at any scale, and the
	// caret is in the field however long the text is.
	// Test ID: dgyna
	#[test]
	#[cfg_attr(miri, ignore = "too slow under Miri")]
	fn the_dialog_fits_what_it_shows() {
		for scale in [1.0, 1.25, 1.5, 2.0, 3.0] {
			let mut text = TextCtx::new_cpu(scale);
			let mut ui = FindUi::new(&mut text, &plain(&"long ".repeat(40)));
			let (w, h) = ui.size();
			for (i, a) in ui.lay.parts.iter().enumerate() {
				assert!(a.x >= 0.0 && a.y >= 0.0 && a.x + a.w <= w && a.y + a.h <= h, "{:?} at {scale}", WALK[i]);
				for b in &ui.lay.parts[i + 1..] {
					assert!(a.x + a.w <= b.x || b.x + b.w <= a.x || a.y + a.h <= b.y || b.y + b.h <= a.y, "{:?} at {scale}", WALK[i]);
				}
			}
			let attrs = ui_attrs();
			let mut caret_x = |ui: &FindUi| text.measure_ui_text(&ui.line.text[..ui.line.caret], &attrs) - ui.view;
			let room = ui.rect(Part::Field).w;
			assert!((0.0..=room).contains(&caret_x(&ui)), "at the end");
			named(&mut ui, NamedKey::Home);
			let mut again = TextCtx::new_cpu(scale);
			ui.show_caret(&mut again);
			assert_eq!(caret_x(&ui), 0.0, "and at the start");
		}
	}

	// Asked for again while open, it's ready to type over.
	// Test ID: dgynb
	#[test]
	#[cfg_attr(miri, ignore = "too slow under Miri")]
	fn opening_it_again_selects_the_text() {
		let (mut ui, _) = ui(&plain("old"));
		assert_eq!(ui.line.selected(), Some("old"));
		typed(&mut ui, "new");
		named(&mut ui, NamedKey::Tab);
		ui.start_over();
		assert_eq!((ui.focus, ui.line.selected()), (Part::Field, Some("new")));
	}
}
