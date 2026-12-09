// SPDX-License-Identifier: GPL-2.0-or-later
// Copyright © 2026 Jim Collier [ID: 2უNაɘ«҂թȹɤξπ๙¿ձϖ]

//! Whether other windows cover this one completely. Windows sends no occlusion
//! events, so a covered window counted as on screen, kept building frames, and
//! waited "Minutes otherwise" rather than "Minutes when hidden". Worked out the
//! way Chromium's occlusion tracker does it: hooks on the desktop's window
//! events say when to look again, and a walk down the z-order takes away every
//! window above this one that is known to be opaque. A window that might be
//! seen through, or that isn't sure to be where it says, never counts, since a
//! window wrongly taken as covered stops drawing while someone reads it.
//!
//! Only asked while the window is unfocused. A focused window counts as shown,
//! and its hooks are off, so nothing else on the desktop wakes it.

/// A screen rectangle, right and bottom outside it.
#[cfg(any(windows, target_os = "linux", test))]
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(super) struct Rect {
	pub l: i32,
	pub t: i32,
	pub r: i32,
	pub b: i32,
}

#[cfg(any(windows, target_os = "linux", test))]
impl Rect {
	fn empty(self) -> bool {
		self.l >= self.r || self.t >= self.b
	}

	fn overlaps(self, o: Rect) -> bool {
		self.l < o.r && o.l < self.r && self.t < o.b && o.t < self.b
	}

	// What's left of self with `cut` taken out, as up to 4 pieces.
	fn minus(self, cut: Rect, out: &mut Vec<Rect>) {
		if !self.overlaps(cut) {
			out.push(self);
			return;
		}
		let (t, b) = (self.t.max(cut.t), self.b.min(cut.b));
		let pieces = [Rect { b: cut.t, ..self }, Rect { t: cut.b, ..self }, Rect { t, b, r: cut.l, ..self }, Rect { t, b, l: cut.r, ..self }];
		out.extend(pieces.into_iter().filter(|p| !p.empty()));
	}
}

// Past this many pieces the answer is "not covered". A desktop with that many
// windows cutting this one up is better treated as showing it.
#[cfg(any(windows, target_os = "linux", test))]
const MAX_PIECES: usize = 512;

/// Whether `target` is all under the rectangles in `above`. An empty target
/// isn't covered: a window without any area is the minimized check's.
#[cfg(any(windows, target_os = "linux", test))]
pub(super) fn all_under(target: Rect, above: impl IntoIterator<Item = Rect>) -> bool {
	if target.empty() {
		return false;
	}
	let mut left = vec![target];
	let mut next = Vec::new();
	for cut in above {
		next.clear();
		for piece in &left {
			piece.minus(cut, &mut next);
		}
		std::mem::swap(&mut left, &mut next);
		if left.is_empty() {
			return true;
		}
		if left.len() > MAX_PIECES {
			return false;
		}
	}
	false
}

#[cfg(windows)]
pub(super) use win::Cover;

#[cfg(target_os = "linux")]
pub(super) use x11::Cover;

#[cfg(not(any(windows, target_os = "linux")))]
pub(super) use other::Cover;

#[cfg(not(any(windows, target_os = "linux")))]
mod other {
	use crate::term::UserEvent;
	use winit::event_loop::EventLoopProxy;
	use winit::window::Window;

	/// Other desktops report occlusion themselves, where they do at all.
	#[derive(Debug)]
	pub(in crate::app) struct Cover;

	#[allow(clippy::unused_self, reason = "the same calls as the Windows one")]
	impl Cover {
		pub(in crate::app) fn new(_: &EventLoopProxy<UserEvent>) -> Self {
			Cover
		}

		pub(in crate::app) fn check(&mut self, _: &Window, _: bool) -> bool {
			false
		}

		pub(in crate::app) fn loses_pixels(&self) -> bool {
			false
		}

		pub(in crate::app) fn touch(&mut self) {}
	}
}

/// What an X11 window's own state and the windows above it say, read in one look.
#[cfg(any(target_os = "linux", test))]
#[derive(Debug)]
pub(super) struct Seen {
	pub viewable: bool,
	pub minimized: bool,
	pub desktop: Option<u32>,
	pub current: Option<u32>,
	// the window manager keeps other desktops' windows mapped, and its desktops span every monitor, as KWin's do
	pub keeps_mapped: bool,
	pub client: Rect,
	pub screen: Rect,
	pub overlays: Vec<Rect>,
}

// _NET_WM_DESKTOP for a window on every desktop
#[cfg(any(target_os = "linux", test))]
const ALL_DESKTOPS: u32 = 0xFFFF_FFFF;

