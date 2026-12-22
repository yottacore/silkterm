// SPDX-License-Identifier: GPL-2.0-or-later
// Copyright © 2026 Jim Collier [ID: 2უNაɘ«҂թȹɤξπ๙¿ձϖ]

//! Whether a lost focus went anywhere. X11 says the focus is gone while any
//! program's hotkey has the keyboard grabbed, a volume key included, and winit
//! passes that on as a real change (2026122200322842). The server knows which
//! window has it, so ask. Everywhere else a lost focus is taken at its word.

use std::time::Instant;
use winit::window::Window;

#[derive(Debug, Default)]
pub(super) struct FocusAsk {
	#[cfg(target_os = "linux")]
	kept: Option<x11::Kept>,
}

#[cfg(target_os = "linux")]
impl FocusAsk {
	/// The desktop says the focus was lost. True when it did go. When it didn't, keep asking with `gone`: a focus that moves while the grab lasts, as Alt+Tab does it, sends nothing more.
	pub fn lost(&mut self, window: &Window) -> bool {
		self.kept = x11::Kept::ask(window);
		self.kept.is_none()
	}

	/// True once, when the focus has gone after all. `lost` had found it still here.
	pub fn gone(&mut self, now: Instant) -> bool {
		let Some(kept) = self.kept.as_mut().filter(|kept| now >= kept.next) else {
			return false;
		};
		if kept.still_ours() {
			kept.next = now + x11::ASK_IVL;
			return false;
		}
		self.kept = None;
		true
	}

	pub fn settle(&mut self) {
		self.kept = None;
	}

	pub fn wake(&self) -> Option<Instant> {
		self.kept.as_ref().map(|kept| kept.next)
	}
}

#[cfg(not(target_os = "linux"))]
#[allow(clippy::unused_self, reason = "the X11 one asks")]
impl FocusAsk {
	pub fn lost(&mut self, _window: &Window) -> bool {
		true
	}
	pub fn gone(&mut self, _now: Instant) -> bool {
		false
	}
	pub fn settle(&mut self) {}
	pub fn wake(&self) -> Option<Instant> {
		None
	}
}

#[cfg(target_os = "linux")]
mod x11 {
	use std::time::{Duration, Instant};
	use winit::raw_window_handle::{HasWindowHandle, RawWindowHandle};
	use winit::window::Window;
	use x11rb::protocol::xproto::ConnectionExt as _;
	use x11rb::rust_connection::RustConnection;

	pub const ASK_IVL: Duration = Duration::from_millis(100);

	#[derive(Debug)]
	pub struct Kept {
		conn: RustConnection,
		me: u32,
		pub next: Instant,
	}

	impl Kept {
		pub fn ask(window: &Window) -> Option<Self> {
			let me = match window.window_handle().ok()?.as_raw() {
				RawWindowHandle::Xlib(h) => u32::try_from(h.window).ok()?,
				RawWindowHandle::Xcb(h) => h.window.get(),
				_ => return None,
			};
			let (conn, _) = x11rb::connect(None).ok()?;
			let kept = Kept { conn, me, next: Instant::now() + ASK_IVL };
			kept.still_ours().then_some(kept)
		}

		/// A grab leaves the input focus where it is.
		pub fn still_ours(&self) -> bool {
			self.conn.get_input_focus().ok().and_then(|cookie| cookie.reply().ok()).is_some_and(|reply| reply.focus == self.me)
		}
	}
}
