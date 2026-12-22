// SPDX-License-Identifier: GPL-2.0-or-later
// Copyright © 2026 Jim Collier [ID: 2უNაɘ«҂թȹɤξπ๙¿ձϖ]

//! Find, as the main window drives it: opening its dialog, the dialog's events,
//! and the searches, which go on with the dialog closed.

use std::time::Instant;

use winit::event::{ElementState, MouseButton, WindowEvent};
use winit::event_loop::ActiveEventLoop;

use super::{App, MenuAction, State, key_is_typed};
use crate::config;
use crate::dialog::{DialogAction, DialogWin};
use crate::find_ui::Outcome;
use crate::input::{self, Hotkey};
use crate::settings_ui::EditCmd;

// How far in from the terminal's corner Find opens, DIP.
const INSET: f32 = 16.0;

// Find's corner: the terminal's top right, so it stays off of the text being read,
// pulled back onto the work area.
fn corner(term: (i32, i32), term_w: u32, dialog: (u32, u32), inset: i32, work: Option<(i32, i32, i32, i32)>) -> (i32, i32) {
	let (w, h) = (dialog.0 as i32, dialog.1 as i32);
	let (x, y) = (term.0 + term_w as i32 - w - inset, term.1 + inset);
	match work {
		Some((ax, ay, aw, ah)) => (x.clamp(ax, (ax + aw - w).max(ax)), y.clamp(ay, (ay + ah - h).max(ay))),
		None => (x.max(0), y.max(0)),
	}
}

/// What a pick from the macOS menu bar does while Find has the keyboard. None
/// goes on to the terminal.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(super) enum MenuInFind {
	Edit(EditCmd),
	Close,
}

pub(super) fn menu_in_find(action: MenuAction) -> Option<MenuInFind> {
	match action {
		MenuAction::Copy => Some(MenuInFind::Edit(EditCmd::Copy)),
		MenuAction::Paste => Some(MenuInFind::Edit(EditCmd::Paste)),
		MenuAction::CloseTab => Some(MenuInFind::Close),
		_ => None,
	}
}

impl State {
	pub(super) fn open_find(&mut self) {
		self.pending_find = true;
	}

	/// The Find next and Find previous rows and keys. With nothing to look for
	/// yet, they open the dialog.
	pub(super) fn find_again(&mut self, back: bool) {
		if self.query.text.is_empty() {
			self.open_find();
		} else {
			self.find_said = Some(self.find_step(back));
		}
	}

	/// The next match in the focused pane, selected and brought into view. It
	/// never goes to a clipboard, Copy on select or not.
	pub(super) fn find_step(&mut self, back: bool) -> Outcome {
		let needle = match self.query.compile() {
			Ok(needle) => needle,
			Err(bad) => return Outcome::Bad(bad),
		};
		let focused = self.tabs.cur().focused;
		if !self.tabs.cur_mut().panes.get_mut(&focused).is_some_and(|p| p.find(&needle, back)) {
			return Outcome::Nothing { back, wrap: needle.wrap };
		}
		self.note_active("find");
		self.dirty = true;
		Outcome::Found
	}
}

impl App {
	/// Open Find where it was asked for, or bring it forward ready to type over.
	pub(super) fn show_find(&mut self, event_loop: &ActiveEventLoop) {
		let Some(state) = self.state.as_mut() else {
			return;
		};
		if let Some(said) = state.find_said.take()
			&& let Some(find) = self.find.as_mut().and_then(DialogWin::find)
		{
			find.say(said);
			self.find_dirty = true;
		}
		if !std::mem::take(&mut state.pending_find) {
			return;
		}
		if let Some(d) = self.find.as_mut() {
			if let Some(find) = d.find() {
				find.start_over();
			}
			d.window.focus_window();
			self.find_dirty = true;
			return;
		}
		let parent = crate::dialog::Parent::of(&state.window);
		let work = parent.and_then(|p| crate::dialog::work_area_of(p.handle()));
		let inset = state.text.dip(INSET) as i32;
		// Wayland has no positions, and the compositor puts it where it likes
		let term = state.window.inner_position().ok().map(|at| ((at.x, at.y), state.window.inner_size().width));
		let place = |size| term.map(|(at, w)| corner(at, w, size, inset, work));
		let warm = self.gpu_warm.get();
		match DialogWin::new_find(event_loop, &state.query, place, parent, warm.as_ref()) {
			Ok(d) => {
				self.find = Some(d);
				self.find_dirty = true;
				// Windows makes it hidden, so it's drawn before it shows
				#[cfg(target_os = "windows")]
				if let Some(d) = self.find.as_mut() {
					d.render();
					d.window.set_visible(true);
				}
			}
			Err(e) => eprintln!("{}: Find window failed: {e}", config::APP_NAME),
		}
	}