/// Why the window can't be seen, or None if it might be. Only override-redirect windows count as covering it, since those are screen lockers and their like, while a managed window may be see-through under a compositor.
#[cfg(any(target_os = "linux", test))]
pub(super) fn unseen(s: &Seen) -> Option<&'static str> {
	if !s.viewable {
		return Some("unmapped, as on another desktop");
	}
	if s.minimized {
		return Some("minimized");
	}
	// Trusted only where desktops span every monitor. i3, awesome, bspwm and the like give each monitor a workspace, keep every shown one mapped, and make the focused monitor's the current desktop, so a window on the other monitor has a desktop that isn't current.
	if let (true, Some(mine), Some(cur)) = (s.keeps_mapped, s.desktop, s.current)
		&& mine != ALL_DESKTOPS
		&& mine != cur
	{
		return Some("on another desktop");
	}
	// what of it is on the screen at all; a viewport desktop such as Compiz's moves windows off it
	let on = Rect { l: s.client.l.max(s.screen.l), t: s.client.t.max(s.screen.t), r: s.client.r.min(s.screen.r), b: s.client.b.min(s.screen.b) };
	if on.empty() {
		return Some("off the screen, as on another viewport");
	}
	all_under(on, s.overlays.iter().copied()).then_some("under a full-screen window, as a screen locker's")
}

/// Whether a mapped override-redirect window hides what's under it. An input-only one draws nothing, as a keyboard and mouse sharing tool's over the whole screen, and one with an alpha channel, an opacity below full, or a shape may be seen through.
#[cfg(any(target_os = "linux", test))]
fn hides_under(input_output: bool, depth: u8, shaped: bool, opacity: Option<u32>) -> bool {
	input_output && depth != 32 && !shaped && opacity.is_none_or(|o| o == u32::MAX)
}

#[cfg(target_os = "linux")]
mod x11 {
	use super::{Rect, Seen, hides_under, unseen};
	use crate::term::UserEvent;
	use std::sync::Arc;
	use std::sync::atomic::{AtomicBool, Ordering};
	use winit::event_loop::EventLoopProxy;
	use winit::window::Window;
	use x11rb::connection::{Connection, RequestConnection as _};
	use x11rb::protocol::Event;
	use x11rb::protocol::shape::{self, ConnectionExt as _};
	use x11rb::protocol::xproto::{AtomEnum, ChangeWindowAttributesAux, ClientMessageEvent, ConnectionExt as _, CreateWindowAux, EventMask, MapState, WindowClass};
	use x11rb::rust_connection::RustConnection;

	/// Whether the window can be seen at all. winit reports X11 occlusion only from `VisibilityNotify`, which never comes for an unmapped window, and xfwm4 and others unmap windows on other desktops. A thread on its own connection follows map, desktop and stacking changes, and wakes the loop only when the answer changes. It watches a focused window too, since a screen locker can come up over one that is never told it lost focus.
	#[derive(Debug)]
	pub(in crate::app) struct Cover {
		proxy: EventLoopProxy<UserEvent>,
		watch: Option<Watch>,
		tried: bool,
	}

	#[derive(Debug)]
	struct Watch {
		conn: Arc<RustConnection>,
		poke: u32,
		shared: Arc<Shared>,
	}

	#[derive(Debug, Default)]
	struct Shared {
		hidden: AtomicBool,
		stop: AtomicBool,
	}

	struct Atoms {
		wm_state: u32,
		hidden: u32,
		wm_desktop: u32,
		current: u32,
		wm_check: u32,
		wm_name: u32,
		utf8: u32,
		opacity: u32,
	}

	impl Cover {
		pub(in crate::app) fn new(proxy: &EventLoopProxy<UserEvent>) -> Self {
			Cover { proxy: proxy.clone(), watch: None, tried: false }
		}

		pub(in crate::app) fn check(&mut self, window: &Window, _focused: bool) -> bool {
			if !self.tried {
				self.tried = true;
				self.watch = Watch::start(window, self.proxy.clone());
			}
			self.watch.as_ref().is_some_and(|watch| watch.shared.hidden.load(Ordering::Relaxed))
		}

		/// X11 drops what a window showed once it's unmapped or covered, so one shown again needs a frame.
		pub(in crate::app) fn loses_pixels(&self) -> bool {
			self.watch.is_some()
		}

		/// the watcher hears moves and resizes itself
		#[allow(clippy::unused_self, reason = "the same calls as the Windows one")]
		pub(in crate::app) fn touch(&mut self) {}
	}

	impl Drop for Cover {
		fn drop(&mut self) {
			if let Some(watch) = &self.watch {
				watch.shared.stop.store(true, Ordering::Relaxed);
				watch.wake();
			}
		}
	}

	fn x11_id(window: &Window) -> Option<u32> {
		use raw_window_handle::{HasWindowHandle, RawWindowHandle};
		match window.window_handle().ok()?.as_raw() {
			RawWindowHandle::Xlib(h) => u32::try_from(h.window).ok(),
			RawWindowHandle::Xcb(h) => Some(h.window.get()),
			_ => None,
		}
	}

