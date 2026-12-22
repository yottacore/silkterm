// SPDX-License-Identifier: GPL-2.0-or-later
// Copyright © 2026 Jim Collier [ID: 2უNაɘ«҂թȹɤξπ๙¿ձϖ]

//! Pop-out dialog windows (About / Settings) as real child OS windows, so a
//! dialog larger than the main window is still fully visible (the in-surface
//! overlay was clipped by the main window). Each dialog owns its surface + text
//! context and is sized to its content (non-resizable).
use std::borrow::Cow;
use std::collections::HashMap;
use std::sync::Arc;

use glyphon::{Attrs, Color as GColor, Shaping, TextArea, TextBounds};
use winit::event_loop::ActiveEventLoop;
use winit::keyboard::ModifiersState;
use winit::raw_window_handle::RawWindowHandle;
use winit::window::{Window, WindowId};

use crate::config;
use crate::find::Query;
use crate::find_ui::FindUi;
use crate::gfx::{FRAME_RETRY_FIRST, FRAME_RETRY_MAX, Gfx, RectInstance, RectRenderer, Retry};
use crate::pane::Rect;
use crate::settings_ui::{Action, EditCmd, Marks, SettingsDialog, View, quad};
use crate::text::{TextCtx, ui_attrs};

// A laid-out line of static dialog text (window-relative coords).
struct Line {
	text: String,
	x: f32,
	y: f32,
	color: [u8; 3],
	bold: bool,
	scale: f32,
	band: Option<Rect>, // a button's caption centers its capitals in the button
}

// A clickable region in the About box. `button` links draw a filled box behind
// their label (the Support button); plain links are colored text. A link with a
// `tooltip` shows it as a flyover while the pointer is over it, so the Support
// button can show the URL it opens without putting it in the label.
struct AboutLink {
	rect: Rect,
	// None closes the window, which is a notice's OK
	url: Option<String>,
	tooltip: Option<String>,
	button: bool,
	// what it is in the tmux question, which answers in place of a url
	pick: Option<AskPart>,
}

enum Content {
	// the About box, or a notice laid out the same way
	About {
		lines: Vec<Line>,
		links: Vec<AboutLink>,
		// what the lines were made from, so a scale change can make them again
		source: AboutSource,
	},
	Settings(SettingsDialog),
	Find(FindUi),
}

// Neither box can be resized and both are laid out once at open, so a change of
// display scale has to run the layout again from scratch.
enum AboutSource {
	About(Box<wgpu::AdapterInfo>),
	// Windows says a notice with MessageBoxW, so it has no dialog window of its own
	#[cfg(not(target_os = "windows"))]
	Notice(Vec<String>),
	// Windows has no tmux, so nothing there ever asks
	#[cfg(not(target_os = "windows"))]
	Ask(Ask),
}

impl AboutSource {
	fn is_notice(&self) -> bool {
		match self {
			AboutSource::About(_) => false,
			#[cfg(not(target_os = "windows"))]
			AboutSource::Notice(_) => true,
			#[cfg(not(target_os = "windows"))]
			AboutSource::Ask(_) => false,
		}
	}

	fn ask(&self) -> Option<&Ask> {
		match self {
			#[cfg(not(target_os = "windows"))]
			AboutSource::Ask(ask) => Some(ask),
			_ => None,
		}
	}

	fn ask_mut(&mut self) -> Option<&mut Ask> {
		match self {
			#[cfg(not(target_os = "windows"))]
			AboutSource::Ask(ask) => Some(ask),
			_ => None,
		}
	}
}

/// What closing a pane in tmux asks (app/closing.rs): its paragraphs, the
/// "Don't ask me next time" box, and which part the keyboard is on.
#[derive(Debug)]
#[cfg_attr(target_os = "windows", allow(dead_code, reason = "Windows has no tmux to ask about"))]
struct Ask {
	paras: Vec<String>,
	remember: bool,
	focus: AskPart,
}

// The parts of the question, in Tab order. Detach is the default button.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum AskPart {
	Remember,
	Cancel,
	End,
	Detach,
}

const ASK_WALK: [AskPart; 4] = [AskPart::Remember, AskPart::Cancel, AskPart::End, AskPart::Detach];

impl Ask {
	// Tab and Shift+Tab, round the end
	fn step(&mut self, back: bool) {
		let at = ASK_WALK.iter().position(|p| *p == self.focus).unwrap_or(0);
		let n = ASK_WALK.len();
		self.focus = ASK_WALK[if back { (at + n - 1) % n } else { (at + 1) % n }];
	}

	// A click, or Space on the part with the focus. The box only changes
	// state; each button answers.
	fn press(&mut self, part: AskPart) -> Option<DialogAction> {
		self.focus = part;
		let remember = self.remember;
		match part {
			AskPart::Remember => {
				self.remember = !self.remember;
				None
			}
			AskPart::Cancel => Some(DialogAction::Close),
			AskPart::End => Some(DialogAction::Tmux { end: true, remember }),
			AskPart::Detach => Some(DialogAction::Tmux { end: false, remember }),
		}
	}

	// Enter is the default button, unless the keyboard is on another one.
	fn enter(&mut self) -> Option<DialogAction> {
		match self.focus {
			AskPart::Remember => self.press(AskPart::Detach),
			part => self.press(part),
		}
	}
}

#[derive(Debug, PartialEq, Eq)]
pub enum DialogAction {
	OpenUrl(String),
	Apply,         // apply settings, keep the dialog open (live preview)
	ApplyAndClose, // OK
	Close,         // Cancel / Esc / window close
	// the tmux question's Detach or End, and whether to stop asking
	Tmux { end: bool, remember: bool },
	// Find's Previous or Next
	Find { back: bool },
}

pub struct DialogWin {
	// kept for its drop, and ahead of the window so it goes first
	_modal: ModalHint,
	pub window: Arc<Window>,
	gfx: Gfx,
	text: TextCtx,
	rects: RectRenderer,
	content: Content,
	mouse: (f32, f32),
	// field-edit animation (view scroll / caret ease / blink): frame timing and
	// the wake cadence the app loop should keep while something animates
	last_frame: std::time::Instant,
	anim_wake: Option<u64>,
	/// a frame the surface refused, drawn again on this (read by the app loop)
	pub refused: Retry,
	// what the pointer is resting on, and since when: flyover help waits the same
	// DELAY here as it does in the tab strip and the menus
	tip: crate::tip::Dwell<Rect>,
	// the tip the last frame drew, so a dwell that ripens between frames is due one
	tip_drawn: Option<Rect>,
	// no tips while the window is in the background
	focus: crate::tip::Focus,
	shaped: ShapedText,
	// the last frame's lists, emptied, for the next frame to fill
	kept: Scene,
	// the terminal window this dialog belongs to, so we can restack it beneath
	// us when we're activated (see raise_parent).
	parent: Option<RawWindowHandle>,
	// the size of the terminal's monitor when this opened, logical pixels
	parent_monitor: Option<(f32, f32)>,
	// a resize snap has been asked for and not yet seen: see snap_to_natural
	snapped: bool,
	// what the screen leaves this window, physical pixels. The snap may not pull
	// it back past this. Unbounded for About, which can't be resized.
	caps: (f32, f32),
	// The held keys, as this window last reported them. They go with the
	// window: a closing macOS window never hears its keys let go, and one
	// that gains the focus is told nothing until a key changes.
	mods: ModifiersState,
}

impl std::fmt::Debug for DialogWin {
	fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
		f.debug_struct("DialogWin").field("window", &self.window.id()).finish_non_exhaustive()
	}
}

/// The window a dialog belongs to. On Wayland the tie goes on its
/// `xdg_toplevel`, which the raw handle doesn't have.
#[derive(Debug, Clone, Copy)]
pub struct Parent {
	handle: RawWindowHandle,
	// Logical pixels, by the window's own scale, since a Wayland output reports
	// a whole number for a scale of 1.5. None when the window can't say.
	monitor: Option<(f32, f32)>,
	#[cfg(target_os = "linux")]
	toplevel: Option<std::ptr::NonNull<std::ffi::c_void>>,
}

impl Parent {
	pub fn of(window: &Window) -> Option<Self> {
		use winit::raw_window_handle::HasWindowHandle;
		Some(Self {
			handle: window.window_handle().ok()?.as_raw(),
			monitor: monitor_size(window).map(|m| logical_size(m, window.scale_factor())),
			#[cfg(target_os = "linux")]
			toplevel: winit::platform::wayland::WindowExtWayland::xdg_toplevel(window),
		})
	}

	pub fn handle(self) -> RawWindowHandle {
		self.handle
	}
}

// How a dialog's window is made.
#[derive(Clone, Copy)]
struct Shape {
	resizable: bool,
	// blocks the terminal's input while it's up, as every dialog but Find does
	modal: bool,
	at: Option<(i32, i32)>,
}

impl Shape {
	const FIXED: Shape = Shape { resizable: false, modal: true, at: None };
}

impl DialogWin {
	pub fn device(&self) -> &wgpu::Device {
		&self.gfx.device
	}

	pub fn id(&self) -> WindowId {
		self.window.id()
	}

	/// Restack the terminal to sit directly beneath this dialog. Called when the
	/// dialog gains focus, so a window that got in front of the terminal can't
	/// stay wedged between them. The transient hints alone don't force this on
	/// WMs that don't raise a transient's parent with it (Compiz).
	pub fn raise_parent(&self) {
		// SILK_MODALDBG=1 traces the restack and the stack order that results, so a
		// WM where this misbehaves, such as a Compiz profile that ignores the
		// restack, can be diagnosed from the terminal.
		let dbg = std::env::var_os("SILK_MODALDBG").is_some();
		restack_parent_below(&self.window, self.parent.as_ref(), dbg, self.kind());
	}