	pub(super) fn handle_find_event(&mut self, event: WindowEvent) {
		let (Some(d), Some(state)) = (self.find.as_mut(), self.state.as_mut()) else {
			return;
		};
		let mut act = None;
		let mut shown = true;
		match event {
			WindowEvent::CloseRequested => act = Some(DialogAction::Close),
			WindowEvent::Resized(_) => {
				let now = d.window.inner_size();
				d.resize(now.width, now.height);
			}
			WindowEvent::ScaleFactorChanged { scale_factor, .. } => d.set_scale(scale_factor),
			WindowEvent::RedrawRequested => {
				d.render();
				shown = false;
			}
			WindowEvent::Focused(focused) => {
				d.set_focus(focused);
				if focused {
					d.raise_parent();
				}
			}
			WindowEvent::CursorMoved { position, .. } => shown = d.set_cursor(position.x as f32, position.y as f32),
			WindowEvent::MouseInput { state: ElementState::Pressed, button: MouseButton::Left, .. } => act = d.mouse_down(None),
			WindowEvent::MouseInput { state: ElementState::Released, button: MouseButton::Left, .. } => act = d.mouse_up(),
			WindowEvent::ModifiersChanged(mods) => {
				d.set_mods(mods.state());
				shown = false;
			}
			WindowEvent::KeyboardInput { event: key_event, is_synthetic, .. } if key_is_typed(key_event.state, is_synthetic) => {
				let key = input::name_typed(key_event, d.mods(), input::chord_held(d.mods(), cfg!(target_os = "macos"), false)).logical_key;
				match input::hotkey_for(&key, d.mods(), false) {
					Some(Hotkey::Find) => state.open_find(),
					Some(hotkey @ (Hotkey::FindNext | Hotkey::FindPrevious)) => state.find_again(hotkey == Hotkey::FindPrevious),
					_ => act = d.find_key(&key, Some(&mut state.clipboard)),
				}
			}
			_ => shown = false,
		}
		// an event that doesn't change the dialog never asks for anything
		if shown {
			self.find_dirty = true;
			self.after_find(act.as_ref());
		}
	}

	/// A Copy, Paste, or Close tab from the macOS menu bar, for Find to have
	/// while it has the keyboard. False when it's the terminal's.
	pub(super) fn find_takes_menu(&mut self, action: MenuAction) -> bool {
		let Some(takes) = menu_in_find(action) else {
			return false;
		};
		let Some(d) = self.find.as_mut().filter(|d| d.window.has_focus()) else {
			return false;
		};
		match takes {
			MenuInFind::Edit(cmd) => {
				d.menu_edit(cmd, self.state.as_mut().map(|s| &mut s.clipboard));
				self.find_dirty = true;
				self.after_find(None);
			}
			MenuInFind::Close => self.find = None,
		}
		true
	}

	// The terminal keeps what the dialog has now, for Find next and Find previous, and then does what was asked.
	fn after_find(&mut self, act: Option<&DialogAction>) {
		let (Some(state), Some(find)) = (self.state.as_mut(), self.find.as_mut().and_then(DialogWin::find)) else {
			return;
		};
		state.query = find.query();
		match act {
			Some(DialogAction::Find { back }) => find.say(state.find_step(*back)),
			Some(DialogAction::Close) => self.find = None,
			_ => {}
		}
	}

	/// Draw Find when it changed or a refused frame is due again.
	pub(super) fn draw_find(&mut self) {
		let Some(d) = self.find.as_mut() else {
			self.find_dirty = false;
			return;
		};
		if d.refused.take_due(Instant::now()) || self.find_dirty {
			d.render();
			self.find_dirty = false;
		}
	}
}

#[cfg(test)]
mod tests {
	use super::*;

	// Find opens over the terminal's top right corner, and no part of it goes
	// off the work area.
	// Test ID: dgync
	#[test]
	fn find_opens_at_the_top_right_and_on_screen() {
		let work = Some((0, 30, 1920, 1000));
		assert_eq!(corner((100, 100), 900, (400, 250), 16, work), (584, 116));
		assert_eq!(corner((1500, 100), 900, (400, 250), 16, work), (1520, 116));
		assert_eq!(corner((100, 900), 900, (400, 250), 16, work), (584, 780));
		assert_eq!(corner((-600, 0), 300, (400, 250), 16, work), (0, 30));
		assert_eq!(corner((-600, 0), 300, (400, 250), 16, None), (0, 16));
	}

	// With Find in front, only the rows that mean something to it are its own.
	// Test ID: dgynd
	#[test]
	fn the_mac_menu_bar_edits_in_find() {
		assert_eq!(menu_in_find(MenuAction::Copy), Some(MenuInFind::Edit(EditCmd::Copy)));
		assert_eq!(menu_in_find(MenuAction::Paste), Some(MenuInFind::Edit(EditCmd::Paste)));
		assert_eq!(menu_in_find(MenuAction::CloseTab), Some(MenuInFind::Close));
		for action in [MenuAction::Find, MenuAction::FindNext, MenuAction::NewTab, MenuAction::Settings, MenuAction::Quit] {
			assert_eq!(menu_in_find(action), None, "{action:?}");
		}
	}
}