	impl Watch {
		fn start(window: &Window, proxy: EventLoopProxy<UserEvent>) -> Option<Self> {
			let me = x11_id(window)?;
			let (conn, screen) = x11rb::connect(None).ok()?;
			let root = conn.setup().roots.get(screen)?.root;
			let atom = |name: &[u8]| conn.intern_atom(false, name).ok()?.reply().ok().map(|r| r.atom);
			let atoms = Atoms { wm_state: atom(b"_NET_WM_STATE")?, hidden: atom(b"_NET_WM_STATE_HIDDEN")?, wm_desktop: atom(b"_NET_WM_DESKTOP")?, current: atom(b"_NET_CURRENT_DESKTOP")?, wm_check: atom(b"_NET_SUPPORTING_WM_CHECK")?, wm_name: atom(b"_NET_WM_NAME")?, utf8: atom(b"UTF8_STRING")?, opacity: atom(b"_NET_WM_WINDOW_OPACITY")? };
			// a window of our own to send the thread a wake to
			let poke = conn.generate_id().ok()?;
			conn.create_window(0, poke, root, 0, 0, 1, 1, 0, WindowClass::INPUT_ONLY, 0, &CreateWindowAux::new()).ok()?;
			conn.change_window_attributes(me, &ChangeWindowAttributesAux::new().event_mask(EventMask::STRUCTURE_NOTIFY | EventMask::PROPERTY_CHANGE)).ok()?.check().ok()?;
			conn.change_window_attributes(root, &ChangeWindowAttributesAux::new().event_mask(EventMask::SUBSTRUCTURE_NOTIFY | EventMask::PROPERTY_CHANGE)).ok()?.check().ok()?;
			let conn = Arc::new(conn);
			let shared = Arc::new(Shared::default());
			let (c, sh) = (Arc::clone(&conn), Arc::clone(&shared));
			std::thread::Builder::new().name("x11-cover".into()).spawn(move || listen(&c, me, root, &atoms, &sh, &proxy)).ok()?;
			let watch = Watch { conn, poke, shared };
			// the first look
			watch.wake();
			Some(watch)
		}

		fn wake(&self) {
			let msg = ClientMessageEvent::new(32, self.poke, AtomEnum::ATOM, [0u32; 5]);
			let _ = self.conn.send_event(false, self.poke, EventMask::NO_EVENT, msg);
			let _ = self.conn.flush();
		}
	}

	fn listen(conn: &RustConnection, me: u32, root: u32, atoms: &Atoms, shared: &Shared, proxy: &EventLoopProxy<UserEvent>) {
		while let Ok(first) = conn.wait_for_event() {
			let mut gone = matches!(first, Event::DestroyNotify(e) if e.window == me);
			// a burst of moves is looked at once
			while let Ok(Some(ev)) = conn.poll_for_event() {
				gone |= matches!(ev, Event::DestroyNotify(e) if e.window == me);
			}
			if gone || shared.stop.load(Ordering::Relaxed) {
				return;
			}
			let why = look(conn, me, root, atoms).ok().flatten();
			if shared.hidden.swap(why.is_some(), Ordering::Relaxed) != why.is_some() {
				super::super::idle::idledbg(why.unwrap_or("seen again"));
				let _ = proxy.send_event(UserEvent::Restacked);
			}
		}
	}

	type Res<T> = Result<T, x11rb::errors::ReplyError>;

	fn look(conn: &RustConnection, me: u32, root: u32, atoms: &Atoms) -> Res<Option<&'static str>> {
		let prop = |w: u32, atom: u32, kind: AtomEnum, len: u32| -> Res<Vec<u32>> { Ok(conn.get_property(false, w, atom, kind, 0, len)?.reply()?.value32().map(Iterator::collect).unwrap_or_default()) };
		let attrs = conn.get_window_attributes(me)?.reply()?;
		let geo = conn.get_geometry(me)?.reply()?;
		let at = conn.translate_coordinates(me, root, 0, 0)?.reply()?;
		let screen = conn.get_geometry(root)?.reply()?;
		let client = Rect { l: at.dst_x.into(), t: at.dst_y.into(), r: i32::from(at.dst_x) + i32::from(geo.width), b: i32::from(at.dst_y) + i32::from(geo.height) };
		// KWin keeps other desktops' windows mapped, stacked under the rest, for their thumbnails
		let wm = prop(root, atoms.wm_check, AtomEnum::WINDOW, 1)?.first().copied();
		let keeps_mapped = wm.and_then(|w| conn.get_property(false, w, atoms.wm_name, atoms.utf8, 0, 16).ok()?.reply().ok()).is_some_and(|r| r.value == b"KWin");
		let mut seen = Seen { viewable: attrs.map_state == MapState::VIEWABLE, minimized: prop(me, atoms.wm_state, AtomEnum::ATOM, 32)?.contains(&atoms.hidden), desktop: prop(me, atoms.wm_desktop, AtomEnum::CARDINAL, 1)?.first().copied(), current: prop(root, atoms.current, AtomEnum::CARDINAL, 1)?.first().copied(), keeps_mapped, client, screen: Rect { l: 0, t: 0, r: screen.width.into(), b: screen.height.into() }, overlays: Vec::new() };
		if unseen(&seen).is_none() {
			seen.overlays = overlays_above(conn, me, root, atoms.opacity)?;
		}
		Ok(unseen(&seen))
	}

	// Where the mapped override-redirect windows above this one's frame draw, as a screen locker's do, leaving out any that might be seen through.
	fn overlays_above(conn: &RustConnection, me: u32, root: u32, opacity: u32) -> Res<Vec<Rect>> {
		let mut top = me;
		loop {
			let parent = conn.query_tree(top)?.reply()?.parent;
			if parent == root || parent == 0 {
				break;
			}
			top = parent;
		}
		let kids = conn.query_tree(root)?.reply()?.children;
		let Some(at) = kids.iter().position(|&w| w == top) else { return Ok(Vec::new()) };
		// bottom to top, so everything after the frame is above it; asked all at once, then read
		let above = &kids[at + 1..];
		let asks = above.iter().map(|&w| conn.get_window_attributes(w)).collect::<Result<Vec<_>, _>>()?;
		let over: Vec<(u32, bool)> = above.iter().zip(asks).filter_map(|(&w, ask)| ask.reply().ok().filter(|a| a.override_redirect && a.map_state == MapState::VIEWABLE).map(|a| (w, a.class == WindowClass::INPUT_OUTPUT))).collect();
		let geos = over.iter().map(|&(w, _)| conn.get_geometry(w)).collect::<Result<Vec<_>, _>>()?;
		let opacities = over.iter().map(|&(w, _)| conn.get_property(false, w, opacity, AtomEnum::CARDINAL, 0, 1)).collect::<Result<Vec<_>, _>>()?;
		// no SHAPE, no shaped windows
		let has_shape = conn.extension_information(shape::X11_EXTENSION_NAME).ok().flatten().is_some();
		let shapes = over.iter().map(|&(w, _)| has_shape.then(|| conn.shape_query_extents(w).ok()).flatten()).collect::<Vec<_>>();
		let found = over
			.iter()
			.zip(geos)
			.zip(opacities)
			.zip(shapes)
			.filter_map(|(((&(w, input_output), geo), op), shape)| {
				let g = geo.reply().ok()?;
				// a window gone since is left out either way
				let shaped = shape.is_some_and(|c| c.reply().map_or(true, |r| r.bounding_shaped));
				let op = op.reply().ok().and_then(|r| r.value32().and_then(|mut v| v.next()));
				if !hides_under(input_output, g.depth, shaped, op) {
					return None;
				}
				// one that counts is heard if it fades or takes a shape later, so it stops counting
				let _ = conn.change_window_attributes(w, &ChangeWindowAttributesAux::new().event_mask(EventMask::PROPERTY_CHANGE));
				if has_shape {
					let _ = conn.shape_select_input(w, true);
				}
				Some(g)
			})
			.map(|g| {
				let (x, y, border) = (i32::from(g.x), i32::from(g.y), i32::from(g.border_width));
				Rect { l: x, t: y, r: x + i32::from(g.width) + 2 * border, b: y + i32::from(g.height) + 2 * border }
			})
			.collect();
		// the selections above go out now, not with the next look
		let _ = conn.flush();
		Ok(found)
	}
}