	fn kind(&self) -> &'static str {
		match &self.content {
			Content::About { source, .. } if source.is_notice() => "Notice",
			Content::About { source, .. } if source.ask().is_some() => "Ask",
			Content::About { .. } => "About",
			Content::Settings(_) => "Settings",
			Content::Find(_) => "Find",
		}
	}

	fn make(el: &ActiveEventLoop, title: String, w: f32, h: f32, kind: Shape, parent: Option<Parent>, warm: Option<&crate::gfx::DialogGpu>) -> anyhow::Result<(ModalHint, Arc<Window>, Gfx, TextCtx, RectRenderer)> {
		let handle = parent.map(Parent::handle);
		#[allow(unused_mut, reason = "reassigned on linux, windows, and macos below")]
		let mut attrs = Window::default_attributes().with_title(title).with_window_icon(crate::app::load_icon()).with_resizable(kind.resizable).with_inner_size(winit::dpi::PhysicalSize::new(w.ceil().max(1.0) as u32, h.ceil().max(1.0) as u32));
		// Tie the dialog to the terminal window so the WM keeps it above its
		// parent and groups them. Windows needs an owned popup rather than winit's
		// parent_window, which makes a WS_CHILD window there: embedded in the
		// terminal's client area, clipped to it, and never given keyboard focus.
		// An owned popup floats above the owner, takes focus, and stays off the
		// taskbar. On macOS parent_window is what's wanted. On X11 it means X
		// reparenting, an embedded child the WM doesn't manage, so WM_TRANSIENT_FOR
		// is set after creation instead (below). Wayland has no parent in winit,
		// so xdg_toplevel.set_parent goes on the raw toplevel, also below.
		#[cfg(target_os = "windows")]
		if let Some(RawWindowHandle::Win32(h)) = handle {
			use winit::platform::windows::WindowAttributesExtWindows;
			attrs = attrs.with_owner_window(h.hwnd.get());
		}
		#[cfg(target_os = "macos")]
		if handle.is_some() {
			// SAFETY: the handle comes from the live main window on this same thread.
			attrs = unsafe { attrs.with_parent_window(handle) };
		}
		// X11: create unmapped so WM_TRANSIENT_FOR and the modal and dialog hints are
		// set before the WM maps the window and fixes its stacking group. Compiz and
		// others read a property written after the map too late, which is why
		// selecting the dialog again raised it alone and left the parent buried. The
		// caller shows the window after the final resize (see new_about /
		// new_settings). Windows: an owned popup gets no auto-placement and appears at
		// the screen origin, so it's created hidden, centered over the terminal, drawn
		// once, then shown by the caller. Otherwise it flashes at (0,0) and jumps.
		#[cfg(any(target_os = "linux", target_os = "windows"))]
		{
			attrs = attrs.with_visible(false);
		}
		// X11 window managers place a window themselves unless it's made with one
		if let Some((x, y)) = kind.at {
			attrs = attrs.with_position(winit::dpi::PhysicalPosition::new(x, y));
		}
		let window = Arc::new(el.create_window(attrs)?);
		set_transient_for(&window, handle.as_ref(), kind.modal);
		#[cfg(target_os = "linux")]
		let modal = set_toplevel_parent(&window, parent, kind.modal);
		#[cfg(not(target_os = "linux"))]
		let modal = ModalHint::default();
		// PRIMARY (no GL): the main window may hold a glutin GL/EGL context, and a
		// second wgpu GL instance would panic in EGL teardown. Dialogs are opaque,
		// so Vulkan/Metal/DX12 is all they need. The warm context (see DialogGpu)
		// has already paid for the instance/adapter/device; without it, or if its
		// adapter can't present here, build one the slow way.
		let warmed = warm.and_then(|gpu| Gfx::with_dialog_gpu(window.clone(), gpu));
		let mut gfx = match warmed {
			Some(gfx) => gfx,
			None => Gfx::with_backends(window.clone(), wgpu::Backends::PRIMARY, crate::gfx::wanted())?,
		};
		// adopt the size winit gave us
		let size = window.inner_size();
		gfx.resize(size.width, size.height);
		let scale = config::display_scale(window.scale_factor());
		let text = TextCtx::new(&gfx.device, &gfx.queue, gfx.format, &gfx.loss, scale);
		let rects = RectRenderer::new(&gfx.device, gfx.format);
		Ok((modal, window, gfx, text, rects))
	}

	pub fn new_about(el: &ActiveEventLoop, adapter: &wgpu::AdapterInfo, parent: Option<Parent>, warm: Option<&crate::gfx::DialogGpu>) -> anyhow::Result<Self> {
		// provisional window so we have a TextCtx to measure with
		let (modal, window, mut gfx, mut text, rects) = Self::make(el, format!("About {}", config::APP_NAME), 560.0, 360.0, Shape::FIXED, parent, warm)?;
		let (lines, links, size) = layout_about(&mut text, adapter);
		fit_window(&window, &mut gfx, size);
		// mapped last, at the final size, with the transient hints already in place
		#[cfg(target_os = "linux")]
		window.set_visible(true);
		let content = Content::About { lines, links, source: AboutSource::About(Box::new(adapter.clone())) };
		Ok(Self::assemble((modal, window, gfx, text, rects), content, parent, (f32::MAX, f32::MAX)))
	}

	/// A message and an OK button, standing in for the system's message box on a
	/// platform that has none SilkTerm can count on.
	#[cfg(not(target_os = "windows"))]
	pub fn new_notice(el: &ActiveEventLoop, title: String, paras: &[String], parent: Option<Parent>, warm: Option<&crate::gfx::DialogGpu>) -> anyhow::Result<Self> {
		let (modal, window, mut gfx, mut text, rects) = Self::make(el, title, 480.0, 200.0, Shape::FIXED, parent, warm)?;
		let (lines, links, size) = layout_notice(&mut text, paras);
		fit_window(&window, &mut gfx, size);
		#[cfg(target_os = "linux")]
		window.set_visible(true);
		let content = Content::About { lines, links, source: AboutSource::Notice(paras.to_vec()) };
		Ok(Self::assemble((modal, window, gfx, text, rects), content, parent, (f32::MAX, f32::MAX)))
	}

	/// The question closing a tab, pane, or window with a pane in tmux asks:
	/// detach from the sessions, end them, or don't close.
	#[cfg(not(target_os = "windows"))]
	pub fn new_ask(el: &ActiveEventLoop, title: String, paras: &[String], parent: Option<Parent>, warm: Option<&crate::gfx::DialogGpu>) -> anyhow::Result<Self> {
		let (modal, window, mut gfx, mut text, rects) = Self::make(el, title, 480.0, 200.0, Shape::FIXED, parent, warm)?;
		let ask = Ask { paras: paras.to_vec(), remember: false, focus: AskPart::Detach };
		let (lines, links, size) = layout_ask(&mut text, &ask);
		fit_window(&window, &mut gfx, size);
		#[cfg(target_os = "linux")]
		window.set_visible(true);
		let content = Content::About { lines, links, source: AboutSource::Ask(ask) };
		Ok(Self::assemble((modal, window, gfx, text, rects), content, parent, (f32::MAX, f32::MAX)))
	}

	/// `resume` is the view a recently closed Settings window was left on (see
	/// `App::settings_view`); None opens at the top of the first tab. `sized` is a
	/// size the user dragged it to earlier this session, which outlives the view
	/// and is never written anywhere.
	pub fn new_settings(el: &ActiveEventLoop, parent: Option<Parent>, resume: Option<View>, sized: Option<(f32, f32)>, warm: Option<&crate::gfx::DialogGpu>, base: config::Settings) -> anyhow::Result<Self> {
		// provisional window first: sizing needs a TextCtx to measure labels in
		// the real UI font (same pattern as About)
		let (modal, window, mut gfx, mut text, rects) = Self::make(el, "Settings".into(), 560.0, 800.0, Shape { resizable: true, ..Shape::FIXED }, parent, warm)?;
		let scale = config::display_scale(window.scale_factor());
		let chrome = crate::settings_ui::chrome_widths(&mut text, scale);
		// Cap the window to the part of the screen it can occupy, which is the
		// monitor minus the taskbar and the frame the WM puts round it, and to
		// about 1010 DIP tall. A tab that doesn't fit scrolls instead of pushing the
		// footer buttons off the bottom. SettingsDialog divides these by the scale
		// factor on the way in, so every figure here is physical.
		let (max_w, max_h) = Self::settings_caps(&window, parent.map(Parent::handle), parent.and_then(|p| p.monitor), false, scale);
		// laid out at the origin
		let mut dialog = SettingsDialog::new(0.0, 0.0, text.ui_line_h, chrome, max_w, max_h, scale);
		dialog.start_from(base);
		dialog.set_tmux_found(crate::tmux::program().is_some());
		if let Some(view) = resume {
			dialog.restore(view);
		}
		let (min_w, min_h) = dialog.min_size();
		window.set_min_inner_size(Some(winit::dpi::PhysicalSize::new(min_w.ceil() as u32, min_h.ceil() as u32)));
		// The size the user last dragged it to wins over the natural one, but it
		// still has to fit the screen this window came up on. It was kept in DIP,
		// so a reopen at another scale is the same apparent size.
		let (w, h) = match sized {
			Some((sw, sh)) => ((sw * scale).clamp(min_w, max_w.max(min_w)), (sh * scale).clamp(min_h, max_h.max(min_h))),
			None => dialog.size(),
		};
		dialog.set_size(w, h);
		let requested_size = winit::dpi::PhysicalSize::new(w.ceil() as u32, h.ceil() as u32);
		if let Some(applied) = crate::app::request_size(&window, requested_size) {
			gfx.resize(applied.width, applied.height);
			dialog.set_size(applied.width as f32, applied.height as f32);
		}
		// mapped last, at the final size, with the transient hints already in place
		#[cfg(target_os = "linux")]
		window.set_visible(true);
		Ok(Self::assemble((modal, window, gfx, text, rects), Content::Settings(dialog), parent, (max_w, max_h)))
	}

	/// Find, which leaves the terminal usable. `place` turns its size into
	/// where it goes, or None where that's the desktop's to say.
	pub fn new_find(el: &ActiveEventLoop, query: &Query, place: impl Fn((u32, u32)) -> Option<(i32, i32)>, parent: Option<Parent>, warm: Option<&crate::gfx::DialogGpu>) -> anyhow::Result<Self> {
		let shape = Shape { modal: false, at: place((480, 280)), ..Shape::FIXED };
		let (modal, window, mut gfx, mut text, rects) = Self::make(el, "Find".into(), 480.0, 280.0, shape, parent, warm)?;
		let find = FindUi::new(&mut text, query);
		fit_window(&window, &mut gfx, find.size());
		// again at the size it came to
		if let Some((x, y)) = place((find.size().0.ceil() as u32, find.size().1.ceil() as u32)) {
			window.set_outer_position(winit::dpi::PhysicalPosition::new(x, y));
		}
		#[cfg(target_os = "linux")]
		window.set_visible(true);
		Ok(Self::assemble((modal, window, gfx, text, rects), Content::Find(find), parent, (f32::MAX, f32::MAX)))
	}

	pub fn find(&mut self) -> Option<&mut FindUi> {
		match &mut self.content {
			Content::Find(find) => Some(find),
			_ => None,
		}
	}

	/// A key in Find, which doesn't use any of the other dialogs' keys.
	pub fn find_key(&mut self, key: &winit::keyboard::Key, clip: Option<&mut crate::clipboard::Clipboard>) -> Option<DialogAction> {
		match &mut self.content {
			Content::Find(find) => find.key(key, self.mods, clip, &mut self.text),
			_ => None,
		}
	}

	// The state every dialog starts with, given its window and its content.
	fn assemble((modal, window, gfx, text, rects): (ModalHint, Arc<Window>, Gfx, TextCtx, RectRenderer), content: Content, parent: Option<Parent>, caps: (f32, f32)) -> Self {
		Self { _modal: modal, window, gfx, text, rects, content, mouse: (0.0, 0.0), last_frame: std::time::Instant::now(), anim_wake: None, refused: Retry::default(), tip: crate::tip::Dwell::default(), tip_drawn: None, focus: crate::tip::Focus::default(), shaped: ShapedText::default(), kept: Scene::default(), parent: parent.map(Parent::handle), parent_monitor: parent.and_then(|p| p.monitor), snapped: false, caps, mods: ModifiersState::empty() }
	}

	/// (orig, edited) for the app to apply, if this is Settings, and the baseline
	/// the file still has when an earlier Apply couldn't write it.
	pub fn settings_values(&self) -> Option<(config::Settings, config::Settings, Option<config::Settings>)> {
		match &self.content {
			Content::Settings(dialog) => Some((dialog.orig().clone(), dialog.edited().clone(), dialog.unsaved().cloned())),
			Content::About { .. } | Content::Find(_) => None,
		}
	}

	/// Another window saved the settings file (`SettingsDialog::follow_file`).
	pub fn follow_file(&mut self, base: config::Settings) {
		if let Content::Settings(dialog) = &mut self.content {
			dialog.follow_file(base);
		}
	}

	/// Whether an Apply has to read the file back, since another window saved
	/// while this one had changes.
	pub fn take_behind(&mut self) -> bool {
		match &mut self.content {
			Content::Settings(dialog) => dialog.take_behind(),
			Content::About { .. } | Content::Find(_) => false,
		}
	}

	/// A background shell scan arrived while this dialog was open. Fold it into the
	/// settings both copies have: the edited one so the user sees what turned up,
	/// and the baseline so the fold doesn't read as an edit they made.
	pub fn fold_shells(&mut self, found: &[crate::shells::Found]) {
		if let Content::Settings(dialog) = &mut self.content {
			dialog.fold_shells(found);
		}
	}

	/// Settings follows the main window's monitor and its last size, which the
	/// automatic Columns and Rows show. True when that changed what it shows.
	pub fn follow_window(&mut self, monitor: Option<&str>, live: &config::Settings) -> bool {
		match &mut self.content {
			Content::Settings(dialog) => dialog.follow_window(monitor, live),
			Content::About { .. } | Content::Find(_) => false,
		}
	}

	/// The tab + scroll this dialog is sitting on, for a later reopen to resume.
	pub fn settings_view(&self) -> Option<View> {
		match &self.content {
			Content::Settings(dialog) => Some(dialog.view()),
			Content::About { .. } | Content::Find(_) => None,
		}
	}

	/// The size it is sitting at, in DIP. Kept for the rest of the session so a
	/// reopen comes back the size it was dragged to, and on a monitor at another
	/// scale, the same apparent size rather than the same count of pixels.
	pub fn settings_size(&self) -> Option<(f32, f32)> {
		match &self.content {
			Content::Settings(_) => {
				let size = self.window.inner_size();
				let scale = crate::settings_ui::sane_scale(config::display_scale(self.window.scale_factor()));
				Some((size.width as f32 / scale, size.height as f32 / scale))
			}
			Content::About { .. } | Content::Find(_) => None,
		}
	}

	/// After an Apply, reset the settings baseline to the applied values so a later
	/// Apply diffs against the live state (see `SettingsDialog::commit_baseline`).
	pub fn commit_baseline(&mut self, unsaved: Option<config::Settings>) {
		if let Content::Settings(dialog) = &mut self.content {
			dialog.commit_baseline(unsaved);
		}
	}

	/// Config keys the user hit "revert to default" on since the last Apply; the
	/// app comments them out in config.shcl (`config::revert_keys`).
	pub fn take_reverted(&mut self) -> Vec<&'static str> {
		match &mut self.content {
			Content::Settings(dialog) => dialog.take_reverted(),
			Content::About { .. } | Content::Find(_) => Vec::new(),
		}
	}

	/// True when the move changed what the window shows, so it needs a frame.
	pub fn set_cursor(&mut self, x: f32, y: f32) -> bool {
		let from = std::mem::replace(&mut self.mouse, (x, y));
		if crate::input::pointer_went(from, (x, y)) {
			self.focus = self.focus.moved();
		}
		pointer_moved(&mut self.content, &mut self.text, &mut self.tip, self.focus.tips(), from, (x, y))
	}

	/// The window gained or lost the focus. True when a tip it had up has to go.
	pub fn set_focus(&mut self, focused: bool) -> bool {
		self.focus = self.focus.changed(focused);
		if self.focus.tips() {
			return false;
		}
		self.tip.point_at(None);
		self.tip_drawn.is_some()
	}

	pub fn mouse_down(&mut self, clip: Option<&mut crate::clipboard::Clipboard>) -> Option<DialogAction> {
		let (mx, my) = self.mouse;
		match &mut self.content {
			Content::About { links, source, .. } => {
				let link = links.iter().find(|link| link.rect.contains(mx, my))?;
				if let Some(part) = link.pick {
					return source.ask_mut().and_then(|ask| ask.press(part));
				}
				Some(link.url.clone().map_or(DialogAction::Close, DialogAction::OpenUrl))
			}
			Content::Settings(dialog) => {
				let (w, h) = dialog.size();
				// ignore clicks outside the panel (would otherwise Cancel)
				if mx < 0.0 || my < 0.0 || mx > w || my > h {
					return None;
				}
				// disjoint field borrow: measure via the text context (click-to-caret)
				let attrs = ui_attrs();
				let text = &mut self.text;
				let mut measure = |s: &str| text.measure_ui_text(s, &attrs);
				let action = dialog.mouse_down(mx, my, &mut measure);
				if let Action::Edit(cmd) = action {
					edit_cmd(dialog, cmd, clip);
					return None;
				}
				map_action(action)
			}
			Content::Find(find) => find.press((mx, my), self.mods.shift_key(), &mut self.text),
		}
	}

	/// Right mouse button: pop the field context menu (Settings only). `paste_ok`
	/// grays the Paste item when the clipboard is empty.
	pub fn mouse_right(&mut self, paste_ok: bool) {
		let (mx, my) = self.mouse;
		if let Content::Settings(dialog) = &mut self.content {
			let attrs = ui_attrs();
			let text = &mut self.text;
			let mut measure = |s: &str| text.measure_ui_text(s, &attrs);
			dialog.mouse_right(mx, my, paste_ok, &mut measure);
		}
	}

	/// Shift held (from the dialog's own modifier tracking): Shift+F10 opens the
	/// field context menu like the Menu key.
	pub fn shift_held(&self) -> bool {
		match &self.content {
			Content::Settings(dialog) => dialog.shift(),
			Content::About { .. } | Content::Find(_) => false,
		}
	}

	/// Keyboard Menu key: context menu at the caret of the active field edit.
	pub fn menu_key(&mut self, paste_ok: bool) {
		if let Content::Settings(dialog) = &mut self.content {
			let attrs = ui_attrs();
			let text = &mut self.text;
			let mut measure = |s: &str| text.measure_ui_text(s, &attrs);
			dialog.menu_key(paste_ok, &mut measure);
		}
	}

	pub fn mouse_up(&mut self) -> Option<DialogAction> {
		let (mx, my) = self.mouse;
		match &mut self.content {
			Content::Settings(dialog) => map_action(dialog.mouse_up(mx, my)),
			Content::Find(find) => {
				find.release();
				None
			}
			Content::About { .. } => None,
		}
	}

	/// wheel scroll for an overflowing settings tab (positive dy = scroll up)
	pub fn wheel(&mut self, dx_px: f32, dy_px: f32) {
		if let Content::Settings(dialog) = &mut self.content {
			dialog.wheel(dx_px, dy_px);
		}
	}

	/// Modifier state (from `ModifiersChanged`), already read for the platform:
	/// Alt underlines button accelerators; Shift and the shortcut key steer
	/// Tab-key focus and tab switching.
	pub fn set_keys(&mut self, keys: crate::input::EditKeys) {
		if let Content::Settings(dialog) = &mut self.content {
			dialog.set_keys(keys);
		}
	}

	pub fn set_mods(&mut self, mods: ModifiersState) {
		self.mods = mods;
	}

	pub fn mods(&self) -> ModifiersState {
		self.mods
	}

	/// A press while a Keys row waits for its new chord, which takes every key
	/// until it has one. False when nothing is waiting.
	pub fn capture_key(&mut self, key: &winit::keyboard::Key) -> bool {
		match &mut self.content {
			Content::Settings(dialog) => dialog.capture_key(key, self.mods),
			Content::About { .. } | Content::Find(_) => false,
		}
	}

	/// Copy or Paste from the macOS menu bar, which takes Command+C and
	/// Command+V before the dialog sees them.
	pub fn menu_edit(&mut self, cmd: EditCmd, clip: Option<&mut crate::clipboard::Clipboard>) {
		match &mut self.content {
			Content::Settings(dialog) => edit_cmd(dialog, cmd, clip),
			Content::Find(find) => {
				if let Some(clip) = clip {
					find.menu_edit(cmd, clip, &mut self.text);
				}
			}
			Content::About { .. } => {}
		}
	}

	/// The tab to the left or right, from the macOS Window menu's tab rows.
	pub fn switch_tab(&mut self, forward: bool) {
		if let Content::Settings(dialog) = &mut self.content {
			dialog.switch_tab(forward);
		}
	}

	/// Tab key: walk control focus (Ctrl = switch tabs, Shift = backwards).
	pub fn key_tab(&mut self) {
		let back = self.mods.shift_key();
		match &mut self.content {
			Content::Settings(dialog) => dialog.key_tab(),
			Content::About { source, .. } => {
				if let Some(ask) = source.ask_mut() {
					ask.step(back);
				}
			}
			// its keys come through find_key
			Content::Find(_) => {}
		}
	}
	/// Ctrl+PageUp / Ctrl+PageDown: cycle tabs (PageDown = next).
	pub fn key_page(&mut self, forward: bool) {
		if let Content::Settings(dialog) = &mut self.content {
			dialog.key_page(forward);
		}
	}
	/// Up / Down: walk control focus.
	pub fn focus_vertical(&mut self, forward: bool) {
		if let Content::Settings(dialog) = &mut self.content {
			dialog.key_vertical(forward);
		}
	}
	/// Left / Right: caret motion (editing) or adjust the focused slider/radio.
	pub fn key_horizontal(&mut self, dir: i32) {
		if let Content::Settings(dialog) = &mut self.content {
			dialog.key_horizontal(dir);
		}
	}
	/// Space: type into an active edit, activate a focused footer button, or
	/// activate the focused control.
	pub fn key_space(&mut self) -> Option<DialogAction> {
		match &mut self.content {
			Content::Settings(dialog) => map_action(dialog.key_space()),
			Content::About { source, .. } => match source.ask_mut() {
				Some(ask) => ask.press(ask.focus),
				// a notice's one button has the focus
				None => source.is_notice().then_some(DialogAction::Close),
			},
			Content::Find(_) => None,
		}
	}

	/// A character key: while Alt is held it's an accelerator (Cancel/Apply/OK);
	/// while the shortcut key (Ctrl, Command on a Mac) is held it's an edit
	/// shortcut (select-all/copy/cut/paste); otherwise it types into the focused
	/// field.
	pub fn key_char(&mut self, ch: char, clip: Option<&mut crate::clipboard::Clipboard>) -> Option<DialogAction> {
		match &mut self.content {
			Content::Settings(dialog) if dialog.alt() => map_action(dialog.alt_key(ch)),
			Content::Settings(dialog) if dialog.ctrl() => {
				let cmd = match ch.to_ascii_lowercase() {
					'a' => EditCmd::SelectAll,
					'c' => EditCmd::Copy,
					'x' => EditCmd::Cut,
					'v' => EditCmd::Paste,
					'f' => {
						dialog.search_focus();
						return None;
					}
					_ => return None,
				};
				edit_cmd(dialog, cmd, clip);
				None
			}
			Content::Settings(dialog) => {
				dialog.char_input(ch);
				None
			}
			Content::About { .. } | Content::Find(_) => None,
		}
	}

	pub fn backspace(&mut self) {
		if let Content::Settings(dialog) = &mut self.content {
			dialog.backspace();
		}
	}

	/// Home / End / Delete / Insert inside a focused settings field (Left/Right go
	/// through `key_horizontal` so they can double as slider/radio adjust when not
	/// editing). Shift+Delete = cut, Ctrl+Insert = copy, Shift+Insert = paste.
	pub fn edit_nav(&mut self, key: winit::keyboard::NamedKey, clip: Option<&mut crate::clipboard::Clipboard>) {
		use winit::keyboard::NamedKey as N;
		let Content::Settings(dialog) = &mut self.content else {
			return;
		};
		match key {
			N::Home => dialog.cursor_home(),
			N::End => dialog.cursor_end(),
			N::Delete if dialog.shift() => {
				if let (Some(clip), Some(text)) = (clip, dialog.selected_text()) {
					clip.set_clipboard(text);
					dialog.delete_selection();
				} else {
					dialog.delete_forward();
				}
			}
			N::Delete => dialog.delete_forward(),
			N::Insert if dialog.shift() => {
				if let Some(text) = clip.and_then(super::clipboard::Clipboard::get_clipboard) {
					dialog.insert_str(&text);
				}
			}
			N::Insert if dialog.ctrl() => {
				if let (Some(clip), Some(text)) = (clip, dialog.selected_text()) {
					clip.set_clipboard(text);
				}
			}
			_ => {}
		}
	}

	pub fn key_escape(&mut self) -> Option<DialogAction> {
		match &mut self.content {
			Content::About { .. } | Content::Find(_) => Some(DialogAction::Close),
			Content::Settings(dialog) => map_action(dialog.key_escape()),
		}
	}

	pub fn key_enter(&mut self, clip: Option<&mut crate::clipboard::Clipboard>) -> Option<DialogAction> {
		match &mut self.content {
			Content::Settings(dialog) => {
				let action = dialog.key_enter();
				if let Action::Edit(cmd) = action {
					edit_cmd(dialog, cmd, clip);
					return None;
				}
				map_action(action)
			}
			Content::About { source, .. } => match source.ask_mut() {
				Some(ask) => ask.enter(),
				None => source.is_notice().then_some(DialogAction::Close),
			},
			Content::Find(_) => None,
		}
	}

	/// When the loop next has to draw this dialog with no input: the next step
	/// of a field edit's animation (view scroll, caret ease, blink), or a resting
	/// pointer's tip coming due.
	pub fn wake_at(&self) -> Option<std::time::Instant> {
		let anim = self.anim_wake.map(|ms| self.last_frame + std::time::Duration::from_millis(ms));
		match (anim, self.tip.wake()) {
			(Some(step), Some(tip)) => Some(step.min(tip)),
			(step, tip) => step.or(tip),
		}
	}

	pub fn owes_frame(&self, now: std::time::Instant) -> bool {
		frame_due(self.wake_at(), &self.tip, self.tip_drawn, now)
	}

	pub fn resize(&mut self, w: u32, h: u32) {
		self.gfx.resize(w, h);
		if let Content::Settings(dialog) = &mut self.content {
			dialog.set_size(w as f32, h as f32);
			self.snap_to_natural(w as f32, h as f32);
		}
		self.window.request_redraw();
	}

	/// DPI/scale changed under an open dialog: dragged to a monitor at another
	/// scale, or the desktop's scaling changed. Only the boundary follows. The text
	/// context rasterizes at the new size and the chrome is measured again, while
	/// every value and unapplied edit stays put.
	pub fn set_scale(&mut self, scale_factor: f64) {
		let scale = config::display_scale(scale_factor);
		let was = self.text.scale;
		if (scale - was).abs() < 1e-4 {
			return;
		}
		self.text = TextCtx::new(&self.gfx.device, &self.gfx.queue, self.gfx.format, &self.gfx.loss, scale);
		match &mut self.content {
			Content::About { .. } => self.rescale_about(),
			Content::Settings(_) => self.rescale_settings(was, scale),
			Content::Find(find) => {
				find.rescale(&mut self.text);
				fit_window(&self.window, &mut self.gfx, find.size());
			}
		}
		self.window.request_redraw();
	}

	// About and the notice have no layout of their own to adjust, so they are
	// laid out again from what they were built from and the window asked for the
	// size that comes back. Neither can be resized, so there is nothing else to
	// keep in step.
	fn rescale_about(&mut self) {
		let Content::About { source, .. } = &self.content else {
			return;
		};
		let (lines, links, size) = layout_source(&mut self.text, source);
		if let Content::About { lines: old_lines, links: old_links, .. } = &mut self.content {
			*old_lines = lines;
			*old_links = links;
		}
		fit_window(&self.window, &mut self.gfx, size);
	}

	fn rescale_settings(&mut self, was: f32, scale: f32) {
		let chrome = crate::settings_ui::chrome_widths(&mut self.text, scale);
		let (max_w, max_h) = Self::settings_caps(&self.window, self.parent, self.parent_monitor, true, scale);
		let old_caps = std::mem::replace(&mut self.caps, (max_w, max_h));
		let line_h = self.text.ui_line_h;
		let Content::Settings(dialog) = &mut self.content else {
			return;
		};
		// What the window followed at the old scale, in DIP: the content's own
		// size, or the cap that held it under that. The text measures a little
		// wider or narrower at another scale, so the content's size moves too.
		let was = crate::settings_ui::sane_scale(was);
		let (nat_w, nat_h) = dialog.natural_size();
		let followed = (nat_w.min(old_caps.0) / was, nat_h.min(old_caps.1) / was);
		dialog.rescale(line_h, chrome, max_w, max_h, scale);
		// the floor is physical, so it was wrong the moment the factor moved
		let (min_w, min_h) = dialog.min_size();
		self.window.set_min_inner_size(Some(winit::dpi::PhysicalSize::new(min_w.ceil() as u32, min_h.ceil() as u32)));
		// Nothing guarantees a Resized. winit keeps the logical size, so an
		// ordinary window gets one with the new physical size, but a maximized or
		// tiled window keeps its physical size and sends nothing, and the layout
		// would then be drawn at the new scale inside the old window. Hand the
		// dialog what the window measures, then ask for a size that still fits
		// the screen, since it fits fewer DIP at a higher scale.
		let now = self.window.inner_size();
		dialog.set_size(now.width as f32, now.height as f32);
		let (want_w, want_h) = size_after_rescale((now.width, now.height), crate::settings_ui::sane_scale(scale), (!self.window.is_maximized()).then_some(followed), dialog.natural_size(), (max_w, max_h));
		let want = winit::dpi::PhysicalSize::new(want_w, want_h);
		// the natural size is a different number of pixels now, so let the snap
		// have another go at whatever size we end up with
		self.snapped = false;
		// a platform that resizes synchronously returns the size here and doesn't
		// send a Resized
		if want != now
			&& let Some(applied) = crate::app::request_size(&self.window, want)
		{
			self.resize(applied.width, applied.height);
		}
	}

	// Magnetic snap: within a few DIP of the size the content wants, the window
	// settles exactly on it; drag further and it lets go. `snapped` is the guard
	// against a window manager that declines the request. Without it, one decline
	// would mean asking again on every event.
	fn snap_to_natural(&mut self, w: f32, h: f32) {
		let Content::Settings(dialog) = &self.content else {
			return;
		};
		if self.window.is_maximized() {
			return;
		}
		let snap = DLG_SNAP * config::display_scale(self.window.scale_factor());
		let (nat_w, nat_h) = dialog.natural_size();
		// Only toward a size that fits the screen. Snapping back to one that doesn't is
		// how the footer buttons end up behind the taskbar again.
		let want_w = if nat_w <= self.caps.0 { snap_to(w, nat_w, snap) } else { w };
		let want_h = if nat_h <= self.caps.1 { snap_to(h, nat_h, snap) } else { h };
		if (want_w - w).abs() < 0.5 && (want_h - h).abs() < 0.5 {
			self.snapped = false;
			return;
		}
		if self.snapped {
			return;
		}
		self.snapped = true;
		let size = winit::dpi::PhysicalSize::new(want_w as u32, want_h as u32);
		// A platform that resizes synchronously answers here and sends no Resized,
		// so the surface and the layout have to be told from this side.
		if let Some(applied) = crate::app::request_size(&self.window, size) {
			self.gfx.resize(applied.width, applied.height);
			if let Content::Settings(dialog) = &mut self.content {
				dialog.set_size(applied.width as f32, applied.height as f32);
			}
		}
	}

	// How big the Settings window may be: the part of the screen it can occupy,
	// less the frame the WM puts round it, and no taller than DLG_MAX_H.
	// The parent names the monitor. A dialog created hidden has never been placed,
	// so asking which monitor it is on gives wherever the origin is, which is the
	// primary rather than the screen the terminal is on. `placed` is false for
	// that first measurement; see `pick_monitor` for what it changes.
	fn settings_caps(window: &Window, parent: Option<RawWindowHandle>, parent_monitor: Option<(f32, f32)>, placed: bool, scale: f32) -> (f32, f32) {
		let work = parent.and_then(work_area_of).or_else(|| work_area(window)).map(|(_, _, w, h)| (w as f32, h as f32));
		// The terminal's monitor is kept in logical pixels and goes into this
		// window's. On Wayland those are at scale 1 until the first scale change,
		// so the window doesn't open taller than the screen.
		let own = monitor_size(window).map(|(w, h)| (w as f32, h as f32));
		let factor = window.scale_factor() as f32;
		let parent = parent_monitor.map(|(w, h)| (w * factor, h * factor));
		let monitor = pick_monitor(own, parent, placed);
		caps_from(usable_screen(work, monitor), decor_extra(window), scale)
	}

	// A new device on the same window once the old one is lost, built cold,
	// since the warm one was most likely lost with it. The text keeps its fonts
	// and shaping, and only what it put on the device is made again. On false
	// the dialog refuses frames, and this is tried again on the frame backoff.
	fn regain_gpu(&mut self) -> bool {
		if self.gfx.regain(&self.window).is_err() {
			return false;
		}
		let size = self.window.inner_size();
		self.gfx.resize(size.width, size.height);
		self.text.detach_gpu();
		self.text.attach_gpu(&self.gfx.device, &self.gfx.queue, self.gfx.format, &self.gfx.loss);
		self.rects = RectRenderer::new(&self.gfx.device, self.gfx.format);
		eprintln!("{}: a dialog lost its GPU device and has a new one", config::APP_NAME);
		true
	}

	pub fn render(&mut self) {
		// advance the field-edit animation (view scroll ease, caret ease, blink)
		// with real frame time before anything is laid out
		let now = std::time::Instant::now();
		let dt = (now - self.last_frame).as_secs_f32().min(0.1);
		self.last_frame = now;
		self.anim_wake = if let Content::Settings(dialog) = &mut self.content {
			let attrs = ui_attrs();
			let text = &mut self.text;
			dialog.animate(dt, &mut |s| text.measure_ui_text(s, &attrs))
		} else {
			None
		};
		let (w, h) = (self.gfx.config.width, self.gfx.config.height);
		let (scene, tip_drawn) = compose_into(std::mem::take(&mut self.kept), &self.content, &mut self.text, &mut self.shaped, &mut self.tip, self.focus.tips(), self.mouse, now, (w, h));
		self.tip_drawn = tip_drawn;
		if self.gfx.lost() && !self.regain_gpu() {
			self.refused.missed(now, FRAME_RETRY_FIRST, FRAME_RETRY_MAX);
			self.kept = scene.emptied();
			return;
		}
		let Ok(frame) = self.gfx.begin_frame() else {
			// nothing else asks again (see the terminal's own refused frame)
			self.refused.missed(now, FRAME_RETRY_FIRST, FRAME_RETRY_MAX);
			self.kept = scene.emptied();
			return;
		};
		let view = self.gfx.frame_view(&frame);
		self.text.update_viewport(&self.gfx.queue, w, h);
		// The panel's own colors decide it here, not the terminal's.
		let cfg = config::settings();
		self.text.set_text_blend(&self.gfx.queue, crate::text::text_blend(cfg.dialog_fg, cfg.dialog_bg, cfg.text_dark_on_light));

		let areas = text_areas(&scene.texts, &self.shaped.bufs, (w, h));
		if let Err(err) = self.text.prepare(&self.gfx.device, &self.gfx.queue, areas) {
			// same atlas-full recovery as the main window: trim so the next
			// frame re-prepares with room, instead of dropping the dialog text
			eprintln!("{}: dialog text prepare failed; trimming atlas: {err:?}", config::APP_NAME);
			self.text.trim_atlas();
		}
		// open-dropdown popup text prepared into the overlay renderer (second pass)
		if scene.overlay_range.is_some() {
			let ov_areas = text_areas(&scene.overlay_texts, &self.shaped.bufs, (w, h));
			if let Err(err) = self.text.prepare_overlay(&self.gfx.device, &self.gfx.queue, ov_areas) {
				eprintln!("{}: dialog overlay prepare failed; trimming atlas: {err:?}", config::APP_NAME);
				self.text.trim_atlas();
			}
		}
		if scene.tip_range.is_some() {
			let tip_areas = text_areas(&scene.tip_texts, &self.shaped.bufs, (w, h));
			if let Err(err) = self.text.prepare_tip(&self.gfx.device, &self.gfx.queue, tip_areas) {
				eprintln!("{}: dialog tip prepare failed; trimming atlas: {err:?}", config::APP_NAME);
				self.text.trim_atlas();
			}
		}
		let rect_inst = &scene.rects;
		if !rect_inst.is_empty() {
			self.rects.set_resolution(&self.gfx.queue, w as f32, h as f32);
			self.rects.upload(&self.gfx.device, &self.gfx.queue, rect_inst);
		}

		let bg = config::srgb_f32(scene.clear);
		let mut encoder = self.gfx.device.create_command_encoder(&wgpu::CommandEncoderDescriptor { label: Some("dialog") });
		{
			let mut pass = encoder.begin_render_pass(&wgpu::RenderPassDescriptor { label: Some("dialog pass"), color_attachments: &[Some(wgpu::RenderPassColorAttachment { view: &view, resolve_target: None, depth_slice: None, ops: wgpu::Operations { load: wgpu::LoadOp::Clear(wgpu::Color { r: bg[0] as f64, g: bg[1] as f64, b: bg[2] as f64, a: 1.0 }), store: wgpu::StoreOp::Store } })], depth_stencil_attachment: None, timestamp_writes: None, occlusion_query_set: None, multiview_mask: None });
			if !rect_inst.is_empty() {
				let (rect_split, rows_end) = (scene.rect_split, scene.rows_end);
				self.rects.draw(&mut pass, 0..rect_split as u32);
				// scrolled settings rows, clipped to the viewport
				if rows_end > rect_split
					&& let Some(vp) = scene.scissor_vp
				{
					let x = vp.x.max(0.0).min(w as f32) as u32;
					let y = vp.y.max(0.0).min(h as f32) as u32;
					let sw = vp.w.max(0.0).min(w as f32 - x as f32) as u32;
					let sh = vp.h.max(0.0).min(h as f32 - y as f32) as u32;
					if sw > 0 && sh > 0 {
						pass.set_scissor_rect(x, y, sw, sh);
						self.rects.draw(&mut pass, rect_split as u32..rows_end as u32);
						pass.set_scissor_rect(0, 0, w, h);
					}
				}
			}
			let _ = self.text.render(&mut pass);
		}
		// second pass: the open dropdown popup on top (preserves the first pass),
		// then the tip over that. Each layer's text draws before the next layer's
		// rects, which is what keeps one layer's text off the next one's box.
		if scene.overlay_range.is_some() || scene.tip_range.is_some() {
			let mut pass = encoder.begin_render_pass(&wgpu::RenderPassDescriptor { label: Some("dialog overlay pass"), color_attachments: &[Some(wgpu::RenderPassColorAttachment { view: &view, resolve_target: None, depth_slice: None, ops: wgpu::Operations { load: wgpu::LoadOp::Load, store: wgpu::StoreOp::Store } })], depth_stencil_attachment: None, timestamp_writes: None, occlusion_query_set: None, multiview_mask: None });
			if let Some((start, end)) = scene.overlay_range {
				self.rects.draw(&mut pass, start..end);
				let _ = self.text.render_overlay(&mut pass);
			}
			if let Some((start, end)) = scene.tip_range {
				self.rects.draw(&mut pass, start..end);
				let _ = self.text.render_tip(&mut pass);
			}
		}
		self.gfx.queue.submit(Some(encoder.finish()));
		// a device lost during this frame showed nothing, and is built again next
		if self.gfx.end_frame(frame).is_ok() && !self.gfx.lost() {
			self.refused = Retry::default();
		} else {
			self.refused.missed(now, FRAME_RETRY_FIRST, FRAME_RETRY_MAX);
		}
		self.text.trim_atlas();
		self.kept = scene.emptied();
	}
}

