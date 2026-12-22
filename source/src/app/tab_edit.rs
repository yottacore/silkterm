// SPDX-License-Identifier: GPL-2.0-or-later
// Copyright © 2026 Jim Collier [ID: 2უNაɘ«҂թȹɤξπ๙¿ձϖ]

//! Renaming a tab in place, in a text box drawn inside the tab button.

use super::menus::{Entry, MenuAction, entry_item_accel};
use super::tabs::tab_edit_box;
use super::{State, TAB_EDIT_PAD};
use crate::input;
use crate::pane::Rect;
use crate::settings_ui::EditCmd;
use crate::textedit::{LineEdit, LineKey, caret_from_click, line_key};
use std::time::Instant;
use winit::keyboard::Key;

// The title to keep from what was typed. A blank one, or one that matches the
// automatic name, means no override, so the tab goes back to naming itself.
fn typed_title(typed: String, auto: &str) -> Option<String> {
	(!typed.trim().is_empty() && typed != auto).then_some(typed)
}

/// A tab title being typed in place. Committing text that matches what the tab
/// would have said on its own puts it back to naming the shell.
#[derive(Debug)]
pub(super) struct TabEdit {
	pub(super) tab: usize,
	pub(super) line: LineEdit,
}

impl TabEdit {
	fn new(tab: usize, text: String) -> TabEdit {
		TabEdit { tab, line: LineEdit::new(text) }
	}
}

// The rename's own right-click menu: a text box's rows, less any with nothing
// to act on.
fn tab_edit_menu_items(selected: bool, has_text: bool, can_paste: bool) -> Vec<Entry> {
	let mut entries = Vec::new();
	if selected {
		entries.extend([entry_item_accel('t', "Cut", MenuAction::Edit(EditCmd::Cut)), entry_item_accel('C', "Copy", MenuAction::Edit(EditCmd::Copy))]);
	}
	if can_paste {
		entries.push(entry_item_accel('P', "Paste", MenuAction::Edit(EditCmd::Paste)));
	}
	if selected {
		entries.push(entry_item_accel('D', "Delete", MenuAction::Edit(EditCmd::Delete)));
	}
	if has_text {
		entries.push(entry_item_accel('a', "Select all", MenuAction::Edit(EditCmd::SelectAll)));
	}
	entries
}

// A menu pick that goes to a tab being renamed rather than to the pane: the
// rename's own rows, and Copy, Paste, and Paste selection from any menu, as in
// any text box with the focus.
fn tab_edit_takes(action: MenuAction) -> bool {
	matches!(action, MenuAction::Edit(_) | MenuAction::Copy | MenuAction::Paste | MenuAction::PasteSelection)
}

impl State {
	/// Start renaming tab `i` in place, seeded with what it says now and with all
	/// of that selected, so the first thing typed replaces it.
	pub(super) fn begin_tab_edit(&mut self, tab: usize) {
		let text = self.tabs.list.get(tab).and_then(|pm| pm.title_override.clone()).unwrap_or_else(|| self.tab_label_forms(tab).into_iter().next().unwrap_or_default());
		let mut edit = TabEdit::new(tab, text);
		// begun by a double-click, so one more press is the third
		edit.line.clicks = Some((Instant::now(), 2));
		self.tab_edit = Some(edit);
		// the pointer hasn't moved, so the tip would come straight back
		self.tab_hover.point_at(None);
		self.tab_tip = None;
		self.dirty = true;
	}

	/// Take what was typed. A title that matches what the tab would have said
	/// anyway is dropped rather than frozen, and so is a blank one. Either way the
	/// tab goes back to naming itself.
	pub(super) fn commit_tab_edit(&mut self) {
		let Some(edit) = self.tab_edit.take() else {
			return;
		};
		// What this tab would say with no title of its own. The override is cleared
		// first, since the label is built from it.
		if let Some(pm) = self.tabs.list.get_mut(edit.tab) {
			pm.title_override = None;
		}
		let auto = self.tab_label_forms(edit.tab).into_iter().next().unwrap_or_default();
		if let Some(pm) = self.tabs.list.get_mut(edit.tab) {
			pm.title_override = typed_title(edit.line.text, &auto);
		}
		self.update_title();
		self.dirty = true;
	}

	/// Change the edit in place and redraw. Every key that types into a tab title
	/// goes through here so no path forgets the redraw.
	pub(super) fn edit_tab(&mut self, change: impl FnOnce(&mut TabEdit)) {
		if let Some(edit) = self.tab_edit.as_mut() {
			change(edit);
			self.dirty = true;
		}
	}

	pub(super) fn cancel_tab_edit(&mut self) {
		if self.tab_edit.take().is_some() {
			self.dirty = true;
		}
	}

	/// A key while a rename is up. Every key is the rename's, so nothing typed
	/// goes to the shell.
	pub(super) fn tab_edit_key(&mut self, key: &Key) {
		let keys = input::edit_keys(self.mods, cfg!(target_os = "macos"));
		let selected = self.tab_edit.as_ref().is_some_and(|e| e.line.selected().is_some());
		match line_key(key, keys, selected) {
			Some(LineKey::Commit) => self.commit_tab_edit(),
			Some(LineKey::Cancel) => self.cancel_tab_edit(),
			Some(LineKey::Menu) => {
				if let Some(field) = self.tab_edit_field() {
					self.open_tab_edit_menu(field.x, field.y + field.h);
				}
			}
			Some(LineKey::Edit(cmd)) => self.tab_edit_cmd(cmd),
			Some(LineKey::Type(typed)) => self.edit_tab(|edit| edit.line.insert(&typed)),
			Some(LineKey::Erase { back, reach }) => {
				self.edit_tab(|edit| edit.line.erase(back, reach));
			}
			Some(LineKey::Move { to, select }) => {
				self.edit_tab(|edit| edit.line.move_caret(to, select));
			}
			None => {}
		}
	}