#[cfg(windows)]
mod win {
	use super::{Rect, all_under};
	use crate::term::UserEvent;
	use std::cell::{Cell, RefCell};
	use windows_sys::Win32::Foundation::{BOOL, HWND, LPARAM, POINT, RECT};
	use windows_sys::Win32::Graphics::Dwm::{DWMWA_CLOAKED, DWMWA_EXTENDED_FRAME_BOUNDS, DwmGetWindowAttribute};
	use windows_sys::Win32::Graphics::Gdi::{ClientToScreen, CreateRectRgn, DeleteObject, GetWindowRgn, MONITOR_DEFAULTTONULL, MonitorFromRect};
	use windows_sys::Win32::System::RemoteDesktop::{WTS_CURRENT_SERVER_HANDLE, WTS_CURRENT_SESSION, WTS_SESSIONSTATE_LOCK, WTSActive, WTSFreeMemory, WTSINFOEXW, WTSQuerySessionInformationW, WTSSessionInfoEx};
	use windows_sys::Win32::System::StationsAndDesktops::{CloseDesktop, DESKTOP_READOBJECTS, GetThreadDesktop, GetUserObjectInformationW, HDESK, OpenInputDesktop, UOI_NAME};
	use windows_sys::Win32::System::Threading::{GetCurrentProcessId, GetCurrentThreadId};
	use windows_sys::Win32::UI::Accessibility::{HWINEVENTHOOK, SetWinEventHook, UnhookWinEvent};
	use windows_sys::Win32::UI::WindowsAndMessaging::{CHILDID_SELF, EVENT_OBJECT_CLOAKED, EVENT_OBJECT_DESTROY, EVENT_OBJECT_HIDE, EVENT_OBJECT_LOCATIONCHANGE, EVENT_OBJECT_REORDER, EVENT_OBJECT_SHOW, EVENT_OBJECT_STATECHANGE, EVENT_OBJECT_UNCLOAKED, EVENT_SYSTEM_DESKTOPSWITCH, EVENT_SYSTEM_FOREGROUND, EVENT_SYSTEM_MINIMIZEEND, EnumWindows, GA_ROOT, GWL_EXSTYLE, GWL_STYLE, GetAncestor, GetClientRect, GetWindowLongW, GetWindowThreadProcessId, IsIconic, IsWindowVisible, OBJID_WINDOW, WINEVENT_OUTOFCONTEXT, WS_EX_LAYERED, WS_EX_NOREDIRECTIONBITMAP, WS_EX_TOOLWINDOW, WS_EX_TRANSPARENT, WS_POPUP};
	use winit::event_loop::EventLoopProxy;
	use winit::window::Window;

	thread_local! {
		// Set by the hooks, which run on this thread inside the event loop's
		// message pump. The pass after looks again.
		static STALE: Cell<bool> = const { Cell::new(false) };
		static WAKE: RefCell<Option<EventLoopProxy<UserEvent>>> = const { RefCell::new(None) };
	}