// One piece of text placed for drawing, and which of the frame's shaped
// buffers it draws.
struct Placed {
	x: f32,
	y: f32,
	scale: f32,
	color: [u8; 3],
	clip: Option<Rect>,
	buf: usize,
}

// What one frame draws, worked out with no surface.
#[derive(Default)]
struct Scene {
	clear: [u8; 3],
	rects: Vec<RectInstance>,
	// rects before `rect_split` draw unclipped; Settings rows from there to
	// `rows_end` draw scissored to the scroll viewport
	rect_split: usize,
	rows_end: usize,
	scissor_vp: Option<Rect>,
	// an open dropdown, field menu, prompt, or picker, drawn on top in a second pass
	overlay_range: Option<(u32, u32)>,
	// a tip, drawn last of all, over the overlay too
	tip_range: Option<(u32, u32)>,
	texts: Vec<Placed>,
	overlay_texts: Vec<Placed>,
	tip_texts: Vec<Placed>,
}

impl Scene {
	fn emptied(mut self) -> Self {
		self.rects.clear();
		self.texts.clear();
		self.overlay_texts.clear();
		self.tip_texts.clear();
		self
	}
}

// Shaped dialog text, kept from one frame to the next. Shaping is most of what
// a frame costs, and a frame mostly shows what the last one did. A buffer is
// found again by everything shaping reads: the text, its attrs (font, weight,
// color) and its line box. Where it sits and what clips it are given when it
// is drawn, so neither needs a new shape. What a frame doesn't ask for is
// dropped at the next one.
#[derive(Default)]
struct ShapedText {
	// the text context these were shaped in; a font, size, or scale change
	// builds a new one, and nothing shaped in the old one is any use
	generation: u64,
	// this frame's buffers, in the order first asked for, and what each was
	// shaped from, with its hash
	bufs: Vec<glyphon::Buffer>,
	keys: Vec<(u64, ShapeKey)>,
	// Both maps go by the key's hash, so a lookup doesn't build an owned key.
	// The key kept with each entry is compared, and a hash shared by 2 keys is a
	// miss.
	index: HashMap<u64, usize>,
	// last frame's, until this one asks for them
	spare: HashMap<u64, (ShapeKey, glyphon::Buffer)>,
	// the flyover's words wrapped and measured, kept while it stays up
	tip: crate::tip::Wrapped,
}

#[derive(Clone, PartialEq, Eq, Hash)]
struct ShapeKey {
	text: String,
	attrs: Attrs<'static>,
	// the buffer's height, as bits, since an f32 has no Hash
	height: u32,
	// marked spans, their color, and their size as bits
	marks: Option<(Vec<(usize, usize)>, [u8; 3], u32)>,
}

// A `ShapeKey` as a frame asks for it, borrowed from the text item.
#[derive(Hash)]
struct ShapeAsk<'a> {
	text: &'a str,
	attrs: &'a Attrs<'static>,
	height: u32,
	marks: Option<(&'a [(usize, usize)], [u8; 3], u32)>,
}

impl ShapeAsk<'_> {
	fn hash_of(&self) -> u64 {
		use std::hash::{Hash, Hasher};
		let mut hasher = std::hash::DefaultHasher::new();
		self.hash(&mut hasher);
		hasher.finish()
	}

	fn is(&self, key: &ShapeKey) -> bool {
		self.text == key.text && *self.attrs == key.attrs && self.height == key.height && self.marks == key.marks.as_ref().map(|(s, c, z)| (s.as_slice(), *c, *z))
	}

	fn owned(&self) -> ShapeKey {
		ShapeKey { text: self.text.to_string(), attrs: self.attrs.clone(), height: self.height, marks: self.marks.map(|(s, c, z)| (s.to_vec(), c, z)) }
	}
}

impl ShapedText {
	fn start_frame(&mut self, text: &TextCtx) {
		self.spare.clear();
		if self.generation != text.generation {
			self.generation = text.generation;
			self.bufs.clear();
			self.keys.clear();
			self.index.clear();
			return;
		}
		self.index.clear();
		for (buf, (hash, key)) in self.bufs.drain(..).zip(self.keys.drain(..)) {
			self.spare.insert(hash, (key, buf));
		}
	}

	// This frame's buffer for `line` in `attrs`, shaped only when the last frame
	// had none like it. A width change lays a kept one out again, which costs
	// far less than shaping it.
	fn buffer(&mut self, text: &mut TextCtx, line: &str, attrs: &Attrs<'static>, width: f32, height: f32) -> usize {
		self.marked(text, line, attrs, None, width, height)
	}

	// The same, with some of the line drawn bold, larger, and in another color.
	fn marked(&mut self, text: &mut TextCtx, line: &str, attrs: &Attrs<'static>, marks: Option<&Marks>, width: f32, height: f32) -> usize {
		let ask = ShapeAsk { text: line, attrs, height: height.to_bits(), marks: marks.map(|m| (m.spans.as_slice(), m.color, m.scale.to_bits())) };
		let hash = ask.hash_of();
		if let Some(&slot) = self.index.get(&hash)
			&& ask.is(&self.keys[slot].1)
		{
			return slot;
		}
		let (key, buf) = match self.spare.remove(&hash) {
			Some((key, mut kept)) if ask.is(&key) => {
				text.resize_buffer(&mut kept, width, height);
				(key, kept)
			}
			_ => {
				let buf = match marks {
					Some(marks) => shape_marked(text, line, attrs, marks, width, height),
					None => shape(text, line, attrs, width, height),
				};
				(ask.owned(), buf)
			}
		};
		self.bufs.push(buf);
		self.keys.push((hash, key));
		self.index.insert(hash, self.bufs.len() - 1);
		self.bufs.len() - 1
	}
}

fn shape(text: &mut TextCtx, line: &str, attrs: &Attrs, width: f32, height: f32) -> glyphon::Buffer {
	#[cfg(test)]
	SHAPED.with(|n| n.set(n.get() + 1));
	let mut buf = text.new_ui_buffer(width, height);
	buf.set_text(&mut text.font_system, line, attrs, Shaping::Advanced, None);
	buf.shape_until_scroll(&mut text.font_system, false);
	buf
}

// The marked spans take a bigger size on the same line height, so the line box
// and where the text sits in its row stay as an unmarked line's.
fn shape_marked(text: &mut TextCtx, line: &str, attrs: &Attrs, marks: &Marks, width: f32, height: f32) -> glyphon::Buffer {
	#[cfg(test)]
	SHAPED.with(|n| n.set(n.get() + 1));
	let mut buf = text.new_ui_buffer(width, height);
	let base = buf.metrics();
	let mut strong = attrs.clone();
	strong.weight = crate::text::ui_bold_weight();
	strong.color_opt = Some(GColor::rgb(marks.color[0], marks.color[1], marks.color[2]));
	let strong = strong.metrics(glyphon::Metrics::new(base.font_size * marks.scale, base.line_height));
	let mut spans: Vec<(&str, Attrs)> = Vec::new();
	let mut at = 0;
	for &(a, b) in &marks.spans {
		let (a, b) = (a.clamp(at, line.len()), b.clamp(at, line.len()));
		if !(line.is_char_boundary(a) && line.is_char_boundary(b)) {
			continue;
		}
		if a > at {
			spans.push((&line[at..a], attrs.clone()));
		}
		if b > a {
			spans.push((&line[a..b], strong.clone()));
		}
		at = b;
	}
	if at < line.len() {
		spans.push((&line[at..], attrs.clone()));
	}
	// an empty span can hang the layout (G108)
	spans.retain(|(t, _)| !t.is_empty());
	if spans.is_empty() {
		return shape(text, line, attrs, width, height);
	}
	buf.set_rich_text(&mut text.font_system, spans, attrs, Shaping::Advanced, None);
	buf.shape_until_scroll(&mut text.font_system, false);
	buf
}

// Buffers shaped on this thread, so a test can hold a frame to a number.
#[cfg(test)]
thread_local! {
	static SHAPED: std::cell::Cell<usize> = const { std::cell::Cell::new(0) };
}

fn text_areas<'a>(placed: &[Placed], bufs: &'a [glyphon::Buffer], (w, h): (u32, u32)) -> impl Iterator<Item = TextArea<'a>> {
	placed.iter().map(move |p| {
		let bounds = match p.clip {
			Some(rect) => TextBounds { left: rect.x as i32, top: rect.y as i32, right: (rect.x + rect.w) as i32, bottom: (rect.y + rect.h) as i32 },
			None => TextBounds { left: 0, top: 0, right: w as i32, bottom: h as i32 },
		};
		TextArea { buffer: &bufs[p.buf], left: p.x, top: p.y, scale: p.scale, bounds, default_color: GColor::rgb(p.color[0], p.color[1], p.color[2]), custom_glyphs: &[] }
	})
}

// A tip found under the pointer, before its words are built.
#[derive(Debug, Clone, Copy, PartialEq)]
enum Tip<'a> {
	Said(&'a str),
	Settings(crate::settings_ui::TipAt),
}

// The tip under the pointer, and the rect it hangs from. A frame asks once.
// The words wait for `tip_words`, since a pointer move and a frame whose tip
// isn't due yet only need the rect.
fn tip_under(content: &Content, (mx, my): (f32, f32)) -> Option<(Tip<'_>, Rect)> {
	match content {
		Content::About { links, .. } => links.iter().find(|link| link.tooltip.is_some() && link.rect.contains(mx, my)).and_then(|link| link.tooltip.as_deref().map(|tip| (Tip::Said(tip), link.rect))),
		Content::Settings(dialog) => dialog.hover_at(mx, my).map(|(at, anchor)| (Tip::Settings(at), anchor)),
		Content::Find(_) => None,
	}
}

fn tip_words<'a>(content: &'a Content, tip: Tip<'a>) -> Cow<'a, str> {
	match (tip, content) {
		(Tip::Said(said), _) => Cow::Borrowed(said),
		(Tip::Settings(at), Content::Settings(dialog)) => dialog.tip_words(at),
		// a Settings tip only ever comes from a Settings dialog
		(Tip::Settings(_), Content::About { .. } | Content::Find(_)) => Cow::Borrowed(""),
	}
}

// A pointer move: true when what the window shows moved with it. Settings draws nothing from the pointer itself, only from what a move changes (a drag, the item lit in a dropdown or menu) and the tip. About lights a button under it. `tips` is false while the window may not raise one (`tip::Focus`).
fn pointer_moved(content: &mut Content, text: &mut TextCtx, tip: &mut crate::tip::Dwell<Rect>, tips: bool, from: (f32, f32), to: (f32, f32)) -> bool {
	if !crate::input::pointer_went(from, to) {
		return false;
	}
	let changed = match content {
		Content::About { links, .. } => {
			let lit = |(x, y): (f32, f32)| links.iter().position(|link| link.button && link.rect.contains(x, y));
			lit(from) != lit(to)
		}
		Content::Settings(dialog) => {
			let attrs = ui_attrs();
			dialog.mouse_move(to.0, to.1, &mut |s| text.measure_ui_text(s, &attrs))
		}
		Content::Find(find) => find.moved(from, to, text),
	};
	let over = if tips { tip_under(content, to).map(|(_, anchor)| anchor) } else { None };
	let tip_moved = tip.point_at(over);
	changed || tip_moved
}

// Everything one frame draws, worked out with no surface, and the tip it drew.
// Flyover help waits for the pointer to rest, the same as the tab strip and the
// menus do. A dialog that showed one the moment the pointer crossed a control
// would read as a different kind of tip. The wake the wait asks for is read
// through `wake_at`, since a move can start it between frames.
#[cfg(test)]
fn compose(content: &Content, text: &mut TextCtx, shaped: &mut ShapedText, dwell: &mut crate::tip::Dwell<Rect>, tips: bool, mouse: (f32, f32), now: std::time::Instant, size: (u32, u32)) -> (Scene, Option<Rect>) {
	compose_into(Scene::default(), content, text, shaped, dwell, tips, mouse, now, size)
}

// `compose`, filling `kept`'s lists, which come in empty.
fn compose_into(kept: Scene, content: &Content, text: &mut TextCtx, shaped: &mut ShapedText, dwell: &mut crate::tip::Dwell<Rect>, tips: bool, mouse: (f32, f32), now: std::time::Instant, size: (u32, u32)) -> (Scene, Option<Rect>) {
	let found = if tips { tip_under(content, mouse) } else { None };
	let (drawn, _) = tip_gate(dwell, found.map(|(_, anchor)| anchor), now);
	let tip = found.filter(|(_, anchor)| drawn == Some(*anchor)).map(|(tip, anchor)| (tip_words(content, tip), anchor));
	let tip = tip.as_ref().map(|(tip, anchor)| (tip.as_ref(), *anchor));
	(scene_into(kept, content, text, shaped, mouse, tip, size), drawn)
}

// Whether a dialog is due a frame with no input. A tip that ripened since the
// last frame counts even once its wake has passed, since `Dwell::wake` returns
// nothing once the time is up.
fn frame_due(wake: Option<std::time::Instant>, dwell: &crate::tip::Dwell<Rect>, drawn: Option<Rect>, now: std::time::Instant) -> bool {
	wake.is_some_and(|at| at <= now) || dwell.ripe() != drawn
}

// Everything one frame draws, with `tip` the flyover to draw, if one is up.
#[cfg(test)]
fn scene(content: &Content, text: &mut TextCtx, shaped: &mut ShapedText, mouse: (f32, f32), tip: Option<(&str, Rect)>, size: (u32, u32)) -> Scene {
	scene_into(Scene::default(), content, text, shaped, mouse, tip, size)
}