	// Cut, Copy, Paste, Delete, or Select all on the name being typed.
	fn tab_edit_cmd(&mut self, cmd: EditCmd) {
		let Some(edit) = self.tab_edit.as_mut() else {
			return;
		};
		edit.line.run(cmd, &mut self.clipboard);
		self.dirty = true;
	}

	/// A middle-click on the name, or Paste selection from a menu: the primary
	/// selection where there is one, else the clipboard.
	pub(super) fn tab_edit_paste_primary(&mut self) {
		if let Some(text) = self.clipboard.get_primary() {
			self.edit_tab(|edit| edit.line.paste(&text));
		}
	}

	/// While a tab is being renamed, a menu's Copy and Paste act on the name.
	/// Any other pick ends the rename first, as a click elsewhere does. True
	/// when the rename took the pick.
	pub(super) fn menu_reaches_tab_edit(&mut self, action: MenuAction) -> bool {
		if self.tab_edit.is_none() {
			return false;
		}
		if !tab_edit_takes(action) {
			self.commit_tab_edit();
			return false;
		}
		match action {
			MenuAction::Edit(cmd) => self.tab_edit_cmd(cmd),
			MenuAction::Copy => self.tab_edit_cmd(EditCmd::Copy),
			MenuAction::Paste => self.tab_edit_cmd(EditCmd::Paste),
			_ => self.tab_edit_paste_primary(),
		}
		true
	}

	pub(super) fn open_tab_edit_menu(&mut self, x: f32, y: f32) {
		let Some(edit) = self.tab_edit.as_ref() else {
			return;
		};
		let (selected, has_text) = (edit.line.selected().is_some(), !edit.line.text.is_empty());
		let can_paste = self.clipboard.get_clipboard().is_some_and(|t| !t.is_empty());
		let entries = tab_edit_menu_items(selected, has_text, can_paste);
		if entries.is_empty() {
			return;
		}
		let target = self.tabs.cur().focused;
		self.bar_open = None;
		self.popup(target, entries, x, y);
		self.dirty = true;
	}

	// The box a rename types into, where its tab is on the page.
	fn tab_edit_field(&mut self) -> Option<Rect> {
		let tab = self.tab_edit.as_ref()?.tab;
		let (x, w) = self.tab_box(tab)?;
		Some(tab_edit_box(x, w, self.menubar_h(), self.tab_bar_h(), self.text.ui_line_h, self.text.scale))
	}

	/// The byte offset in the name nearest a pointer at `x`.
	pub(super) fn tab_edit_offset(&mut self, x: f32) -> Option<usize> {
		let field = self.tab_edit_field()?;
		let rel_x = x - (field.x + self.text.dip(TAB_EDIT_PAD));
		let edit = self.tab_edit.as_ref()?;
		let text_ctx = &mut self.text;
		let attrs = crate::text::ui_attrs();
		Some(caret_from_click(&edit.line.text, rel_x, &mut |s: &str| text_ctx.measure_ui_text(s, &attrs)))
	}
}

#[cfg(test)]
mod tests {
	use super::super::menus::{Entry, MenuAction, accel_clash, entry_label};
	use super::{tab_edit_menu_items, tab_edit_takes, typed_title};
	use crate::settings_ui::EditCmd;
	// Clearing the box is how a renamed tab goes back to naming itself, so a
	// blank title must not be stored as one.
	// Test ID: dbzdg
	#[test]
	fn a_cleared_tab_title_is_no_title_at_all() {
		assert_eq!(typed_title(String::new(), "bash"), None);
		assert_eq!(typed_title("   ".to_string(), "bash"), None);
		assert_eq!(typed_title("bash".to_string(), "bash"), None);
		assert_eq!(typed_title("notes".to_string(), "bash"), Some("notes".to_string()));
	}

	// Copy, Paste, and Paste selection from any menu go to a tab being renamed,
	// and so do the rename's own rows. Anything else ends the rename. Its own
	// menu leaves out rows with nothing to act on.
	// Test ID: dde0v
	#[test]
	fn menus_reach_a_tab_rename() {
		for action in [MenuAction::Copy, MenuAction::Paste, MenuAction::PasteSelection, MenuAction::Edit(EditCmd::Cut), MenuAction::Edit(EditCmd::SelectAll)] {
			assert!(tab_edit_takes(action), "{action:?}");
		}
		for action in [MenuAction::NewTab, MenuAction::CloseTab, MenuAction::ToggleSingleTab, MenuAction::Settings, MenuAction::CopyLink] {
			assert!(!tab_edit_takes(action), "{action:?}");
		}
		let labels = |entries: Vec<Entry>| -> Vec<String> { entries.iter().filter_map(|entry| entry_label(entry).map(str::to_string)).collect() };
		let all = tab_edit_menu_items(true, true, true);
		assert_eq!(accel_clash(&all), None);
		assert_eq!(labels(all), ["Cut", "Copy", "Paste", "Delete", "Select all"]);
		assert_eq!(labels(tab_edit_menu_items(false, true, true)), ["Paste", "Select all"]);
		assert_eq!(labels(tab_edit_menu_items(false, true, false)), ["Select all"]);
		assert!(tab_edit_menu_items(false, false, false).is_empty());
	}
}