	// The events that can change what covers a window, as Chromium's tracker
	// takes them: activation, moves and resizes by the user, minimize and
	// restore, task switching, show, hide, and close, z-order, maximize and
	// restore, and a move to another virtual desktop. Location changes come
	// apart (`Cover::follow`), since hooked for every process they come with
	// every pointer move.
	const RANGES: [(u32, u32); 4] = [(EVENT_SYSTEM_FOREGROUND, EVENT_SYSTEM_MINIMIZEEND), (EVENT_OBJECT_DESTROY, EVENT_OBJECT_REORDER), (EVENT_OBJECT_STATECHANGE, EVENT_OBJECT_STATECHANGE), (EVENT_OBJECT_CLOAKED, EVENT_OBJECT_UNCLOAKED)];

	unsafe extern "system" fn heard(_: HWINEVENTHOOK, event: u32, hwnd: HWND, object: i32, child: i32, _: u32, _: u32) {
		// a top-level window itself, not a caret, a cursor, or a control, or a switch of desktop object, as a lock or unlock makes
		if event != EVENT_SYSTEM_DESKTOPSWITCH && (hwnd.is_null() || object != OBJID_WINDOW || child != CHILDID_SELF as i32) {
			return;
		}
		// SAFETY: any handle may be asked about; a stale one gives null, which
		// a closed window's handle already is
		if event != EVENT_OBJECT_DESTROY && event != EVENT_SYSTEM_DESKTOPSWITCH && unsafe { GetAncestor(hwnd, GA_ROOT) } != hwnd {
			return;
		}
		if !STALE.replace(true) {
			// the pump wakes the loop for the hook as it is, and this makes sure of it
			WAKE.with_borrow(|proxy| proxy.as_ref().map(|p| p.send_event(UserEvent::Restacked)));
		}
	}

	fn hook(min: u32, max: u32, pid: u32) -> Option<HWINEVENTHOOK> {
		// SAFETY: out of context, so `heard` runs on this thread from its pump,
		// and it's unhooked on this thread too (`Cover::unhook`).
		let h = unsafe { SetWinEventHook(min, max, std::ptr::null_mut(), Some(heard), pid, 0, WINEVENT_OUTOFCONTEXT) };
		(!h.is_null()).then_some(h)
	}

	fn unhook(h: HWINEVENTHOOK) {
		// SAFETY: a hook this thread set and hasn't unhooked
		unsafe { UnhookWinEvent(h) };
	}

	#[derive(Debug)]
	pub(in crate::app) struct Cover {
		why: Option<&'static str>,
		stale: bool,
		// desktop switches, and our own windows shown and hidden, kept while focused too, since a lock or a desktop manager can put away a focused window
		always: Vec<HWINEVENTHOOK>,
		hooks: Vec<HWINEVENTHOOK>,
		// location changes, only from the processes whose windows cover this one
		follow: Vec<(u32, HWINEVENTHOOK)>,
	}

	impl Cover {
		pub(in crate::app) fn new(proxy: &EventLoopProxy<UserEvent>) -> Self {
			WAKE.with_borrow_mut(|wake| *wake = Some(proxy.clone()));
			Cover { why: None, stale: true, always: Vec::new(), hooks: Vec::new(), follow: Vec::new() }
		}

		/// Something about this window moved: look again on the next check.
		pub(in crate::app) fn touch(&mut self) {
			self.stale = true;
		}

		/// DWM keeps a cloaked or covered window's last frame
		#[allow(clippy::unused_self, reason = "the same calls as the X11 one")]
		pub(in crate::app) fn loses_pixels(&self) -> bool {
			false
		}

		/// Whether the window is all covered, or on another virtual desktop.
		/// Looks again only after a hook or `touch` said something changed.
		pub(in crate::app) fn check(&mut self, window: &Window, focused: bool) -> bool {
			if self.always.is_empty() {
				// SAFETY: plain call
				let own = unsafe { GetCurrentProcessId() };
				self.always = [(EVENT_SYSTEM_DESKTOPSWITCH, EVENT_SYSTEM_DESKTOPSWITCH, 0), (EVENT_OBJECT_SHOW, EVENT_OBJECT_HIDE, own)].iter().filter_map(|&(min, max, pid)| hook(min, max, pid)).collect();
				self.stale = true;
			}
			if focused && (!self.hooks.is_empty() || !self.follow.is_empty()) {
				self.unhook_cover();
				self.stale = true;
			} else if !focused && self.hooks.is_empty() {
				self.hooks = RANGES.iter().filter_map(|&(min, max)| hook(min, max, 0)).collect();
				self.stale = true;
			}
			if !(STALE.replace(false) | std::mem::take(&mut self.stale)) {
				return self.why.is_some();
			}
			// a focused window isn't covered, but can still be locked away
			let (why, pids) = match hwnd_of(window) {
				Some(me) if focused => (away(me), Vec::new()),
				Some(me) => look(me),
				None => (None, Vec::new()),
			};
			if why != self.why {
				super::super::idle::idledbg(why.unwrap_or("seen again"));
			}
			self.why = why;
			self.follow_only(&pids);
			why.is_some()
		}