// `scene`, filling `kept`'s lists, which come in empty.
fn scene_into(kept: Scene, content: &Content, text: &mut TextCtx, shaped: &mut ShapedText, (mx, my): (f32, f32), tip: Option<(&str, Rect)>, (w, h): (u32, u32)) -> Scene {
	shaped.start_frame(text);
	let Scene { mut rects, mut texts, mut overlay_texts, mut tip_texts, .. } = kept;
	let mut overlay_range: Option<(u32, u32)> = None;
	let mut tip_range: Option<(u32, u32)> = None;
	let line_h = text.ui_line_h;
	let border_col = crate::settings_ui::dialog_border();
	match content {
		Content::About { lines, links, source } => {
			let ask = source.ask();
			// a notice's OK is the default button, outlined the way Settings
			// outlines its own, and so is the question's Detach
			let default_button = |link: &AboutLink| match ask {
				Some(_) => link.pick == Some(AskPart::Detach),
				None => source.is_notice(),
			};
			// filled boxes behind button-style links (the Support button),
			// brightened while hovered
			for link in links.iter().filter(|link| link.button) {
				let fill = if link.rect.contains(mx, my) { crate::settings_ui::dialog_btn_hl() } else { crate::settings_ui::dialog_btn() };
				let btn_border = if default_button(link) { crate::settings_ui::dialog_btn_hl() } else { border_col };
				let r = link.rect;
				let b = text.dip(ABOUT_BORDER);
				rects.push(quad(r.x - b, r.y - b, r.w + 2.0 * b, r.h + 2.0 * b, btn_border));
				rects.push(quad(r.x, r.y, r.w, r.h, fill));
			}
			if let Some(ask) = ask {
				ask_quads(ask, links, text, &mut rects);
			}
			for line in lines {
				let mut attrs = ui_attrs();
				attrs.color_opt = Some(GColor::rgb(line.color[0], line.color[1], line.color[2]));
				if line.bold {
					attrs.weight = crate::text::ui_bold_weight();
				}
				let buf = shaped.buffer(text, &line.text, &attrs, w as f32, line_h);
				texts.push(Placed { x: line.x, y: line.band.map_or(line.y, |b| text.ui_cap_top(b.y, b.h)), scale: line.scale, color: line.color, clip: None, buf });
			}
			let rect_split = rects.len();
			// flyover: show the destination URL of the hovered link in a small
			// box under it (the Support label hides its URL; this reveals it).
			// It goes in the tip layer, or the lines below the link draw over it.
			if let Some((tip, anchor)) = tip {
				let attrs = ui_attrs();
				let tip_w = text.measure_ui_text(tip, &attrs);
				let at = crate::tip::lay_out(anchor, 1, tip_w, line_h, (w as f32, h as f32), text.scale);
				let (b, f) = (at.border, at.fill);
				let start = rects.len() as u32;
				rects.push(quad(b.x, b.y, b.w, b.h, border_col));
				rects.push(quad(f.x, f.y, f.w, f.h, crate::settings_ui::dialog_btn()));
				tip_range = Some((start, rects.len() as u32));
				let dim = crate::settings_ui::dialog_dim();
				let mut a = ui_attrs();
				a.color_opt = Some(GColor::rgb(dim[0], dim[1], dim[2]));
				let buf = shaped.buffer(text, tip, &a, w as f32, line_h);
				tip_texts.push(Placed { x: at.text_x, y: at.text_y, scale: 1.0, color: dim, clip: None, buf });
			}
			Scene { clear: crate::settings_ui::dialog_bg(), rects, rect_split, rows_end: 0, scissor_vp: None, overlay_range, tip_range, texts, overlay_texts, tip_texts }
		}
		Content::Settings(dialog) => {
			let attrs = ui_attrs();
			let (fixed, rows) = dialog.rects(line_h, |s| text.measure_ui_text(s, &attrs));
			let rect_split = fixed.len();
			rects.extend(fixed);
			rects.extend(rows);
			let items = dialog.texts(line_h, |s| text.measure_ui_text(s, &attrs));
			// The dialog centers its text by line box; this drops each buffer so
			// what reads as centered is the text itself.
			let ink_dy = text.ui_center_dy();
			let mut place = |text: &mut TextCtx, item: &crate::settings_ui::TextItem| {
				let mut attrs = ui_attrs();
				attrs.color_opt = Some(GColor::rgb(item.color[0], item.color[1], item.color[2]));
				if item.bold {
					attrs.weight = crate::text::ui_bold_weight();
				}
				if item.italic {
					attrs.style = glyphon::Style::Italic;
				}
				let tall = item.scale.max(1.0);
				let buf = shaped.marked(text, &item.text, &attrs, item.marks.as_ref(), w as f32, line_h * tall);
				// the offset is the glyphs', so it scales with them either way
				let y = match item.band {
					Some(band) => text.ui_cap_top(band.y, band.h),
					None => item.y + ink_dy * item.scale,
				};
				Placed { x: item.x, y, scale: item.scale, color: item.color, clip: item.clip, buf }
			};
			texts.extend(items.iter().map(|item| place(text, item)));
			let rows_end = rects.len();
			// open dropdown popup / field context menu: rects appended after the
			// rows (drawn on top, unscissored, in a second pass); text goes to
			// the overlay renderer
			if dialog.overlay_open() {
				let (ov_rects, ov_texts) = dialog.overlay(&mut |s| text.measure_ui_text(s, &attrs));
				let start = rects.len() as u32;
				rects.extend(ov_rects);
				overlay_range = Some((start, rects.len() as u32));
				overlay_texts.extend(ov_texts.iter().map(|item| place(text, item)));
			}
			// flyover: what a control does, or why it is grayed out. A small box
			// under it, in a layer of its own drawn after everything else, so no
			// row, list, or picker text draws over it. It wraps, since a sentence long
			// enough to outrun the panel would be clamped to the edge and run off it,
			// and the panel can't grow to fit.
			if let Some((tip, anchor)) = tip {
				let scale = text.scale;
				let avail = crate::tip::wrap_budget(w as f32, scale);
				// out for the frame, since shaping each line takes `shaped` whole
				let mut wrapped = std::mem::take(&mut shaped.tip);
				let generation = text.generation;
				let (lines, tip_w) = wrapped.lay(tip, avail, generation, |s| text.measure_ui_text(s, &attrs));
				let at = crate::tip::lay_out(anchor, lines.len(), tip_w, line_h, (w as f32, h as f32), scale);
				let (b, f) = (at.border, at.fill);
				let start = rects.len() as u32;
				rects.push(quad(b.x, b.y, b.w, b.h, border_col));
				rects.push(quad(f.x, f.y, f.w, f.h, crate::settings_ui::dialog_btn()));
				tip_range = Some((start, rects.len() as u32));
				let dim = crate::settings_ui::dialog_dim();
				let mut a = ui_attrs();
				a.color_opt = Some(GColor::rgb(dim[0], dim[1], dim[2]));
				for (n, line) in lines.iter().enumerate() {
					let buf = shaped.buffer(text, line, &a, w as f32, line_h);
					tip_texts.push(Placed { x: at.text_x, y: at.text_y + line_h * n as f32, scale: 1.0, color: dim, clip: None, buf });
				}
				shaped.tip = wrapped;
			}
			Scene { clear: crate::settings_ui::dialog_bg(), rects, rect_split, rows_end, scissor_vp: Some(dialog.viewport_px()), overlay_range, tip_range, texts, overlay_texts, tip_texts }
		}
		Content::Find(find) => {
			find.quads((mx, my), text, &mut rects);
			for said in find.said(text) {
				let mut attrs = ui_attrs();
				attrs.color_opt = Some(GColor::rgb(said.color[0], said.color[1], said.color[2]));
				let buf = shaped.buffer(text, said.text, &attrs, w as f32, line_h);
				texts.push(Placed { x: said.x, y: text.ui_cap_top(said.band.y, said.band.h), scale: 1.0, color: said.color, clip: said.clip, buf });
			}
			let rect_split = rects.len();
			Scene { clear: crate::settings_ui::dialog_bg(), rects, rect_split, rows_end: 0, scissor_vp: None, overlay_range, tip_range, texts, overlay_texts, tip_texts }
		}
	}
}

// The question's check box, and the ring round whatever the keyboard is on. A
// ring hugs a button's own outline and stands a little off the box and label.
#[cfg_attr(target_os = "windows", allow(dead_code, reason = "Windows has no tmux to ask about"))]
fn ask_quads(ask: &Ask, links: &[AboutLink], text: &TextCtx, rects: &mut Vec<RectInstance>) {
	let b = text.dip(ABOUT_BORDER);
	for link in links {
		let r = link.rect;
		if link.pick == Some(AskPart::Remember) {
			check_box(r, ask.remember, b, rects);
		}
		if link.pick == Some(ask.focus) {
			let off = if link.button { b } else { text.dip(4.0) };
			ring(rects, Rect { x: r.x - off, y: r.y - off, w: r.w + 2.0 * off, h: r.h + 2.0 * off }, text.dip(2.0), crate::settings_ui::dialog_focus());
		}
	}
}

/// A check box at the left of `r`, the box and its label together, with an
/// outline `b` thick.
pub fn check_box(r: Rect, on: bool, b: f32, rects: &mut Vec<RectInstance>) {
	let size = check_box_size(r.h);
	let (x, y) = (r.x, r.y + (r.h - size) / 2.0);
	rects.push(quad(x, y, size, size, crate::settings_ui::dialog_border()));
	rects.push(quad(x + b, y + b, size - 2.0 * b, size - 2.0 * b, crate::settings_ui::dialog_field()));
	if on {
		let inset = (size * 0.22).round();
		rects.push(quad(x + inset, y + inset, size - 2.0 * inset, size - 2.0 * inset, crate::settings_ui::dialog_handle()));
	}
}

/// The 4 quads round `r`, `t` thick, drawn inside it.
pub fn ring(rects: &mut Vec<RectInstance>, r: Rect, t: f32, color: [u8; 3]) {
	rects.push(quad(r.x, r.y, r.w, t, color));
	rects.push(quad(r.x, r.y + r.h - t, r.w, t, color));
	rects.push(quad(r.x, r.y, t, r.h, color));
	rects.push(quad(r.x + r.w - t, r.y, t, r.h, color));
}

// X11: make the dialog a proper transient modal of the terminal with WM hints.
// That's WM_TRANSIENT_FOR, which winit has no API for there, plus the EWMH
// dialog type and the MODAL / SKIP_TASKBAR / SKIP_PAGER states. That gives the
// usual Linux modal behavior (kept off the taskbar, pager, and alt+tab, stacked
// above and raised with its parent, keeps focus) without any input tricks. Same
// throwaway-connection pattern as app::set_blur_behind. No-op off X11.
#[cfg(target_os = "linux")]
fn set_transient_for(window: &Window, parent: Option<&RawWindowHandle>, modal_window: bool) {
	use winit::raw_window_handle::HasWindowHandle;
	use x11rb::connection::Connection;
	use x11rb::protocol::xproto::{AtomEnum, ClientMessageEvent, ConnectionExt as _, EventMask, PropMode};
	use x11rb::wrapper::ConnectionExt as _;

	let Ok(handle) = window.window_handle() else {
		return;
	};
	let xid = match handle.as_raw() {
		RawWindowHandle::Xlib(h) => h.window as u32,
		RawWindowHandle::Xcb(h) => h.window.get(),
		_ => return,
	};
	let Ok((conn, screen)) = x11rb::connect(None) else {
		return;
	};
	let root = conn.setup().roots[screen].root;

	let atom = |name: &[u8]| -> Option<u32> { Some(conn.intern_atom(false, name).ok()?.reply().ok()?.atom) };
	let (Some(wt), Some(wt_dialog), Some(state), Some(modal), Some(skip), Some(skip_pager)) = (atom(b"_NET_WM_WINDOW_TYPE"), atom(b"_NET_WM_WINDOW_TYPE_DIALOG"), atom(b"_NET_WM_STATE"), atom(b"_NET_WM_STATE_MODAL"), atom(b"_NET_WM_STATE_SKIP_TASKBAR"), atom(b"_NET_WM_STATE_SKIP_PAGER")) else {
		return;
	};

	if let Some(parent_xid) = parent.and_then(|p| match p {
		RawWindowHandle::Xlib(h) => Some(h.window as u32),
		RawWindowHandle::Xcb(h) => Some(h.window.get()),
		_ => None,
	}) {
		let _ = conn.change_property32(PropMode::REPLACE, xid, AtomEnum::WM_TRANSIENT_FOR, AtomEnum::WINDOW, &[parent_xid]);
	}
	let _ = conn.change_property32(PropMode::REPLACE, xid, wt, AtomEnum::ATOM, &[wt_dialog]);
	let mut states = vec![skip, skip_pager];
	if modal_window {
		states.push(modal);
	}
	let _ = conn.change_property32(PropMode::REPLACE, xid, state, AtomEnum::ATOM, &states);

	// also request the states via the EWMH client message (action ADD=1, source
	// = application=1), for a WM that has already taken the window and only
	// honors a state change that way rather than a bare property write.
	let add_state = |st: u32| {
		let ev = ClientMessageEvent::new(32, xid, state, [1, st, 0, 1, 0]);
		let _ = conn.send_event(false, root, EventMask::SUBSTRUCTURE_REDIRECT | EventMask::SUBSTRUCTURE_NOTIFY, ev);
	};
	if modal_window {
		add_state(modal);
	}
	add_state(skip);
	add_state(skip_pager);
	// A round trip, not only a flush: winit maps the window on its own
	// connection, and the server guarantees no order between 2 clients. A map read
	// first comes up as a plain window.
	if let Ok(cookie) = conn.get_input_focus() {
		let _ = cookie.reply();
	}
}
#[cfg(not(target_os = "linux"))]
fn set_transient_for(_window: &Window, _parent: Option<&RawWindowHandle>, _modal: bool) {}

// Wayland's transient-for: the compositor keeps the dialog above the terminal,
// and may leave it out of the taskbar and alt+tab (2026110118260314). Where it
// offers xdg-dialog the dialog also asks to be modal, as on X11. Sent before
// the first buffer, so it's there when the dialog maps. No-op off Wayland,
// where neither window has a toplevel.
#[cfg(target_os = "linux")]
fn set_toplevel_parent(window: &Window, parent: Option<Parent>, modal: bool) -> ModalHint {
	use wayland_backend::client::ObjectId;
	use wayland_client::Proxy;
	use wayland_protocols::xdg::shell::client::xdg_toplevel::XdgToplevel;
	use winit::platform::wayland::WindowExtWayland;

	let (Some(ours), Some(theirs)) = (window.xdg_toplevel(), parent.and_then(|p| p.toplevel)) else {
		return ModalHint::default();
	};
	let Some(guest) = wl_guest::on(window) else {
		return ModalHint::default();
	};
	let toplevel = |ptr: std::ptr::NonNull<std::ffi::c_void>| {
		// SAFETY: both are winit's toplevels, live while their windows are, and
		// the interface is checked by name.
		let id = unsafe { ObjectId::from_ptr(XdgToplevel::interface(), ptr.as_ptr().cast()) };
		id.ok().and_then(|id| XdgToplevel::from_id(&guest.conn, id).ok())
	};
	let (Some(ours), Some(theirs)) = (toplevel(ours), toplevel(theirs)) else {
		return ModalHint::default();
	};
	ours.set_parent(Some(&theirs));
	let modal = ModalHint(if modal { guest.modal(&ours) } else { None });
	let _ = guest.conn.flush();
	modal
}

/// A dialog's xdg-dialog object, which asks the compositor for modal. Let go
/// before the window, while winit's connection is sure to be live.
#[derive(Debug, Default)]
struct ModalHint(#[cfg(target_os = "linux")] Option<wayland_protocols::xdg::dialog::v1::client::xdg_dialog_v1::XdgDialogV1>);

#[cfg(target_os = "linux")]
impl Drop for ModalHint {
	fn drop(&mut self) {
		let Some(dialog) = self.0.take() else {
			return;
		};
		dialog.destroy();
		if let Some(guest) = wl_guest::GUEST.get() {
			let _ = guest.conn.flush();
		}
	}
}

// A guest on winit's connection, as in monitor.rs, kept for the program's
// life: binding xdg-dialog takes a registry, and a registry can't be
// destroyed. Its queue gets the registry's events, and nothing else.
#[cfg(target_os = "linux")]
mod wl_guest {
	use std::sync::{Mutex, OnceLock};
	use wayland_backend::client::Backend;
	use wayland_client::globals::{GlobalListContents, registry_queue_init};
	use wayland_client::protocol::wl_registry::WlRegistry;
	use wayland_client::{Connection, Dispatch, EventQueue, QueueHandle};
	use wayland_protocols::xdg::dialog::v1::client::xdg_dialog_v1::XdgDialogV1;
	use wayland_protocols::xdg::dialog::v1::client::xdg_wm_dialog_v1::XdgWmDialogV1;
	use wayland_protocols::xdg::shell::client::xdg_toplevel::XdgToplevel;
	use winit::raw_window_handle::{HasDisplayHandle, RawDisplayHandle};
	use winit::window::Window;

	pub static GUEST: OnceLock<Guest> = OnceLock::new();

	#[derive(Debug)]
	pub struct Guest {
		pub conn: Connection,
		// None where the compositor doesn't offer xdg-dialog
		dialogs: Option<Dialogs>,
	}

	#[derive(Debug)]
	struct Dialogs {
		wm: XdgWmDialogV1,
		handle: QueueHandle<Deaf>,
		queue: Mutex<EventQueue<Deaf>>,
	}

	/// Nothing here has an event worth hearing.
	#[derive(Debug)]
	pub struct Deaf;

	impl Dispatch<WlRegistry, GlobalListContents> for Deaf {
		fn event(_: &mut Self, _: &WlRegistry, _: <WlRegistry as wayland_client::Proxy>::Event, _: &GlobalListContents, _: &Connection, _: &QueueHandle<Self>) {}
	}

	impl Dispatch<XdgWmDialogV1, ()> for Deaf {
		fn event(_: &mut Self, _: &XdgWmDialogV1, _: <XdgWmDialogV1 as wayland_client::Proxy>::Event, (): &(), _: &Connection, _: &QueueHandle<Self>) {}
	}

	impl Dispatch<XdgDialogV1, ()> for Deaf {
		fn event(_: &mut Self, _: &XdgDialogV1, _: <XdgDialogV1 as wayland_client::Proxy>::Event, (): &(), _: &Connection, _: &QueueHandle<Self>) {}
	}

	pub fn on(window: &Window) -> Option<&'static Guest> {
		if let Some(guest) = GUEST.get() {
			return Some(guest);
		}
		let RawDisplayHandle::Wayland(display) = window.display_handle().ok()?.as_raw() else {
			return None;
		};
		// SAFETY: winit's display, live while its windows are. Every dialog
		// window is winit's, on that one display.
		let conn = Connection::from_backend(unsafe { Backend::from_foreign_display(display.display.as_ptr().cast()) });
		Some(GUEST.get_or_init(|| {
			let dialogs = registry_queue_init::<Deaf>(&conn).ok().and_then(|(globals, queue)| {
				let handle = queue.handle();
				let wm = globals.bind::<XdgWmDialogV1, _, _>(&handle, 1..=1, ()).ok()?;
				Some(Dialogs { wm, handle, queue: Mutex::new(queue) })
			});
			Guest { conn, dialogs }
		}))
	}

	impl Guest {
		pub fn modal(&self, toplevel: &XdgToplevel) -> Option<XdgDialogV1> {
			let dialogs = self.dialogs.as_ref()?;
			// a monitor plugged in queues a registry event here
			if let Ok(mut queue) = dialogs.queue.lock() {
				let _ = queue.dispatch_pending(&mut Deaf);
			}
			let dialog = dialogs.wm.get_xdg_dialog(toplevel, &dialogs.handle, ());
			dialog.set_modal();
			Some(dialog)
		}
	}
}

// Keep the parent (terminal) window directly below `dialog` in the stack, via an
// EWMH _NET_RESTACK_WINDOW client message to the root window. xfwm4/GNOME raise a
// transient's parent with it automatically, but Compiz doesn't. So when the
// dialog is activated again after another window came forward, the terminal
// stays buried behind that window, and this puts it back just beneath the
// dialog. The message goes to root, the only stacking path Compiz honors for
// a managed window, since it reparents clients into decoration frames and a
// direct XConfigureWindow on the client does nothing. Focus is untouched.
#[cfg(target_os = "linux")]
fn restack_parent_below(dialog: &Window, parent: Option<&RawWindowHandle>, dbg: bool, kind: &str) {
	use winit::raw_window_handle::HasWindowHandle;
	use x11rb::connection::Connection;
	use x11rb::protocol::xproto::{AtomEnum, ClientMessageEvent, ConnectionExt as _, EventMask};

	let xid = |h: &RawWindowHandle| -> Option<u32> {
		match h {
			RawWindowHandle::Xlib(x) => Some(x.window as u32),
			RawWindowHandle::Xcb(x) => Some(x.window.get()),
			_ => None,
		}
	};
	let Some(parent_xid) = parent.and_then(xid) else {
		return;
	};
	let Ok(handle) = dialog.window_handle() else {
		return;
	};
	let Some(dlg_xid) = xid(&handle.as_raw()) else {
		return;
	};
	let Ok((conn, screen)) = x11rb::connect(None) else {
		return;
	};
	let root = conn.setup().roots[screen].root;
	let atom = |name: &[u8]| -> Option<u32> { Some(conn.intern_atom(false, name).ok()?.reply().ok()?.atom) };
	let Some(restack) = atom(b"_NET_RESTACK_WINDOW") else {
		return;
	};
	let mask = EventMask::SUBSTRUCTURE_REDIRECT | EventMask::SUBSTRUCTURE_NOTIFY;
	// terminal below the dialog (source = application(1), sibling = dialog,
	// detail = Below(1)).
	let ev = ClientMessageEvent::new(32, parent_xid, restack, [1, dlg_xid, 1, 0, 0]);
	let _ = conn.send_event(false, root, mask, ev);
	let _ = conn.flush();

	if dbg {
		// read back where the WM put things (parent should end up right
		// below dialog). Prints "term below dialog" or the offending gap.
		let order = atom(b"_NET_CLIENT_LIST_STACKING").and_then(|prop| conn.get_property(false, root, prop, AtomEnum::WINDOW, 0, 1024).ok()?.reply().ok()).map_or_else(Vec::new, |reply| reply.value32().map(Iterator::collect).unwrap_or_default());
		let pos = |w: u32| order.iter().position(|&x| x == w);
		let (tp, dp) = (pos(parent_xid), pos(dlg_xid));
		let ok = matches!((tp, dp), (Some(t), Some(d)) if t + 1 == d);
		eprintln!(
			"[modal] {kind}: restack term={parent_xid:#x} below dialog={dlg_xid:#x} -> \
			 term_pos={tp:?} dialog_pos={dp:?} adjacent={ok}"
		);
	}
}
#[cfg(not(target_os = "linux"))]
fn restack_parent_below(_d: &Window, _p: Option<&RawWindowHandle>, _dbg: bool, _kind: &str) {}

// Field context-menu command against the active edit; the clipboard glue is
// here (settings_ui stays clipboard-free). The Ctrl+letter shortcuts, Command on
// a Mac, come here too.
fn edit_cmd(dialog: &mut SettingsDialog, cmd: EditCmd, clip: Option<&mut crate::clipboard::Clipboard>) {
	match cmd {
		EditCmd::Cut => {
			if let (Some(clip), Some(text)) = (clip, dialog.selected_text()) {
				clip.set_clipboard(text);
				dialog.delete_selection();
			}
		}
		EditCmd::Copy => {
			if let (Some(clip), Some(text)) = (clip, dialog.selected_text()) {
				clip.set_clipboard(text);
			}
		}
		EditCmd::Paste => {
			if let Some(text) = clip.and_then(super::clipboard::Clipboard::get_clipboard) {
				dialog.insert_str(&text);
			}
		}
		EditCmd::Delete => dialog.delete_selection(),
		EditCmd::SelectAll => dialog.select_all(),
	}
}