		// Location changes from exactly these processes.
		fn follow_only(&mut self, pids: &[u32]) {
			self.follow.retain(|&(pid, h)| {
				let keep = pids.contains(&pid);
				if !keep {
					unhook(h);
				}
				keep
			});
			for &pid in pids {
				if !self.follow.iter().any(|&(p, _)| p == pid)
					&& let Some(h) = hook(EVENT_OBJECT_LOCATIONCHANGE, EVENT_OBJECT_LOCATIONCHANGE, pid)
				{
					self.follow.push((pid, h));
				}
			}
		}

		fn unhook_cover(&mut self) {
			for h in self.hooks.drain(..) {
				unhook(h);
			}
			for (_, h) in self.follow.drain(..) {
				unhook(h);
			}
		}
	}

	impl Drop for Cover {
		fn drop(&mut self) {
			self.unhook_cover();
			for h in self.always.drain(..) {
				unhook(h);
			}
		}
	}

	fn hwnd_of(window: &Window) -> Option<HWND> {
		use raw_window_handle::{HasWindowHandle, RawWindowHandle};
		match window.window_handle().ok()?.as_raw() {
			RawWindowHandle::Win32(h) => Some(h.hwnd.get() as HWND),
			_ => None,
		}
	}

	fn cloaked(hwnd: HWND) -> bool {
		let mut cloak: u32 = 0;
		// SAFETY: a u32 out value, its size given
		let hr = unsafe { DwmGetWindowAttribute(hwnd, DWMWA_CLOAKED as u32, (&raw mut cloak).cast(), 4) };
		hr >= 0 && cloak != 0
	}

	fn rect(r: RECT) -> Rect {
		Rect { l: r.left, t: r.top, r: r.right, b: r.bottom }
	}

	// The client area on screen: what nobody would see if it were all covered.
	fn client_on_screen(hwnd: HWND) -> Option<Rect> {
		let mut r = RECT { left: 0, top: 0, right: 0, bottom: 0 };
		let mut at = POINT { x: 0, y: 0 };
		// SAFETY: the live window's own handle and plain out values
		let ok = unsafe { GetClientRect(hwnd, &raw mut r) != 0 && ClientToScreen(hwnd, &raw mut at) != 0 };
		ok.then(|| Rect { l: at.x, t: at.y, r: at.x + r.right, b: at.y + r.bottom })
	}

	// Where a window above this one draws, if it's sure to hide what's under
	// it. Visible, not minimized, not cloaked, not another of ours, not
	// layered, click-through, or drawn without a redirection bitmap, since any
	// of those may be seen through. Not a tool window or a popup, whose bounds
	// can be bigger than what shows, and not shaped by a window region. The
	// bounds are the frame as drawn, without the invisible resize border.
	fn opaque(hwnd: HWND, own_pid: u32) -> Option<(Rect, u32)> {
		// SAFETY: every call takes any window handle and fails on a stale one
		unsafe {
			if IsWindowVisible(hwnd) == 0 || IsIconic(hwnd) != 0 {
				return None;
			}
			let mut pid = 0;
			GetWindowThreadProcessId(hwnd, &raw mut pid);
			if pid == own_pid || pid == 0 {
				return None;
			}
			let ex = GetWindowLongW(hwnd, GWL_EXSTYLE) as u32;
			if ex & (WS_EX_LAYERED | WS_EX_TRANSPARENT | WS_EX_NOREDIRECTIONBITMAP | WS_EX_TOOLWINDOW) != 0 {
				return None;
			}
			if GetWindowLongW(hwnd, GWL_STYLE) as u32 & WS_POPUP != 0 {
				return None;
			}
			if cloaked(hwnd) {
				return None;
			}
			let rgn = CreateRectRgn(0, 0, 0, 0);
			let shaped = !rgn.is_null() && GetWindowRgn(hwnd, rgn) != 0;
			if !rgn.is_null() {
				DeleteObject(rgn);
			}
			if shaped {
				return None;
			}
			let mut r = RECT { left: 0, top: 0, right: 0, bottom: 0 };
			let hr = DwmGetWindowAttribute(hwnd, DWMWA_EXTENDED_FRAME_BOUNDS as u32, (&raw mut r).cast(), size_of::<RECT>() as u32);
			(hr >= 0).then(|| (rect(r), pid))
		}
	}

	struct Walk {
		me: HWND,
		target: Rect,
		own_pid: u32,
		above: Vec<Rect>,
		pids: Vec<u32>,
		found: bool,
	}

	unsafe extern "system" fn each(hwnd: HWND, lp: LPARAM) -> BOOL {
		// SAFETY: `look` passes its own Walk and outlives the enumeration
		let walk = unsafe { &mut *(lp as *mut Walk) };
		if hwnd == walk.me {
			walk.found = true;
			return 0;
		}
		if let Some((r, pid)) = opaque(hwnd, walk.own_pid)
			&& r.overlaps(walk.target)
		{
			walk.above.push(r);
			if !walk.pids.contains(&pid) {
				walk.pids.push(pid);
			}
		}
		1
	}

	// Out of sight whatever is above it. Virtual desktops cloak a window, and third-party ones hide it or park it off every monitor. A lock, a disconnected remote session, or another desktop object, as Sysinternals Desktops makes, leave nothing of it on the screen.
	fn away(me: HWND) -> Option<&'static str> {
		if cloaked(me) {
			return Some("cloaked, as on another virtual desktop");
		}
		// SAFETY: the live window's own handle
		if unsafe { IsWindowVisible(me) } == 0 {
			return Some("hidden, as a desktop manager does on another desktop");
		}
		if let Some(at) = client_on_screen(me) {
			let r = RECT { left: at.l, top: at.t, right: at.r, bottom: at.b };
			// SAFETY: a plain rectangle
			if unsafe { MonitorFromRect(&raw const r, MONITOR_DEFAULTTONULL) }.is_null() {
				return Some("off every monitor, as a desktop manager parks it");
			}
		}
		if let Some(why) = session_away() {
			return Some(why);
		}
		if !on_input_desktop() {
			return Some("another desktop object has the screen");
		}
		None
	}

	fn session_away() -> Option<&'static str> {
		let mut buf: *mut u16 = std::ptr::null_mut();
		let mut len = 0u32;
		// SAFETY: plain out values; the buffer is the system's, read only if it's a whole WTSINFOEXW, and freed with its own call
		unsafe {
			if WTSQuerySessionInformationW(WTS_CURRENT_SERVER_HANDLE, WTS_CURRENT_SESSION, WTSSessionInfoEx, &raw mut buf, &raw mut len) == 0 || buf.is_null() {
				return None;
			}
			let info = (len as usize >= size_of::<WTSINFOEXW>()).then(|| buf.cast::<WTSINFOEXW>().read_unaligned());
			WTSFreeMemory(buf.cast());
			let level = info.filter(|i| i.Level == 1)?.Data.WTSInfoExLevel1;
			if level.SessionState != WTSActive {
				Some("the session is disconnected")
			} else if level.SessionFlags == WTS_SESSIONSTATE_LOCK as i32 {
				Some("the session is locked")
			} else {
				None
			}
		}
	}

	// False only when the desktop object taking input is known and isn't this thread's. One that can't be opened, such as the secure desktop, is left to the session check.
	fn on_input_desktop() -> bool {
		fn name(desk: HDESK) -> Option<Vec<u16>> {
			let mut buf = [0u16; 256];
			let mut needed = 0u32;
			// SAFETY: a desktop handle and a buffer whose size is given
			let ok = unsafe { GetUserObjectInformationW(desk, UOI_NAME, buf.as_mut_ptr().cast(), size_of_val(&buf) as u32, &raw mut needed) } != 0;
			ok.then(|| buf.iter().copied().take_while(|&c| c != 0).collect())
		}
		// SAFETY: plain calls; the thread's desktop isn't closed, the opened one is
		unsafe {
			let input = OpenInputDesktop(0, 0, DESKTOP_READOBJECTS);
			if input.is_null() {
				return true;
			}
			let mine = GetThreadDesktop(GetCurrentThreadId());
			let same = match (name(input), name(mine)) {
				(Some(a), Some(b)) => a == b,
				_ => true,
			};
			CloseDesktop(input);
			same
		}
	}

	// Covered, and the processes whose windows cover it. Away with nothing to follow: coming back raises an event of its own.
	fn look(me: HWND) -> (Option<&'static str>, Vec<u32>) {
		if let Some(why) = away(me) {
			return (Some(why), Vec::new());
		}
		let Some(target) = client_on_screen(me) else {
			return (None, Vec::new());
		};
		// SAFETY: plain call
		let own_pid = unsafe { GetCurrentProcessId() };
		let mut walk = Walk { me, target, own_pid, above: Vec::new(), pids: Vec::new(), found: false };
		// SAFETY: `each` reads the Walk only during this call. Top-level windows
		// come from the top of the z-order down, and it stops at this one.
		unsafe { EnumWindows(Some(each), &raw mut walk as LPARAM) };
		if !walk.found {
			return (None, Vec::new());
		}
		if all_under(target, walk.above.iter().copied()) { (Some("covered by other windows"), walk.pids) } else { (None, Vec::new()) }
	}
}

#[cfg(test)]
mod tests {
	use super::{Rect, all_under};

	fn r(l: i32, t: i32, r: i32, b: i32) -> Rect {
		Rect { l, t, r, b }
	}

	// The idlebehind layout and its near misses.
	// Test ID: dfsm7
	#[test]
	fn a_window_counts_as_covered_only_with_none_of_it_left() {
		let me = r(100, 100, 500, 400);
		assert!(!all_under(me, []), "nothing above");
		assert!(all_under(me, [r(0, 0, 800, 600)]), "one window over all of it");
		assert!(all_under(me, [r(100, 100, 500, 400)]), "exactly its size");
		// the idlebehind case: all but a strip on the left
		assert!(!all_under(me, [r(110, 0, 800, 600)]), "a strip left showing");
		assert!(all_under(me, [r(110, 0, 800, 600), r(0, 0, 120, 600)]), "the strip covered by a second one");
		// 4 quarters, one short by a pixel
		let quarters = [r(0, 0, 300, 250), r(300, 0, 600, 250), r(0, 250, 300, 500), r(300, 250, 600, 500)];
		assert!(all_under(me, quarters));
		let short = [r(0, 0, 300, 250), r(300, 0, 600, 250), r(0, 250, 300, 500), r(301, 250, 600, 500)];
		assert!(!all_under(me, short), "a one-pixel gap");
		// a hole in the middle, framed by 4 windows
		let frame = [r(0, 0, 600, 200), r(0, 300, 600, 500), r(0, 0, 250, 500), r(350, 0, 600, 500)];
		assert!(!all_under(me, frame), "a hole in the middle");
		assert!(!all_under(r(0, 0, 0, 0), [r(0, 0, 10, 10)]), "no area is the minimized check's");
		assert!(!all_under(me, [r(600, 600, 700, 700), r(0, 0, 50, 50)]), "windows elsewhere");
	}