fn map_action(action: Action) -> Option<DialogAction> {
	match action {
		Action::Apply => Some(DialogAction::Apply),
		Action::Ok => Some(DialogAction::ApplyAndClose),
		Action::Cancel => Some(DialogAction::Close),
		// None, plus context-menu Edit cmds (handled by edit_cmd before mapping)
		Action::None | Action::Edit(_) => None,
	}
}

// Settings-window height caps, DIP (see config::dip).
const DLG_MAX_H: f32 = 1010.0;
const DLG_DECOR_HEADROOM: f32 = 38.0; // room left for the WM's own title bar
const DLG_SNAP: f32 = 12.0; // how close a resize gets before it settles on the natural size

// About-panel geometry, DIP (see config::dip).
const ABOUT_PAD: f32 = 20.0; // panel inset around the whole content column
const ABOUT_INDENT: f32 = 16.0; // indent of a detail line under its heading
const ABOUT_TIGHT_GAP: f32 = 2.0; // heading to its first detail line
const ABOUT_LOOSE_GAP: f32 = 4.0; // title to the version line
const ABOUT_BTN_PAD_X: f32 = 16.0;
const ABOUT_BTN_PAD_Y: f32 = 8.0;
const ABOUT_TIP_ROOM: f32 = 14.0; // headroom kept below the button for its flyover
const ABOUT_BORDER: f32 = 1.0; // 1px rule around the Support button
// The flyover box's own measurements are shared with the Settings dialog's, in
// tip.rs, since both windows draw the same box.

// Ask for a laid-out box's size, and follow it at once where the platform
// resizes synchronously and doesn't send a Resized.
fn fit_window(window: &Window, gfx: &mut Gfx, size: (f32, f32)) {
	let want = winit::dpi::PhysicalSize::new(size.0.ceil() as u32, size.1.ceil() as u32);
	if let Some(applied) = crate::app::request_size(window, want) {
		gfx.resize(applied.width, applied.height);
	}
}

// The size to ask the window for after a change of display scale: the pixels it
// has now, kept to what still fits the screen. A screen fits fewer DIP at a
// higher scale, so a window dragged from a wide monitor to a smaller one at a
// higher scale comes out taller than the screen with its footer buttons under
// the taskbar.
fn size_within_caps(now: (u32, u32), caps: (f32, f32)) -> (u32, u32) {
	let cap = |px: u32, cap: f32| {
		if cap.is_finite() && cap >= 1.0 { (px as f32).min(cap).round() as u32 } else { px }
	};
	(cap(now.0, caps.0), cap(now.1, caps.1))
}

// The size a Settings window asks for after a scale change. One that sat on
// the content's size, or on the cap that held it under that, takes the
// content's size at the new scale, capped again. On Wayland the window opens
// at scale 1 and learns its real scale after, so this is the first open there.
// A size the user dragged to is kept, within the new caps. `followed` is in
// DIP and None for a maximized window; the other sizes are physical.
fn size_after_rescale(now: (u32, u32), scale: f32, followed: Option<(f32, f32)>, natural: (f32, f32), caps: (f32, f32)) -> (u32, u32) {
	let kept = size_within_caps(now, caps);
	let Some(followed) = followed else {
		return kept;
	};
	// a part pixel rounds up, as the snap does, unless the cap is what limits it
	let fit = |nat: f32, cap: f32| {
		if nat <= cap || !cap.is_finite() || cap < 1.0 { nat.ceil() as u32 } else { cap.round() as u32 }
	};
	// one DIP either way, for the rounding at both scales
	let on = |px: u32, dip: f32| (px as f32 / scale - dip).abs() <= 1.0;
	(if on(now.0, followed.0) { fit(natural.0, caps.0) } else { kept.0 }, if on(now.1, followed.1) { fit(natural.1, caps.1) } else { kept.1 })
}

// Build the About content laid out at the window origin; returns
// (lines, clickable links, (width, height)) in physical px.
fn layout_about(text: &mut TextCtx, info: &wgpu::AdapterInfo) -> (Vec<Line>, Vec<AboutLink>, (f32, f32)) {
	let menu_fg = crate::settings_ui::dialog_text();
	let menu_dim = crate::settings_ui::dialog_dim();
	let menu_link = config::MENU_LINK;
	let accel = crate::gfx::acceleration(info);
	let repo_url = env!("CARGO_PKG_REPOSITORY").to_string();
	// Every measurement below is DIP, converted here rather than at a boundary,
	// since the panel is small enough that one conversion per number is clearer
	// than a second coordinate space (settings_ui.rs is the one that needs it).
	let gap = text.dip(config::MENU_SEP_H);
	let indent = text.dip(ABOUT_INDENT);
	let tight = text.dip(ABOUT_TIGHT_GAP);
	let loose = text.dip(ABOUT_LOOSE_GAP);
	// which build this is, then which cross target it was compiled for
	let build = config::build_target();
	// read as the box opens, so it is what the session had reached then rather
	// than a figure that ticks while nobody is reading it
	let uptime = crate::tabtitle::elapsed(config::uptime().as_secs());
	#[rustfmt::skip]
	let content: Vec<(String, [u8; 3], f32, f32, bool, f32)> = vec![
		(format!("About {}", config::APP_NAME), menu_fg, 0.0, 0.0, true, 1.5),
		(format!("Version {}", env!("CARGO_PKG_VERSION")), menu_dim, 0.0, loose, false, 1.0),
		("Copyright © 2026 Jim Collier [ID: 2უNაɘ«҂թȹɤξπ๙¿ձϖ]".into(), menu_dim, 0.0, 0.0, false, 1.0),
		(format!("License: {}", env!("CARGO_PKG_LICENSE")), menu_dim, 0.0, 0.0, false, 1.0),
		("Info".into(), menu_fg, 0.0, gap, true, 1.0),
		(format!("Build:  {}  {build}", config::build_label()), menu_dim, indent, tight, false, 1.0),
		(format!("Renderer:  {}", info.name), menu_dim, indent, 0.0, false, 1.0),
		(format!("Backend:  {:?}", info.backend), menu_dim, indent, 0.0, false, 1.0),
		(format!("Acceleration:  {accel}"), menu_dim, indent, 0.0, false, 1.0),
		(format!("Uptime:  {uptime}"), menu_dim, indent, 0.0, false, 1.0),
		(repo_url.clone(), menu_link, 0.0, gap, false, 1.0),
		("Click a link to open it in your browser  ·  Esc to close".into(), menu_dim, 0.0, gap, false, 1.0),
	];

	let attrs = ui_attrs();
	let pad = text.dip(ABOUT_PAD);
	let line_h = text.ui_line_h;
	let mut content_w: f32 = 0.0;
	let mut widths = Vec::with_capacity(content.len());
	for (line_text, _, indent, _, _, scale) in &content {
		let width = indent + text.measure_ui_text(line_text, &attrs) * scale;
		widths.push(width);
		content_w = content_w.max(width);
	}

	// Support button: a filled box with a centered label; opens DONATE.md and
	// reveals that URL as a flyover on hover (config::DONATE_URL).
	let btn_label = "Support SilkTerm!";
	let (btn_pad_x, btn_pad_y) = (text.dip(ABOUT_BTN_PAD_X), text.dip(ABOUT_BTN_PAD_Y));
	let label_w = text.measure_ui_text(btn_label, &attrs);
	let btn_w = label_w + btn_pad_x * 2.0;
	let btn_h = (line_h + btn_pad_y * 2.0).max(crate::text::ui_band_floor(line_h));
	content_w = content_w.max(btn_w);
	// the button's hover flyover shows the full donate URL; size the window so it
	// isn't clipped
	content_w = content_w.max(text.measure_ui_text(config::DONATE_URL, &attrs));
	let box_w = content_w + pad * 2.0;

	let mut lines = Vec::with_capacity(content.len() + 1);
	let mut links = Vec::with_capacity(2);
	let mut y = pad;
	for (i, (line_text, color, indent, gap_before, bold, scale)) in content.into_iter().enumerate() {
		y += gap_before;
		let x = pad + indent;
		if color == menu_link {
			links.push(AboutLink { rect: Rect { x, y, w: widths[i], h: line_h }, url: Some(repo_url.clone()), tooltip: None, button: false, pick: None });
		}
		lines.push(Line { text: line_text, x, y, color, bold, scale, band: None });
		y += line_h * scale;
	}

	// Support button below the text, centered in the content column
	y += gap * 1.5;
	let btn_x = pad + (content_w - btn_w) * 0.5;
	links.push(AboutLink { rect: Rect { x: btn_x, y, w: btn_w, h: btn_h }, url: Some(config::DONATE_URL.to_string()), tooltip: Some(config::DONATE_URL.to_string()), button: true, pick: None });
	lines.push(Line { text: btn_label.into(), x: btn_x + (btn_w - label_w) * 0.5, y: y + btn_pad_y, color: menu_fg, bold: true, scale: 1.0, band: Some(Rect { x: btn_x, y, w: btn_w, h: btn_h }) });
	y += btn_h;

	// leave room below the button for the URL flyover to appear on hover
	let box_h = y + pad + line_h + text.dip(ABOUT_TIP_ROOM);
	(lines, links, (box_w, box_h))
}

fn layout_source(text: &mut TextCtx, source: &AboutSource) -> (Vec<Line>, Vec<AboutLink>, (f32, f32)) {
	match source {
		AboutSource::About(info) => layout_about(text, info),
		#[cfg(not(target_os = "windows"))]
		AboutSource::Notice(paras) => layout_notice(text, paras),
		#[cfg(not(target_os = "windows"))]
		AboutSource::Ask(ask) => layout_ask(text, ask),
	}
}

// "Line 3", "Lines 3 and 40", or "A line" when shcl couldn't say which.
fn line_names(lines: &[usize], lost: usize) -> String {
	match lines {
		[] if lost == 1 => "A line".to_string(),
		[] => format!("{lost} lines"),
		[one] => format!("Line {one}"),
		many => {
			let shown: Vec<String> = many.iter().take(5).map(ToString::to_string).collect();
			match many.len() - shown.len() {
				0 => format!("Lines {} and {}", shown[..shown.len() - 1].join(", "), shown[shown.len() - 1]),
				more => format!("Lines {} and {more} more", shown.join(", ")),
			}
		}
	}
}

/// A notice's window title and its paragraphs. The path is a paragraph of its
/// own, since it is the one part that can't be wrapped at a space.
pub fn refusal_notice(refusal: &config::Refusal) -> (String, Vec<String>) {
	let which = line_names(&refusal.lines, refusal.lost);
	let many = refusal.lines.len() > 1 || (refusal.lines.is_empty() && refusal.lost > 1);
	let it = if many { "them" } else { "it" };
	("Settings not saved".to_string(), vec![format!("{} can't save its settings file.", config::APP_NAME), refusal.path.display().to_string(), format!("{which} can't be read, and saving now would delete {it}."), "Until that's fixed, changes such as the window size, new shells, and anything set in Settings are used but not saved.".to_string()])
}

/// What a launch says when converting the settings file left settings behind:
/// how many, and the name the file as it was is kept under, in the same folder.
pub fn conversion_notice(loss: &config::ConversionLoss) -> (String, Vec<String>) {
	let (done, lost) = match (loss.how, loss.lost) {
		(config::Converted::Dropped(rewrite), _) => return dropped_notice(loss, rewrite),
		(config::Converted::InPlace, 1) => ("converted its settings file to a new format.", "One setting couldn't be converted and now does nothing.".to_string()),
		(config::Converted::InPlace, n) => ("converted its settings file to a new format.", format!("{n} settings couldn't be converted and now do nothing.")),
		(config::Converted::Rewritten, 1) => ("couldn't convert its settings file to the new format, so it wrote a new one.", "One setting couldn't be copied to the new file.".to_string()),
		(config::Converted::Rewritten, n) => ("couldn't convert its settings file to the new format, so it wrote a new one.", format!("{n} settings couldn't be copied to the new file.")),
	};
	let mut paras = vec![format!("{} {done}", config::APP_NAME), loss.path.display().to_string(), lost];
	paras.extend(backup_para(loss));
	("Settings not converted".to_string(), paras)
}

fn backup_para(loss: &config::ConversionLoss) -> Option<String> {
	let name = loss.backup.as_ref().and_then(|b| b.file_name())?;
	Some(format!("The old file was saved in the same folder, as {}.", name.to_string_lossy()))
}

// A current settings file with lines that aren't UTF-8 was written again
// without them. Some editors show such a line as if nothing were wrong, so the
// notice names each one, and the copy that still has them.
fn dropped_notice(loss: &config::ConversionLoss, rewrite: config::Rewrite) -> (String, Vec<String>) {
	let done = match rewrite {
		config::Rewrite::Kept => "wrote the file again without it",
		config::Rewrite::Template => "wrote a new one from the defaults, with every setting it could still read",
	};
	let which = line_names(&loss.lines, loss.lines.len());
	let were = if loss.lines.len() == 1 { "was" } else { "were" };
	let carried = match (rewrite, loss.lost) {
		(config::Rewrite::Kept, _) | (config::Rewrite::Template, 0) => String::new(),
		(config::Rewrite::Template, 1) => " One setting couldn't be copied to the new file.".to_string(),
		(config::Rewrite::Template, n) => {
			format!(" {n} settings couldn't be copied to the new file.")
		}
	};
	let gone = format!("{which} {were} left out.{carried}");
	let mut paras = vec![format!("{} found text that isn't UTF-8 in its settings file, and {done}.", config::APP_NAME), loss.path.display().to_string(), gone];
	paras.extend(backup_para(loss));
	("Settings file rewritten".to_string(), paras)
}

// Notice geometry, DIP (see config::dip). Windows draws its own message box.
#[cfg(not(target_os = "windows"))]
const NOTICE_WRAP: f32 = 440.0; // widest a paragraph runs before it wraps
#[cfg(not(target_os = "windows"))]
const NOTICE_PARA_GAP: f32 = 10.0;
#[cfg(not(target_os = "windows"))]
const NOTICE_BTN_MIN_W: f32 = 88.0;
#[cfg(not(target_os = "windows"))]
const ASK_BOX_GAP: f32 = 8.0; // check box -> its label
#[cfg(not(target_os = "windows"))]
const ASK_BTN_GAP: f32 = 10.0; // between the question's buttons

// Paragraphs wrapped at word breaks to NOTICE_WRAP: each row's text, its color,
// and the gap above it. The paragraph at `path` is a path, which sits right
// under the sentence before it, breaks after a separator, and shows dimmed.
#[cfg(not(target_os = "windows"))]
fn wrap_paras(text: &mut TextCtx, paras: &[String], path: Option<usize>) -> Vec<(String, [u8; 3], f32)> {
	let fg = crate::settings_ui::dialog_text();
	let dim = crate::settings_ui::dialog_dim();
	let attrs = ui_attrs();
	let wrap = text.ui_text_dip(NOTICE_WRAP);
	let para_gap = text.dip(NOTICE_PARA_GAP);
	let mut rows: Vec<(String, [u8; 3], f32)> = Vec::new();
	for (i, para) in paras.iter().enumerate() {
		let is_path = path == Some(i);
		let gap = match i {
			0 => 0.0,
			_ if is_path => text.dip(ABOUT_TIGHT_GAP),
			_ => para_gap,
		};
		let color = if is_path { dim } else { fg };
		let (words, joiner): (Vec<&str>, &str) = if is_path { (para.split_inclusive(['/', '\\']).collect(), "") } else { (para.split(' ').collect(), " ") };
		let mut row = String::new();
		let mut first = true;
		for word in words {
			let tried = if row.is_empty() { word.to_string() } else { format!("{row}{joiner}{word}") };
			if !row.is_empty() && text.measure_ui_text(&tried, &attrs) > wrap {
				rows.push((std::mem::take(&mut row), color, if first { gap } else { 0.0 }));
				first = false;
				row = word.to_string();
			} else {
				row = tried;
			}
		}
		rows.push((row, color, if first { gap } else { 0.0 }));
	}
	rows
}

// The tmux question laid out at the window origin: its paragraphs, the "Don't
// ask me next time" box, and Cancel, End, and Detach at the bottom right with
// Detach the default. Physical px, like the notice.
#[cfg(not(target_os = "windows"))]
fn layout_ask(text: &mut TextCtx, ask: &Ask) -> (Vec<Line>, Vec<AboutLink>, (f32, f32)) {
	let fg = crate::settings_ui::dialog_text();
	let attrs = ui_attrs();
	let pad = text.dip(ABOUT_PAD);
	let line_h = text.ui_line_h;
	let rows = wrap_paras(text, &ask.paras, None);
	let box_sz = check_box_size(line_h);
	let box_gap = text.dip(ASK_BOX_GAP);
	let remember_label = "Don't ask me next time";
	let remember_w = box_sz + box_gap + text.measure_ui_text(remember_label, &attrs);

	let (btn_pad_x, btn_pad_y) = (text.dip(ABOUT_BTN_PAD_X), text.dip(ABOUT_BTN_PAD_Y));
	let btn_h = (line_h + btn_pad_y * 2.0).max(crate::text::ui_band_floor(line_h));
	let btn_gap = text.dip(ASK_BTN_GAP);
	let buttons: Vec<(&str, AskPart, f32, f32)> = [("Cancel", AskPart::Cancel), ("End", AskPart::End), ("Detach", AskPart::Detach)]
		.into_iter()
		.map(|(label, part)| {
			let label_w = text.measure_ui_text(label, &attrs);
			let w = (label_w + btn_pad_x * 2.0).max(text.dip(NOTICE_BTN_MIN_W));
			(label, part, label_w, w)
		})
		.collect();
	let run_w = buttons.iter().map(|b| b.3).sum::<f32>() + btn_gap * 2.0;

	let mut content_w = run_w.max(remember_w);
	for (row, _, _) in &rows {
		content_w = content_w.max(text.measure_ui_text(row, &attrs));
	}
	let mut lines = Vec::with_capacity(rows.len() + 4);
	let mut links = Vec::with_capacity(4);
	let mut y = pad;
	for (row, color, gap) in rows {
		y += gap;
		lines.push(Line { text: row, x: pad, y, color, bold: false, scale: 1.0, band: None });
		y += line_h;
	}
	y += text.dip(NOTICE_PARA_GAP) * 1.5;
	// the box and its label are one target, the way a toggle's are in Settings
	links.push(AboutLink { rect: Rect { x: pad, y, w: remember_w, h: line_h }, url: None, tooltip: None, button: false, pick: Some(AskPart::Remember) });
	lines.push(Line { text: remember_label.into(), x: pad + box_sz + box_gap, y, color: fg, bold: false, scale: 1.0, band: None });
	y += line_h;
	y += text.dip(config::MENU_SEP_H) * 2.0;
	let mut x = pad + content_w - run_w;
	for (label, part, label_w, w) in buttons {
		links.push(AboutLink { rect: Rect { x, y, w, h: btn_h }, url: None, tooltip: None, button: true, pick: Some(part) });
		lines.push(Line { text: label.into(), x: x + (w - label_w) * 0.5, y: y + btn_pad_y, color: fg, bold: false, scale: 1.0, band: Some(Rect { x, y, w, h: btn_h }) });
		x += w + btn_gap;
	}
	y += btn_h;
	(lines, links, (content_w + pad * 2.0, y + pad))
}

/// Side of a check box, for a UI line `line_h` tall.
pub fn check_box_size(line_h: f32) -> f32 {
	(line_h * 0.8).round()
}

// A notice laid out at the window origin: its paragraphs wrapped at word
// breaks, and an OK button at the bottom right. Physical px, like layout_about.
#[cfg(not(target_os = "windows"))]
fn layout_notice(text: &mut TextCtx, paras: &[String]) -> (Vec<Line>, Vec<AboutLink>, (f32, f32)) {
	let fg = crate::settings_ui::dialog_text();
	let attrs = ui_attrs();
	let pad = text.dip(ABOUT_PAD);
	let line_h = text.ui_line_h;
	let rows = wrap_paras(text, paras, Some(1));

	let label = "OK";
	let (btn_pad_x, btn_pad_y) = (text.dip(ABOUT_BTN_PAD_X), text.dip(ABOUT_BTN_PAD_Y));
	let label_w = text.measure_ui_text(label, &attrs);
	let btn_w = (label_w + btn_pad_x * 2.0).max(text.dip(NOTICE_BTN_MIN_W));
	let btn_h = (line_h + btn_pad_y * 2.0).max(crate::text::ui_band_floor(line_h));
	let mut content_w = btn_w;
	for (row, _, _) in &rows {
		content_w = content_w.max(text.measure_ui_text(row, &attrs));
	}

	let mut lines = Vec::with_capacity(rows.len() + 1);
	let mut y = pad;
	for (row, color, gap) in rows {
		y += gap;
		lines.push(Line { text: row, x: pad, y, color, bold: false, scale: 1.0, band: None });
		y += line_h;
	}
	// clear of the text above it, the way the Settings footer is
	y += text.dip(config::MENU_SEP_H) * 2.0;
	let btn_x = pad + content_w - btn_w;
	let links = vec![AboutLink { rect: Rect { x: btn_x, y, w: btn_w, h: btn_h }, url: None, tooltip: None, button: true, pick: None }];
	lines.push(Line { text: label.into(), x: btn_x + (btn_w - label_w) * 0.5, y: y + btn_pad_y, color: fg, bold: false, scale: 1.0, band: Some(Rect { x: btn_x, y, w: btn_w, h: btn_h }) });
	y += btn_h;
	(lines, links, (content_w + pad * 2.0, y + pad))
}

/// The part of the screen a window can occupy: the monitor minus the
/// taskbar/panels/docks. winit has no API for it, so each platform is asked in
/// its own way and anything else falls back to the whole monitor. Physical
/// pixels, screen coordinates. Takes a handle rather than a window because the
/// window that wants the answer often isn't the one to ask (see `settings_caps`).
#[cfg(target_os = "windows")]
pub fn work_area_of(handle: RawWindowHandle) -> Option<(i32, i32, i32, i32)> {
	use windows_sys::Win32::Graphics::Gdi::{GetMonitorInfoW, MONITOR_DEFAULTTONEAREST, MONITORINFO, MonitorFromWindow};

	let RawWindowHandle::Win32(h) = handle else {
		return None;
	};
	// SAFETY: a dead hwnd only gets a null monitor, checked below. `info` is an
	// all-integer struct, zeroed with `cbSize` set, and outlives the call.
	unsafe {
		let monitor = MonitorFromWindow(h.hwnd.get() as *mut _, MONITOR_DEFAULTTONEAREST);
		if monitor.is_null() {
			return None;
		}
		let mut info: MONITORINFO = core::mem::zeroed();
		info.cbSize = core::mem::size_of::<MONITORINFO>() as u32;
		if GetMonitorInfoW(monitor, core::ptr::addr_of_mut!(info)) == 0 {
			return None;
		}
		let r = info.rcWork;
		Some((r.left, r.top, r.right - r.left, r.bottom - r.top))
	}
}

/// X11 publishes it as `_NET_WORKAREA` on the root window, 4 CARDINALs per
/// virtual desktop, so the current desktop picks the entry. It spans the whole
/// virtual screen rather than one monitor, which is as much as the protocol
/// offers, so `usable_screen` treats it as a cap rather than an answer. Wayland
/// has no equivalent and returns None.
#[cfg(target_os = "linux")]
pub fn work_area_of(handle: RawWindowHandle) -> Option<(i32, i32, i32, i32)> {
	use x11rb::connection::Connection;
	use x11rb::protocol::xproto::{AtomEnum, ConnectionExt as _};

	match handle {
		RawWindowHandle::Xlib(_) | RawWindowHandle::Xcb(_) => {}
		_ => return None,
	}
	let (conn, screen) = x11rb::connect(None).ok()?;
	let root = conn.setup().roots.get(screen)?.root;
	let read = |name: &[u8], len: u32| -> Option<Vec<u32>> {
		let atom = conn.intern_atom(true, name).ok()?.reply().ok()?.atom;
		let reply = conn.get_property(false, root, atom, AtomEnum::CARDINAL, 0, len).ok()?.reply().ok()?;
		Some(reply.value32()?.collect())
	};
	// A window manager that publishes the work area but not the current desktop
	// still has a usable first entry; don't throw the answer away over it.
	let desktop = read(b"_NET_CURRENT_DESKTOP", 1).and_then(|v| v.first().copied()).unwrap_or(0) as usize;
	let areas = read(b"_NET_WORKAREA", 256)?;
	let quad = areas.chunks_exact(4).nth(desktop).or_else(|| areas.chunks_exact(4).next())?;
	Some((quad[0] as i32, quad[1] as i32, quad[2] as i32, quad[3] as i32))
}

/// macOS: the screen's visible frame, which leaves out the menu bar and the
/// Dock. Without it the cap was the whole display, and a dialog that tall was
/// pushed down from under the menu bar until its buttons left the screen.
#[cfg(target_os = "macos")]
pub fn work_area_of(handle: RawWindowHandle) -> Option<(i32, i32, i32, i32)> {
	use objc2::MainThreadMarker;
	use objc2_app_kit::{NSScreen, NSView};

	let RawWindowHandle::AppKit(h) = handle else {
		return None;
	};
	let mtm = MainThreadMarker::new()?;
	// SAFETY: an AppKit handle names the window's live NSView, and the marker
	// above proves this is the main thread, the only one AppKit runs on.
	let view: &NSView = unsafe { h.ns_view.cast::<NSView>().as_ref() };
	let screen = view.window()?.screen()?;
	// Cocoa's origin is the bottom-left of the first screen, the one with the
	// menu bar, which is the same display winit measures from.
	let primary = NSScreen::screens(mtm).firstObject()?;
	let area = screen.visibleFrame();
	Some(flip_cocoa_rect((area.origin.x, area.origin.y), (area.size.width, area.size.height), primary.frame().size.height, screen.backingScaleFactor()))
}

#[cfg(not(any(target_os = "windows", target_os = "linux", target_os = "macos")))]
pub fn work_area_of(_handle: RawWindowHandle) -> Option<(i32, i32, i32, i32)> {
	None
}

// Cocoa measures the screen in points from the bottom-left of the primary
// display, y up. winit measures in physical pixels from its top-left, y down.
#[cfg_attr(not(target_os = "macos"), allow(dead_code, reason = "Cocoa only, tested everywhere"))]
fn flip_cocoa_rect(origin: (f64, f64), size: (f64, f64), primary_h: f64, scale: f64) -> (i32, i32, i32, i32) {
	let top = primary_h - (origin.1 + size.1);
	((origin.0 * scale).round() as i32, (top * scale).round() as i32, (size.0 * scale).round() as i32, (size.1 * scale).round() as i32)
}

/// Where a dialog goes: centered over the terminal, then pulled back onto the
/// work area, or a tall dialog centered on a tall terminal puts its own buttons
/// under the taskbar or the Dock. With no work area to go by it only keeps off
/// the negative side of the origin.
#[cfg_attr(not(any(target_os = "windows", target_os = "macos")), allow(dead_code, reason = "Linux window managers place transients themselves"))]
pub fn dialog_origin(parent_pos: (i32, i32), parent_size: (u32, u32), dialog: (u32, u32), work: Option<(i32, i32, i32, i32)>) -> (i32, i32) {
	let (dlg_w, dlg_h) = (dialog.0 as i32, dialog.1 as i32);
	let x = parent_pos.0 + (parent_size.0 as i32 - dlg_w) / 2;
	let y = parent_pos.1 + (parent_size.1 as i32 - dlg_h) / 2;
	match work {
		Some((ax, ay, aw, ah)) => (x.clamp(ax, (ax + aw - dlg_w).max(ax)), y.clamp(ay, (ay + ah - dlg_h).max(ay))),
		None => (x.max(0), y.max(0)),
	}
}

pub fn work_area(window: &Window) -> Option<(i32, i32, i32, i32)> {
	use winit::raw_window_handle::HasWindowHandle;
	work_area_of(window.window_handle().ok()?.as_raw())
}

// The screen a dialog may use. The work area is what a window can occupy once
// the taskbar has had its share, but on X11 it spans every monitor at once, so
// it is a cap rather than an answer: the smaller of the 2 is what one window
// gets. The monitor alone still counts whatever the taskbar has taken.
fn usable_screen(work: Option<(f32, f32)>, monitor: Option<(f32, f32)>) -> (f32, f32) {
	match (work, monitor) {
		(Some(work), Some(monitor)) => (work.0.min(monitor.0), work.1.min(monitor.1)),
		(Some(only), None) | (None, Some(only)) => only,
		(None, None) => (f32::MAX, f32::MAX),
	}
}

// The monitor a window is on, physical pixels. None when it can't say, as a
// Wayland window can't until the compositor has shown it on an output, or when
// the output reports no mode.
fn monitor_size(window: &Window) -> Option<(u32, u32)> {
	let size = window.current_monitor()?.size();
	(size.width > 0 && size.height > 0).then_some((size.width, size.height))
}

fn logical_size(physical: (u32, u32), factor: f64) -> (f32, f32) {
	let factor = if factor > 0.0 && factor.is_finite() { factor } else { 1.0 };
	((f64::from(physical.0) / factor) as f32, (f64::from(physical.1) / factor) as f32)
}

// Which monitor a dialog's caps go by. Before it is placed, its own answer is
// for wherever the origin is, and on Wayland there is none, so the terminal it
// opens over comes first. Once placed it may have been dragged to another
// monitor, so its own answer wins and the terminal's is the fallback. On
// Wayland it may still have none at the first scale change.
fn pick_monitor(own: Option<(f32, f32)>, parent: Option<(f32, f32)>, placed: bool) -> Option<(f32, f32)> {
	if placed { own.or(parent) } else { parent.or(own) }
}

// The size caps, given what the screen leaves and what the frame costs. Split
// out from the window so the arithmetic can be tested without one.
fn caps_from(screen: (f32, f32), decor: (f32, f32), scale: f32) -> (f32, f32) {
	// The frame can only be measured once there is one, and X11 adds it at map
	// time, after the first measurement. Hence the DIP allowance to fall back on.
	let decor_h = if decor.1 > 0.0 { decor.1 } else { DLG_DECOR_HEADROOM * scale };
	((screen.0 - decor.0).max(1.0), (screen.1 - decor_h).min(DLG_MAX_H * scale).max(1.0))
}

// Magnetic snap: a size within `snap` of the one the content wants settles
// exactly on it, and anything further away is left alone. A part pixel rounds
// up, since a window a fraction short of the content scrolls sideways by it.
fn snap_to(have: f32, want: f32, snap: f32) -> f32 {
	if (have - want).abs() <= snap { want.ceil() } else { have }
}

// What the window manager's own frame adds around the client area. Zero before
// the window is mapped (X11 has no frame yet), which is what the DIP fallback
// beside every caller is for.
fn decor_extra(window: &Window) -> (f32, f32) {
	let (outer, inner) = (window.outer_size(), window.inner_size());
	((outer.width as f32 - inner.width as f32).max(0.0), (outer.height as f32 - inner.height as f32).max(0.0))
}

// What a dialog draws a tip for this frame, and when the loop has to come back
// to raise one. Split out of `render` because the drawing needs a surface and
// the decision doesn't.
fn tip_gate(dwell: &mut crate::tip::Dwell<Rect>, over: Option<Rect>, now: std::time::Instant) -> (Option<Rect>, Option<u64>) {
	dwell.point_at(over);
	let wake = dwell.wake().map(|due| due.saturating_duration_since(now).as_millis() as u64);
	(dwell.ripe(), wake)
}

#[cfg(test)]
mod tests {
	use std::time::Instant;

	use super::{ABOUT_PAD, AboutSource, DLG_DECOR_HEADROOM, DLG_MAX_H, DLG_SNAP, Rect, caps_from, conversion_notice, dialog_origin, flip_cocoa_rect, layout_about, layout_source, logical_size, pick_monitor, refusal_notice, size_after_rescale, size_within_caps, snap_to, tip_gate, usable_screen};
	use crate::config;
	use crate::text::{TextCtx, ui_attrs};

	// What a conversion that left settings behind says: which file, how many,
	// and the name of the copy beside it.
	// Test ID: ddex3
	#[test]
	fn a_conversion_notice_says_how_many_and_where_the_copy_is() {
		let said = |lost: usize, backup: Option<&str>| conversion_notice(&config::ConversionLoss { path: std::path::PathBuf::from("/home/me/.config/silkterm/config.shcl"), backup: backup.map(|name| std::path::Path::new("/home/me/.config/silkterm").join(name)), lost, how: config::Converted::InPlace, lines: Vec::new() });
		let (title, paras) = said(2, Some("config_backup_20261003-142233_format-v2.shcl"));
		assert_eq!(title, "Settings not converted");
		assert_eq!(paras.len(), 4, "{paras:?}");
		assert_eq!(paras[1], "/home/me/.config/silkterm/config.shcl");
		assert_eq!(paras[2], "2 settings couldn't be converted and now do nothing.");
		assert_eq!(paras[3], "The old file was saved in the same folder, as config_backup_20261003-142233_format-v2.shcl.");
		let (_, one) = said(1, None);
		assert_eq!(one[2], "One setting couldn't be converted and now does nothing.");
		assert_eq!(one.len(), 3, "no copy, nothing said about one");
	}

	// A file that couldn't be converted in place was written new, and its
	// notice says so, with what was left behind and the copy that still has it.
	// Test ID: ddf6h
	#[test]
	fn a_rewritten_file_notice_says_it_was_written_new() {
		let said = |lost: usize| conversion_notice(&config::ConversionLoss { path: std::path::PathBuf::from("/home/me/.config/silkterm/config.shcl"), backup: Some(std::path::PathBuf::from("/home/me/.config/silkterm/config_backup_20261003-142233_format-v2.shcl")), lost, how: config::Converted::Rewritten, lines: Vec::new() });
		let (title, paras) = said(3);
		assert_eq!(title, "Settings not converted");
		assert_eq!(paras[0], format!("{} couldn't convert its settings file to the new format, so it wrote a new one.", config::APP_NAME));
		assert_eq!(paras[2], "3 settings couldn't be copied to the new file.");
		assert!(paras[3].ends_with("config_backup_20261003-142233_format-v2.shcl."));
		assert_eq!(said(1).1[2], "One setting couldn't be copied to the new file.");
	}

	// What a refused save says: which file, which lines, and what that costs.
	// Test ID: dct5m
	#[test]
	fn a_refused_save_names_the_file_and_the_lines() {
		let said = |lines: &[usize], lost: usize| {
			let refusal = crate::config::Refusal { path: std::path::PathBuf::from("/home/me/.config/silkterm/config.shcl"), lines: lines.to_vec(), lost };
			refusal_notice(&refusal)
		};
		let (title, paras) = said(&[12], 1);
		assert_eq!(title, "Settings not saved");
		assert_eq!(paras[1], "/home/me/.config/silkterm/config.shcl");
		assert_eq!(paras[2], "Line 12 can't be read, and saving now would delete it.");
		assert!(paras[3].contains("not saved"));
		assert_eq!(said(&[3, 40], 2).1[2], "Lines 3 and 40 can't be read, and saving now would delete them.");
		assert_eq!(said(&[1, 2, 3, 4, 5, 6, 7], 7).1[2], "Lines 1, 2, 3, 4, 5 and 2 more can't be read, and saving now would delete them.");
		assert_eq!(said(&[], 1).1[2], "A line can't be read, and saving now would delete it.");
		assert_eq!(said(&[], 3).1[2], "3 lines can't be read, and saving now would delete them.");
	}

	// Off since a current file that isn't UTF-8 is written again without those
	// lines (2026100315581313), so no save is refused for them and `Refusal` no
	// longer says why. `a_notice_for_dropped_lines_names_them_and_the_copy` covers
	// the notice now.
	// // Lines that aren't UTF-8 look fine in some editors, so the notice says
	// // what is wrong with them.
	// // Test ID: ddf77
	// #[test]
	// fn a_notice_for_lines_that_are_not_utf8_says_so() {
	// 	let said = |lines: &[usize]| {
	// 		refusal_notice(&crate::config::Refusal {
	// 			path: std::path::PathBuf::from("/home/me/.config/silkterm/config.shcl"),
	// 			lines: lines.to_vec(),
	// 			lost: lines.len(),
	// 			why: crate::config::Unreadable::NotUtf8,
	// 		})
	// 	};
	// 	let (title, paras) = said(&[3]);
	// 	assert_eq!(title, "Settings not saved");
	// 	assert_eq!(
	// 		paras[2],
	// 		"Line 3 cannot be read, since it is not UTF-8 text, and saving now would delete it."
	// 	);
	// 	assert_eq!(
	// 		said(&[3, 40]).1[2],
	// 		"Lines 3 and 40 cannot be read, since they are not UTF-8 text, and saving now would delete them."
	// 	);
	// }

	// A file written again without lines that aren't UTF-8 says which lines
	// went and where the copy that has them is. One that had to start from the
	// template also says what it couldn't copy.
	// Test ID: ddf92
	#[test]
	fn a_notice_for_dropped_lines_names_them_and_the_copy() {
		let said = |lines: &[usize], lost: usize, rewrite: config::Rewrite| conversion_notice(&config::ConversionLoss { path: std::path::PathBuf::from("/home/me/.config/silkterm/config.shcl"), backup: Some(std::path::PathBuf::from("/home/me/.config/silkterm/config_backup_20261003-142233_format-v3.shcl")), lost, how: config::Converted::Dropped(rewrite), lines: lines.to_vec() });
		let (title, paras) = said(&[3], 1, config::Rewrite::Kept);
		assert_eq!(title, "Settings file rewritten");
		assert_eq!(paras, vec![format!("{} found text that isn't UTF-8 in its settings file, and wrote the file again without it.", config::APP_NAME), "/home/me/.config/silkterm/config.shcl".to_string(), "Line 3 was left out.".to_string(), "The old file was saved in the same folder, as config_backup_20261003-142233_format-v3.shcl.".to_string(),]);
		let (_, paras) = said(&[3, 40], 2, config::Rewrite::Template);
		assert_eq!(paras[0], format!("{} found text that isn't UTF-8 in its settings file, and wrote a new one from the defaults, with every setting it could still read.", config::APP_NAME));
		assert_eq!(paras[2], "Lines 3 and 40 were left out. 2 settings couldn't be copied to the new file.");
		assert_eq!(said(&[3], 0, config::Rewrite::Template).1[2], "Line 3 was left out.");
	}

	// A tip in a dialog waits for the pointer to rest, the way one in the tab
	// strip or a menu does. Drawing it needs a GPU, so what is pinned here is the
	// decision render asks for: whether there is a tip to draw, and when to come
	// back for one.
	// Test ID: dcq5s
	#[test]
	fn a_dialog_tip_waits_for_the_pointer_to_rest() {
		let mut dwell = crate::tip::Dwell::default();
		let ok = Rect { x: 10.0, y: 20.0, w: 60.0, h: 24.0 };
		let (drawn, wake) = tip_gate(&mut dwell, Some(ok), Instant::now());
		assert_eq!(drawn, None, "the tip came up before the pointer had rested");
		assert!(wake.is_some(), "nothing would wake the loop to raise it");
		std::thread::sleep(crate::tip::DELAY);
		let (drawn, wake) = tip_gate(&mut dwell, Some(ok), Instant::now());
		assert_eq!(drawn, Some(ok), "a rested pointer got no tip");
		assert_eq!(wake, None, "a tip already up still asked for a wake-up");
		// crossing to another control starts the wait again
		let cancel = Rect { x: 80.0, y: 20.0, w: 60.0, h: 24.0 };
		assert_eq!(tip_gate(&mut dwell, Some(cancel), Instant::now()).0, None);
		// and leaving them all puts the tip away
		assert_eq!(tip_gate(&mut dwell, None, Instant::now()).0, None);
	}

	// A 1080p screen at 150% with a taskbar leaves 1008 usable, and the dialog
	// was being sized against the full 1080, so its footer buttons sat behind the
	// taskbar with no way to reach OK.
	// Test ID: dcd34
	#[test]
	fn the_height_cap_comes_off_the_usable_screen_not_the_monitor() {
		let scale = 1.5;
		let frame = 45.0; // a measured Windows title bar at 150%
		let screen = usable_screen(Some((1920.0, 1008.0)), Some((1920.0, 1080.0)));
		assert_eq!(screen, (1920.0, 1008.0), "the taskbar's share is not ours");
		let (_, usable) = caps_from(screen, (6.0, frame), scale);
		assert!(usable + frame <= 1008.0, "a window of {usable} plus its {frame} frame does not fit 1008");
		// and the whole monitor would have been too tall by more than the frame
		let (_, whole) = caps_from((1920.0, 1080.0), (6.0, frame), scale);
		assert!(whole > usable);
	}

	// Before the window is mapped there is no frame to measure, so the allowance
	// stands in for one. It's a DIP figure, so it grows with the scale.
	// Test ID: dcd35
	#[test]
	fn an_unmapped_window_falls_back_to_the_dip_allowance() {
		for scale in [1.0, 1.5, 2.0] {
			let (_, h) = caps_from((1920.0, 1000.0), (0.0, 0.0), scale);
			assert_eq!(h, (1000.0 - DLG_DECOR_HEADROOM * scale).min(DLG_MAX_H * scale));
		}
	}

	// On Wayland a dialog learns its output only once it is shown, after its
	// first measurement and its first scale change. With only its own monitor to
	// go by, the cap was DLG_MAX_H alone, and at 1.5 the window came out taller
	// than a 1200 pixel screen.
	// Test ID: dez6a
	#[test]
	fn a_dialog_that_cannot_name_its_monitor_goes_by_the_terminals() {
		// A 1600 x 1200 output at 1.5 is 800 tall to a window still at scale 1.
		let (w, h) = logical_size((1600, 1200), 1.5);
		assert!((w - 1066.67).abs() < 0.01 && (h - 800.0).abs() < 0.01);
		for (scale, screen_h) in [(1.0, 800.0), (1.5, 1200.0)] {
			let terminal = Some((w * scale, h * scale));
			assert_eq!(pick_monitor(None, terminal, false), terminal);
			assert_eq!(pick_monitor(None, terminal, true), terminal);
			let (_, cap) = caps_from(usable_screen(None, terminal), (0.0, 0.0), scale);
			assert!(cap < screen_h, "at {scale} a cap of {cap} does not fit a screen {screen_h} tall");
		}
		let terminal = Some((1600.0, 1200.0));
		// Not yet placed, its own answer is for the origin's monitor.
		let origin = Some((3440.0, 1440.0));
		assert_eq!(pick_monitor(origin, terminal, false), terminal);
		// Placed, it may have been dragged to another one.
		assert_eq!(pick_monitor(origin, terminal, true), origin);
		assert_eq!(pick_monitor(origin, None, false), origin);
		assert_eq!(pick_monitor(None, None, true), None);
	}

	// Test ID: dcd36
	#[test]
	fn a_screen_that_answers_nothing_still_yields_a_usable_cap() {
		let (w, h) = caps_from(usable_screen(None, None), (0.0, 0.0), 1.0);
		assert!(w > 0.0 && h > 0.0 && h <= DLG_MAX_H);
		// no work area published: the monitor is all there is to go on
		assert_eq!(usable_screen(None, Some((800.0, 600.0))), (800.0, 600.0));
	}