	fn seen() -> super::Seen {
		super::Seen { viewable: true, minimized: false, desktop: Some(0), current: Some(0), keeps_mapped: false, client: r(100, 100, 500, 400), screen: r(0, 0, 1920, 1080), overlays: Vec::new() }
	}

	// Each way an X11 window can be out of sight, as xfwm4, Compiz, KWin and the lockers leave it.
	// Test ID: dgc2s
	#[test]
	fn an_x11_window_is_unseen_each_way_a_desktop_can_hide_it() {
		use super::{ALL_DESKTOPS, unseen};
		assert_eq!(unseen(&seen()), None);
		assert!(unseen(&super::Seen { viewable: false, ..seen() }).is_some(), "unmapped, as xfwm4 leaves another desktop's windows");
		assert!(unseen(&super::Seen { minimized: true, ..seen() }).is_some(), "minimized but still mapped, as KWin keeps them for thumbnails");
		assert!(unseen(&super::Seen { desktop: Some(1), keeps_mapped: true, ..seen() }).is_some(), "mapped on another desktop");
		assert_eq!(unseen(&super::Seen { desktop: Some(ALL_DESKTOPS), keeps_mapped: true, ..seen() }), None, "on every desktop");
		assert_eq!(unseen(&super::Seen { desktop: None, current: None, keeps_mapped: true, ..seen() }), None, "no desktops known");
		assert!(unseen(&super::Seen { client: r(2000, 100, 2400, 400), ..seen() }).is_some(), "off the screen, as on another Compiz viewport");
		// a locker draws one window per monitor
		let monitors = vec![r(0, 0, 960, 1080), r(960, 0, 1920, 1080)];
		assert!(unseen(&super::Seen { client: r(800, 100, 1200, 400), overlays: monitors, ..seen() }).is_some(), "under a locker on 2 monitors");
	}

	// What must never count as hidden, since a window wrongly taken as hidden stops drawing while someone reads it.
	// Test ID: dgc2t
	#[test]
	fn an_x11_window_with_any_of_it_showing_is_seen() {
		use super::unseen;
		assert_eq!(unseen(&super::Seen { overlays: vec![r(0, 0, 400, 1080)], ..seen() }), None, "an override-redirect window over part of it");
		assert_eq!(unseen(&super::Seen { client: r(1800, 100, 2200, 400), ..seen() }), None, "partly off the screen");
		// the part off the screen can't be seen, so a locker over the screen covers it
		assert!(unseen(&super::Seen { client: r(1800, 100, 2200, 400), overlays: vec![r(0, 0, 1920, 1080)], ..seen() }).is_some());
	}

	// A workspace per monitor, as i3, awesome, bspwm, herbstluftwm, qtile and xmonad keep them: the focused monitor's is the current desktop, and the other monitor's windows stay mapped.
	// Test ID: dgdey
	#[test]
	fn an_x11_window_on_another_monitors_workspace_is_seen() {
		use super::unseen;
		assert_eq!(unseen(&super::Seen { desktop: Some(1), ..seen() }), None, "mapped and on the screen, its workspace not the current one");
		assert!(unseen(&super::Seen { desktop: Some(1), viewable: false, ..seen() }).is_some(), "a workspace no monitor shows is unmapped");
		assert!(unseen(&super::Seen { desktop: Some(1), client: r(2000, 100, 2400, 400), ..seen() }).is_some(), "off the screen still counts");
	}

	// An override-redirect window counts as covering only when nothing under it can show through.
	// Test ID: dgdez
	#[test]
	fn an_x11_overlay_that_might_be_seen_through_never_covers() {
		use super::hides_under;
		assert!(hides_under(true, 24, false, None), "a locker's plain window");
		assert!(hides_under(true, 24, false, Some(u32::MAX)), "fully opaque");
		assert!(!hides_under(false, 0, false, None), "InputOnly, as a keyboard and mouse sharing tool maps over the screen");
		assert!(!hides_under(true, 32, false, None), "an alpha channel");
		assert!(!hides_under(true, 24, true, None), "shaped");
		assert!(!hides_under(true, 24, false, Some(0x8000_0000)), "half opaque");
	}

	// Thin slivers each leave pieces either side, and past the cap the answer
	// is shown, even though the last window would cover it all.
	// Test ID: dfsm8
	#[test]
	fn a_window_cut_into_too_many_pieces_counts_as_shown() {
		let me = r(0, 0, 2000, 2000);
		let slivers = (0..1000).map(|i| r(2 * i, 2 * i, 2 * i + 1, 2 * i + 1));
		assert!(!all_under(me, slivers.chain([r(0, 0, 2000, 2000)])));
	}
}