	// A Mac laptop: a Retina screen that looks like 1440x900, a 25 point menu
	// bar and a Dock. Sized against the whole display, the dialog plus its title
	// bar was taller than what lies below the menu bar, so macOS pushed it down
	// until the buttons were off the bottom. Off the visible frame it fits, and
	// placed over a terminal near the top it still clears the menu bar.
	// Test ID: ddcdz
	#[test]
	fn a_mac_dialog_fits_between_the_menu_bar_and_the_dock() {
		let scale = 2.0;
		let (menu_bar, dock) = (25.0, 70.0);
		let work = flip_cocoa_rect((0.0, dock), (1440.0, 900.0 - menu_bar - dock), 900.0, scale);
		assert_eq!(work, (0, 50, 2880, 1610), "below the menu bar, above the Dock");
		let (ax, ay, aw, ah) = work;
		let title_bar = 28.0 * 2.0;
		let screen = usable_screen(Some((aw as f32, ah as f32)), Some((2880.0, 1800.0)));
		let (_, cap) = caps_from(screen, (0.0, title_bar), scale as f32);
		let outer = (cap + title_bar) as u32;
		assert!(outer <= ah as u32, "{outer} tall does not fit {ah}");
		let (x, y) = dialog_origin((200, 60), (1600, 1300), (1300, outer), Some(work));
		assert!(y >= ay && y + outer as i32 <= ay + ah, "y {y} runs off");
		assert!(x >= ax && x + 1300 <= ax + aw);
	}

	// A second monitor above or left of the primary has negative coordinates,
	// and a dialog on it stays there rather than jumping to the primary.
	// Test ID: ddce0
	#[test]
	fn a_dialog_stays_on_a_monitor_left_of_the_primary() {
		let work = flip_cocoa_rect((-1920.0, 0.0), (1920.0, 1055.0), 1080.0, 1.0);
		assert_eq!(work, (-1920, 25, 1920, 1055));
		let (x, y) = dialog_origin((-1800, 100), (1600, 900), (800, 1000), Some(work));
		assert_eq!((x, y), (-1400, 50));
		// nothing known about the screen: only the negative side is refused
		assert_eq!(dialog_origin((-1800, -50), (1600, 900), (800, 1000), None), (0, 0));
		assert_eq!(dialog_origin((100, 100), (1000, 800), (600, 400), None), (300, 300));
	}

	// Test ID: dcd37
	#[test]
	fn a_resize_settles_on_the_natural_size_and_lets_go_past_the_snap() {
		let want = 648.0;
		assert_eq!(snap_to(want - DLG_SNAP + 1.0, want, DLG_SNAP), want);
		assert_eq!(snap_to(want + DLG_SNAP - 1.0, want, DLG_SNAP), want);
		let far = want + DLG_SNAP + 1.0;
		assert_eq!(snap_to(far, want, DLG_SNAP), far);
		// already there: the snap is a no-op, which is what stops it looping
		assert_eq!(snap_to(want, want, DLG_SNAP), want);
		// content a fraction wider than a whole pixel gets the next pixel, or the
		// window is short of it and scrolls sideways by the fraction
		assert_eq!(snap_to(705.0, 706.4, DLG_SNAP), 707.0);
		assert_eq!(snap_to(707.0, 706.4, DLG_SNAP), 707.0);
	}

	// A scale change leaves the window at the pixels it already had, and the
	// screen fits fewer DIP at the higher scale. Nothing else pulls the window
	// back onto it.
	// Test ID: dcwhr
	#[test]
	fn a_window_is_capped_to_what_the_screen_can_fit_at_the_new_scale() {
		// inside the caps: left exactly as it is, no resize asked for
		assert_eq!(size_within_caps((800, 600), (1920.0, 1080.0)), (800, 600));
		// taller than the screen now fits: pulled back, width untouched
		assert_eq!(size_within_caps((800, 1400), (1920.0, 1080.0)), (800, 1080));
		// and both, dragged to a smaller monitor at a higher scale
		assert_eq!(size_within_caps((2000, 1400), (1280.0, 700.0)), (1280, 700));
		// About and the notice never measure a cap, so an unset one changes nothing
		assert_eq!(size_within_caps((800, 600), (f32::MAX, f32::MAX)), (800, 600));
		// a screen that measured as nothing isn't a reason to shrink to nothing
		assert_eq!(size_within_caps((800, 600), (0.0, 0.0)), (800, 600));
	}

	// On Wayland Settings opens at scale 1, sized to its content there, and then
	// learns the real scale. The window keeps its DIP size, but the content
	// measures a little larger at 1.25, so it was left short and scrolled both
	// ways. A window that sat on its content's size, or on the cap under it,
	// takes the content's new size. One the user dragged keeps its size.
	// Test ID: dez60
	#[test]
	fn a_window_on_its_natural_size_takes_the_new_one_after_a_scale_change() {
		let caps = (3.0e38, 1262.5);
		// opened at 1x on 837 x 914, now 1046 x 1143 at 1.25, and the content
		// wants 1082 x 1170 there
		let natural = (1081.998, 1170.0);
		assert_eq!(size_after_rescale((1046, 1143), 1.25, Some((836.88, 914.0)), natural, caps), (1082, 1170));
		// dragged away from it on both sides: kept
		assert_eq!(size_after_rescale((1250, 1000), 1.25, Some((836.88, 914.0)), natural, caps), (1250, 1000));
		// each side on its own: the width was dragged, the height wasn't
		assert_eq!(size_after_rescale((1250, 1143), 1.25, Some((836.88, 914.0)), natural, caps), (1250, 1170));
		// held under its content by the cap, it follows the new cap
		assert_eq!(size_after_rescale((1046, 1263), 1.25, Some((836.88, 1010.0)), (1082.0, 1400.0), (1920.0, 1200.0)), (1082, 1200));
		// a maximized window is the window manager's, so only the caps apply
		assert_eq!(size_after_rescale((1046, 1143), 1.25, None, natural, caps), (1046, 1143));
		// what the screen leaves still wins over the content
		assert_eq!(size_after_rescale((1046, 1143), 1.25, Some((836.88, 914.0)), natural, (1000.0, 1100.0)), (1000, 1100));
	}

	// A notice is whatever was laid out from a notice's paragraphs. Nothing else
	// says so, so the box's title, focus, and OK all follow its source.
	// Test ID: ddj86
	#[test]
	fn only_a_notice_source_is_a_notice() {
		assert!(!AboutSource::About(Box::new(adapter())).is_notice());
		#[cfg(not(target_os = "windows"))]
		assert!(AboutSource::Notice(vec!["text".into()]).is_notice());
	}

	fn adapter() -> wgpu::AdapterInfo {
		crate::gfx::test_adapter("X", wgpu::DeviceType::Cpu)
	}

	// A button's caption centers its capitals in the button, as a Settings tab
	// title does, and the button is tall enough for that with the descenders
	// clear. Every box with buttons: About, a notice, and the tmux question.
	// Test ID: df4cw
	#[test]
	#[cfg_attr(miri, ignore = "too slow under Miri")]
	fn each_button_caption_centers_its_capitals_in_the_button() {
		let sources = [
			AboutSource::About(Box::new(adapter())),
			#[cfg(not(target_os = "windows"))]
			AboutSource::Notice(vec!["Something to say.".into()]),
			#[cfg(not(target_os = "windows"))]
			AboutSource::Ask(super::Ask { paras: vec!["A question.".into()], remember: false, focus: super::AskPart::Detach }),
		];
		for scale in [1.0, 1.5] {
			let mut text = TextCtx::new_cpu(scale);
			let floor = crate::text::ui_band_floor(text.ui_line_h);
			for source in &sources {
				let (lines, links, _) = layout_source(&mut text, source);
				let buttons: Vec<_> = links.iter().filter(|l| l.button).collect();
				assert!(!buttons.is_empty());
				for b in buttons {
					assert!(b.rect.h + 0.01 >= floor, "a button shorter than its text needs");
					let captions = lines.iter().filter(|l| l.band == Some(b.rect)).count();
					assert_eq!(captions, 1, "one caption centered in each button");
				}
				let banded = lines.iter().filter(|l| l.band.is_some()).count();
				assert_eq!(banded, links.iter().filter(|l| l.button).count());
			}
		}
	}

	// The Support button opens the donation page and shows its address as a
	// flyover, and the box is wide enough that the flyover isn't cut off.
	// Test ID: dd5ne
	#[test]
	#[cfg_attr(miri, ignore = "too slow under Miri")]
	fn the_about_box_has_a_support_button_with_room_for_its_address() {
		let mut text = TextCtx::new_cpu(1.0);
		let (lines, links, (box_w, _)) = layout_about(&mut text, &adapter());
		let buttons: Vec<_> = links.iter().filter(|l| l.button).collect();
		assert_eq!(buttons.len(), 1);
		assert_eq!(buttons[0].url.as_deref(), Some(config::DONATE_URL));
		assert_eq!(buttons[0].tooltip.as_deref(), Some(config::DONATE_URL));
		assert!(lines.iter().any(|l| l.text == "Support SilkTerm!"));
		let pad = text.dip(ABOUT_PAD);
		let tip = text.measure_ui_text(config::DONATE_URL, &ui_attrs());
		assert!(box_w >= tip + pad * 2.0, "{box_w} clips a {tip} flyover");
	}

	// Test ID: dd5nf
	#[test]
	#[cfg_attr(miri, ignore = "too slow under Miri")]
	fn the_about_box_names_the_version_copyright_license_and_build() {
		let (lines, _, _) = layout_about(&mut TextCtx::new_cpu(1.0), &adapter());
		let said: Vec<&str> = lines.iter().map(|l| l.text.as_str()).collect();
		let version = format!("Version {}", env!("CARGO_PKG_VERSION"));
		let build = format!("Build:  {}  {}", config::build_label(), config::build_target());
		assert!(said.contains(&version.as_str()), "{said:?}");
		assert!(said.iter().any(|l| l.starts_with("Copyright © ")), "{said:?}");
		assert!(said.contains(&"License: GPL-2.0-or-later"), "{said:?}");
		assert!(said.contains(&build.as_str()), "{said:?}");
		assert!(said.contains(&"Acceleration:  Software (CPU)"), "{said:?}");
	}

	// Test ID: dd5ng
	#[test]
	#[cfg_attr(miri, ignore = "too slow under Miri")]
	fn the_about_box_leads_with_a_bold_title_and_links_the_repository() {
		let (lines, links, _) = layout_about(&mut TextCtx::new_cpu(1.0), &adapter());
		assert_eq!(lines[0].text, format!("About {}", config::APP_NAME));
		assert!(lines[0].bold);
		assert!((lines[0].scale - 1.5).abs() < f32::EPSILON);
		let repo = env!("CARGO_PKG_REPOSITORY");
		let line = lines.iter().find(|l| l.text == repo).expect("a repository line");
		let link = links.iter().find(|l| l.url.as_deref() == Some(repo)).expect("a repository link");
		assert!(!link.button);
		let r = &link.rect;
		assert!(r.w > 0.0 && r.h > 0.0);
		assert!(r.x <= line.x && line.x < r.x + r.w, "link {r:?}, line x {}", line.x);
		assert!(r.y <= line.y && line.y < r.y + r.h, "link {r:?}, line y {}", line.y);
	}

	// Both boxes are laid out again from their source when the display scale
	// changes, and what comes back has to be measured at the new scale.
	// Test ID: dd5nh
	#[test]
	#[cfg_attr(miri, ignore = "too slow under Miri")]
	fn about_and_the_notice_lay_out_again_at_twice_the_size() {
		let sources = [
			AboutSource::About(Box::new(adapter())),
			#[cfg(not(target_os = "windows"))]
			AboutSource::Notice(refusal_notice(&config::Refusal { path: "/home/me/.config/silkterm/config.shcl".into(), lines: vec![12], lost: 1 }).1),
			#[cfg(not(target_os = "windows"))]
			AboutSource::Notice(conversion_notice(&config::ConversionLoss { path: "/home/me/.config/silkterm/config.shcl".into(), backup: Some("/home/me/.config/silkterm/config_backup_20261003-142233_format-v2.shcl".into()), lost: 2, how: config::Converted::InPlace, lines: Vec::new() }).1),
		];
		let (mut one, mut two) = (TextCtx::new_cpu(1.0), TextCtx::new_cpu(2.0));
		for source in &sources {
			let (_, _, (w1, h1)) = layout_source(&mut one, source);
			let (_, _, (w2, h2)) = layout_source(&mut two, source);
			for (at1, at2) in [(w1, w2), (h1, h2)] {
				let ratio = at2 / at1;
				assert!((1.85..2.15).contains(&ratio), "{at1} -> {at2}");
			}
		}
	}

	// A notice breaks its lines at the same words at any scale. The sentence is
	// one that wrapped a line further at 2x, and the runs of x before it move
	// where its row ends, so some row sits close to the wrap width.
	// Test ID: df4rf
	#[test]
	#[cfg(not(target_os = "windows"))]
	#[cfg_attr(miri, ignore = "too slow under Miri")]
	fn a_notice_wraps_at_the_same_words_at_any_scale() {
		let sentence = "Until that is fixed, changes such as the window size, new shells, and anything set in Settings are used now but not kept.";
		let paras: Vec<String> = (0..24).map(|n| format!("{} {sentence}", "x".repeat(n + 1))).collect();
		let rows = |text: &mut TextCtx| -> Vec<String> { super::wrap_paras(text, &paras, None).into_iter().map(|(row, _, _)| row).collect() };
		let at_1x = rows(&mut TextCtx::new_cpu(1.0));
		for scale in [1.25, 1.5, 2.0, 3.0] {
			assert_eq!(rows(&mut TextCtx::new_cpu(scale)), at_1x, "at {scale}x");
		}
	}

	// The text one frame draws, as the next frame would compare it: what each
	// piece says, where, in what color and clip.
	type Drawn = Vec<(String, u32, u32, [u8; 3], Option<(u32, u32, u32, u32)>)>;
	fn drawn(scene: &super::Scene, shaped: &super::ShapedText) -> Drawn {
		scene
			.texts
			.iter()
			.chain(&scene.overlay_texts)
			.chain(&scene.tip_texts)
			.map(|p| {
				let said: String = shaped.bufs[p.buf].lines.iter().map(glyphon::BufferLine::text).collect();
				let clip = p.clip.map(|r| (r.x.to_bits(), r.y.to_bits(), r.w.to_bits(), r.h.to_bits()));
				(said, p.x.to_bits(), p.y.to_bits(), p.color, clip)
			})
			.collect()
	}

	fn settings_content(text: &mut TextCtx) -> super::Content {
		let chrome = crate::settings_ui::chrome_widths(text, 1.0);
		let mut dialog = crate::settings_ui::SettingsDialog::new(0.0, 0.0, text.ui_line_h, chrome, f32::MAX, 700.0, 1.0);
		let (w, h) = dialog.size();
		dialog.set_size(w, h);
		super::Content::Settings(dialog)
	}

	fn shaped_so_far() -> usize {
		super::SHAPED.with(std::cell::Cell::get)
	}

	// One frame as render works it out, the pointer off the window.
	fn frame(content: &super::Content, text: &mut TextCtx, shaped: &mut super::ShapedText, size: (u32, u32)) -> super::Scene {
		let mut dwell = crate::tip::Dwell::default();
		super::compose(content, text, shaped, &mut dwell, true, (-1.0, -1.0), Instant::now(), size).0
	}

	fn switch_tab(content: &mut super::Content) {
		if let super::Content::Settings(dialog) = content {
			dialog.switch_tab(true);
		}
	}

	// A pointer move used to draw the dialog again, and every frame made and
	// shaped a new buffer for every piece of text on it. A frame that shows what
	// the last one did shapes nothing, on every tab.
	// Test ID: ddgh1
	#[test]
	#[cfg_attr(miri, ignore = "too slow under Miri")]
	fn a_dialog_frame_shapes_nothing_the_last_one_did() {
		let mut text = TextCtx::new_cpu(1.0);
		let mut content = settings_content(&mut text);
		let mut shaped = super::ShapedText::default();
		for tab in 0..crate::settings_ui::tab_titles().len() {
			let first = frame(&content, &mut text, &mut shaped, (800, 700));
			let first = drawn(&first, &shaped);
			assert!(!first.is_empty(), "tab {tab} drew no text");
			let before = shaped_so_far();
			let second = frame(&content, &mut text, &mut shaped, (800, 700));
			let shapes = shaped_so_far() - before;
			assert_eq!(shapes, 0, "tab {tab}: a frame with nothing changed shaped {shapes}");
			assert_eq!(drawn(&second, &shaped), first, "tab {tab} drew something else");
			switch_tab(&mut content);
		}
	}

	// What a frame shapes is exactly the text the last frame didn't have, as
	// tabs, values, scrolling, and the window's width change under it. A move or
	// a new clip is the same text somewhere else.
	// Test ID: ddgh2
	#[test]
	#[cfg_attr(miri, ignore = "too slow under Miri")]
	fn a_dialog_frame_shapes_only_text_that_changed() {
		let mut text = TextCtx::new_cpu(1.0);
		let mut content = settings_content(&mut text);
		let mut shaped = super::ShapedText::default();
		let keys = |shaped: &super::ShapedText| shaped.keys.iter().map(|(_, key)| key.clone()).collect::<std::collections::HashSet<_>>();
		let _ = frame(&content, &mut text, &mut shaped, (800, 700));
		let mut seen = keys(&shaped);
		let (mut reshaped, mut kept) = (0, 0);
		for step in 0..4 * crate::settings_ui::tab_titles().len() {
			let mut width = 800;
			match step % 4 {
				0 => switch_tab(&mut content),
				1 => {
					use crate::ui_spec::Key;
					use knobs::Value;
					let s = (*config::settings()).clone();
					let (margin, size) = (s.margin + 3.0, s.font_size + 1.0);
					let s = crate::fields::owning(s, &[(Key::Margin, Value::Float(f64::from(margin))), (Key::SystemFontSize, Value::Bool(false)), (Key::FontSize, Value::Float(f64::from(size)))]);
					if let super::Content::Settings(dialog) = &mut content {
						dialog.start_from(s);
					}
				}
				2 => {
					if let super::Content::Settings(dialog) = &mut content {
						dialog.wheel(0.0, -120.0);
					}
				}
				_ => width = 640,
			}
			let before = shaped_so_far();
			let scene = frame(&content, &mut text, &mut shaped, (width, 700));
			let shapes = shaped_so_far() - before;
			let now = keys(&shaped);
			let new = now.difference(&seen).count();
			assert_eq!(shapes, new, "step {step} shaped {shapes} for {new} new pieces of text");
			for p in scene.texts.iter().chain(&scene.overlay_texts).chain(&scene.tip_texts) {
				assert_eq!(shaped.bufs[p.buf].size().0, Some(width as f32), "step {step}");
			}
			if shapes > 0 {
				reshaped += 1;
			} else {
				kept += 1;
			}
			seen = now;
		}
		assert!(reshaped > 0 && kept > 0, "{reshaped} steps shaped and {kept} did not");
	}

	// A frame that asks for what the last one shaped finds it by a borrowed
	// key, so a dialog at rest doesn't build any key, plain or marked. A line asked for
	// twice in a frame is one buffer, and a new line still builds its key.
	// Test ID: dfe86
	#[test]
	#[cfg_attr(miri, ignore = "too slow under Miri")]
	fn kept_text_is_found_without_building_a_key() {
		let mut text = TextCtx::new_cpu(1.0);
		let mut shaped = super::ShapedText::default();
		let line_h = text.ui_line_h;
		let attrs = ui_attrs();
		let marks = crate::settings_ui::Marks { spans: vec![(5, 9)], color: [200, 120, 10], scale: 1.2 };
		let lines = ["General", "Font size", "Scrollback lines"];
		let ask = |shaped: &mut super::ShapedText, text: &mut TextCtx, slots: &mut Vec<usize>| {
			shaped.start_frame(text);
			slots.clear();
			for line in lines {
				slots.push(shaped.buffer(text, line, &attrs, 300.0, line_h));
			}
			slots.push(shaped.marked(text, lines[1], &attrs, Some(&marks), 300.0, line_h));
			slots.push(shaped.buffer(text, lines[0], &attrs, 300.0, line_h));
		};
		let mut first = Vec::with_capacity(8);
		ask(&mut shaped, &mut text, &mut first);
		assert_eq!(first[0], first[4], "the same line twice is one buffer");
		assert_ne!(first[1], first[3], "marks make another buffer");
		let shaped_before = shaped_so_far();
		let mut found = Vec::with_capacity(8);
		ask(&mut shaped, &mut text, &mut found);
		let before = crate::perf::thread_allocs();
		for _ in 0..60 {
			ask(&mut shaped, &mut text, &mut found);
			assert_eq!(found, first);
		}
		let spent = crate::perf::thread_allocs() - before;
		assert_eq!(spent, 0, "allocations over 60 frames at rest");
		assert_eq!(shaped_so_far(), shaped_before, "nothing shaped again");
		shaped.start_frame(&text);
		let before = crate::perf::thread_allocs();
		let _ = shaped.buffer(&mut text, "Bell", &attrs, 300.0, line_h);
		if cfg!(debug_assertions) {
			assert!(crate::perf::thread_allocs() > before);
		}
	}

	// A dialog frame fills the last frame's lists, which come back with the
	// buffers they had, so it allocates less than a frame that starts empty.
	// Test ID: dfe87
	#[test]
	#[cfg_attr(miri, ignore = "too slow under Miri")]
	fn a_frame_fills_the_last_frames_lists() {
		let mut text = TextCtx::new_cpu(1.0);
		let content = settings_content(&mut text);
		let mut shaped = super::ShapedText::default();
		let mut dwell = crate::tip::Dwell::default();
		let mut run = |kept: super::Scene, text: &mut TextCtx| {
			let before = crate::perf::thread_allocs();
			let (scene, _) = super::compose_into(kept, &content, text, &mut shaped, &mut dwell, true, (-1.0, -1.0), Instant::now(), (800, 700));
			(scene, crate::perf::thread_allocs() - before)
		};
		// a few frames first, so the shaped text's own maps are grown
		let mut kept = super::Scene::default();
		for _ in 0..3 {
			kept = run(kept, &mut text).0.emptied();
		}
		let at = |scene: &super::Scene| (scene.rects.as_ptr() as usize, scene.texts.as_ptr() as usize);
		let was = at(&kept);
		let (fresh, fresh_cost) = run(super::Scene::default(), &mut text);
		let (again, kept_cost) = run(kept, &mut text);
		assert_eq!(at(&again), was, "the same buffers back");
		assert_eq!(again.texts.len(), fresh.texts.len());
		assert_eq!(again.rects.len(), fresh.rects.len());
		if cfg!(debug_assertions) {
			assert!(kept_cost < fresh_cost, "{kept_cost} kept, {fresh_cost} fresh");
		}
	}

	// A search result's matched text is a step larger and in its own color, on
	// the same line box as an unmarked line, so the row it sits in doesn't move.
	// Other marks on the same text are another buffer.
	// Test ID: de04b
	#[test]
	#[cfg_attr(miri, ignore = "too slow under Miri")]
	fn marked_text_is_larger_and_colored_on_the_same_line_box() {
		let mut text = TextCtx::new_cpu(1.0);
		let mut shaped = super::ShapedText::default();
		let line_h = text.ui_line_h;
		let attrs = ui_attrs();
		let line = "Window \u{23f5} Columns";
		let at = line.find("Col").unwrap();
		let marks = crate::settings_ui::Marks { spans: vec![(at, at + 3)], color: [200, 120, 10], scale: 1.15 };
		shaped.start_frame(&text);
		let plain = shaped.buffer(&mut text, line, &attrs, 800.0, line_h);
		let marked = shaped.marked(&mut text, line, &attrs, Some(&marks), 800.0, line_h);
		assert_ne!(plain, marked);
		let fewer = crate::settings_ui::Marks { spans: vec![(at, at + 2)], ..marks.clone() };
		let other = shaped.marked(&mut text, line, &attrs, Some(&fewer), 800.0, line_h);
		assert_ne!(other, marked, "other marks, other buffer");
		let run = |slot: usize| {
			let run = shaped.bufs[slot].layout_runs().next().expect("one line");
			let glyphs: Vec<(usize, f32, Option<glyphon::Color>)> = run.glyphs.iter().map(|g| (g.start, g.font_size, g.color_opt)).collect();
			(run.line_top, run.line_height, run.line_y, glyphs)
		};
		let (p_top, p_h, p_y, p_glyphs) = run(plain);
		let (m_top, m_h, m_y, m_glyphs) = run(marked);
		assert_eq!((p_top, p_h), (m_top, m_h), "the same line box");
		assert!((m_y - p_y).abs() < line_h * 0.1, "baseline {p_y} -> {m_y}");
		let size = p_glyphs[0].1;
		let mut seen = 0;
		for (start, font_size, color) in m_glyphs {
			if (at..at + 3).contains(&start) {
				seen += 1;
				assert!((font_size - size * 1.15).abs() < 0.01, "{start}: {font_size}");
				assert_eq!(color, Some(glyphon::Color::rgb(200, 120, 10)));
			} else {
				assert!((font_size - size).abs() < 0.01, "{start}: {font_size}");
			}
		}
		assert_eq!(seen, 3);
	}

	// A kept buffer is found by everything shaping reads. A new color, weight,
	// font, or line box shapes again, and so does a new text context, which is
	// what a font, size, or scale change makes. A new width lays the kept shape
	// out again, the same as a fresh one.
	// Test ID: ddgh3
	#[test]
	#[cfg_attr(miri, ignore = "too slow under Miri")]
	fn a_kept_buffer_is_shaped_again_when_what_shaping_reads_changes() {
		let mut text = TextCtx::new_cpu(1.0);
		let mut shaped = super::ShapedText::default();
		let line_h = text.ui_line_h;
		let base = ui_attrs();
		let mut red = ui_attrs();
		red.color_opt = Some(glyphon::Color::rgb(200, 0, 0));
		let mut heavy = ui_attrs();
		heavy.weight = glyphon::Weight(if base.weight.0 == 700 { 400 } else { 700 });
		let mut serif = ui_attrs();
		serif.family = glyphon::Family::Serif;
		let asks = [("Label", &base, line_h), ("Label", &red, line_h), ("Label", &heavy, line_h), ("Label", &serif, line_h), ("Label", &base, line_h * 2.0), ("Other", &base, line_h)];
		let ask_all = |shaped: &mut super::ShapedText, text: &mut TextCtx, width: f32| {
			shaped.start_frame(text);
			let before = shaped_so_far();
			let slots: Vec<usize> = asks.iter().map(|(line, attrs, h)| shaped.buffer(text, line, attrs, width, *h)).collect();
			(slots, shaped_so_far() - before)
		};
		let (slots, shapes) = ask_all(&mut shaped, &mut text, 800.0);
		assert_eq!(shapes, asks.len(), "each ask differs in something shaping reads");
		let unique: std::collections::HashSet<_> = slots.iter().collect();
		assert_eq!(unique.len(), asks.len());
		let (_, shapes) = ask_all(&mut shaped, &mut text, 800.0);
		assert_eq!(shapes, 0, "the same asks a frame later shaped again");
		// asked twice in one frame: one buffer is used for both
		let again = shaped.buffer(&mut text, "Label", &base, 800.0, line_h);
		assert_eq!(again, shaped.buffer(&mut text, "Label", &base, 800.0, line_h));
		// a narrower window keeps the shape and lays it out to the new width
		let (slots, shapes) = ask_all(&mut shaped, &mut text, 300.0);
		assert_eq!(shapes, 0, "a width change shaped again");
		let glyphs = |buf: &glyphon::Buffer| buf.layout_runs().flat_map(|run| run.glyphs.iter().map(|g| (g.glyph_id, g.x.to_bits()))).collect::<Vec<_>>();
		for (slot, (line, attrs, h)) in slots.iter().zip(asks) {
			let kept = &shaped.bufs[*slot];
			assert_eq!(kept.size(), (Some(300.0), Some(h)));
			let fresh = super::shape(&mut text, line, attrs, 300.0, h);
			assert_eq!(glyphs(kept), glyphs(&fresh), "{line} laid out unlike a fresh shape");
		}
		// a new context shapes everything again, and what a frame never asked for
		// is gone by the next
		let mut other = TextCtx::new_cpu(2.0);
		let (_, shapes) = ask_all(&mut shaped, &mut other, 800.0);
		assert_eq!(shapes, asks.len(), "a new text context reused old shapes");
		shaped.start_frame(&other);
		shaped.start_frame(&other);
		let before = shaped_so_far();
		let _ = shaped.buffer(&mut other, "Label", &base, 800.0, line_h);
		assert_eq!(shaped_so_far() - before, 1, "a buffer outlived a frame that skipped it");
	}

	// The layers render draws, in order: the rects each one draws and the text
	// drawn over them. A layer's text draws on top of every rect in it, whatever
	// order the rects come in.
	fn passes(scene: &super::Scene) -> Vec<(std::ops::Range<u32>, Vec<&super::Placed>)> {
		let first = scene.rect_split.max(scene.rows_end) as u32;
		let mut out = vec![(0..first, scene.texts.iter().collect())];
		if let Some((start, end)) = scene.overlay_range {
			out.push((start..end, scene.overlay_texts.iter().collect()));
		}
		if let Some((start, end)) = scene.tip_range {
			out.push((start..end, scene.tip_texts.iter().collect()));
		}
		out
	}

	fn said(shaped: &super::ShapedText, placed: &super::Placed) -> String {
		shaped.bufs[placed.buf].lines.iter().map(glyphon::BufferLine::text).collect()
	}

	// Asserts a tip is the last thing a frame draws, alone in its pass, so no
	// other text can draw on top of its box.
	fn assert_tip_on_top(scene: &super::Scene, shaped: &super::ShapedText, tip: &str, what: &str) {
		let passes = passes(scene);
		let (rects, texts) = passes.last().unwrap();
		assert_eq!(rects.end as usize, scene.rects.len(), "{what}: something draws after the tip's pass");
		assert_eq!(rects.len(), 2, "{what}: the tip's pass draws other rects");
		assert!(!texts.is_empty(), "{what}: the tip's text is not in the last pass");
		for placed in texts {
			let line = said(shaped, placed);
			assert!(tip.contains(line.trim()), "{what}: {line:?} draws in the tip's pass, on top of the tip");
		}
		for (_, texts) in &passes[..passes.len() - 1] {
			assert!(texts.iter().all(|p| said(shaped, p) != tip), "{what}: the tip's text draws under the last pass");
		}
	}

	// A tip draws over everything a dialog shows: an open dropdown's list, a
	// field menu, the color picker, and the About text alike. The list's text once
	// shared the tip's pass and was drawn on top of its box (2026100913394952).
	// Test ID: ddwjb
	#[test]
	#[cfg_attr(miri, ignore = "too slow under Miri")]
	fn a_tip_draws_over_everything_else_in_a_dialog() {
		let tip = "A tip";
		let mut text = TextCtx::new_cpu(1.0);
		let mut content = settings_content(&mut text);
		let mut opened = false;
		for _ in 0..crate::settings_ui::tab_titles().len() {
			if let super::Content::Settings(dialog) = &mut content {
				opened = dialog.open_a_dropdown();
			}
			if opened {
				break;
			}
			switch_tab(&mut content);
		}
		assert!(opened, "no tab has a dropdown");
		let anchor = Rect { x: 40.0, y: 40.0, w: 300.0, h: 20.0 };
		let mut shaped = super::ShapedText::default();
		let size = (800, 700);
		let open = super::scene(&content, &mut text, &mut shaped, (-1.0, -1.0), Some((tip, anchor)), size);
		assert!(open.overlay_range.is_some());
		assert_tip_on_top(&open, &shaped, tip, "an open dropdown");
		let plain = settings_content(&mut text);
		let rows = super::scene(&plain, &mut text, &mut shaped, (-1.0, -1.0), Some((tip, anchor)), size);
		assert_tip_on_top(&rows, &shaped, tip, "the rows");
		let (lines, links, _) = layout_about(&mut text, &adapter());
		let link = links.iter().find(|l| l.tooltip.is_some()).unwrap();
		let url = link.tooltip.clone().unwrap();
		let anchor = link.rect;
		let about = super::Content::About { lines, links, source: AboutSource::About(Box::new(adapter())) };
		let drawn = super::scene(&about, &mut text, &mut shaped, (-1.0, -1.0), Some((&url, anchor)), size);
		assert_tip_on_top(&drawn, &shaped, &url, "About");
	}

	// A dialog in the background draws no tip: one that was up goes, and a
	// pointer resting or moving there starts no clock (2026101009220760).
	// Test ID: ddwjd
	#[test]
	#[cfg_attr(miri, ignore = "too slow under Miri")]
	fn a_dialog_without_the_focus_draws_no_tip() {
		let mut text = TextCtx::new_cpu(1.0);
		let mut content = settings_content(&mut text);
		let mut shaped = super::ShapedText::default();
		let mut dwell = crate::tip::Dwell::default();
		let (w, h) = match &content {
			super::Content::Settings(dialog) => dialog.size(),
			super::Content::About { .. } | super::Content::Find(_) => unreachable!(),
		};
		let at = (0..400).map(|k| (w * ((k % 20) as f32 + 0.5) / 20.0, h * ((k / 20) as f32 + 0.5) / 20.0)).find(|&to| super::tip_under(&content, to).is_some()).expect("no point on the dialog has a tip");
		let mut frame = |dwell: &mut crate::tip::Dwell<Rect>, tips: bool| super::compose(&content, &mut text, &mut shaped, dwell, tips, at, Instant::now(), (800, 700)).1;
		let _ = frame(&mut dwell, true);
		std::thread::sleep(crate::tip::DELAY);
		assert!(frame(&mut dwell, true).is_some(), "a rested pointer got no tip");
		assert_eq!(frame(&mut dwell, false), None, "the tip stayed up in the background");
		assert_eq!(dwell.ripe(), None);
		let near = (at.0 + 1.0, at.1);
		let mut text = TextCtx::new_cpu(1.0);
		let _ = super::pointer_moved(&mut content, &mut text, &mut dwell, false, at, near);
		assert_eq!(dwell.wake(), None, "a move in the background started a tip's clock");
	}

	// A frame used to look up the tip under the pointer twice, once to time it
	// and once to draw it.
	// Test ID: ddgh4
	#[test]
	#[cfg_attr(miri, ignore = "too slow under Miri")]
	fn a_dialog_frame_looks_up_the_tip_once() {
		let mut text = TextCtx::new_cpu(1.0);
		let content = settings_content(&mut text);
		let mut shaped = super::ShapedText::default();
		let mut dwell = crate::tip::Dwell::default();
		let super::Content::Settings(dialog) = &content else { unreachable!() };
		let (w, h) = dialog.size();
		let mut points = vec![(-1.0, -1.0)];
		for k in 1..40 {
			points.push((w * k as f32 / 40.0, h * k as f32 / 40.0));
		}
		for at in points {
			let before = crate::settings_ui::hover_tips();
			let _ = super::compose(&content, &mut text, &mut shaped, &mut dwell, true, at, Instant::now(), (800, 700));
			let asks = crate::settings_ui::hover_tips() - before;
			assert_eq!(asks, 1, "a frame with the pointer at {at:?} looked the tip up {asks} times");
		}
	}

	// A pointer move used to build the whole tip of each row it crossed, only
	// to learn whether there was one. Neither a move nor a frame whose tip
	// isn't due builds the words now, and a frame that draws one builds it once.
	// Test ID: dfe4h
	#[test]
	#[cfg_attr(miri, ignore = "too slow under Miri")]
	fn only_a_drawn_tip_builds_its_words() {
		let mut text = TextCtx::new_cpu(1.0);
		let mut content = settings_content(&mut text);
		let mut dwell = crate::tip::Dwell::default();
		let (w, h) = match &content {
			super::Content::Settings(dialog) => dialog.size(),
			super::Content::About { .. } | super::Content::Find(_) => unreachable!(),
		};
		let before = crate::settings_ui::row_tips();
		let (mut from, mut tipped) = ((0.0, 0.0), None);
		for row in 0..30 {
			for col in 0..12 {
				let to = (w * (col as f32 + 0.5) / 12.0, h * (row as f32 + 0.5) / 30.0);
				let _ = super::pointer_moved(&mut content, &mut text, &mut dwell, true, from, to);
				if let Some((super::Tip::Settings(crate::settings_ui::TipAt::Row(..)), _)) = super::tip_under(&content, to) {
					tipped = tipped.or(Some(to));
				}
				from = to;
			}
		}
		assert_eq!(crate::settings_ui::row_tips() - before, 0, "pointer moves built tip words");
		let at = tipped.expect("no row on the dialog has a tip");
		let mut shaped = super::ShapedText::default();
		let mut dwell = crate::tip::Dwell::default();
		let mut frame = |dwell: &mut crate::tip::Dwell<Rect>| {
			let before = crate::settings_ui::row_tips();
			let (_, drawn) = super::compose(&content, &mut text, &mut shaped, dwell, true, at, Instant::now(), (800, 700));
			(drawn, crate::settings_ui::row_tips() - before)
		};
		let (drawn, built) = frame(&mut dwell);
		assert_eq!((drawn, built), (None, 0), "a tip not yet due built its words");
		std::thread::sleep(crate::tip::DELAY);
		let (drawn, built) = frame(&mut dwell);
		assert!(drawn.is_some(), "a rested pointer got no tip");
		assert_eq!(built, 1, "a drawn tip built its words {built} times");
	}

	// A Settings tip on screen was wrapped, and every line measured again, on
	// each frame. It's wrapped once while it stays up.
	// Test ID: dfe5v
	#[test]
	#[cfg_attr(miri, ignore = "too slow under Miri")]
	fn a_drawn_tip_is_wrapped_once_while_it_stays_up() {
		let mut text = TextCtx::new_cpu(1.0);
		let content = settings_content(&mut text);
		let (w, h) = match &content {
			super::Content::Settings(dialog) => dialog.size(),
			super::Content::About { .. } | super::Content::Find(_) => unreachable!(),
		};
		let at = (0..30).flat_map(|row| (0..12).map(move |col| (w * (col as f32 + 0.5) / 12.0, h * (row as f32 + 0.5) / 30.0))).find(|&to| matches!(super::tip_under(&content, to), Some((super::Tip::Settings(crate::settings_ui::TipAt::Row(..)), _)))).expect("no row on the dialog has a tip");
		let mut shaped = super::ShapedText::default();
		let mut dwell = crate::tip::Dwell::default();
		let mut drawn = None;
		for frame in 0..6 {
			if frame == 1 {
				std::thread::sleep(crate::tip::DELAY);
			}
			(_, drawn) = super::compose(&content, &mut text, &mut shaped, &mut dwell, true, at, Instant::now(), (800, 700));
		}
		assert!(drawn.is_some(), "a rested pointer got no tip");
		assert_eq!(shaped.tip.wraps, 1, "the tip was wrapped again with nothing changed");
	}

	// A pointer move draws nothing unless something drawn moved with it: a
	// lit button, or a tip going away. A tip coming due gets its frame from
	// the clock, not from the next move, and it gets it even once the dwell's
	// wake has passed, since the wake returns nothing then.
	// Test ID: ddgh5
	#[test]
	#[cfg_attr(miri, ignore = "too slow under Miri")]
	fn a_pointer_move_that_changes_nothing_drawn_needs_no_frame() {
		let mut text = TextCtx::new_cpu(1.0);
		let mut content = settings_content(&mut text);
		let mut dwell = crate::tip::Dwell::default();
		let (w, h) = match &content {
			super::Content::Settings(dialog) => dialog.size(),
			super::Content::About { .. } | super::Content::Find(_) => unreachable!(),
		};
		let mut from = (0.0, 0.0);
		let (mut tipped, mut bare) = (None, None);
		for row in 0..30 {
			for col in 0..12 {
				let to = (w * (col as f32 + 0.5) / 12.0, h * (row as f32 + 0.5) / 30.0);
				assert!(!super::pointer_moved(&mut content, &mut text, &mut dwell, true, from, to), "a move to {to:?} asked for a frame");
				match super::tip_under(&content, to) {
					Some((_, anchor)) => tipped = tipped.or(Some((to, anchor))),
					None => bare = bare.or(Some(to)),
				}
				from = to;
			}
		}
		let ((at, anchor), bare) = (tipped.unwrap(), bare.unwrap());
		let _ = super::pointer_moved(&mut content, &mut text, &mut dwell, true, from, at);
		let now = Instant::now();
		assert!(!super::frame_due(dwell.wake(), &dwell, None, now), "a tip still waiting asked for a frame");
		std::thread::sleep(crate::tip::DELAY);
		assert!(super::frame_due(dwell.wake(), &dwell, None, Instant::now()), "a tip that came due got no frame");
		let mut shaped = super::ShapedText::default();
		let (_, drawn) = super::compose(&content, &mut text, &mut shaped, &mut dwell, true, at, Instant::now(), (800, 700));
		assert_eq!(drawn, Some(anchor));
		assert!(!super::frame_due(dwell.wake(), &dwell, drawn, Instant::now()));
		let inside = (at.0 + 1.0, at.1);
		assert_eq!(super::tip_under(&content, inside).map(|(_, r)| r), Some(anchor));
		assert!(!super::pointer_moved(&mut content, &mut text, &mut dwell, true, at, inside), "a move inside the tip's control asked for a frame");
		assert!(super::pointer_moved(&mut content, &mut text, &mut dwell, true, inside, bare), "leaving a tip up drew nothing");
		// About lights its button under the pointer
		let (lines, links, _) = layout_about(&mut text, &adapter());
		let button = links.iter().find(|l| l.button).unwrap().rect;
		let mut about = super::Content::About { lines, links, source: AboutSource::About(Box::new(adapter())) };
		let mut dwell = crate::tip::Dwell::default();
		let on = (button.x + 2.0, button.y + 2.0);
		let off = (button.x - 5.0, button.y - 5.0);
		assert!(super::pointer_moved(&mut about, &mut text, &mut dwell, true, off, on));
		assert!(!super::pointer_moved(&mut about, &mut text, &mut dwell, true, on, (on.0 + 1.0, on.1)));
		assert!(super::pointer_moved(&mut about, &mut text, &mut dwell, true, on, off));
	}

	// An open list keeps the item the arrow keys picked until the pointer moves.
	// Test ID: dgzbz
	#[test]
	#[cfg_attr(miri, ignore = "too slow under Miri")]
	fn a_resting_pointer_leaves_an_open_list_alone() {
		let mut text = TextCtx::new_cpu(1.0);
		let mut content = settings_content(&mut text);
		let mut dwell = crate::tip::Dwell::default();
		let mut lit = None;
		for _ in 0..crate::settings_ui::tab_titles().len() {
			let super::Content::Settings(dialog) = &mut content else { unreachable!() };
			let (w, h) = dialog.size();
			if dialog.open_a_dropdown() {
				let mut from = (-1.0, -1.0);
				for (x, y) in (0..h as u32 / 4).flat_map(|row| (0..w as u32 / 20).map(move |col| (col as f32 * 20.0 + 0.5, row as f32 * 4.0 + 0.5))) {
					if super::pointer_moved(&mut content, &mut text, &mut dwell, false, from, (x, y)) {
						lit = Some((x, y));
						break;
					}
					from = (x, y);
				}
			}
			if lit.is_some() {
				break;
			}
			switch_tab(&mut content);
		}
		let at = lit.expect("no open list lit an item under the pointer");
		let super::Content::Settings(dialog) = &mut content else { unreachable!() };
		dialog.key_vertical(false);
		assert!(!super::pointer_moved(&mut content, &mut text, &mut dwell, false, at, at), "the list went back to the item under the pointer");
		assert!(!super::pointer_moved(&mut content, &mut text, &mut dwell, false, at, (at.0.floor(), at.1.floor())), "a lost fraction counted as a move");
		assert!(super::pointer_moved(&mut content, &mut text, &mut dwell, false, at, (at.0 + 1.0, at.1)), "a real move didn't light the item under it");
	}
}
