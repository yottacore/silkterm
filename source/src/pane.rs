// SPDX-License-Identifier: GPL-2.0-or-later
// Copyright © 2026 Jim Collier [ID: 2უNაɘ«҂թȹɤξπ๙¿ձϖ]

use std::collections::HashMap;
use std::sync::atomic::{AtomicU64, Ordering};

use alacritty_terminal::grid::{BidirectionalIterator, Dimensions, Grid, Row, Scroll as GridScroll};
use alacritty_terminal::index::{Column, Line, Point, Side};
use alacritty_terminal::selection::{Selection, SelectionRange, SelectionType};
use alacritty_terminal::sync::FairMutex;
use alacritty_terminal::term::Term;
use alacritty_terminal::term::TermMode;
use alacritty_terminal::term::cell::{Cell, Flags};
use alacritty_terminal::term::color::Colors;
use alacritty_terminal::vte::ansi::CursorShape;
use glyphon::cosmic_text::{LineEnding, Scroll as TextScroll};
use glyphon::{AttrsList, Buffer, BufferLine, Color as GColor, CustomGlyph, Shaping, Style, TextArea, TextBounds, Weight};
use winit::event_loop::EventLoopProxy;

use crate::cellshapes;
use crate::config;
use crate::gfx::RectInstance;
use crate::minimap::{self, Minimap};
use crate::palette;
use crate::scroll::Scroll;
use crate::term::{PaneId, TermInstance, UserEvent};
use crate::text::{TextCtx, mono_attrs};

// Pane ids must be unique across all tabs (each tab is a separate PaneManager),
// since the shell-exit event has only the id, and a collision closes the wrong
// tab and cascades. Allocate from one global counter.
static PANE_ID_SEQ: AtomicU64 = AtomicU64::new(1);
fn alloc_pane_id() -> PaneId {
	PANE_ID_SEQ.fetch_add(1, Ordering::Relaxed)
}

// SILK_SCROLLDBG: a per-frame trace of the app-scroll slide.
static DBG_FRAME: AtomicU64 = AtomicU64::new(0);
fn scroll_dbg() -> bool {
	use std::sync::OnceLock;
	static ON: OnceLock<bool> = OnceLock::new();
	*ON.get_or_init(|| std::env::var_os("SILK_SCROLLDBG").is_some())
}

// Cursor animation tunables (internal).
const CURSOR_MOVE_TAU_MS: f32 = 55.0; // horizontal slide responsiveness (lower = snappier)
// Catch-up: the slide's time constant shrinks by a factor per cell the cursor
// trails its real column, so a fast burst or paste doesn't leave it lagging
// across the line. It never trails more than CURSOR_MAX_LAG cells.
const CURSOR_CATCHUP: f32 = 0.45; // tau divisor per cell of lag
const CURSOR_MAX_LAG: f32 = 8.0; // hard cap on how far behind the slide may sit (cells)
pub(crate) const CURSOR_ALPHA: f32 = 0.55; // solid block-cursor alpha; theme.rs tests cursor colors against it
/// The same plate over a light background. A linear-light blend moves a light
/// ground very little, so at 55% the darkest plate any cursor could draw sat
/// barely 0.2 Oklab L under the built-in light backgrounds. At 80% it can reach
/// the floor from the text with the cursor itself still mid-toned, so its hue
/// shows. `cursor_alpha` picks which one a palette gets.
pub(crate) const CURSOR_ALPHA_LIGHT: f32 = 0.8;
// Escape hatch: true restores the old always-running animation (the removed
// cursor_animation_input = "continuous"), bypassing the pause/park machinery.
const CURSOR_ANIM_CONTINUOUS: bool = false;
// A cursor move this soon after the user sent input is that input's echo; a
// later move is the program's own output. Only echoed input gets the full
// resume delay. See resume_delay.
const TYPED_ECHO_S: f32 = 0.2;
// Resume delay for a pause that output caused: enough stillness that a
// gap between 2 writes can't unpark it, short enough to read as "the moment
// the prompt came back". The configured delay is for typing, not for output.
const OUTPUT_RESUME_S: f32 = 0.05;
// Only the focused pane of the focused window animates its cursor, and every
// other pane parks at full size. It's the same glide to full and resume from
// full, so the size stays continuous.
const FREEZE_UNFOCUSED_BLINK: bool = true;
const BELL_BRIGHTEN: f32 = 0.6; // max lerp of text toward white at the bell flash peak

// Alt-screen app-scroll tunables.
const APP_SCROLL_MAX: usize = 24; // max per-step shift the fingerprint slide detector will believe
// Whether the smooth slide is used for full-screen apps that keep a static top
// band, such as the title bar in nano or muffer. It was off while the strip was
// filled from one kept frame, since the strip could fall short by the ease lag
// and moved every step, which bounced the band and the scrim. The scrolled-off
// strip (OffStrip below) fills the gap exactly and never moves, so it's on
// again. Apps that fill from the top with only a bottom status line, such as
// less or vim, have no top band and slide either way.
const SLIDE_TOP_BAND_APPS: bool = true;
// Whether a slide down into rows that were blank to the bottom of the screen
// eases. That is content making room for itself, not a scroll: a paste growing
// an input box pushes the footer under it into empty rows, and sliding it drops
// the new lines out from behind the rows above, last line first. A terminal
// shows them, so they pop in. True brings the slide back.
const SLIDE_DOWN_INTO_ROOM: bool = false;
// The most a slide may still have to go when a region scrolled away whole
// reads as a clear (`region_wiped`): the line or two of the Enter that ran it.
// A flood's frames fall anywhere in tmux's draws, but its slide is far behind
// by then.
const WIPE_MAX_SLIDE: f32 = 3.0;

const PROMPT_ABOVE_MAX: usize = 4; // rows above the prompt considered for multi-line-prompt learning
// Skeleton segments a row must have before it can be learned as a prompt row.
// The skeleton collapses every run of letters and digits to one 'a', which lets
// a prompt's clock and cwd change without breaking the match, so every one-word
// row hashes alike. A pair of commands that each printed a single
// word therefore taught the learner that the row above the input line was
// prompt, and the strip then ate the real last line of every copy after that
// (measured in PowerShell: 2 of 5 commands copied nothing at all).
// The bias has to run this way round: a row wrongly learned as prompt deletes
// output, while one wrongly left as output only puts a prompt line on the
// clipboard.
const PROMPT_SKEL_MIN: usize = 6;

// Consecutive frames that may reuse the last built frame before build() stops
// trying and waits for the terminal (see the lock in build). A value of 2 keeps
// the pane under ~3 frames stale while costing nothing when nothing is contending.
const LOCK_WAIT_AFTER: u32 = 2;

/// The 2 independent auto-copy triggers a pane can have on. Each is a per-pane
/// bool; the enum names which one a UI action or menu row refers to. Copy on
/// output is session-only. A copy-on-select toggle is saved as the default for new
/// panes.
#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub enum CopyKind {
	Select, // copy the highlighted selection the moment a select finishes
	Output, // copy a command's output once the pane settles back at the prompt
}

// One styled cell captured for the scrolled-off strip. Colors are resolved at
// capture time, since the palette or theme can change later and the strip shows
// what was on screen. `wide` is the cell count: 0 = wide-char spacer (skip), 1,
// or 2.
#[derive(Clone, Copy, PartialEq, Debug)]
struct StripCell {
	c: char,
	fg: [u8; 3],
	bg: Option<[u8; 3]>,
	bold: bool,
	italic: bool,
	wide: u8,
	rules: CellRules,
}

/// A line drawn across a cell besides its glyph.
#[derive(Clone, Copy, PartialEq, Eq, Debug)]
enum Rule {
	Single,
	Double,
	Curly,
	Dotted,
	Dashed,
	Strike,
}

/// What a cell asks to be lined with: one underline style (SGR 4 and its
/// sub-styles) and a strike through (SGR 9), each in its color.
#[derive(Clone, Copy, PartialEq, Eq, Debug, Default)]
struct CellRules {
	under: Option<(Rule, [u8; 3])>,
	strike: Option<[u8; 3]>,
}

// The engine keeps one underline style at a time, and SGR 24 or 4:0 clears it.
fn underline_style(flags: Flags) -> Option<Rule> {
	[(Flags::UNDERCURL, Rule::Curly), (Flags::DOUBLE_UNDERLINE, Rule::Double), (Flags::DOTTED_UNDERLINE, Rule::Dotted), (Flags::DASHED_UNDERLINE, Rule::Dashed), (Flags::UNDERLINE, Rule::Single)].into_iter().find(|(flag, _)| flags.contains(*flag)).map(|(_, rule)| rule)
}

// `fg` is the text color as drawn, lifted off `behind` already. An underline
// color the program set (SGR 58) gets the same lift, or a red squiggle on a
// red-ish background would vanish. Concealed text hides its lines too.
fn cell_rules(cell: &Cell, fg: [u8; 3], behind: [u8; 3], colors: &Colors, settings: &config::Settings, readable: &mut palette::Readable) -> CellRules {
	if cell.flags.contains(Flags::HIDDEN) {
		return CellRules::default();
	}
	let under = underline_style(cell.flags).map(|rule| {
		let color = cell.underline_color().map_or(fg, |color| readable.get(palette::resolve(color, colors, settings), behind, settings.min_contrast()));
		(rule, color)
	});
	CellRules { under, strike: cell.flags.contains(Flags::STRIKEOUT).then_some(fg) }
}

/// Thickness of an underline, and how far its top sits below the cell's top.
/// The mono baseline isn't published, so it goes off the cell box instead,
/// which is close enough for a thin rule and scales with the font.
fn underline_metrics(cell_h: f32) -> (f32, f32) {
	let thick = (cell_h * 0.06).round().max(1.0);
	let gap = (cell_h * 0.10).round();
	(thick, cell_h - thick - gap)
}

/// Cells in one row under the same rule and color, `first..end` in columns.
/// Kept whole so a curl or a dash pattern runs on unbroken across cells.
#[derive(Clone, Copy, PartialEq, Debug)]
struct RuleSpan {
	rule: Rule,
	color: [u8; 3],
	row: i32,
	y: f32,
	first: usize,
	end: usize,
}

fn push_rule(spans: &mut Vec<RuleSpan>, rule: Rule, color: [u8; 3], row: i32, y: f32, column: usize, cells: usize) {
	if let Some(last) = spans.last_mut()
		&& last.row == row
		&& last.end == column
		&& (last.rule, last.color) == (rule, color)
	{
		last.end = column + cells;
		return;
	}
	spans.push(RuleSpan { rule, color, row, y, first: column, end: column + cells });
}

fn push_cell_rules(rules: CellRules, (unders, strikes): (&mut Vec<RuleSpan>, &mut Vec<RuleSpan>), row: i32, y: f32, column: usize, cells: usize) {
	if let Some((rule, color)) = rules.under {
		push_rule(unders, rule, color, row, y, column, cells);
	}
	if let Some(color) = rules.strike {
		push_rule(strikes, Rule::Strike, color, row, y, column, cells);
	}
}

/// The quads for one span, `x0` the left edge of column 0. A quad that would
/// cross `clip` is left out rather than cut, since a cut curl or dash would
/// redraw squashed into what is left.
fn span_quads(span: &RuleSpan, x0: f32, (cell_w, cell_h): (f32, f32), clip: Option<(f32, f32)>, out: &mut Vec<RectInstance>) {
	use crate::gfx::QuadMode;
	let (thick, drop) = underline_metrics(cell_h);
	let line_y = span.y + drop;
	let bottom = span.y + cell_h;
	let x = x0 + span.first as f32 * cell_w;
	let w = (span.end - span.first) as f32 * cell_w;
	let mut quad = |top: f32, h: f32, mode: QuadMode, period: f32| {
		if clip.is_some_and(|(clip_t, clip_b)| top < clip_t || top + h > clip_b) {
			return;
		}
		out.push(RectInstance { pos: [x, top], size: [w, h], color: config::srgb_f32(span.color), params: [mode.code(), period] });
	};
	match span.rule {
		Rule::Single => quad(line_y, thick, QuadMode::Solid, 0.0),
		Rule::Double => {
			// the first rule where a single one goes, unless a short cell has no
			// room for the second under it
			let lower = (line_y + 2.0 * thick).min(bottom - thick);
			quad(lower - 2.0 * thick, thick, QuadMode::Solid, 0.0);
			quad(lower, thick, QuadMode::Solid, 0.0);
		}
		Rule::Curly => {
			let h = 4.0 * thick;
			quad((line_y - 1.5 * thick).min(bottom - h), h, QuadMode::Curl, cell_w);
		}
		Rule::Dotted => quad(line_y, thick, QuadMode::Dashes, 2.0 * thick),
		Rule::Dashed => quad(line_y, thick, QuadMode::Dashes, cell_w),
		Rule::Strike => quad((span.y + cell_h * 0.55 - thick * 0.5).round(), thick, QuadMode::Solid, 0.0),
	}
}

// Scrolled-off strip: the rows a scroll pushed out of an app's region, kept
// styled and top to bottom so the slide can draw them in the gap it opens. The
// strip is fixed to the content edge and grows by each step's shift while
// app_off grows by the same, so the gap is always filled exactly, and only
// region rows are ever captured. `dir` is +1 for a strip above the content
// (content moved up) and -1 for below. `region` is the screen rows (top, one
// past the bottom) the rows came from, and a step from another region starts
// over. `buf` has one line per row in the same order, so a row keeps its
// shaping while the slide moves the window over it. Under a flood, shaping the
// whole window again every frame cost a quarter of the frame inside tmux.
// `built` says which lines have their row's text yet, and the rest are blank
// until the window takes them in. `shaped` is the window the buffer is
// scrolled to (see `shape`).
struct OffStrip {
	rows: std::collections::VecDeque<Vec<StripCell>>,
	built: std::collections::VecDeque<bool>,
	buf: Buffer,
	dir: i8,
	region: (usize, usize),
	shaped: std::ops::Range<usize>,
}

impl OffStrip {
	// the most a slide can lag, so older rows are invisible
	const CAP: usize = crate::scroll::SLIDE_ROWS;

	fn new(buf: Buffer) -> Self {
		Self { rows: std::collections::VecDeque::new(), built: std::collections::VecDeque::new(), buf, dir: 0, region: (0, 0), shaped: 0..0 }
	}

	fn len(&self) -> usize {
		self.rows.len()
	}

	fn clear(&mut self) {
		self.rows.clear();
		self.built.clear();
		self.buf.lines.clear();
		self.dir = 0;
		self.shaped = 0..0;
	}

	// a stand-in until the row is built; never drawn, so it needs no font
	fn blank_line() -> BufferLine {
		BufferLine::new("", LineEnding::default(), AttrsList::new(&glyphon::Attrs::new()), Shaping::Advanced)
	}

	// Append the rows a step pushed off `region` (`chunk` in visual order). A
	// direction flip or a region sharing no row with this one discards the old
	// strip. A region that overlaps continues with the rows it has: the ledger
	// narrows its region to what both scrolls moved and records what crossed
	// that edge, so the strip stays welded where it was (nano's edit window,
	// which ncurses extends over the blank status row every so often).
	fn push_step(&mut self, dir: i8, region: (usize, usize), chunk: Vec<Vec<StripCell>>) {
		let overlap = region.0 < self.region.1 && self.region.0 < region.1;
		if self.dir != dir || !overlap {
			self.clear();
			self.dir = dir;
		}
		self.region = region;
		let added = chunk.len();
		if dir > 0 {
			// content moved up: rows left off the top of the region, the newest
			// chunk nearest the content = at the strip's bottom
			self.rows.extend(chunk);
			self.built.extend(std::iter::repeat_n(false, added));
			self.buf.lines.extend(std::iter::repeat_with(Self::blank_line).take(added));
			let excess = self.rows.len().saturating_sub(Self::CAP);
			self.rows.drain(..excess);
			self.built.drain(..excess);
			self.buf.lines.drain(..excess);
		} else {
			// content moved down: rows left off the bottom, the newest chunk at
			// the strip's top (nearest the content), keeping its internal order
			for row in chunk.into_iter().rev() {
				self.rows.push_front(row);
				self.built.push_front(false);
			}
			self.buf.lines.splice(0..0, std::iter::repeat_with(Self::blank_line).take(added));
			self.rows.truncate(Self::CAP);
			self.built.truncate(Self::CAP);
			self.buf.lines.truncate(Self::CAP);
		}
	}

	// The rows a slide of `app_off` lines can show: those nearest the content,
	// one more than the offset covers so the part-row at the far edge is drawn.
	// An offset past the region's height has slid the rows nearest the content
	// out of the region, so those are left out, less one row for the content's
	// part-row. A flood lets the offset run to the cap, more than twice a
	// screenful, and shaping those rows was most of the strip's cost.
	fn visible(&self, app_off: f32) -> std::ops::Range<usize> {
		let len = self.rows.len();
		let off = app_off.abs().min(len as f32);
		let far = (off.ceil() as usize + 1).min(len);
		let height = self.region.1.saturating_sub(self.region.0) as f32;
		let near = ((off - height).max(0.0).floor() as usize).saturating_sub(1).min(far);
		if app_off > 0.0 { len - far..len - near } else { near..far }
	}

	// Scroll the buffer to `window` and shape it. A row gets its text the first
	// time a window takes it in and keeps its shaping after that, so a frame
	// shapes only the rows new to it. Returns how many that was.
	// The height stays at the cap, since any change to it lays out every shaped
	// line again. Lines past the window are left to the clip. Each line is laid
	// out here rather than through shape_until_scroll, which would pull the
	// scroll back to fill the height from lines that may not be built.
	fn shape(&mut self, ctx: &mut TextCtx, fg: [u8; 3], width: f32, window: std::ops::Range<usize>) -> usize {
		self.shaped = window.clone();
		if window.is_empty() {
			return 0;
		}
		ctx.resize_buffer(&mut self.buf, width.max(1.0), (Self::CAP as f32 + 1.0) * ctx.cell_h);
		self.buf.set_scroll(TextScroll::new(window.start, 0.0, 0.0));
		let mut fresh = 0;
		for j in window {
			if !self.built[j] {
				self.buf.lines[j] = strip_line(ctx, fg, &self.rows[j]);
				self.built[j] = true;
				fresh += 1;
			}
			self.buf.line_layout(&mut ctx.font_system, j);
		}
		fresh
	}
}

// The term for this frame, or None to reuse the last one: an unfair try while
// the misses stay under LOCK_WAIT_AFTER, then the fair lock (see build).
fn lock_for_frame<'a, T>(term: &'a FairMutex<T>, misses: &mut u32) -> Option<impl std::ops::DerefMut<Target = T> + use<'a, T>> {
	let guard = if *misses >= LOCK_WAIT_AFTER {
		term.lock()
	} else if let Some(guard) = term.try_lock_unfair() {
		guard
	} else {
		*misses += 1;
		crate::perf::bump(&crate::perf::LOCK_MISS);
		return None;
	};
	*misses = 0;
	Some(guard)
}

// Lines that entered the scrollback between 2 depth samples. A drop can only
// mean the buffer was cleared (`clear`'s E3), and everything left in it arrived
// after that, so the whole of it is new; anything else is ordinary growth. The
// count alone can't distinguish a clear-and-refill that ends on the same depth,
// which is why this is sampled per PTY read cycle rather than per frame.
fn pushed_since(history: usize, baseline: usize) -> usize {
	if history < baseline { history } else { history - baseline }
}

// The scrollback depth as the PTY wakeups and the builds both sample it, against
// one baseline: whichever gets to the grid first banks the growth, and the other
// finds nothing left.
#[derive(Default)]
struct DepthSampler {
	hist: usize,
	pushed: usize,
	cleared: bool,
}

impl DepthSampler {
	fn sample(&mut self, depth: usize) {
		self.cleared |= depth < self.hist;
		self.pushed += pushed_since(depth, self.hist);
		self.hist = depth;
	}

	// Whether a scrollback clear fell in the span the last `take` handed over.
	fn take_cleared(&mut self) -> bool {
		std::mem::take(&mut self.cleared)
	}

	// A build's sample: everything banked so far plus its own, handed over.
	fn take(&mut self, depth: usize) -> usize {
		self.sample(depth);
		std::mem::take(&mut self.pushed)
	}

	fn rebaseline(&mut self, depth: usize) {
		self.pushed = 0;
		self.cleared = false;
		self.hist = depth;
	}
}

// The rows a detected step pushed out of the scroll region, as a range into the
// previous frame's rows. shift > 0 = content moved up, rows left off the top of
// the region (just under any title band); shift < 0 = off the bottom.
fn vanished_range(shift: i32, st: usize, sb: usize, lines: usize) -> std::ops::Range<usize> {
	let region_top = st.min(lines);
	let region_bot = lines.saturating_sub(sb).max(region_top);
	let k = (shift.unsigned_abs() as usize).min(region_bot - region_top);
	if shift > 0 { region_top..region_top + k } else { region_bot - k..region_bot }
}

// The slide's region clip: band boundaries tightened to the shifted content's
// extent. The gap between a band and the content edge belongs to the strip;
// without the weld, band rows translated by voff render inside the band clip
// as ghost copies (see the Slide doc).
fn weld_region_clip(top_split_y: f32, split_y: f32, content_top_y: f32, content_bot_y: f32) -> (f32, f32) {
	(top_split_y.max(content_top_y), split_y.min(content_bot_y))
}

// The clip for whatever is placed by row during a slide. A row that moves is cut off at the region's edges, and a held one isn't clipped. Strip rows use `region` as it is.
#[derive(Clone, Copy)]
struct RowClips {
	rows: (i32, i32), // the first row that moves, and one past the last
	region: Option<(f32, f32)>,
}

impl RowClips {
	fn new(slide: Option<&Slide>, rows: (i32, i32), rect: Rect, margin: f32, app_slide: bool) -> Self {
		let region = slide.map(|sl| {
			let top = if sl.has_top_band {
				sl.top_split_y
			} else if app_slide {
				rect.y + margin
			} else {
				rect.y // the output band keeps the overscan row
			};
			(top, if sl.has_band { sl.split_y } else { rect.y + rect.h - margin })
		});
		Self { rows, region }
	}

	fn of(&self, screen_row: i32) -> Option<(f32, f32)> {
		self.region.filter(|_| screen_row >= self.rows.0 && screen_row < self.rows.1)
	}
}

// Cut a quad to `clip`. False when nothing of it is left.
fn clip_quad(quad: &mut RectInstance, clip: Option<(f32, f32)>) -> bool {
	if let Some((clip_t, clip_b)) = clip {
		let bottom = (quad.pos[1] + quad.size[1]).min(clip_b);
		quad.pos[1] = quad.pos[1].max(clip_t);
		quad.size[1] = (bottom - quad.pos[1]).max(0.0);
	}
	quad.size[1] > 0.0
}

// The pane's content area, cut to `clip`. All pane text takes its bounds from here, so its edges round to the same pixel.
fn text_bounds(rect: Rect, margin: f32, clip: Option<(f32, f32)>) -> TextBounds {
	let (clip_t, clip_b) = clip.unwrap_or((f32::MIN, f32::MAX));
	TextBounds { left: (rect.x + margin) as i32, top: (rect.y + margin).max(clip_t) as i32, right: (rect.x + rect.w - margin) as i32, bottom: (rect.y + rect.h - margin).min(clip_b) as i32 }
}

// Fingerprint every visible row (FNV-1a over the chars) and, when `styled` is
// given, snapshot the styled cells too, as the source for the scrolled-off
// strip. Colors resolve the way build()'s cell loop does, less the bell flash
// and selection, which don't belong in a kept row. Recycles the
// caller's row allocations and its contrast memo. One entry per column; a
// wide-char spacer stays as a wide=0 placeholder so indexes keep matching columns.
#[cfg(test)]
fn snapshot_rows(grid: &Grid<Cell>, lines: usize, cols: usize, styled: Option<(&Colors, &config::Settings, &mut Vec<Vec<StripCell>>, &mut palette::Readable)>) -> Vec<u64> {
	let mut rows = Vec::with_capacity(lines);
	snapshot_rows_into(grid, lines, cols, styled, &mut rows);
	rows
}

// `snapshot_rows` into the caller's list, so a rebuild reuses last time's.
fn snapshot_rows_into(grid: &Grid<Cell>, lines: usize, cols: usize, styled: Option<(&Colors, &config::Settings, &mut Vec<Vec<StripCell>>, &mut palette::Readable)>, rows: &mut Vec<u64>) {
	rows.clear();
	let mut styled = styled;
	if let Some((_, _, out, _)) = &mut styled {
		out.resize_with(lines, Vec::new);
	}
	for i in 0..lines as i32 {
		let row = &grid[Line(i)];
		rows.push(row_print(row, cols));
		if let Some((colors, settings, out, readable)) = &mut styled {
			let out_row = &mut out[i as usize];
			out_row.clear();
			out_row.extend((0..cols).map(|c| strip_cell(row, c, colors, settings, readable)));
		}
	}
}

// A row's fingerprint, FNV-1a over its chars.
fn row_print(row: &Row<Cell>, cols: usize) -> u64 {
	let mut hash: u64 = 0xcbf2_9ce4_8422_2325;
	for c in 0..cols {
		hash = (hash ^ row[Column(c)].c as u64).wrapping_mul(0x100_0000_01b3);
	}
	hash
}

fn row_skel(row: &Row<Cell>, cols: usize) -> u64 {
	fnv_row_skel((0..cols).map(|c| row[Column(c)].c)).0
}

fn skel_rows(grid: &Grid<Cell>, lines: usize, cols: usize, out: &mut Vec<u64>) {
	out.clear();
	out.extend((0..lines as i32).map(|i| row_skel(&grid[Line(i)], cols)));
}

// The color `c` is drawn in over `behind`: lifted off it to stay readable, unless its color has to match the cell beside it.
fn ink_color(c: char, fg: [u8; 3], behind: [u8; 3], settings: &config::Settings, readable: &mut palette::Readable) -> [u8; 3] {
	if cellshapes::keeps_color(c) { fg } else { readable.get(fg, behind, settings.min_contrast()) }
}

// How many cells a character takes: 2 for a wide one, and 0 for its second half. An erase or a shift can take either half away, and what's left is 1 cell like any other, so a row always adds up to its columns.
fn cells_of(row: &Row<Cell>, col: usize) -> u8 {
	let half = |at: usize, flag: Flags| at < row.len() && row[Column(at)].flags.contains(flag);
	if half(col, Flags::WIDE_CHAR) {
		1 + u8::from(half(col + 1, Flags::WIDE_CHAR_SPACER))
	} else if half(col, Flags::WIDE_CHAR_SPACER) {
		u8::from(col == 0 || !half(col - 1, Flags::WIDE_CHAR))
	} else {
		1
	}
}

// Whether a character shows as selected. A copy takes a wide one whole when either half is in the range, so both halves show it.
fn is_selected(range: Option<&SelectionRange>, at: Point, cells: u8) -> bool {
	range.is_some_and(|range| range.contains(at) || (cells == 2 && range.contains(Point::new(at.line, at.column + 1))))
}

// The background behind a character, all its cells in one quad.
fn push_back(color: [u8; 3], pos: [f32; 2], cells: u8, (cell_w, cell_h): (f32, f32), clip: Option<(f32, f32)>, out: &mut Vec<RectInstance>) {
	let mut quad = RectInstance { pos, size: [f32::from(cells) * cell_w, cell_h], color: config::srgb_f32(color), ..Default::default() };
	if clip_quad(&mut quad, clip) {
		out.push(quad);
	}
}

// Where the cursor is drawn, and over how many cells. On either half of a wide character it covers both.
fn cursor_cells(grid: &Grid<Cell>, mut at: Point) -> (Point, u8) {
	let row = &grid[at.line];
	if at.column.0 > 0 && cells_of(row, at.column.0) == 0 {
		at.column -= 1;
	}
	(at, cells_of(row, at.column.0))
}

// How far into its cell the cursor starts, and how wide it is. Only one as wide as its cell stretches over a wide character, so a bar stays a bar.
fn cursor_span(cell_w: f32, cells: u8, full_w: f32, w_frac: f32, pulsing: bool) -> (f32, f32) {
	let room = if full_w >= 1.0 { cell_w * f32::from(cells) } else { cell_w };
	// A pulsing width grows from the middle and may shrink to nothing for a moment, so it skips the 2px floor.
	if pulsing { ((room - room * w_frac) / 2.0, room * w_frac) } else { (0.0, (room * w_frac).max(2.0)) }
}

// One styled cell for the strip. Colors resolve the way build()'s cell loop does, minus the transient bell flash and selection, which don't belong in a retained row.
fn strip_cell(row: &Row<Cell>, col: usize, colors: &Colors, settings: &config::Settings, readable: &mut palette::Readable) -> StripCell {
	let cell = &row[Column(col)];
	let flags = cell.flags;
	let wide = cells_of(row, col);
	if wide == 0 {
		return StripCell { c: ' ', fg: [0; 3], bg: None, bold: false, italic: false, wide: 0, rules: CellRules::default() };
	}
	let mut fg = palette::resolve(cell.fg, colors, settings);
	let mut cell_bg = palette::resolve(cell.bg, colors, settings);
	if flags.contains(Flags::INVERSE) {
		std::mem::swap(&mut fg, &mut cell_bg);
	}
	if flags.contains(Flags::HIDDEN) {
		fg = cell_bg;
	}
	if flags.contains(Flags::DIM) {
		fg = [fg[0] / 2 + fg[0] / 4, fg[1] / 2 + fg[1] / 4, fg[2] / 2 + fg[2] / 4];
	}
	fg = ink_color(cell.c, fg, cell_bg, settings, readable);
	let rules = cell_rules(cell, fg, cell_bg, colors, settings, readable);
	StripCell { c: cell.c, fg, rules, bg: (cell_bg != settings.bg).then_some(cell_bg), bold: flags.contains(Flags::BOLD) || (settings.embolden_inverse && flags.contains(Flags::INVERSE)), italic: flags.contains(Flags::ITALIC), wide }
}

// The engine's record of the rows a scroll pushed off its region, styled for the strip. A row of another width (a resize in between) is left out.
fn strip_rows(rows: &std::collections::VecDeque<Row<Cell>>, cols: usize, colors: &Colors, settings: &config::Settings, readable: &mut palette::Readable) -> Vec<Vec<StripCell>> {
	rows.iter().filter(|row| row.len() == cols).map(|row| (0..cols).map(|c| strip_cell(row, c, colors, settings, readable)).collect()).collect()
}

// Whether to draw a cursor at all, and as what. DECTCEM (CSI ?25 l/h) is in
// the terminal mode, and `cursor_style()` reports the shape an app asked for
// but nothing about whether it wants one drawn. So both are read, the way the
// engine's own renderable content does. Without it a TUI that hides the cursor
// to repaint still gets one painted wherever the paint left it.
fn shown_cursor_shape(mode: TermMode, shape: CursorShape) -> CursorShape {
	if mode.contains(TermMode::SHOW_CURSOR) { shape } else { CursorShape::Hidden }
}

// The rendered cursor geometry as (width, height) fractions of the cell. An
// app-set Beam or Underline (DECSCUSR) maps to a thin bar or underline. A plain
// Block uses the configured cursor_size_*, except on the alt screen, where the
// app (vim, less) gets a full block.
fn cursor_geometry(shape: CursorShape, alt_screen: bool, settings: &config::Settings) -> (f32, f32) {
	match shape {
		CursorShape::Beam => (0.15, 1.0),      // thin vertical bar
		CursorShape::Underline => (1.0, 0.15), // thin bottom strip
		_ if alt_screen => (1.0, 1.0),         // alt-screen app owns its block cursor
		_ => (
			(settings.cursor_size_width / 100.0).clamp(0.02, 1.0),  // width, from left
			(settings.cursor_size_height / 100.0).clamp(0.02, 1.0), // height, from bottom
		),
	}
}

// Pulse envelope over one cycle: grow, hold full, shrink, then a brief disappear.
fn pulse_env(phase: f32) -> f32 {
	let smooth = |t: f32| {
		let t = t.clamp(0.0, 1.0);
		t * t * (3.0 - 2.0 * t)
	};
	if phase < 0.40 {
		smooth(phase / 0.40) // grow 0 -> 1
	} else if phase < 0.60 {
		1.0 // hold at full
	} else if phase < 0.90 {
		1.0 - smooth((phase - 0.60) / 0.30) // shrink 1 -> 0
	} else {
		0.0 // disappear momentarily
	}
}

/// The block cursor's plate alpha for this text, background, and cursor. Dark
/// text on a light ground takes the stronger light alpha, but only as far as the
/// text on the plate still clears the contrast floor. The built-in light cursors
/// are chosen to reach it; a saved theme or an overridden cursor picked against
/// the old 55% stops where its text would start to sink into the plate, so it
/// keeps about the plate it always had. Everything else keeps `CURSOR_ALPHA`.
pub(crate) fn cursor_alpha(fg: [u8; 3], bg: [u8; 3], cursor: [u8; 3], floor: f32) -> f32 {
	let fg_l = palette::to_oklab(fg).0;
	if fg_l >= palette::to_oklab(bg).0 {
		return CURSOR_ALPHA;
	}
	let clears = |alpha: f32| palette::to_oklab(cursor_plate(cursor, bg, alpha)).0 - fg_l >= floor;
	if clears(CURSOR_ALPHA_LIGHT) {
		return CURSOR_ALPHA_LIGHT;
	}
	if !clears(CURSOR_ALPHA) {
		return CURSOR_ALPHA;
	}
	let (mut lo, mut hi) = (CURSOR_ALPHA, CURSOR_ALPHA_LIGHT);
	for _ in 0..12 {
		let mid = 0.5 * (lo + hi);
		if clears(mid) {
			lo = mid;
		} else {
			hi = mid;
		}
	}
	lo
}

/// The plate a cursor draws at `alpha` over `bg`, blended in linear light as the
/// sRGB surface does.
pub(crate) fn cursor_plate(cursor: [u8; 3], bg: [u8; 3], alpha: f32) -> [u8; 3] {
	let mix = |k: usize| config::from_linear_u8(config::to_linear(cursor[k]) * alpha + config::to_linear(bg[k]) * (1.0 - alpha));
	[mix(0), mix(1), mix(2)]
}

/// How the cursor moves while it blinks, `cursor.animation`. Not blinking at
/// all is `cursor.blink`, so there is no "none" here.
#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub enum CursorAnimation {
	Phase,
	PulseVertical,
	PulseHorizontal,
	PulseBoth,
}

impl config::Choice for CursorAnimation {
	const ALL: &'static [Self] = &[Self::Phase, Self::PulseVertical, Self::PulseHorizontal, Self::PulseBoth];

	fn key(self) -> &'static str {
		match self {
			Self::Phase => "phase",
			Self::PulseVertical => "pulse_vertical",
			Self::PulseHorizontal => "pulse_horizontal",
			Self::PulseBoth => "pulse_both",
		}
	}
}

// What the animation makes of the cursor at `phase` of its cycle: the (width,
// height) fractions, the alpha, and whether each axis pulses. Phase fades
// `full`, the plate's own alpha, on a cosine; the pulses scale an axis by
// `pulse_env`; None, a cursor that doesn't blink, is left as it is.
fn cursor_envelope(anim: Option<CursorAnimation>, phase: f32, geom: (f32, f32), full: f32) -> (f32, f32, f32, bool, bool) {
	let (mut w_frac, mut h_frac) = geom;
	let mut alpha = full;
	let (pulsing_w, pulsing_h) = match anim {
		Some(CursorAnimation::Phase) => {
			alpha = full * (0.5 + 0.5 * (phase * std::f32::consts::TAU).cos());
			(false, false)
		}
		Some(CursorAnimation::PulseVertical) => {
			h_frac *= pulse_env(phase);
			(false, true)
		}
		Some(CursorAnimation::PulseHorizontal) => {
			w_frac *= pulse_env(phase);
			(true, false)
		}
		Some(CursorAnimation::PulseBoth) => {
			let envelope = pulse_env(phase);
			w_frac *= envelope;
			h_frac *= envelope;
			(true, true)
		}
		None => (false, false),
	};
	(w_frac, h_frac, alpha, pulsing_w, pulsing_h)
}

// Lerp a text color toward white by `t` (0..1) of the BELL_BRIGHTEN ceiling, for
// the visual-bell flash. Identity at t<=0.
fn bell_brighten(color: [u8; 3], t: f32) -> [u8; 3] {
	if t <= 0.0 {
		return color;
	}
	let t = (t * BELL_BRIGHTEN).clamp(0.0, 1.0);
	let up = |v: u8| (v as f32 + (255.0 - v as f32) * t).round() as u8;
	[up(color[0]), up(color[1]), up(color[2])]
}

// How long to leave a running command alone before asking again whether it has
// finished. Matches the throttle the tab-title work already uses; on unix each
// ask costs a `tcgetpgrp`.
const CAPTURE_RETRY: std::time::Duration = std::time::Duration::from_millis(250);

// When the next poll is worth doing. Both halves matter: the settle window, and
// a floor a busy poll pushes forward. Without the floor the deadline sat in the
// past for the whole life of a command that printed nothing, and the event loop
// woke on it every pass.
fn next_capture_poll(last_output: std::time::Instant, settle: std::time::Duration, retry_at: std::time::Instant) -> std::time::Instant {
	(last_output + settle).max(retry_at)
}

// FNV-1a over a row's chars: the fingerprint copy-output uses to re-find the
// arm-time prompt row at capture time (same constants as build()'s inline rows).
fn fnv_row(chars: impl Iterator<Item = char>) -> u64 {
	let mut hash: u64 = 0xcbf2_9ce4_8422_2325;
	for c in chars {
		hash = (hash ^ c as u64).wrapping_mul(0x100_0000_01b3);
	}
	hash
}

// Skeleton fingerprint for learning and stripping prompts: runs of letters and
// digits collapse to one marker and runs of spaces to one space, so a prompt
// row whose content changes per command (cwd, git branch, clock, right-aligned
// segments) still hashes the same, while its punctuation and box drawing have
// to match exactly. An exact compare here misses every dynamic multi-line
// prompt, which then gets copied as output.
fn fnv_row_skel(chars: impl Iterator<Item = char>) -> (u64, usize) {
	let mut hash: u64 = 0xcbf2_9ce4_8422_2325;
	let mut last = '\0';
	let mut segments = 0;
	for c in chars {
		let k = if c.is_alphanumeric() { 'a' } else { c };
		if (k == 'a' || k == ' ') && k == last {
			continue;
		}
		last = k;
		segments += 1;
		hash = (hash ^ k as u64).wrapping_mul(0x100_0000_01b3);
	}
	(hash, segments)
}

/// The char to give the shaper for a grid cell. A cell may hold a literal
/// control char, since alacritty leaves the '\t' in the first tab cell and fills
/// to the tab stop with spaces. cosmic-text shapes a raw tab as a full 8-column
/// stop, which shifts the rest of the row off the `col * cell_w` grid, so the text
/// no longer lines up with the cells, and double-click missed on tabbed output
/// like `zpool status`. The cell already has the padding, so any control char
/// is drawn as a plain 1-cell space.
pub(crate) fn render_char(c: char) -> char {
	if c.is_control() { ' ' } else { c }
}

// Edge autoscroll while a selection is being dragged. Lines a second right at
// the edge, plus this much more for every cell the pointer is held past it, up
// to the cap. The creep at the edge is what lets a careful drag pick up one more
// line without overshooting; the cap stops a pointer flung to the top of the
// screen from crossing the whole buffer before the button comes up.
const EDGE_SCROLL_MIN: f32 = 3.0;
const EDGE_SCROLL_PER_CELL: f32 = 9.0;
const EDGE_SCROLL_MAX_CELLS: f32 = 6.0;
// Seconds of holding past the edge to reach the same speed as pushing the
// pointer the full distance. A maximized window has its top edge against the top
// of the screen, so there is nowhere to push the pointer and distance alone
// would leave that window creeping forever.
const EDGE_SCROLL_RAMP_S: f32 = 2.0;

/// Lines a second the view should crawl while a drag-selection is held past the
/// top (positive, back into history) or bottom (negative) of its pane. It's 0
/// while the pointer is inside. `held_s` is how long it has been past the edge.
pub fn edge_scroll_rate(y: f32, top: f32, bottom: f32, cell_h: f32, held_s: f32) -> f32 {
	let over = if y < top {
		top - y
	} else if y > bottom {
		bottom - y
	} else {
		return 0.0;
	};
	let cells = (over.abs() / cell_h.max(1.0)).min(EDGE_SCROLL_MAX_CELLS);
	let ramp = (held_s / EDGE_SCROLL_RAMP_S).clamp(0.0, 1.0) * EDGE_SCROLL_MAX_CELLS;
	(EDGE_SCROLL_MIN + cells.max(ramp) * EDGE_SCROLL_PER_CELL) * over.signum()
}

// Rows a hyperlink may span. A logical line can be the entire scrollback (one
// `cat` of a huge line wraps forever) and this scan runs per pointer move, so
// the wrap walk is capped instead of following the line to its real ends.
const LINK_WRAP_ROWS: i32 = 4;

// The link under window pixel (px, py), as a grid span. `display_offset` and the
// grid come from the frame being built, so the answer can't disagree with what
// is on screen. Strict bounds, unlike point_at's clamping: the pointer sitting
// in the margin is over no cell at all, not over the first one.
#[allow(clippy::too_many_arguments)]
fn link_at(
	grid: &Grid<Cell>,
	colors: &Colors,
	settings: &config::Settings,
	rect: Rect,
	px: f32,
	py: f32,
	metrics: (f32, f32, f32), // cell_w, cell_h, margin
	dims: (usize, usize),     // cols, lines
	display_offset: i32,
) -> Option<LinkHit> {
	let (cell_w, cell_h, margin) = metrics;
	let (cols, lines) = dims;
	if cols == 0 || lines == 0 || cell_w <= 0.0 || cell_h <= 0.0 {
		return None;
	}
	let (rel_x, rel_y) = (px - rect.x - margin, py - rect.y - margin);
	if rel_x < 0.0 || rel_y < 0.0 {
		return None;
	}
	let col = (rel_x / cell_w).floor() as usize;
	let screen_row = (rel_y / cell_h).floor() as i32;
	if col >= cols || screen_row < 0 || screen_row >= lines as i32 {
		return None;
	}
	let line = screen_row - display_offset;
	let (top, bot) = (-(grid.history_size() as i32), lines as i32 - 1);
	if line < top || line > bot {
		return None;
	}
	// A soft-wrapped URL is one logical line, so the scan spans the wrap.
	let end_col = Column(cols - 1);
	let wraps = |l: i32| grid[Line(l)][end_col].flags.contains(Flags::WRAPLINE);
	let mut first_line = line;
	while first_line > top && line - first_line < LINK_WRAP_ROWS && wraps(first_line - 1) {
		first_line -= 1;
	}
	let mut last_line = line;
	while last_line < bot && last_line - line < LINK_WRAP_ROWS && wraps(last_line) {
		last_line += 1;
	}
	let rows = (last_line - first_line + 1) as usize;
	let mut text = Vec::with_capacity(rows * cols);
	for l in first_line..=last_line {
		let row = &grid[Line(l)];
		text.extend((0..cols).map(|c| render_char(row[Column(c)].c)));
	}
	let hit = (line - first_line) as usize * cols + col;
	let (start, end, url) = crate::links::find_at(&text, hit)?;
	let point_of = |i: usize| Point::new(Line(first_line + (i / cols) as i32), Column(i % cols));
	let start_pt = point_of(start);
	let cell = &grid[start_pt.line][start_pt.column];
	// Underline in the link's own color, so a colored URL keeps its color,
	// including the minimum-contrast lift, or the rule would sit off the text.
	let (fg, bg) = if cell.flags.contains(Flags::INVERSE) { (cell.bg, cell.fg) } else { (cell.fg, cell.bg) };
	let fg = palette::readable(palette::resolve(fg, colors, settings), palette::resolve(bg, colors, settings), settings.min_contrast());
	Some(LinkHit { url, start: start_pt, end: point_of(end - 1), fg })
}

// The same spans at a single weight, for the scrim's de-bolded buffer. Derived
// on demand rather than built alongside the real list, so a screen with no bold on
// it pays nothing.
fn debold_attrs(src: &AttrsList, weight: Weight) -> AttrsList {
	let mut out = AttrsList::new(&src.defaults());
	for (range, attrs) in src.spans_iter() {
		let mut plain = attrs.as_attrs();
		plain.weight = weight;
		out.add_span(range.clone(), &plain);
	}
	out
}

// How a character is drawn. The row's text has a space in place of any that isn't `Row`, so whatever builds that text has to draw the others too.
#[derive(Clone, Copy, PartialEq, Eq, Debug)]
enum Ink {
	Row,
	Quads, // see cellshapes.rs
	Loose, // one by one, since the mono face lacks it or gives it another width, which would shift the rest of the row
}

fn ink_of(ctx: &mut TextCtx, c: char, cells: u8) -> Ink {
	if c.is_ascii() {
		Ink::Row
	} else if cellshapes::drawn(c) {
		Ink::Quads
	} else if ctx.covered_at(c, cells) {
		Ink::Row
	} else {
		Ink::Loose
	}
}

// Draw the characters `strip_line` left spaces for in a strip row at `pos`.
fn strip_gaps(ctx: &mut TextCtx, row: &[StripCell], pos: [f32; 2], size: [f32; 2], clip: Option<(f32, f32)>, quads: &mut Vec<RectInstance>, loose: &mut Vec<LooseCell>) {
	for (col, cell) in row.iter().enumerate().filter(|(_, cell)| cell.wide > 0) {
		match ink_of(ctx, cell.c, cell.wide) {
			Ink::Row => {}
			Ink::Quads => cellshapes::push(cell.c, config::srgb_f32(cell.fg), [pos[0] + col as f32 * size[0], pos[1]], size, clip, quads),
			Ink::Loose => loose.push(LooseCell { c: cell.c, fg: cell.fg, bold: cell.bold, italic: cell.italic, col, y: pos[1], cells: cell.wide, slides: true }),
		}
	}
}

// One strip row as a buffer line, styled the way build()'s main loop styles a screen row: runs merged by (color, bold, italic). `strip_gaps` draws what this leaves a space for.
fn strip_line(ctx: &mut TextCtx, fg: [u8; 3], row: &[StripCell]) -> BufferLine {
	fn add_run(attrs: &mut AttrsList, (base, bold_weight): (&glyphon::Attrs<'static>, Weight), range: std::ops::Range<usize>, style: ([u8; 3], bool, bool)) {
		if range.is_empty() {
			return;
		}
		let mut span = base.clone();
		span.color_opt = Some(GColor::rgb(style.0[0], style.0[1], style.0[2]));
		if style.1 {
			span.weight = bold_weight;
		}
		if style.2 {
			span.style = Style::Italic;
		}
		attrs.add_span(range, &span);
	}
	// hoisted, as in build: both take a lock, too hot per run
	let base = mono_attrs();
	let fonts = (&base, crate::text::mono_bold_weight());
	let mut attrs = AttrsList::new(&base);
	let mut text = String::with_capacity(row.len());
	let mut run_start = 0;
	let mut run_style = (fg, false, false);
	for cell in row {
		if cell.wide == 0 {
			continue; // wide-char spacer
		}
		if ink_of(ctx, cell.c, cell.wide) != Ink::Row {
			for _ in 0..cell.wide {
				text.push(' ');
			}
			continue;
		}
		let style = (cell.fg, cell.bold, cell.italic);
		if style != run_style {
			add_run(&mut attrs, fonts, run_start..text.len(), run_style);
			run_start = text.len();
			run_style = style;
		}
		text.push(render_char(cell.c));
	}
	add_run(&mut attrs, fonts, run_start..text.len(), run_style);
	BufferLine::new(text, LineEnding::default(), attrs, Shaping::Advanced)
}

// Assign one built row per buffer line. `set_text` compares against what the line
// already has and only drops its cached shaping when something differs, so an
// unchanged row costs a string compare instead of a re-shape. Mirrors what
// set_rich_text does around the lines themselves (reset scroll, no alignment).
fn set_buffer_rows<'a>(buf: &mut Buffer, rows: impl ExactSizeIterator<Item = (&'a str, AttrsList)>) {
	let count = rows.len();
	for (i, (text, attrs)) in rows.enumerate() {
		if let Some(line) = buf.lines.get_mut(i) {
			line.set_text(text, LineEnding::default(), attrs);
		} else {
			buf.lines.push(BufferLine::new(text, LineEnding::default(), attrs, Shaping::Advanced));
		}
	}
	buf.lines.truncate(count);
	buf.set_scroll(TextScroll::default());
}

// One step of the cursor's horizontal slide toward `target` (visual columns).
// Exponential easing whose time constant shrinks with the gap, so the cursor
// speeds up the farther it trails its real column and a burst or paste catches
// up, while a one-cell move keeps the gentle slide. A hard cap keeps it from
// sitting more than CURSOR_MAX_LAG cells behind.
fn cursor_slide_step(cursor_x: f32, target: f32, dt: f32) -> f32 {
	let gap = (target - cursor_x).abs();
	let tau = CURSOR_MOVE_TAU_MS / (1.0 + gap * CURSOR_CATCHUP);
	let mut next = cursor_x + (target - cursor_x) * (1.0 - (-dt * 1000.0 / tau).exp());
	let lag = target - next;
	if lag.abs() > CURSOR_MAX_LAG {
		next = target - CURSOR_MAX_LAG * lag.signum();
	}
	next
}

// Advance the blink phase one frame toward `full_phase` (the point in the cycle
// where the cursor is full-size) at its normal speed. Returns the new blink_t
// and whether it reached full this step.
fn glide_to_full(blink_t: f32, dt: f32, period: f32, full_phase: f32) -> (f32, bool) {
	let prev = (blink_t / period).fract();
	let next = blink_t + dt;
	let now = (next / period).fract();
	let crossed = if prev <= now {
		prev <= full_phase && full_phase <= now
	} else {
		full_phase >= prev || full_phase <= now // wrapped past 1.0 this step
	};
	if crossed { (full_phase * period, true) } else { (next, false) }
}

// One animation cycle: (period seconds, the phase where the cursor is at its
// largest). That full-size phase is the only point a pause ever parks at and
// the only point a resume ever starts from, since "phase" fades from full at 0
// and the pulses peak mid-cycle. Both the pause and the refocus resume read it here so
// they can't drift apart. The rate is the whole cycle, peak to peak.
fn cursor_cycle(anim: CursorAnimation, blink_rate_s: f32) -> (f32, f32) {
	let period = blink_rate_s.max(0.05);
	let full_phase = match anim {
		CursorAnimation::Phase => 0.0,
		CursorAnimation::PulseVertical | CursorAnimation::PulseHorizontal | CursorAnimation::PulseBoth => 0.5,
	};
	(period, full_phase)
}

// Was a cursor move the echo of user input, or the program's own output? The
// echo of a keystroke arrives within a frame or two of the write; anything later
// belongs to whatever is running.
fn move_is_input(typed_at: Option<std::time::Instant>, now: std::time::Instant) -> bool {
	typed_at.is_some_and(|at| now.saturating_duration_since(at).as_secs_f32() < TYPED_ECHO_S)
}

// How long a pause stays at full size before the cycle resumes. Typing gets the
// configured delay, so the cursor stays still between keystrokes. Output gets
// almost none, since a command scrolling the screen isn't the user doing
// anything. Once it stops and the prompt is back, the cursor starts again at once.
fn resume_delay(by_input: bool, configured_s: f32) -> f32 {
	if by_input { configured_s } else { OUTPUT_RESUME_S }
}

// Seconds until a parked cursor resumes on its own, or None when no timer may
// end the park: a long-idle stop or a pane that isn't the active one waits for
// activity or focus instead, and a cursor that isn't parked needs no wake.
fn cursor_wake_after(parked: bool, idle_stopped: bool, blocked: bool, resume_s: f32, idle_t: f32, hold_t: f32) -> Option<f32> {
	(parked && !idle_stopped && !blocked).then(|| (resume_s - idle_t).max(resume_s - hold_t).max(0.0) + 0.02)
}

// Cursor animation pause. On input or a long idle the cycle runs at its normal
// speed until it next reaches the full-size phase, parks there, then starts
// again from that same point. So the size is continuous at every step, with no
// snap to full on a keystroke and no snap to small on resume, even when the
// glide outlasts the idle window at slow blink rates. While parked no frames
// are drawn, which saves the CPU, so the timers take a wall-clock dt.
#[derive(Default)]
struct PauseState {
	active: bool, // an episode is in progress (gliding or holding)
	parked: bool, // reached the full-size phase, holding there
	hold_t: f32,  // seconds parked at full (wall clock)
}

impl PauseState {
	#[allow(clippy::too_many_arguments, reason = "private helper; the inputs are the whole story")]
	fn advance(&mut self, blink_t: f32, dt: f32, wall_dt: f32, period: f32, full_phase: f32, resume_s: f32, idle_stop_s: f32, moved: bool, idle_t: f32, input_idle_t: f32, blocked: bool) -> f32 {
		// past the long-idle threshold the animation stops outright: park (via
		// the same glide, so it stops at full) and stay parked until activity.
		// A blocked pane, one that isn't the focused pane of the focused window,
		// parks the same way and stays parked until it's active again, with no
		// timeout.
		// The threshold is measured from the last input, not from the cursor's
		// own stillness: a clock in a prompt or a TUI redrawing on its own timer
		// moves the cursor every few seconds, and reading that as the user being
		// here left the animation running for as long as the program did.
		let idle_stopped = idle_stop_s > 0.0 && input_idle_t >= idle_stop_s;
		let held = idle_stopped || blocked;
		if (moved || held) && !self.active {
			self.active = true;
			self.parked = false;
			self.hold_t = 0.0;
		}
		if !self.active {
			return blink_t + dt;
		}
		if !self.parked {
			let (next, parked) = glide_to_full(blink_t, dt, period, full_phase);
			self.parked = parked;
			return next;
		}
		// parked: hold at full until input has been idle and the hold has lasted
		// the resume delay (a long glide can eat the whole idle window). A cursor
		// move resets idle_t, so a long-idle park then resumes the resume delay
		// after it; a refocus skips the wait entirely via resume().
		self.hold_t += wall_dt;
		if !held && self.hold_t >= resume_s && idle_t >= resume_s {
			self.active = false;
			return full_phase * period + dt; // resume the cycle from full
		}
		full_phase * period
	}

	// End the episode now instead of waiting out the resume delay. Only for a
	// refocus, where the caller also parks blink_t at the full-size phase, so
	// this still resumes from full like every other resume.
	fn resume(&mut self) {
		self.active = false;
		self.parked = false;
		self.hold_t = 0.0;
	}
}

// Expand `line` up and down across soft-wrapped rows, clamped to [top, bot].
// `wrapped(l)` is true when grid row l's last cell has WRAPLINE (the logical
// line continues into row l+1). Returns the (first, last) grid row of the whole
// logical line, for triple-click line selection.
fn logical_line_bounds(line: i32, top: i32, bot: i32, wrapped: impl Fn(i32) -> bool) -> (i32, i32) {
	let line = line.clamp(top, bot);
	let mut start = line;
	while start > top && wrapped(start - 1) {
		start -= 1;
	}
	let mut end = line;
	while end < bot && wrapped(end) {
		end += 1;
	}
	(start, end)
}

#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Rect {
	pub x: f32,
	pub y: f32,
	pub w: f32,
	pub h: f32,
}

impl Rect {
	pub fn contains(&self, x: f32, y: f32) -> bool {
		x >= self.x && x < self.x + self.w && y >= self.y && y < self.y + self.h
	}
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Dir {
	// children laid out left | right
	Vertical,
	// children laid out top / bottom
	Horizontal,
}

/// Which way a focus move goes.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Toward {
	Left,
	Right,
	Up,
	Down,
}

/// The pane next to `from` in that direction: the nearest one wholly on that
/// side that shares some of its edge. Of several the same distance off, the one
/// the last move came from, so a move and its opposite go back and forth, then
/// the top or left one. None at the window's edge; a move doesn't wrap around.
pub fn neighbor_toward(from: (PaneId, Rect), panes: &[(PaneId, Rect)], toward: Toward, came_from: Option<PaneId>) -> Option<PaneId> {
	// panes laid out side by side can touch, or sit a divider apart; a pixel of
	// slack keeps a rounding error from hiding a neighbor
	const SLACK: f32 = 1.0;
	let (from_id, f) = from;
	let overlap = |a: f32, a_len: f32, b: f32, b_len: f32| (a + a_len).min(b + b_len) - a.max(b);
	let near = |gap: f32| (gap / SLACK).round() as i64;
	panes
		.iter()
		.filter(|(id, _)| *id != from_id)
		.filter_map(|(id, r)| {
			let (gap, shared, start) = match toward {
				Toward::Right => (r.x - (f.x + f.w), overlap(f.y, f.h, r.y, r.h), r.y),
				Toward::Left => (f.x - (r.x + r.w), overlap(f.y, f.h, r.y, r.h), r.y),
				Toward::Down => (r.y - (f.y + f.h), overlap(f.x, f.w, r.x, r.w), r.x),
				Toward::Up => (f.y - (r.y + r.h), overlap(f.x, f.w, r.x, r.w), r.x),
			};
			let other = came_from != Some(*id);
			(gap > -SLACK && shared > 0.0).then_some((*id, near(gap.max(0.0)), other, start))
		})
		.min_by(|a, b| a.1.cmp(&b.1).then(a.2.cmp(&b.2)).then(a.3.total_cmp(&b.3)))
		.map(|(id, ..)| id)
}

// Seconds the bar stays up after the last user scroll before it starts fading.
const BAR_HOLD_S: f32 = 1.1;
// Fade time constants: appearing is quick, leaving is unhurried.
const BAR_IN_TAU_S: f32 = 0.06;
const BAR_OUT_TAU_S: f32 = 0.22;
// Below this the bar is treated as fully gone: no quads, and no hit-testing (so
// a faded-out bar never steals a click meant for the text under it).
const BAR_VISIBLE_EPS: f32 = 0.02;
// Shortest thumb, as a multiple of the bar's thickness. A huge scrollback would
// otherwise grind the thumb down to a sliver nobody can grab.
const BAR_MIN_THUMB: f32 = 1.6;
// How far outside the bar the pointer still counts as near it, so the bar fades
// in a little before the pointer gets there rather than under it. DIP, like the
// configured thickness it widens.
const BAR_HOVER_SLOP: f32 = 6.0;

/// Where a press hit the scrollbar.
#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub enum BarHit {
	// on the handle
	Thumb,
	// on the track above/below the thumb: pages toward the click
	TrackUp,
	TrackDown,
}

/// A pane's scrollbar geometry for this frame, in absolute window px.
#[derive(Clone, Copy, Debug)]
pub struct Bar {
	pub track: Rect,
	pub thumb: Rect,
}

// Whether a scrollbar means anything for a pane in this state. A full-screen app
// owns its screen and keeps no scrollback, so a bar would have nothing to show,
// and one pinned full height would be wrong. Nothing to scroll gives the same
// answer. A free fn so the rule can be tested without a live PTY.
fn bar_applies_to(cfg: &config::Settings, alt: bool, max_lines: f32) -> bool {
	cfg.scrollbar && !alt && max_lines > 0.0
}

// The bar's track: the far right edge of the pane's whole area, so past the
// minimap column when there is one, the height of the text's content area.
fn bar_track(full: Rect, rect: Rect, thickness: f32, margin: f32) -> Rect {
	Rect { x: full.x + full.w - thickness, y: rect.y + margin, w: thickness, h: (rect.h - 2.0 * margin).max(0.0) }
}

// Thumb length and position for a scroll state. Split out from the pane so the
// mapping (and its inverse, `bar_pos_to_lines`) can be tested directly.
//
// `pos` runs 0 at the bottom (following new output) to 1 at the oldest line, so
// it matches the scroll model's "lines back from the bottom" rather than the
// screen's y axis, and the caller flips it.
fn bar_thumb_span(track_h: f32, thickness: f32, rows: f32, max: f32, pos_lines: f32) -> (f32, f32) {
	// the viewport's share of everything there is to look at
	let visible = (rows / (rows + max)).clamp(0.0, 1.0);
	let thumb_h = (track_h * visible).max(thickness * BAR_MIN_THUMB).min(track_h);
	let pos = if max > 0.0 { (pos_lines / max).clamp(0.0, 1.0) } else { 0.0 };
	// y is measured down the track, so pos 1 (oldest) sits at the top
	let y = (track_h - thumb_h) * (1.0 - pos);
	(y, thumb_h)
}

// Either handle being dragged pins both. Both show the same position, so one
// riding the pointer while the other chased the ease left it trailing the whole
// way down.
fn handle_is_dragged(bar: bool, map: bool) -> bool {
	bar || map
}

// Where a handle sits this frame, in lines. A handle that is being dragged, or
// has just been let go, sits on the target; otherwise it rides the eased text.
// Letting go used to hand it straight back to `visual`, which is still on its
// way, so the handle sprang back the way it came and then crawled forward again.
fn handle_pos(dragged: bool, dropped: bool, target: f32, visual: f32) -> f32 {
	if dragged || dropped { target } else { visual }
}

// The hold after a drop is over once the text has caught up, or at once if
// anything else has moved the target since (a wheel, a jump, new output). From
// there on the handle follows the content again.
fn drop_hold_over(animating: bool, dropped_at: f32, target: f32) -> bool {
	!animating || (target - dropped_at).abs() > config::SETTLE_EPS
}

// Inverse of `bar_thumb_span`: a thumb-top offset down the track, back to a
// scroll position in lines. Used while dragging.
fn bar_pos_to_lines(track_h: f32, thumb_h: f32, max: f32, thumb_y: f32) -> f32 {
	let span = track_h - thumb_h;
	if span <= 0.0 {
		return 0.0;
	}
	(1.0 - (thumb_y / span).clamp(0.0, 1.0)) * max
}

// A thumb drag `moved` px down the track from where the thumb showed
// `from_lines`, back to a scroll position. Measured from the grab rather than
// from the track, since a scrollback that grows mid-drag rescales the track:
// the same pointer y over a deeper scrollback is a different line, and the
// text jumped by the difference at the next move.
fn bar_drag_lines(track_h: f32, thumb_h: f32, max: f32, from_lines: f32, moved: f32) -> f32 {
	if max <= 0.0 {
		return 0.0;
	}
	let from_y = (track_h - thumb_h) * (1.0 - from_lines / max);
	bar_pos_to_lines(track_h, thumb_h, max, from_y + moved)
}

/// Where a handle drag started: the pointer y, the place in lines the handle
/// showed then, and `Scroll::kept` then. Output that arrives while the view is
/// parked carries the view up with the text, and a drag that went on from the
/// old place undid that at the next pointer move, so the text jumped back.
#[derive(Debug, Clone, Copy)]
pub struct HandleGrab {
	y: f32,
	lines: f32,
	kept: f64,
}

impl HandleGrab {
	fn new(y: f32, lines: f32, scroll: &Scroll) -> Self {
		Self { y, lines, kept: scroll.kept() }
	}

	// The pointer y and the place at the grab, the place moved with the text
	// since. The difference of two running totals is small, so f32 holds it.
	fn from(&self, scroll: &Scroll) -> (f32, f32) {
		(self.y, self.lines + (scroll.kept() - self.kept) as f32)
	}
}

enum Node {
	Leaf(PaneId),
	Split {
		dir: Dir,
		ratio: f32,
		// true once the user has dragged this divider: auto even-distribution stops
		// for its same-direction run (successive splits there stay 50/50).
		manual: bool,
		first: Box<Node>, // left or top
		second: Box<Node>,
	},
}

/// result of building one pane's frame: text is in pane.buffer, the
/// quads come back here for the shared rect renderer
#[derive(Debug, Clone)]
pub struct PaneDraw {
	pub top: f32,
	pub bg: Vec<RectInstance>,
	/// Underline quads for the hovered hyperlink. They're kept out of `bg`, since
	/// those double as the scrim's mask for cells that paint their own background,
	/// and filing an underline there would punch the halo out of every line with
	/// a link.
	pub links: Vec<RectInstance>,
	/// Underlines and strike-throughs the text asks for. Out of `bg` for the
	/// same reason as `links`, and drawn with them; unlike them, built with the
	/// text and kept on a cursor-only frame.
	pub rules: Vec<RectInstance>,
	pub cursor: Option<RectInstance>,
	/// App-scroll slide (None = common case: whole pane at `top`). While a
	/// full-screen app's scroll eases, the current frame draws shifted at `top`
	/// and the scrolled-off strip (`pane.strip.buf`) fills the revealed gap.
	pub slide: Option<Slide>,
}

/// One frame of an easing app-scroll slide. The current frame draws at
/// `PaneDraw.top`, clipped to `[region_clip_t, region_clip_b]`. The scrolled-off
/// strip draws at `strip_top`, clipped to the scroll region `[top_split_y,
/// split_y]`, and has only region rows, so nothing bleeds into the bands. The
/// fixed bands, a bottom status or input line (`has_band`, below `split_y`) and
/// a top title bar (`has_top_band`, above `top_split_y`), draw unshifted at
/// `band_top`. `top_split_y` is `f32::MIN` when there's no top band.
///
/// The region clip follows the shifted content's edge as well as the band
/// edges. The current frame is the whole buffer moved by voff, so band rows
/// slid into the region and showed as ghost copies that bounced with the ease.
/// Clipping at the content edge cuts them off, and the strip fills the gap on
/// the other side. See the smooth scrolling design doc, "Full-screen programs".
#[derive(Debug, Clone)]
pub struct Slide {
	pub strip_top: f32,
	/// the strip rows on screen this frame (see `OffStrip::visible`), and where the
	/// first of them draws
	pub strip_rows: std::ops::Range<usize>,
	pub strip_text_top: f32,
	pub top_split_y: f32,
	pub split_y: f32,
	pub region_clip_t: f32,
	pub region_clip_b: f32,
	pub band_top: f32,
	pub has_band: bool,
	pub has_top_band: bool,
}

// A shaped fallback glyph, cached per (char, bold, italic). Color isn't baked in,
// since the TextArea's default_color tints it, so one shaped buffer is used for
// every cell that draws that glyph. Shaping, with harfbuzz fallback matching, is
// the costly part and is paid once per glyph rather than per cell per frame.
// `ink_w` and `ink_off` are the rasterized ink box for fitting it to the cell.
struct FallbackGlyph {
	buf: Buffer,
	ink_w: f32,
	ink_off: f32,
	// what to add to y so it sits on the terminal font's baseline, not its own
	base_dy: f32,
}

// A character for `Ink::Loose`, before it's fitted to its cells.
#[derive(Clone, Copy, Debug)]
struct LooseCell {
	c: char,
	fg: [u8; 3],
	bold: bool,
	italic: bool,
	col: usize,
	y: f32,
	cells: u8,
	slides: bool,
}

// This frame's `Ink::Loose` characters, placed, and the clip they share.
#[derive(Default)]
struct LooseGlyphs {
	glyphs: Vec<((char, bool, bool), f32, f32, GColor, f32)>, // key into `glyph_cache`, x, y, color, and the scale that fits it to its cells
	// Color (COLRv1) glyphs in absolute screen px, drawn through glyphon's color atlas. See coloremoji.rs.
	emoji: Vec<CustomGlyph>,
	clip: Option<(f32, f32)>,
}

/// The hyperlink under the pointer: the URL, and the grid span it occupies so the
/// underline can be drawn (inclusive, absolute grid lines, negative in history).
#[derive(Clone, PartialEq, Eq, Debug)]
pub struct LinkHit {
	pub url: String,
	pub start: Point,
	pub end: Point,
	pub fg: [u8; 3],
}

pub struct Pane {
	pub id: PaneId,
	pub term: TermInstance,
	pub scroll: Scroll,
	pub buffer: Buffer,
	// Scrolled-off strip (see OffStrip): styled rows the app's scroll pushed out
	// of its region, shaped into its own buffer and drawn against the content
	// edge so the slide's gap is always filled exactly. `strip_dirty` scrolls the
	// buffer again on the next build, after a row change or a font rebuild.
	strip: OffStrip,
	strip_dirty: bool,
	// Previous frame's styled cells (captured only in alt-screen smooth-scroll
	// mode): the rows a step pushes off the region are gone from the grid by the
	// time the step is detected, so they have to be captured a frame ahead.
	// `cells_scratch` recycles the row allocations frame to frame.
	last_cells: Vec<Vec<StripCell>>,
	cells_scratch: Vec<Vec<StripCell>>,
	// Recycles the per-row Strings the build's attr-run assembler fills each
	// rebuilt frame, since set_text copies out of them and new ones were waste.
	rows_scratch: Vec<(String, AttrsList)>,

	// `rect` is the text area; `full` is everything the layout gave this pane,
	// which is wider by the minimap column when one is showing.
	pub rect: Rect,
	pub full: Rect,
	pub title: String,
	pub read_only: bool, // accept no PTY input/paste; selection + copy still work

	// --keep-open: hold this pane after its shell exits instead of closing it.
	// `held` is that pane once the shell has gone, showing the exit line and
	// waiting for a key.
	pub keep_open: bool,
	pub held: bool,
	// launch argv (None = default shell); a split inherits this so a new pane
	// runs the same shell as the one it forked off (see design.md). A pane in
	// tmux keeps the shell here, not tmux, so it is named and inherited alike.
	command: Option<Vec<String>>,
	/// `command` is a file `--open` ran. It still names the pane, but a split
	/// or new tab from here starts the default shell rather than run it again.
	pub opened_file: bool,
	/// The tmux session SilkTerm started this pane in, which is the one closing
	/// it may end (tmux.rs).
	pub tmux: Option<crate::tmux::Session>,
	last_draw: PaneDraw,
	// Frames in a row that reused last_draw because the terminal was busy.
	lock_misses: u32,
	// Lines pushed into scrollback since the last build. Sampled per PTY wakeup
	// and again by each build, both against the one baseline. See
	// `note_history` and the growth step in build().
	depth: DepthSampler,
	// On-screen row fingerprints from the last build, used to detect an app's
	// repaint-scroll where the engine recorded none (app-scroll easing). See build().
	last_rows: Vec<u64>,
	// the list the next build's fingerprints go into, last swapped out of `last_rows`
	prints_scratch: Vec<u64>,
	// The same rows by skeleton (`fnv_row_skel`), which still match when a
	// table's columns move over. Only `repaint_shift` reads them.
	last_skel: Vec<u64>,
	// a new size, until the program has drawn for it
	reflowed: Option<Reflow>,
	// Rows of static bottom band (status/input line) that must not slide during the
	// current alt-screen app-scroll ease. Captured when a scroll is detected.
	slide_static: usize,
	// Rows of static top band, a title bar as in nano or muffer, that mustn't
	// slide, the mirror of slide_static. The scrolling region is between the bands.
	slide_static_top: usize,
	// Rows at the bottom a program redrew in place while the output ease chases
	// new lines above them, drawn still (`output_band`). 0 = none.
	out_band: usize,
	// Last detected step's shift in signed lines. It only feeds the SILK_SCROLLDBG
	// trace now, since the strip is placed by app_off alone, but the harness regex
	// reads the field, so it stays.
	slide_sh: f32,
	// Previous frame's alt-screen state. An enter or exit is an instant screen
	// swap rather than a scroll, so it's detected here to cut straight to it.
	last_alt: bool,
	// Set by hard_cut() when this pane comes back from a freeze (hidden tab,
	// minimized window). The next build treats the gap like an alt-screen swap:
	// it rebaselines the scroll detectors, skips the nudge, and jumps at once.
	pending_cut: bool,
	// Fallback glyphs, ones not in the primary mono font, pulled out of `buffer`
	// and drawn one per cell so their font advance can't shift the row.
	// `glyph_cache` has each distinct glyph shaped once, keyed by char, bold, and
	// italic. It lasts across frames and is dropped on a font or size rebuild (see
	// rebuild_buffers).
	glyph_cache: HashMap<(char, bool, bool), FallbackGlyph>,
	loose: [LooseGlyphs; 2], // rows that stay, then rows a slide moves. The emoji in each share a text area, which has one clip
	empty_buf: Buffer,       // for the emoji's text area, which has no text of its own
	// Scrim source with bold stripped (text_scrim_regular_weight): shaped alongside
	// the main buffer only on rebuild frames that contain bold runs.
	// `scrim_debold` says the buffer is valid for the current content.
	scrim_buf: Option<Buffer>,
	scrim_debold: bool,
	// Per-build memo for the minimum-contrast lift (see palette::Readable).
	readable: palette::Readable,
	// Cursor animation: `cursor_x` (visual column) eases toward the target column
	// so the cursor slides with typing; `blink_t` drives a smooth fade-blink while
	// it sits idle. Snaps on a row change so it doesn't slide diagonally on a newline.
	cursor_x: f32,
	cursor_col: f32,
	cursor_row: i32,
	cursor_init: bool,
	blink_t: f32,
	cursor_idle_t: f32, // seconds since the cursor last moved or was poked (pause gating)
	// wall clock behind cursor_idle_t/hold_t: a parked cursor renders no frames,
	// so frame-dt accumulation would freeze the timers across the sleep
	cursor_step_at: Option<std::time::Instant>,
	// When this pane was last worth animating for: input, or a refocus. The long
	// idle stop reads it rather than the cursor's own stillness, since a program
	// nudging the cursor isn't the user being here.
	cursor_active_at: std::time::Instant,
	// when the user last sent input here (keys, paste), and whether the cursor's
	// last move was that input's echo rather than program output, since the 2
	// get different resume delays
	typed_at: Option<std::time::Instant>,
	cursor_by_input: bool,
	cursor_pause: PauseState,
	pub cursor_animating: bool,
	/// parked cursor: when the loop has to wake to resume the cycle, since no
	/// frames are drawn while parked. None while animating, or when parked with
	/// no timed resume.
	pub cursor_wake: Option<std::time::Instant>,
	// Scrollbar fade: `bar_alpha` eases toward 0 or 1, `bar_hold` keeps it up for
	// a moment after the last user scroll. `bar_drag` is where a thumb drag
	// started (Some = dragging).
	bar_alpha: f32,
	bar_hold: f32,
	pub bar_hover: bool,
	pub bar_drag: Option<HandleGrab>,
	pub bar_animating: bool,
	// Minimap column: the rasterized buffer and the image composed from it, plus
	// where a drag of the viewport marker started.
	map: Minimap,
	pub map_drag: Option<HandleGrab>,
	// Where the target sat when a handle drag ended, while the text is still
	// easing up to it. None once both agree. See `handle_lines`.
	handle_drop_at: Option<f32>,
	// Hyperlink hover: the pointer in window px (None = not over this pane), the
	// link it hit, and a request to scan again. The scan needs the grid, so it
	// runs in build() where the term lock is already held. That's on the frame
	// the pointer changed cell, and on any frame that shaped text, since output
	// moves the span out from under a pointer that never moved.
	hover_px: Option<(f32, f32)>,
	link_probe: bool,
	pub link_hover: Option<LinkHit>,
	// false until the first full build, and reset on a buffer rebuild. When the
	// frame only animates the cursor, with no content, scroll, or bell change,
	// build skips the costly text shaping and reuses the cached buffer,
	// backgrounds, and glyphs.
	text_built: bool,
	/// Bumped on every full re-shape, so the renderer can tell "this pane's text
	/// is byte-for-byte the frame before" without inspecting the buffers. Drives
	/// the prepare/scrim skip in app.rs.
	pub shape_rev: u64,
	/// `TermMode` snapshot from the last build, so the keystroke and wheel paths
	/// read it without a lock, at worst a frame stale, rather than taking the term
	/// lock the PTY reader may hold across a whole read cycle.
	pub mode: TermMode,
	/// Is the minimap column showing? A program drawing its own screen can take
	/// it (see `minimap::wanted`), and that changes the text width, so it is
	/// layout state rather than something the draw decides.
	pub map_on: bool,
	/// Keeps `map_on` from flapping while a program toggles what it asks for.
	pub map_hold: minimap::Hold,
	/// The screen modes `sync_minimap` last saw, so a change asks again what runs.
	pub map_modes: TermMode,
	/// This pane's PTY produced output since the last successful build. Set by
	/// the Wakeup(id) event, and cleared in `build()` once the term lock is taken.
	/// A frame with a busy term keeps it, so the rebuild tries again next frame.
	/// It limits shaping to panes that changed, so one busy pane doesn't force its
	/// idle siblings through `set_rich_text` every frame.
	pub content_dirty: bool,

	// Auto-copy triggers, separate and session-only. A new pane takes both from
	// the pane it split off (see `split_at`), and a new tab or window starts with
	// both off. Only the focused pane of the active tab in the focused window
	// copies, and the flags stay set otherwise (see the copy gating in app.rs).
	// `copy_output` drives the command output capture (see `arm_capture` and
	// `poll_capture`). Enter at the shell prompt arms it and records `cmd_start`,
	// the line after the prompt, and when the terminal settles back at the prompt
	// the lines since are copied. `last_output` is refreshed on every Wakeup so
	// the settle timer measures real idle, for instant commands such as ls and
	// long ones alike.
	pub copy_select: bool,
	pub copy_output: bool,
	capture_armed: bool,
	// floor under the next poll, pushed out by a poll that found the shell busy
	capture_retry_at: std::time::Instant,
	cmd_start: usize,
	// Fingerprint of the arm-time prompt row. cmd_start is "history + row", an
	// index whose origin moves once scrollback is at cap (each pushed line evicts
	// the oldest), so capture re-finds the prompt row by content instead and only
	// falls back to cmd_start when it can't (evicted, or redrawn on Enter).
	cmd_anchor: Option<u64>,
	// Multi-line prompt learning: the rows a prompt paints above its input line
	// keep their structure before every command, while output above the prompt
	// changes run to run. Skeleton fingerprints (fnv_row_skel) so dynamic prompt
	// content still matches. `prompt_above` stores the last arm's above-cursor
	// fingerprints; the contiguous match against the current arm's becomes
	// `prompt_block`, and capture strips the same rows off the resumed prompt
	// (see prompt_strip).
	prompt_above: Vec<u64>,
	prompt_block: Vec<u64>,
	last_output: std::time::Instant,
}

// The terminal and the text buffers are far too big to print.
impl std::fmt::Debug for Pane {
	fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
		f.debug_struct("Pane").field("id", &self.id).field("rect", &self.rect).finish_non_exhaustive()
	}
}

impl Pane {
	/// Where a split, new tab, or new window made from this pane starts. A pane
	/// in tmux asks tmux, since the client it runs stays where it started.
	pub fn inherit_cwd(&self) -> Option<std::path::PathBuf> {
		self.tmux.as_ref().and_then(crate::tmux::current_path).or_else(|| self.term.cwd())
	}

	/// `SILK_MEMDBG`: the grid's cells (screen plus scrollback, both screens) and
	/// the minimap's cache. The grid figure leaves out per-row headers and the
	/// rows the engine allocates ahead of use, up to a thousand.
	pub fn memdbg_line(&self) -> String {
		let (hist, screen, cols) = {
			let term = self.term.term.lock();
			let grid = term.grid();
			(grid.history_size(), grid.screen_lines(), grid.columns())
		};
		let cell = std::mem::size_of::<Cell>();
		let grid_bytes = (hist + 2 * screen) * cols * cell;
		format!("pane {}: {hist} history lines x {cols} cols, cells {:.1} MiB at {cell} B; minimap {:.1} MiB; fallback glyphs {}", self.id, crate::memdbg::mib(grid_bytes), crate::memdbg::mib(self.map.heap_bytes()), self.glyph_cache.len())
	}

	/// The program this pane was started with, so a title naming it can be known.
	pub fn launched(&self) -> Option<&str> {
		self.command.as_deref()?.first().map(String::as_str)
	}

	fn passed_on(&self) -> Option<Vec<String>> {
		passed_on(self.command.as_deref(), self.opened_file)
	}

	pub fn build(
		&mut self,
		ctx: &mut TextCtx,
		dt: f32,
		bell: f32,
		force_rebuild: bool,
		map_rebuild: bool, // the minimap may show the change (a moved selection or hover doesn't)
		active: bool,      // the focused pane of the focused window (cursor animates only there)
	) {
		// The result goes in self.last_draw, read through draw(), since returning
		// it by value cloned the whole bg quad Vec per pane per frame.
		let cell_w = ctx.cell_w;
		let cell_h = ctx.cell_h;
		let margin = ctx.margin;
		let content_x = self.rect.x + margin;
		let lines = self.term.lines;
		let settings = config::settings(); // snapshot once, not per cell

		// Don't block the render thread while the PTY reader is mid-burst. It holds
		// the terminal across a whole read cycle, so reuse the last built frame and
		// come back next frame. An unfair try can lose that race forever, since the
		// reader takes the lock again the moment it lets go, so after
		// LOCK_WAIT_AFTER misses take the fair lock instead. That queues on the
		// lease, so this frame goes in at the end of the current read cycle and the
		// reader's next cycle waits behind it. It caps the run of stale frames,
		// which a heavy `cat` stretched to seconds, at the cost of blocking for one
		// cycle, measured under 5ms. See the speed design doc.
		let Some(mut guard) = lock_for_frame(&self.term.term, &mut self.lock_misses) else {
			return;
		};
		self.mode = *guard.mode();
		self.content_dirty = false;

		// Alt-screen enter and exit are an instant full-screen swap rather than a
		// scroll, so the scroll probes below cut straight to it. On enter the
		// app-scroll probe would match blank rows between the old and new screens,
		// and nano jiggled in on launch. On exit the history_size jump, since the
		// alt grid has no scrollback, would fire an output ease that scrolled the
		// restored screen back in. `gesture_active`, an alt-scroll slide already
		// easing, freezes the band sizes across a continuous scroll. The output
		// ease needs no cut here, since set_max(0) below stops it (see
		// Scroll::set_max for the wobble that came from letting it run on).
		let alt = self.mode.contains(TermMode::ALT_SCREEN);
		// a freeze catch-up (pending_cut) works the same as the screen swap:
		// the grid moved arbitrarily far while nothing was built, so every
		// detector must rebaseline and nothing may ease
		let cut = alt != self.last_alt || std::mem::take(&mut self.pending_cut);
		self.last_alt = alt;
		let gesture_active = self.scroll.app_offset() != 0.0;

		let cols = self.term.cols;
		let history = guard.grid().history_size();

		// Output easing: nudge the smooth offset when the view moved while
		// following the bottom. Until the scrollback is full, its growth is the
		// count of lines advanced, and an in-place status line with no newline
		// doesn't grow it, so it doesn't bounce. Once the scrollback fills,
		// history_size stays flat as old lines drop off the top, so growth reads 0
		// while the screen still scrolls, and the engine's own count (`scrolled`,
		// below) takes over.
		// The depth is sampled per PTY wakeup (`note_history`) and again here,
		// against one baseline, so whichever gets to the grid first banks the
		// growth. A baseline of its own here counted a line twice whenever the
		// build won that race, and a steady progress line such as rar's percent
		// showed as the view hopping down a line and easing back up. A screen
		// swap's depth swing is banked the same way and dropped by `!cut` below.
		let grew = self.depth.take(history);
		let cleared = self.depth.take_cleared();
		self.scroll.set_max(history as f32);
		// What the engine recorded scrolling since the last build: the region that
		// moved, by how much, and the rows that left it. Exact and uncapped, so the
		// alt screen (no scrollback to measure) eases off it, and so does a scroll
		// region on either screen. Read here, cleared below whichever way this
		// frame goes.
		let (region, scrolled, pushed, since_clear) = {
			let ledger = guard.scroll_ledger();
			let clamp = |line: Line| (line.0.max(0) as usize).min(lines);
			let r = ledger.region();
			(clamp(r.start)..clamp(r.end), ledger.lines(), ledger.pushed(), ledger.since_clear())
		};
		if cut {
			// cut straight to the screen swap or freeze catch-up: drop any in-flight
			// slide and rebaseline the row fingerprints and the styled snapshot to
			// the new screen, so the app-scroll probe can't diff across the gap.
			end_slide(&mut self.scroll, &mut self.strip);
			let mut rows = std::mem::take(&mut self.prints_scratch);
			if settings.smooth_apps() {
				let mut cur_cells = std::mem::take(&mut self.cells_scratch);
				snapshot_rows_into(guard.grid(), lines, cols, Some((guard.colors(), &settings, &mut cur_cells, &mut self.readable)), &mut rows);
				self.cells_scratch = std::mem::replace(&mut self.last_cells, cur_cells);
			} else {
				snapshot_rows_into(guard.grid(), lines, cols, None, &mut rows);
			}
			redrawn_for_size(&mut self.reflowed, &rows, std::time::Instant::now());
			self.prints_scratch = std::mem::replace(&mut self.last_rows, rows);
			skel_rows(guard.grid(), lines, cols, &mut self.last_skel);
		}
		let whole_screen = region == (0..lines);
		let blank = fnv_row(std::iter::repeat_n(' ', cols));
		let output = Output { grew, pushed, since_clear, was_blank: self.last_rows.iter().all(|&row| row == blank) };
		let (follow, advanced, was_chasing) = ease_output(
			&mut self.scroll,
			alt,
			cut,
			output,
			lines,
			|k| {
				// a scrollback clear took the rows that would show the old screen moved
				let shift = repaint_shift(guard.grid(), &self.last_rows, &self.last_skel, k, cols, blank);
				shift.filter(|_| !cleared)
			},
			|k| blank_went_up(guard.grid(), k, cols, blank),
		);
		if cut || alt || !self.scroll.chasing_output() {
			self.out_band = 0;
		}

		// Minimap: fold this build's grid into the column's cache. Switched off it
		// is one bool, and the cache is freed at relayout. A pure cursor frame
		// changes nothing it shows, so it is skipped there, and so is a frame
		// for a moved selection: a drag draws one every frame, and once the
		// throttle's gap was up each one composed the map again.
		if settings.minimap && (map_rebuild || !self.text_built || advanced > 0 || self.map.pending()) {
			// Where the map has to stop: the output ease is leaving the text this
			// far above the newest line. `Scroll` owns the rule, because a user
			// gesture aimed at the bottom reads exactly like a lag from out here
			// (F150/F153).
			let lag = self.scroll.unshown_lines().round() as usize;
			if let Some(g) = minimap::geom(self.full, margin, ctx.scale, &settings, history + lines, self.map.shown_lines(history, lines), lines, self.scroll.visual_lines(), alt, self.map_on) {
				self.map.update(guard.grid(), guard.colors(), &settings, g.preview.w.round() as usize, g.preview.h.round() as usize, ctx.scale, lines, cols, advanced, lag, self.scroll.unshown_draining(), cut, std::time::Instant::now());
			}
		}

		// App-scroll easing: a full-screen app scrolls a region of its screen in
		// place, with no scrollback behind it. The engine's record says what moved
		// (`ledger_step`). The region sets the bands, the rows that left it fill
		// the gap as the strip, and the slide offset grows by the count so the
		// frame eases into place. Where the engine recorded nothing, such as an app
		// that repaints its lines or ConPTY sending a TUI's region scroll as a
		// repaint, a clean vertical shift is inferred from the row fingerprints
		// (`scroll_shift_signed`, up to APP_SCROLL_MAX rows). Skipped on frames
		// that only animate the cursor, since a shift needs changed content and
		// that forces a full build. The snapshot is refreshed on every content
		// frame, grew > 0 included, or the next repaint diffed across the eased
		// scroll and slid it again, once per output line. See the smooth scrolling
		// design doc, "Full-screen programs".
		let mut shift_dbg = 0i32;
		let step = ledger_step(alt, follow, advanced, whole_screen, scrolled);
		let chunk = step.map(|_| strip_rows(guard.scroll_ledger().rows(), cols, guard.colors(), &settings, &mut self.readable));
		// A clear inside tmux shows at once, like one outside it, and takes the
		// Enter that ran it with it.
		let wiped = self.scroll.app_offset().abs() < WIPE_MAX_SLIDE && step.is_some_and(|step| region_wiped(step, &region, |i| row_print(&guard.grid()[Line(i as i32)], cols) != blank));
		if wiped {
			// the rows above the clear are gone, so no later slide may show them
			end_slide(&mut self.scroll, &mut self.strip);
		}
		let step = step.filter(|&step| {
			let chunk = chunk.as_deref().unwrap_or_default();
			let room = !SLIDE_DOWN_INTO_ROOM && ledger_makes_room(step, &region, lines, &self.last_cells, chunk);
			if room {
				// still traced, so the harness can tell a pop from no scroll at all
				shift_dbg = step;
			}
			let arrived = |from: usize, to: usize| self.last_rows.len() == lines && row_print(&guard.grid()[Line(to as i32)], cols) == self.last_rows[from];
			// A relayout drops the snapshot until the next build takes one. A
			// region scroll on the normal screen that nothing can check against is
			// most likely a shell redrawing its prompt for the new width, so it
			// shows in place. The alt screen still slides on the record alone.
			let unknown = !alt && self.last_cells.len() != lines;
			!unknown && !wiped && slide_is_visible(step, &region, &self.last_cells, chunk, arrived) && !room
		});
		// The fingerprints also feed the output band, which belongs to the output
		// ease and so works with app easing off. The styled cells stay app-only.
		let apps = settings.smooth_apps();
		let mut in_flight = gesture_active;
		if (apps || (settings.scroll_smooth && !alt)) && !cut && (force_rebuild || !self.text_built) {
			let mut cur_cells = std::mem::take(&mut self.cells_scratch);
			let mut rows = std::mem::take(&mut self.prints_scratch);
			snapshot_rows_into(guard.grid(), lines, cols, apps.then_some((guard.colors(), &settings, &mut cur_cells, &mut self.readable)), &mut rows);
			let moved = what_moved(&mut self.reflowed, &rows, std::time::Instant::now(), step, fingerprint_frame(alt, follow, grew, scrolled));
			if let (true, Moved::Recorded(step)) = (apps, moved) {
				shift_dbg = step;
				in_flight = true;
				let mut held = (self.slide_static_top, self.slide_static);
				let fresh = !gesture_active || self.strip.region != (region.start, region.end);
				let pinned = StepRows { cur: &rows, last: &self.last_rows, cells: &cur_cells, was: &self.last_cells }.hold_recorded(&mut held, &region, step, fresh, gesture_active, blank);
				(self.slide_static_top, self.slide_static) = held;
				self.slide_sh = step as f32;
				// The recorded rows have the overlay's old row, which would draw it a
				// second time in the reveal, so a held edge takes last frame's cells.
				let chunk = match pinned {
					None => chunk.unwrap_or_default(),
					Some(range) => take_rows(&mut self.last_cells, &cur_cells, range, step, held),
				};
				if !chunk.is_empty() {
					self.strip.push_step(step.signum() as i8, (region.start, region.end), chunk);
					self.strip_dirty = true;
				}
				// the offset may not open a gap the strip can't fill
				let cover = self.strip.len() as f32;
				let region_rows = (region.end - region.start) as f32;
				self.scroll.app_scroll(step as f32, cover, region_rows);
			} else if let (true, Moved::Unrecorded) = (apps, moved) {
				let step_rows = StepRows { cur: &rows, last: &self.last_rows, cells: &cur_cells, was: &self.last_cells };
				let seen = step_rows.shift(gesture_active.then_some(self.strip.region));
				shift_dbg = seen;
				let shift = if SLIDE_DOWN_INTO_ROOM || !shift_makes_room(&rows, &self.last_rows, seen, blank) { seen } else { 0 };
				let mut held = (self.slide_static_top, self.slide_static);
				if shift != 0 {
					let (edges, range) = step_rows.hold_inferred(&mut held, gesture_active.then_some(self.strip.region), shift);
					(self.slide_static_top, self.slide_static) = held;
					if SLIDE_TOP_BAND_APPS || self.slide_static_top == 0 {
						// Add to the visual offset so the current content stays continuous
						// across overlapping steps. screen row = grid_row + app_off, and the
						// grid already moved by shift, so app_off grows by shift to hold a
						// line still for that instant. The strip grows by the rows the step
						// pushed off the region, from last frame's snapshot, so the gap the
						// offset opens is always filled. A stale or resized snapshot skips
						// the fill for that one step.
						self.slide_sh = shift as f32;
						let chunk = take_rows(&mut self.last_cells, &cur_cells, range, shift, held);
						if !chunk.is_empty() {
							self.strip.push_step(shift.signum() as i8, edges, chunk);
							self.strip_dirty = true;
						}
						let cover = self.strip.len() as f32;
						self.scroll.app_scroll(shift as f32, cover, lines as f32);
					}
				} else if seen == 0 && gesture_active {
					let range = step_rows.hold_still(&mut held, self.strip.region, self.strip.dir, self.scroll.app_offset());
					(self.slide_static_top, self.slide_static) = held;
					let chunk = take_rows(&mut self.last_cells, &cur_cells, range, 0, held);
					if !chunk.is_empty() {
						self.strip.push_step(self.strip.dir, self.strip.region, chunk);
						self.strip_dirty = true;
					}
				}
			}
			if advanced > 0 && follow && !alt && settings.scroll_smooth {
				// rows outside a recorded scroll region stayed put by definition
				let hint = if scrolled > 0 && region.start == 0 && region.end < lines { lines - region.end } else { 0 };
				let measured = output_band(&rows, &self.last_rows, advanced, hint, blank);
				self.out_band = adopt_band(self.out_band, measured, was_chasing);
			}
			self.prints_scratch = std::mem::replace(&mut self.last_rows, rows);
			skel_rows(guard.grid(), lines, cols, &mut self.last_skel);
			if apps {
				self.cells_scratch = std::mem::replace(&mut self.last_cells, cur_cells);
			} else {
				self.cells_scratch = cur_cells;
			}
		}
		// While a slide is in flight the ledger keeps its region and direction, so a scroll of an overlapping region next frame continues from it rather than starting the strip over (nano's odd status-row step). A scroll that didn't slide leaves nothing to continue, and its region would only narrow the next one's.
		if !cut && !wiped && in_flight {
			guard.scroll_ledger_mut().drain();
		} else {
			guard.scroll_ledger_mut().clear();
		}

		// snap the integer grid offset to the floor of the smooth position
		let desired = self.scroll.desired_offset().min(history);
		let current = guard.grid().display_offset();
		let delta = desired as i32 - current as i32;
		if delta != 0 {
			guard.scroll_display(GridScroll::Delta(delta));
		}

		let frac = self.scroll.frac();
		// alt-screen slide rides on top of the fractional scrollback offset (which
		// is 0 on the alt screen); + shifts content down, revealing bg at the top.
		let app_off = self.scroll.app_offset();
		let voff = frac + app_off;
		// an app slide keeps its own bands and wins over the output band
		let ob = if app_off == 0.0 { self.out_band.min(lines / 2) } else { 0 };
		// Dev trace for the alt-screen slide (SILK_SCROLLDBG). Off, it's one cached
		// bool per frame. The per-frame (sh, app_off, slide_sh, st, sb) sequence
		// shows whether the slide eases smoothly, with app_off monotonic and no
		// bounce. `rgn` and `strip` show what a cut-short slide looks like: a region
		// that differs from the strip's throws the strip away, and the offset is
		// then capped to what one step can fill.
		if scroll_dbg() && ((settings.smooth_apps() && (alt || app_off != 0.0 || shift_dbg != 0)) || (!alt && frac > 0.0)) {
			let frame = DBG_FRAME.fetch_add(1, Ordering::Relaxed);
			eprintln!("SCROLLDBG f={frame} pane={} sh={shift_dbg} app_off={app_off:.4} slide_sh={:.4} st={} sb={} frac={frac:.4} alt={} ob={ob} rgn={}..{} strip={}", self.id, self.slide_sh, self.slide_static_top, self.slide_static, alt as u8, region.start, region.end, self.strip.len());
		}
		// Region-aware slide: only the middle scroll region shifts by voff; a static
		// bottom band (status/input line) and a static top band (title bar) keep their
		// fractional-only position. `split_row` is the first row of the bottom band;
		// `top_split_row` is the first row of the scroll region (just below the title).
		// No bands (or no active slide) => whole pane at voff.
		let static_rows = if app_off == 0.0 { ob } else { self.slide_static.min(lines) };
		let static_top = if app_off == 0.0 { 0 } else { self.slide_static_top.min(lines.saturating_sub(static_rows)) };
		let split_row = (lines - static_rows) as i32;
		let top_split_row = static_top as i32;
		// An app slide redraws its bands at the fractional offset. The output band
		// is the live bottom of the grid, which is where it already belongs.
		let band_off = if app_off == 0.0 { 0.0 } else { frac };
		let voff_of = |screen_row: i32| {
			if (static_top > 0 && screen_row < top_split_row) || (static_rows > 0 && screen_row >= split_row) { band_off } else { voff }
		};
		let display_offset = desired as i32;
		let hist = history as i32;
		// fractional scroll shifts content down by frac of a cell, so an extra row
		// is drawn above (screen row -1) to fill the gap.
		let y_of = |screen_row: i32| self.rect.y + margin + (screen_row as f32 + voff_of(screen_row)) * cell_h;
		// The scroll-region draw origin is always the shifted position, independent of
		// the bands (which are redrawn unshifted at band_top); grid elements use y_of.
		let top = self.rect.y + margin + (-1.0 + voff) * cell_h;
		// Slide geometry (only while app_off is easing). The current frame draws at
		// `top` (scroll region, clipped to [top_split_y, split_y]). The scrolled-off
		// strip fills the gap the shift opens, above the content when sliding down
		// (app_off > 0) and below it when sliding up. The strip is fixed to the
		// content edge and moves with the same eased offset, so its last row ends
		// exactly at the region's first row on an up-scroll, and its first row
		// starts one past the region's last on a down-scroll.
		let slide = if app_off == 0.0 && ob == 0 {
			None
		} else if app_off == 0.0 {
			// The output band: no strip, and the eased text keeps the overscan row
			// that fills the top, so only the band's own edge clips it.
			let split_y = self.rect.y + margin + split_row as f32 * cell_h;
			Some(Slide { strip_top: 0.0, strip_rows: 0..0, strip_text_top: 0.0, top_split_y: f32::MIN, split_y, region_clip_t: f32::MIN, region_clip_b: split_y, band_top: self.rect.y + margin - cell_h, has_band: true, has_top_band: false })
		} else {
			// split_y bounds the scroll region below; top_split_y bounds it above (a
			// static top band sits above it; f32::MIN = no band, so the clip is open).
			let split_y = if static_rows > 0 { self.rect.y + margin + (split_row as f32 + frac) * cell_h } else { self.rect.y + self.rect.h };
			let top_split_y = if static_top > 0 { self.rect.y + margin + (top_split_row as f32 + frac) * cell_h } else { f32::MIN };
			let band_top = self.rect.y + margin + (-1.0 + frac) * cell_h;
			let strip_top = if app_off > 0.0 { self.rect.y + margin + (top_split_row as f32 + voff - self.strip.len() as f32) * cell_h } else { self.rect.y + margin + (split_row as f32 + voff) * cell_h };
			// content extent = first/one-past-last region row at the shifted position
			let content_top_y = self.rect.y + margin + (top_split_row as f32 + voff) * cell_h;
			let content_bot_y = self.rect.y + margin + (split_row as f32 + voff) * cell_h;
			let (region_clip_t, region_clip_b) = weld_region_clip(top_split_y, split_y, content_top_y, content_bot_y);
			let strip_rows = self.strip.visible(app_off);
			let strip_text_top = strip_top + strip_rows.start as f32 * cell_h;
			Some(Slide { strip_top, strip_rows, strip_text_top, top_split_y, split_y, region_clip_t, region_clip_b, band_top, has_band: static_rows > 0, has_top_band: static_top > 0 })
		};
		// Region rows shift by voff, and quads and loose glyphs only have the pane's own clip, so each is clipped by its row. That keeps a moving row out of the title and status bands.
		let clips = RowClips::new(slide.as_ref(), (top_split_row, split_row), self.rect, margin, app_off != 0.0);
		// Hyperlink under the pointer. The scan wants the grid, which is locked
		// right here, so it runs on the frame the pointer changed cell and on every
		// frame that shapes text, since output slides the span out from under a
		// pointer that never moved. A missed lock leaves the probe pending.
		if self.link_probe || force_rebuild || !self.text_built {
			self.link_probe = false;
			let hit = if settings.hyperlinks { self.hover_px.and_then(|(px, py)| link_at(guard.grid(), guard.colors(), &settings, self.rect, px, py, (cell_w, cell_h, margin), (cols, lines), display_offset)) } else { None };
			if hit != self.link_hover {
				self.link_hover = hit;
			}
		}
		// Underline quads, rebuilt every frame: they ride the eased scroll offset
		// through y_of, so a cached set would lag the text it belongs to.
		let mut link_rects = Vec::new();
		if let Some(link) = &self.link_hover {
			// where a text underline goes, so one under a link isn't doubled
			let (thick, drop) = underline_metrics(cell_h);
			let color = config::srgb_f32(link.fg);
			for grid_line in link.start.line.0..=link.end.line.0 {
				let screen_row = if ob > 0 && grid_line >= split_row { grid_line } else { grid_line + display_offset };
				// a scrolled-view line that sits under the band is hidden by it
				if screen_row < 0 || screen_row >= lines as i32 || (ob > 0 && grid_line < split_row && screen_row >= split_row) {
					continue;
				}
				let first_col = if grid_line == link.start.line.0 { link.start.column.0 } else { 0 };
				let last_col = if grid_line == link.end.line.0 { link.end.column.0 } else { cols.saturating_sub(1) };
				if last_col < first_col {
					continue;
				}
				let mut line = RectInstance { pos: [content_x + first_col as f32 * cell_w, y_of(screen_row) + drop], size: [(last_col - first_col + 1) as f32 * cell_w, thick], color, ..Default::default() };
				if clip_quad(&mut line, clips.of(screen_row)) {
					link_rects.push(line);
				}
			}
		}

		// Cursor position/shape as plain values (no lasting borrow of the lock), so the fast path below can drop the term lock immediately.
		let (cursor_pt, cursor_wide) = cursor_cells(guard.grid(), guard.grid().cursor.point);
		let cursor_shape = if self.held {
			CursorShape::Hidden // nothing is reading; a blinking cursor would lie
		} else {
			shown_cursor_shape(*guard.mode(), guard.cursor_style().shape)
		};
		// Alt-screen apps own their cursor shape; on the primary screen it's the
		// configured geometry (or the app's DECSCUSR). See cursor_geometry.
		let cursor_geom = cursor_geometry(cursor_shape, guard.mode().contains(TermMode::ALT_SCREEN), &settings);
		let following = desired == 0;

		// Fast path: a frame that only animates the cursor, with no content,
		// scroll, or bell change. Reuse the cached buffer, glyphs, and backgrounds
		// from the last full build and work out only the cursor. That skips
		// set_rich_text and shaping, so a blinking cursor doesn't shape text every
		// frame.
		//
		// `delta` has to be 0 for that to hold. The caller sets `force_rebuild`
		// from `scroll.animating()`, which is already false on the frame an ease
		// ends, and if that last step crossed a line the grid moved under a buffer
		// that wasn't shaped again, so text drew a row off its own backgrounds.
		if !force_rebuild && self.text_built && delta == 0 {
			drop(guard);
			let cursor = self.cursor_quad((cursor_pt, cursor_wide), cursor_shape, cursor_geom, display_offset, lines, following, content_x, cell_w, cell_h, margin, voff, dt, &settings, active);
			// the fast path only animates the cursor and is never taken while a
			// slide eases, since that forces a rebuild, so there's never a slide here
			self.last_draw.top = top;
			self.last_draw.cursor = cursor;
			self.last_draw.links = link_rects;
			self.last_draw.slide = None;
			return;
		}
		self.text_built = true;
		self.shape_rev = self.shape_rev.wrapping_add(1);

		let colors = guard.colors();
		let sel_range = guard.selection.as_ref().and_then(|s| s.to_range(&*guard));
		let grid = guard.grid();

		// last frame's list, emptied, so a rebuild doesn't grow one from nothing
		let mut bg = std::mem::take(&mut self.last_draw.bg);
		bg.clear();
		let mut rules = std::mem::take(&mut self.last_draw.rules);
		rules.clear();
		let (mut unders, mut strikes) = (Vec::new(), Vec::new());
		let mut loose_cells: Vec<LooseCell> = Vec::new();
		let default_attrs = mono_attrs();

		// Build attr-runs, but keep them grouped by row (viewport + 1 overscan row)
		// rather than as one newline-joined blob. Handing cosmic-text the rows one
		// at a time lets it compare each against what that line already has and
		// shape again only the ones that changed, since a keystroke touches one
		// row rather than a screenful. See the buffer update after this loop.
		let mut rows_out = std::mem::take(&mut self.rows_scratch);
		rows_out.reserve(lines + 1);
		let mut rows_used = 0usize;
		let mut line_text = String::new();
		let mut line_attrs = AttrsList::new(&default_attrs);
		let mut run = String::new();
		let mut run_color = settings.fg;
		let mut run_bold = false;
		let mut run_italic = false;
		let mut saw_bold = false;
		// hoisted: mono_attrs() takes an RwLock read, too hot per attribute run
		let bold_weight = crate::text::mono_bold_weight();

		macro_rules! flush_run {
			() => {
				if !run.is_empty() {
					let mut attrs = default_attrs.clone();
					attrs.color_opt = Some(GColor::rgb(run_color[0], run_color[1], run_color[2]));
					if run_bold {
						attrs.weight = bold_weight;
					}
					if run_italic {
						attrs.style = Style::Italic;
					}
					let start = line_text.len();
					line_text.push_str(&run);
					run.clear();
					// same rule cosmic-text uses: a run matching the defaults needs no span
					if attrs != default_attrs {
						line_attrs.add_span(start..line_text.len(), &attrs);
					}
				}
			};
		}
		// End the current row and start a fresh one. Run state (color, bold, italic)
		// stays on purpose: `run` is empty here, so an unchanged attribute
		// at the start of the next row keeps appending. Rows go in recycled
		// scratch slots so their String capacity survives across frames.
		macro_rules! flush_row {
			() => {
				flush_run!();
				let attrs = std::mem::replace(&mut line_attrs, AttrsList::new(&default_attrs));
				if rows_used < rows_out.len() {
					let slot = &mut rows_out[rows_used];
					std::mem::swap(&mut slot.0, &mut line_text);
					slot.1 = attrs;
					line_text.clear(); // recycled slot String, capacity kept
				} else {
					rows_out.push((std::mem::take(&mut line_text), attrs));
				}
				rows_used += 1;
			};
		}

		// the terminal's own background, which a cell left at it doesn't repaint
		let paper = settings.bg;
		for screen_row in -1..(lines as i32) {
			let grid_line = band_row_line(screen_row, display_offset, split_row, ob);
			// off the top/bottom of real content: blank row (still emitted, so the
			// row count always matches the buffer's line count). The overscan row is blank too when the strip is over it.
			if grid_line < -hist || grid_line > (lines as i32 - 1) || (screen_row < 0 && strip_over_overscan(app_off, static_top)) {
				flush_row!();
				continue;
			}
			let row = &grid[Line(grid_line)];
			let y = y_of(screen_row);
			for column in 0..cols {
				let cell = &row[Column(column)];
				let flags = cell.flags;
				let w = cells_of(row, column);
				if w == 0 {
					continue;
				}
				let mut fg = palette::resolve(cell.fg, colors, &settings);
				let mut cell_bg = palette::resolve(cell.bg, colors, &settings);
				if flags.contains(Flags::INVERSE) {
					std::mem::swap(&mut fg, &mut cell_bg);
				}
				if flags.contains(Flags::HIDDEN) {
					fg = cell_bg;
				}
				if flags.contains(Flags::DIM) {
					fg = [fg[0] / 2 + fg[0] / 4, fg[1] / 2 + fg[1] / 4, fg[2] / 2 + fg[2] / 4];
				}
				let selected = is_selected(sel_range.as_ref(), Point::new(Line(grid_line), Column(column)), w);
				// What is painted behind the glyph, which is the selection quad
				// where there is one. The bell flash rides on top of the result, so
				// a flash can brighten but never undoes the lift.
				let behind = if selected { config::SELECTION_BG } else { cell_bg };
				fg = ink_color(cell.c, fg, behind, &settings, &mut self.readable);
				let mut cell_lines = cell_rules(cell, fg, behind, colors, &settings, &mut self.readable);
				if bell > 0.0 {
					fg = bell_brighten(fg, bell); // visual-bell flash
					if let Some((_, color)) = &mut cell_lines.under {
						*color = bell_brighten(*color, bell);
					}
					cell_lines.strike = cell_lines.strike.map(|_| fg);
				}

				let bg_color = if selected {
					Some(config::SELECTION_BG)
				} else if cell_bg != paper {
					Some(cell_bg)
				} else {
					None
				};
				if let Some(col) = bg_color {
					push_back(col, [content_x + column as f32 * cell_w, y], w, (cell_w, cell_h), clips.of(screen_row), &mut bg);
				}

				// reverse-video (dark-on-light) text renders visually thinner than the
				// same weight light-on-dark. Embolden it so inverse chrome, such as nano's
				// and vim's title and status bars, reads as strongly as normal text.
				let bold = flags.contains(Flags::BOLD) || (settings.embolden_inverse && flags.contains(Flags::INVERSE));
				let italic = flags.contains(Flags::ITALIC);
				saw_bold |= bold;
				push_cell_rules(cell_lines, (&mut unders, &mut strikes), screen_row, y, column, usize::from(w));
				match ink_of(ctx, cell.c, w) {
					Ink::Row => {
						if (fg, bold, italic) != (run_color, run_bold, run_italic) {
							flush_run!();
							run_color = fg;
							run_bold = bold;
							run_italic = italic;
						}
						run.push(render_char(cell.c));
					}
					Ink::Quads => {
						cellshapes::push(cell.c, config::srgb_f32(fg), [content_x + column as f32 * cell_w, y], [cell_w, cell_h], clips.of(screen_row), &mut bg);
						run.push(' ');
					}
					Ink::Loose => {
						run.extend(std::iter::repeat_n(' ', usize::from(w)));
						loose_cells.push(LooseCell { c: cell.c, fg, bold, italic, col: column, y, cells: w, slides: clips.of(screen_row).is_some() });
					}
				}
			}
			flush_row!();
		}
		rows_out.truncate(rows_used); // drop stale slots from a taller prior frame
		for span in unders.iter().chain(&strikes) {
			span_quads(span, content_x, (cell_w, cell_h), clips.of(span.row), &mut rules);
		}

		drop(guard);
		let mut cursor = self.cursor_quad((cursor_pt, cursor_wide), cursor_shape, cursor_geom, display_offset, lines, following, content_x, cell_w, cell_h, margin, voff_of(cursor_pt.line.0 + display_offset), dt, &settings, active);
		// the cursor moves with the sliding region too, so clamp it like the
		// background rects, only when it's a region row, since nano parks it in
		// the status band on ^W
		if let Some(quad) = &mut cursor {
			clip_quad(quad, clips.of(cursor_pt.line.0 + display_offset));
		}
		// Update the buffer a line at a time rather than through set_rich_text,
		// which rebuilds every line and drops its cached shaping, so a single
		// changed cell shaped the whole screen again. Per-line assignment compares
		// text and attributes first and only invalidates lines that differ, and
		// shape_until_scroll shapes only those. Shaping is the costly half of a
		// frame.
		// Advanced rather than Basic, so missing glyphs fall back to other fonts
		// (CJK, emoji, math, RTL) instead of drawing tofu. cosmic-text 0.18.2's
		// fallback loop is bounded and keeps monospace alignment. Earlier 0.18
		// releases could hang here.
		//
		// Scrim source with one weight: bold ink is wider, so its halo looks
		// heavier than its neighbors'. With text_scrim_regular_weight on and bold
		// on screen, a second buffer with bold stripped is shaped for the scrim
		// pass, and the crisp text on top keeps its real weight. It costs a second
		// shape only on rebuild frames with bold. Per-cell fallback glyphs keep
		// their weight, since they're rare. ctx.debold_safe guards a font, such as
		// the Windows default faces, whose bold advance differs from cell_w, where
		// the de-bolded buffer drifts from the display buffer along the line. This
		// runs first because it reads the rows the display buffer then takes.
		self.scrim_debold = settings.text_scrim && settings.text_scrim_radius > 0.0 && settings.text_scrim_regular_weight && ctx.debold_safe && saw_bold;
		if self.scrim_debold {
			let (buf_w, buf_h) = self.buffer.size();
			let scrim_buffer = self.scrim_buf.get_or_insert_with(|| {
				let mut buf = Buffer::new(&mut ctx.font_system, ctx.metrics);
				buf.set_wrap(&mut ctx.font_system, glyphon::Wrap::None);
				buf.set_monospace_width(&mut ctx.font_system, Some(cell_w));
				buf
			});
			scrim_buffer.set_metrics(&mut ctx.font_system, ctx.metrics);
			scrim_buffer.set_size(&mut ctx.font_system, buf_w, buf_h);
			// borrow the row text; only the attrs differ (bold stripped)
			set_buffer_rows(scrim_buffer, rows_out.iter().map(|(text, attrs)| (text.as_str(), debold_attrs(attrs, default_attrs.weight))));
			scrim_buffer.shape_until_scroll(&mut ctx.font_system, false);
		}
		set_buffer_rows(&mut self.buffer, rows_out.iter_mut().map(|(text, attrs)| (text.as_str(), std::mem::replace(attrs, AttrsList::new(&default_attrs)))));
		self.buffer.shape_until_scroll(&mut ctx.font_system, false);
		self.rows_scratch = rows_out; // keep the row Strings for the next frame

		// Move the scrolled-off strip to the rows on screen when they changed: new
		// rows pushed, or the ease moved the window (see OffStrip::visible). Only
		// rows new to the window are shaped.
		if let Some(sl) = &slide
			&& !sl.strip_rows.is_empty()
			&& (self.strip_dirty || self.strip.shaped != sl.strip_rows)
		{
			self.strip_dirty = false;
			self.strip.shape(ctx, settings.fg, self.rect.w, sl.strip_rows.clone());
		}
		// Strip cells with their own background (inverse video, colored bg) keep it while revealed, so their rects are drawn at the strip's slide position and cut to the region clip, like the sliding content's rects above.
		if let (Some(sl), Some((clip_t, clip_b))) = (&slide, clips.region) {
			for j in sl.strip_rows.clone() {
				let row = &self.strip.rows[j];
				let y = sl.strip_top + j as f32 * cell_h;
				if y >= clip_b || y + cell_h <= clip_t {
					continue;
				}
				// the grid's span lists are drawn already, so their capacity is reused
				unders.clear();
				strikes.clear();
				for (c, cell) in row.iter().enumerate() {
					if cell.wide == 0 {
						continue;
					}
					push_cell_rules(cell.rules, (&mut unders, &mut strikes), j as i32, y, c, usize::from(cell.wide));
					if let Some(col) = cell.bg {
						push_back(col, [content_x + c as f32 * cell_w, y], cell.wide, (cell_w, cell_h), clips.region, &mut bg);
					}
				}
				strip_gaps(ctx, row, [content_x, y], [cell_w, cell_h], clips.region, &mut bg, &mut loose_cells);
				for span in unders.iter().chain(&strikes) {
					span_quads(span, content_x, (cell_w, cell_h), clips.region, &mut rules);
				}
			}
		}

		// place the per-cell fallback glyphs. Each distinct glyph is shaped once
		// (harfbuzz fallback matching is the cost) and cached. Every cell drawing it
		// reuses that buffer, tinted per cell through TextArea.default_color.
		for loose in &mut self.loose {
			loose.glyphs.clear();
			loose.emoji.clear();
		}
		self.loose[1].clip = clips.region;
		for LooseCell { c: ch, fg: color, bold, italic, col: c, y: row_y, cells, slides } in loose_cells {
			let loose = &mut self.loose[usize::from(slides)];
			let cell_x = content_x + c as f32 * cell_w;
			// A color glyph is a self-contained image, so it goes to the color
			// atlas whole rather than through the monochrome fallback face below.
			let color_glyph = if settings.color_emoji { ctx.color_metrics(ch) } else { None };
			if let Some(metrics) = color_glyph {
				// Fit the design box inside the cell box, keeping its aspect, and
				// center it there. Color glyphs are drawn rather than typeset, and
				// fitting the cell looks better than sitting them on the baseline.
				let target_w = cells as f32 * cell_w;
				let fit = (target_w / metrics.box_w).min(cell_h / metrics.box_h);
				let w = (metrics.box_w * fit).round().max(1.0);
				let h = (metrics.box_h * fit).round().max(1.0);
				ctx.color_warm(metrics.id, w as u16, h as u16);
				loose.emoji.push(CustomGlyph {
					id: metrics.id,
					left: cell_x + (target_w - w) / 2.0,
					top: row_y + (cell_h - h) / 2.0,
					width: w,
					height: h,
					color: None,
					// An image wants whole pixels; this also keeps one raster per
					// size instead of one per subpixel bin.
					snap_to_physical_pixel: true,
					metadata: 0,
				});
				continue;
			}
			let key = (ch, bold, italic);
			let glyph = self.glyph_cache.entry(key).or_insert_with(|| {
				let mut attrs = mono_attrs(); // color left unset - the TextArea tints it
				if bold {
					attrs.weight = crate::text::mono_bold_weight();
				}
				if italic {
					attrs.style = Style::Italic;
				}
				let mut buf = ctx.new_plain_buffer();
				let (ink_w, ink_off, base_dy) = ctx.fill_glyph(&mut buf, ch, &attrs);
				FallbackGlyph { buf, ink_w, ink_off, base_dy }
			});
			// Fit the ink inside its cell box (cells * cell_w wide), only ever
			// shrinking, and center it there, or a fallback face's ink that's wider
			// than a cell would spill over the next cell's text. Back out the ink
			// offset so centering is on the ink rather than the pen.
			let target = cells as f32 * cell_w;
			let scale = if glyph.ink_w > target { target / glyph.ink_w } else { 1.0 };
			let x = cell_x + (target - glyph.ink_w * scale) / 2.0 - glyph.ink_off * scale;
			// plus the shift that puts a fallback face's glyph on the same baseline
			// as the text beside it
			let y = row_y + cell_h * (1.0 - scale) / 2.0 + glyph.base_dy * scale;
			loose.glyphs.push((key, x, y, GColor::rgb(color[0], color[1], color[2]), scale));
		}

		self.last_draw = PaneDraw { top, bg, links: link_rects, rules, cursor, slide };
	}

	/// The frame `build()` just produced (or the retained one on a lock miss).
	pub fn draw(&self) -> &PaneDraw {
		&self.last_draw
	}

	/// Where the pointer sits over this pane (None = elsewhere). Only asks for a
	/// re-scan when the cell changed, so sweeping across a row costs one scan per
	/// cell rather than one per pixel; the scan itself happens in `build()`.
	pub fn set_hover(&mut self, px: Option<(f32, f32)>, ctx: &TextCtx) {
		let cell_of = |(x, y): (f32, f32)| (((x - self.rect.x - ctx.margin) / ctx.cell_w).floor() as i32, ((y - self.rect.y - ctx.margin) / ctx.cell_h).floor() as i32);
		if self.hover_px.map(cell_of) != px.map(cell_of) {
			self.link_probe = true;
		}
		self.hover_px = px;
		if px.is_none() {
			self.link_hover = None;
		}
	}

	/// A re-scan is pending, so the frame it falls on must be drawn.
	pub fn link_probing(&self) -> bool {
		self.link_probe
	}

	/// The link at window pixel (x, y) right now, from its own scan under the
	/// term lock. `link_hover` is a frame behind the pointer, since build fills it
	/// in, which is fine for an underline but not for a click. So the paths that
	/// act on a link ask here, and work even where hover never ran, such as when a
	/// mouse-tracking app owns the pointer but the right-click menu still opens.
	pub fn link_at_px(&self, x: f32, y: f32, ctx: &TextCtx) -> Option<LinkHit> {
		let settings = config::settings();
		if !settings.hyperlinks || !self.rect.contains(x, y) {
			return None;
		}
		let guard = self.term.term.lock_unfair();
		let display_offset = guard.grid().display_offset() as i32;
		link_at(guard.grid(), guard.colors(), &settings, self.rect, x, y, (ctx.cell_w, ctx.cell_h, ctx.margin), (self.term.cols, self.term.lines), display_offset)
	}

	/// The user sent input here (a keystroke, a paste). Stamps the moment so the
	/// cursor move it echoes is told apart from a program's own output.
	pub fn note_typed(&mut self) {
		let now = std::time::Instant::now();
		self.typed_at = Some(now);
		self.cursor_active_at = now;
	}

	/// A refocus of the window, tab, or pane restarts the cursor animation at
	/// once, with no resume delay as a keystroke has, from the top of the cycle.
	/// That's the same full-size point a pause always parks at.
	pub fn poke_cursor(&mut self) {
		let now = std::time::Instant::now();
		self.cursor_idle_t = 0.0;
		self.cursor_step_at = Some(now);
		self.cursor_active_at = now;
		let settings = config::settings();
		let (period, full_phase) = cursor_cycle(settings.cursor_animation, settings.cursor_blink_rate_s);
		self.blink_t = full_phase * period;
		self.cursor_pause.resume();
	}

	fn bar_applies(&self, cfg: &config::Settings) -> bool {
		bar_applies_to(cfg, self.mode.contains(TermMode::ALT_SCREEN), self.scroll.max_lines())
	}

	/// The user scrolled this pane: show the bar, and hold it up briefly afterwards
	/// so a flick of the wheel doesn't leave it flickering. It isn't called for
	/// output scrolling, which happens all the time and would pin the bar on
	/// screen for the life of any busy pane.
	pub fn poke_scrollbar(&mut self) {
		self.bar_hold = BAR_HOLD_S;
	}

	/// Advance the fade. Runs once per pane per frame, before the geometry is asked
	/// for, and sets `bar_animating` so the event loop keeps rendering while it
	/// moves (a bar resting at full or fully gone costs no frames).
	pub fn scrollbar_tick(&mut self, dt: f32, cfg: &config::Settings) {
		self.bar_hold = (self.bar_hold - dt).max(0.0);
		if let Some(at) = self.handle_drop_at
			&& drop_hold_over(self.scroll.animating(), at, self.scroll.target_lines())
		{
			self.handle_drop_at = None;
		}
		// Held up while dragged, hovered, just scrolled, or parked in the
		// scrollback, where the position is what matters.
		let want = if !self.bar_applies(cfg) {
			0.0
		} else if !cfg.scrollbar_auto_hide || self.bar_drag.is_some() || self.bar_hover || self.bar_hold > 0.0 || !self.scroll.following() {
			1.0
		} else {
			0.0
		};
		let tau = if want > self.bar_alpha { BAR_IN_TAU_S } else { BAR_OUT_TAU_S };
		self.bar_alpha += (want - self.bar_alpha) * (1.0 - (-dt / tau).exp());
		if (want - self.bar_alpha).abs() < BAR_VISIBLE_EPS {
			self.bar_alpha = want;
		}
		self.bar_animating = self.bar_alpha != want || self.bar_hold > 0.0;
	}

	/// This frame's fade level, 0..1. At 0 the bar isn't drawn and isn't
	/// clickable. Both have to agree, or an invisible bar takes selection clicks.
	pub fn bar_fade(&self) -> f32 {
		self.bar_alpha
	}

	/// Track and thumb in absolute window px, or None when there's nothing to show.
	/// The bar hugs the pane's far right edge, past the minimap when there is one
	/// (overlay, so it costs the grid no columns), and runs the height of the
	/// content area.
	pub fn scrollbar(&self, ctx: &TextCtx, cfg: &config::Settings) -> Option<Bar> {
		if !self.bar_applies(cfg) || self.bar_alpha <= 0.0 {
			return None;
		}
		let (_, _, _, rows) = content_dims(self.rect, ctx);
		let thickness = ctx.dip(cfg.scrollbar_thickness).min(self.full.w);
		let track = bar_track(self.full, self.rect, thickness, ctx.margin);
		if track.h <= 0.0 || track.w <= 0.0 {
			return None;
		}
		let pos_lines = self.handle_lines();
		let (thumb_y, thumb_h) = bar_thumb_span(track.h, thickness, rows as f32, self.scroll.max_lines(), pos_lines);
		Some(Bar { track, thumb: Rect { x: track.x, y: track.y + thumb_y, w: track.w, h: thumb_h } })
	}

	/// Would a press at (x, y) hit the bar, and where? None when the bar is
	/// faded out, so clicks fall through to selection exactly when it's invisible.
	pub fn bar_hit(&self, x: f32, y: f32, ctx: &TextCtx, cfg: &config::Settings) -> Option<BarHit> {
		let bar = self.scrollbar(ctx, cfg)?;
		if self.bar_alpha < BAR_VISIBLE_EPS || !bar.track.contains(x, y) {
			return None;
		}
		if bar.thumb.contains(x, y) {
			Some(BarHit::Thumb)
		} else if y < bar.thumb.y {
			Some(BarHit::TrackUp)
		} else {
			Some(BarHit::TrackDown)
		}
	}

	/// Is the pointer on (or just beside) the bar's strip? Drives the fade-in, so
	/// it uses the strip rather than a hit: with auto-hide on there is no bar to
	/// hit until this has already brought one back.
	pub fn bar_near(&self, x: f32, y: f32, ctx: &TextCtx, cfg: &config::Settings) -> bool {
		if !self.bar_applies(cfg) {
			return false;
		}
		let thickness = ctx.dip(cfg.scrollbar_thickness).min(self.full.w);
		let slop = ctx.dip(BAR_HOVER_SLOP);
		let strip = Rect { x: self.full.x + self.full.w - thickness - slop, y: self.rect.y, w: thickness + slop, h: self.rect.h };
		strip.contains(x, y)
	}

	/// Start a thumb drag, remembering the pointer and the place the thumb
	/// showed, so the thumb doesn't jump under the pointer.
	pub fn bar_grab(&mut self, y: f32, ctx: &TextCtx, cfg: &config::Settings) {
		if self.scrollbar(ctx, cfg).is_some() {
			self.bar_drag = Some(HandleGrab::new(y, self.handle_lines(), &self.scroll));
			self.poke_scrollbar();
		}
	}

	/// Continue a thumb drag: move the thumb as far as the pointer has moved, and
	/// map that back to a scroll position.
	pub fn bar_drag_to(&mut self, y: f32, ctx: &TextCtx, cfg: &config::Settings) {
		let Some(grab) = self.bar_drag else { return };
		let Some(bar) = self.scrollbar(ctx, cfg) else {
			return;
		};
		let (from_y, from_lines) = grab.from(&self.scroll);
		let lines = bar_drag_lines(bar.track.h, bar.thumb.h, self.scroll.max_lines(), from_lines, y - from_y);
		self.scroll.scroll_to(lines);
		self.poke_scrollbar();
	}

	/// Click on the track above or below the thumb: page that way, like every other
	/// scrollbar. A page is the viewport less one line of overlap.
	pub fn bar_page(&mut self, up: bool, ctx: &TextCtx) {
		let (_, _, _, rows) = content_dims(self.rect, ctx);
		let page = (rows as f32 - 1.0).max(1.0);
		self.scroll.wheel(if up { page } else { -page });
		self.poke_scrollbar();
	}

	// Where the scrollbar thumb and the minimap marker both sit this frame. While
	// either one is being dragged they ride `target`, so the one under the pointer
	// tracks it exactly and the other stays level with it. Off a drag they ride
	// `visual`, so they move with the content they describe.
	fn handle_lines(&self) -> f32 {
		handle_pos(handle_is_dragged(self.bar_drag.is_some(), self.map_drag.is_some()), self.handle_drop_at.is_some(), self.scroll.target_lines(), self.scroll.visual_lines())
	}

	/// End a handle drag. The handle stays where it was let go and the text eases
	/// up to it, instead of snapping back onto text that is still traveling.
	pub fn release_handle(&mut self) {
		self.bar_drag = None;
		self.map_drag = None;
		self.handle_drop_at = Some(self.scroll.target_lines());
		self.poke_scrollbar();
	}

	/// The minimap's pieces for this frame, or None when the column is off.
	pub fn minimap(&self, ctx: &TextCtx, cfg: &config::Settings) -> Option<minimap::Geom> {
		let rows = self.term.lines;
		let pos = self.handle_lines();
		let (total, shown) = self.map_span();
		minimap::geom(self.full, ctx.margin, ctx.scale, cfg, total, shown, rows, pos, self.mode.contains(TermMode::ALT_SCREEN), self.map_on)
	}

	// The whole buffer and the part of it the map draws. The second stops where
	// the eased text has gotten to, so under a flood the column doesn't run on
	// past the last line on screen.
	fn map_span(&self) -> (usize, usize) {
		let hist = self.scroll.max_lines() as usize;
		let rows = self.term.lines;
		(hist + rows, self.map.shown_lines(hist, rows))
	}

	/// The rasterized buffer and the image composed from it, for the renderer.
	pub fn map_cache(&self) -> &Minimap {
		&self.map
	}

	/// When a compose the throttle deferred comes due, the column's hold runs
	/// out, or tmux's answer about what it shows wants reading.
	pub fn map_wake(&self) -> Option<std::time::Instant> {
		[self.map.wake(), self.map_hold.wake(), self.term.tmux_wake()].into_iter().flatten().min()
	}

	/// Start a marker drag, remembering the pointer and what the view sat at.
	/// Working from there rather than from the marker's drawn top is what keeps
	/// a press with no movement from scrolling anything.
	pub fn map_grab(&mut self, y: f32, ctx: &TextCtx, cfg: &config::Settings) {
		if self.minimap(ctx, cfg).and_then(|g| g.handle).is_some() {
			self.map_drag = Some(HandleGrab::new(y, self.scroll.visual_lines(), &self.scroll));
			self.poke_scrollbar();
		}
	}

	pub fn map_drag_to(&mut self, y: f32, ctx: &TextCtx, cfg: &config::Settings) {
		let Some(grab) = self.map_drag else { return };
		let Some(g) = self.minimap(ctx, cfg) else {
			return;
		};
		let rows = self.term.lines;
		let (total, shown) = self.map_span();
		let from = grab.from(&self.scroll);
		self.scroll.scroll_to(minimap::drag_to(&g, total, shown, rows, from, y, ctx.scale));
		self.poke_scrollbar();
	}

	/// A press outside the marker: center the view there, eased rather than cut.
	pub fn map_jump(&mut self, y: f32, ctx: &TextCtx, cfg: &config::Settings) {
		let Some(g) = self.minimap(ctx, cfg) else {
			return;
		};
		let rows = self.term.lines;
		let (total, shown) = self.map_span();
		self.scroll.scroll_to(minimap::center_on(&g, total, shown, rows, y, ctx.scale));
		self.poke_scrollbar();
	}

	/// Coming back from a freeze (hidden tab shown, minimized window restored):
	/// everything that happened meanwhile arrives as one instant cut. Snap any
	/// leftover motion now and flag the next build to rebaseline its scroll
	/// detectors rather than easing across the gap, which bounces.
	pub fn hard_cut(&mut self) {
		self.pending_cut = true;
		self.scroll.snap();
	}

	/// Sample the scrollback depth for this PTY read cycle. `history_size()` is a
	/// count, and `clear` (E3) cuts it, so growth measured between 2 frames reads
	/// 0 across a clear-and-refill. Repeating `clear; ls -lA ~/` eased the first
	/// time and snapped every time after, since the same listing refilled the
	/// buffer to the same depth. A build never sees the dip, since the clear and
	/// the output come in one parse cycle, but a wakeup does. A drop can only
	/// mean the scrollback was cleared, and everything left arrived after it, so
	/// all of it is new. `try_lock_unfair` gives up on a miss, since this mustn't
	/// contend with the reader. The baseline only moves on a successful sample,
	/// so the next one spans the missed cycles.
	/// After a reflow the depth can change with nothing scrolled, so rebaseline
	/// rather than let the next sample read it as a clear. Resizes are rare and
	/// this is bounded to one read cycle, so it takes the fair lock.
	pub fn rebaseline_history(&mut self) {
		self.depth.rebaseline(self.term.term.lock().grid().history_size());
	}

	/// Samples the history depth for the output ease, and skips it when the term lock is busy.
	pub fn note_history(&mut self) {
		let Some(guard) = self.term.term.try_lock_unfair() else {
			return;
		};
		let history = guard.grid().history_size();
		drop(guard);
		self.depth.sample(history);
	}

	// The cursor quad: the visual column eased toward the target, sliding with
	// typing and snapping on a row change, a fade-blink alpha when idle, or None
	// when hidden or scrolled into history. Cheap, and called every frame, the
	// cursor-only fast path included. Runs after the term lock is dropped, since
	// it takes &mut self.
	#[allow(clippy::too_many_arguments)]
	fn cursor_quad(&mut self, (cursor_pt, cells): (Point, u8), cursor_shape: CursorShape, cursor_geom: (f32, f32), display_offset: i32, lines: usize, following: bool, content_x: f32, cell_w: f32, cell_h: f32, margin: f32, voff: f32, dt: f32, settings: &config::Settings, active: bool) -> Option<RectInstance> {
		let cursor_screen_row = cursor_pt.line.0 + display_offset;
		let shown = following && cursor_shape != CursorShape::Hidden && cursor_screen_row >= 0 && (cursor_screen_row as usize) < lines;
		self.cursor_animating = false;
		if !shown {
			self.cursor_wake = None;
			return None;
		}
		// wall-clock dt for the pause timers: while parked no frames are drawn, so the
		// one wake/event frame after a sleep must account for the whole gap
		let step_now = std::time::Instant::now();
		let wall_dt = self.cursor_step_at.map_or(dt, |at| (step_now - at).as_secs_f32());
		self.cursor_step_at = Some(step_now);
		let target_col = cursor_pt.column.0 as f32;
		let row_jump = !self.cursor_init || cursor_screen_row != self.cursor_row;
		let moved = row_jump || (target_col - self.cursor_col).abs() > 0.001;
		if row_jump {
			self.cursor_x = target_col; // snap on first sight / newline (no diagonal slide)
		}
		if moved {
			self.cursor_idle_t = 0.0; // reset idle timer on any cursor move
			// Classify only on a move, so the verdict stays while the cursor sits
			// still. Testing every frame would expire the echo window mid-pause and
			// cut typing's delay short.
			self.cursor_by_input = move_is_input(self.typed_at, step_now);
		} else {
			self.cursor_idle_t += wall_dt;
		}
		self.cursor_init = true;
		self.cursor_row = cursor_screen_row;
		self.cursor_col = target_col;
		// Ease toward the target column, speeding up the farther behind it is (a
		// burst catches up fast, a single-cell move keeps the gentle slide), never
		// trailing more than CURSOR_MAX_LAG cells.
		self.cursor_x = cursor_slide_step(self.cursor_x, target_col, dt);
		let easing = (target_col - self.cursor_x).abs() > 0.01;
		if !easing {
			self.cursor_x = target_col;
		}
		// Animation: blink off is steady, "phase" is a smooth cosine fade, and
		// "pulse_*" grows and shrinks one dimension over a cycle. The envelope
		// applies whenever the animation is on, during a slide too, so the size
		// never jumps on a keystroke. PauseState parks the cycle at full size while
		// typing, resuming cursor_animation_resume_s after input goes idle, and
		// again cursor_animation_idle_stop_s after the last input, for good. Pause
		// and resume both happen at full size. Output parks it the same way with no
		// delay of its own (resume_delay), so the cursor is alive again as soon as
		// a command stops writing. A parked cursor draws no frames. The timed
		// resume comes from cursor_wake, and a refocus ends the park (poke_cursor).
		let cursor_rgb = settings.cursor;
		let anim = settings.cursor_blink.then_some(settings.cursor_animation);
		let (period, full_phase) = cursor_cycle(settings.cursor_animation, settings.cursor_blink_rate_s);
		let anim_on = anim.is_some();
		let mut parked = false;
		self.cursor_wake = None;
		if anim_on && !CURSOR_ANIM_CONTINUOUS {
			let resume_s = resume_delay(self.cursor_by_input, settings.cursor_animation_resume_s);
			let idle_stop_s = settings.cursor_animation_idle_stop_s;
			// only the focused pane of the focused window animates, and every other
			// pane parks at full and stays there until it's the active pane again
			let blocked = FREEZE_UNFOCUSED_BLINK && !active;
			let input_idle_t = (step_now - self.cursor_active_at).as_secs_f32();
			self.blink_t = self.cursor_pause.advance(self.blink_t, dt, wall_dt, period, full_phase, resume_s, idle_stop_s, moved, self.cursor_idle_t, input_idle_t, blocked);
			parked = self.cursor_pause.active && self.cursor_pause.parked;
			let idle_stopped = idle_stop_s > 0.0 && input_idle_t >= idle_stop_s;
			if let Some(wait) = cursor_wake_after(parked, idle_stopped, blocked, resume_s, self.cursor_idle_t, self.cursor_pause.hold_t) {
				self.cursor_wake = Some(step_now + std::time::Duration::from_secs_f32(wait));
			}
		} else {
			self.blink_t += dt;
		}
		let phase = (self.blink_t / period).fract();
		let full = cursor_alpha(settings.fg, settings.bg, cursor_rgb, settings.min_contrast());
		let (w_frac, h_frac, alpha, pulsing_w, pulsing_h) = cursor_envelope(anim, phase, cursor_geom, full);
		// keep frames coming while the cursor slides or the cycle runs. A parked
		// cursor is still at full size, so it needs no frames, which is where idle
		// CPU is saved. The timed resume comes from cursor_wake.
		self.cursor_animating = easing || (anim_on && !parked);
		let mut cursor_color = config::srgb_f32(cursor_rgb);
		cursor_color[3] = alpha;
		let cell_y = self.rect.y + margin + (cursor_screen_row as f32 + voff) * cell_h;
		let cell_x = content_x + self.cursor_x * cell_w;
		let (inset, w) = cursor_span(cell_w, cells, cursor_geom.0, w_frac, pulsing_w);
		// height grows from the bottom, or from the middle while it pulses
		let h = if pulsing_h { cell_h * h_frac } else { (cell_h * h_frac).max(2.0) };
		let y = if pulsing_h { cell_y + (cell_h - h) / 2.0 } else { cell_y + cell_h - h };
		Some(RectInstance { pos: [cell_x + inset, y], size: [w, h], color: cursor_color, ..Default::default() })
	}

	/// Same as `text_area` but for the scrim source pass: uses the de-bolded buffer
	/// when it was built this frame (`text_scrim_regular_weight` + bold on screen), so
	/// the halo weight matches non-bold text while the crisp text keeps its weight.
	pub fn scrim_text_area(&self, top: f32, margin: f32) -> TextArea<'_> {
		let mut area = self.text_area(top, margin);
		if self.scrim_debold
			&& let Some(scrim_buffer) = &self.scrim_buf
		{
			area.buffer = scrim_buffer;
		}
		area
	}

	/// `scrim_text_area` with the band clip of `text_area_band` (see there).
	pub fn scrim_text_area_band(&self, top: f32, margin: f32, clip_top: f32, clip_bottom: f32) -> TextArea<'_> {
		let mut area = self.scrim_text_area(top, margin);
		area.bounds = text_bounds(self.rect, margin, Some((clip_top, clip_bottom)));
		area
	}

	fn buf_area<'a>(&'a self, buf: &'a Buffer, top: f32, margin: f32) -> TextArea<'a> {
		TextArea {
			buffer: buf,
			left: self.rect.x + margin,
			top,
			scale: 1.0,
			bounds: text_bounds(self.rect, margin, None),
			default_color: {
				// one settings() (RwLock read + Arc clone), not 3
				let fg = config::settings().fg;
				GColor::rgb(fg[0], fg[1], fg[2])
			},
			custom_glyphs: &[],
		}
	}

	pub fn text_area(&self, top: f32, margin: f32) -> TextArea<'_> {
		self.buf_area(&self.buffer, top, margin)
	}

	/// Same buffer as `text_area`, positioned at `top`, but with its vertical clip
	/// narrowed to [`clip_top`, `clip_bottom`]. Used by the app-scroll slide to draw the
	/// current buffer clipped to the scroll region and the static band separately.
	pub fn text_area_band(&self, top: f32, margin: f32, clip_top: f32, clip_bottom: f32) -> TextArea<'_> {
		let mut area = self.text_area(top, margin);
		area.bounds = text_bounds(self.rect, margin, Some((clip_top, clip_bottom)));
		area
	}

	/// The scrolled-off strip at its slide position, clipped to the scroll region
	/// like the current content. It has only region rows, so the bands need no
	/// protection from it. None while the strip is empty. Used for the scrim pass
	/// too, since the strip never has the rows with their own background that the
	/// old kept frame had to keep out.
	pub fn strip_text_area<'a>(&'a self, slide: &Slide, margin: f32) -> Option<TextArea<'a>> {
		if slide.strip_rows.is_empty() || self.strip.shaped.is_empty() {
			return None;
		}
		let mut area = self.buf_area(&self.strip.buf, slide.strip_text_top, margin);
		area.bounds = text_bounds(self.rect, margin, Some((slide.top_split_y, slide.split_y)));
		Some(area)
	}

	/// Per-cell fallback glyphs, already positioned (see `Pane::build`). Drawn in
	/// the same text pass as `text_area`, on top of their space placeholders.
	/// An iterator rather than a Vec, since both callers `extend()` into their own
	/// list, and a Vec in between was 2 throwaway allocations per frame.
	pub fn glyph_areas(&self, margin: f32) -> impl Iterator<Item = TextArea<'_>> {
		self.loose.iter().flat_map(move |loose| {
			let bounds = text_bounds(self.rect, margin, loose.clip);
			loose.glyphs.iter().filter_map(move |&(key, x, y, color, scale)| Some(TextArea { buffer: &self.glyph_cache.get(&key)?.buf, left: x, top: y, scale, bounds, default_color: color, custom_glyphs: &[] }))
		})
	}

	/// This frame's color glyphs (see `Pane::build`), in one text area for the rows that stay and one for those that move. Their coordinates are absolute, so an area sits at the origin with an empty buffer and exists only to hand glyphon the custom-glyph list.
	pub fn emoji_areas(&self, margin: f32) -> impl Iterator<Item = TextArea<'_>> {
		self.loose.iter().filter(|loose| !loose.emoji.is_empty()).map(move |loose| TextArea { buffer: &self.empty_buf, left: 0.0, top: 0.0, scale: 1.0, bounds: text_bounds(self.rect, margin, loose.clip), default_color: GColor::rgb(255, 255, 255), custom_glyphs: &loose.emoji })
	}

	/// Copy-output: Enter was pressed at the shell prompt, so a command may be
	/// about to run. Record where its output will start, the line after the
	/// prompt and echoed command, and arm the capture. Only arms at the shell
	/// prompt, so an Enter inside a foreground app such as vim or a REPL doesn't.
	/// A blocking unfair lock, since a `try_lock` here skipped that command's copy
	/// whenever Enter raced a PTY burst.
	pub fn arm_capture(&mut self) {
		if !self.term.at_shell_prompt() {
			return;
		}
		let guard = self.term.term.lock_unfair();
		let grid = guard.grid();
		let cursor_line = grid.cursor.point.line;
		self.cmd_start = grid.history_size() + cursor_line.0.max(0) as usize + 1;
		// fingerprint the prompt row so capture can re-find it (see cmd_anchor);
		// an all-blank row is too ambiguous to anchor on (blank output lines match)
		let cols = grid.columns();
		let row = &grid[cursor_line];
		let blank = (0..cols).all(|c| row[Column(c)].c == ' ');
		self.cmd_anchor = (!blank).then(|| fnv_row((0..cols).map(|c| row[Column(c)].c)));
		// learn the multi-line prompt block: rows above the input line that were
		// also there (same skeleton) at the previous arm are prompt, not output
		let hist = grid.history_size() as i32;
		let above: Vec<u64> = (1..=PROMPT_ABOVE_MAX as i32)
			.map_while(|up| {
				let line = Line(cursor_line.0 - up);
				if line.0 < -hist {
					return None;
				}
				let (skel, segments) = fnv_row_skel((0..cols).map(|c| grid[line][Column(c)].c));
				(segments >= PROMPT_SKEL_MIN).then_some(skel)
			})
			.collect();
		drop(guard);
		let confirmed = above.iter().zip(&self.prompt_above).take_while(|(cur, prev)| cur == prev).count();
		self.prompt_block = above[..confirmed].to_vec();
		self.prompt_above = above;
		self.capture_armed = true;
		self.last_output = std::time::Instant::now();
	}

	/// Cancel a pending capture. Called when the pane stops being the active copy
	/// target (window unfocused, tab switched, focus moved, trigger turned off):
	/// output that finished while the user was elsewhere mustn't copy late on
	/// refocus. Only a command launched after returning copies.
	pub fn disarm_capture(&mut self) {
		self.capture_armed = false;
	}

	/// New PTY output arrived: push the settle deadline out so capture waits for the
	/// command (and its prompt) to finish before copying.
	pub fn note_output(&mut self) {
		self.last_output = std::time::Instant::now();
		// windows: a returning prompt is itself output, so this is where the
		// at-prompt probe's cached answer goes stale (see TermInstance).
		self.term.note_activity();
	}

	/// While armed, the instant the settle timer would fire, so the loop can wake
	/// to check. None when nothing is pending.
	pub fn capture_deadline(&self, settle: std::time::Duration) -> Option<std::time::Instant> {
		self.capture_armed.then(|| next_capture_poll(self.last_output, settle, self.capture_retry_at))
	}

	/// If armed and the terminal has settled (no output for `settle`) back at the
	/// shell prompt, return the command's output as plain text and disarm. It's
	/// read from the parsed grid, so control and color codes are already gone.
	/// Returns None otherwise, and skips empty output such as a bare Enter or `cd`.
	pub fn poll_capture(&mut self, settle: std::time::Duration) -> Option<String> {
		if !self.capture_armed || self.last_output.elapsed() < settle {
			return None;
		}
		if !self.term.at_shell_prompt() {
			// a foreground app is still running, so ask again later rather than at
			// once. The deadline is otherwise in the past for the whole life of a
			// command that prints nothing, and the loop spins on it.
			self.capture_retry_at = std::time::Instant::now() + CAPTURE_RETRY;
			return None;
		}
		let Some(guard) = self.term.term.try_lock_unfair() else {
			self.capture_retry_at = std::time::Instant::now() + CAPTURE_RETRY;
			return None;
		};
		self.capture_armed = false;
		let end = {
			let grid = guard.grid();
			grid.history_size() + grid.cursor.point.line.0.max(0) as usize
		};
		let start = capture_start(&guard, self.cmd_start, self.cmd_anchor, end);
		let end = prompt_strip(&guard, start, end, &self.prompt_block);
		let text = capture_grid_text(&guard, start, end);
		(!text.trim().is_empty()).then_some(text)
	}

	/// Map a window pixel to a 0-based on-screen cell (col, row) within this pane's
	/// viewport, for mouse reporting. Clamped to the grid; None if outside the pane.
	pub fn screen_cell_at(&self, x: f32, y: f32, ctx: &TextCtx) -> Option<(usize, usize)> {
		if !self.rect.contains(x, y) {
			return None;
		}
		let cols = self.term.cols as i32;
		let lines = self.term.lines as i32;
		let rel_x = (x - self.rect.x - ctx.margin).max(0.0);
		let col = ((rel_x / ctx.cell_w).floor() as i32).clamp(0, cols - 1);
		let row = ((y - self.rect.y - ctx.margin) / ctx.cell_h).floor().clamp(0.0, (lines - 1) as f32) as i32;
		Some((col as usize, row as usize))
	}

	/// Map a window pixel to a grid point + which half of the cell, for selection.
	/// Returns None if the pixel is outside this pane.
	pub fn point_at(&self, x: f32, y: f32, ctx: &TextCtx) -> Option<(Point, Side)> {
		self.rect.contains(x, y).then(|| self.point_clamped(x, y, ctx))
	}

	/// Same, but a pixel outside the pane is pulled to the nearest edge cell. This
	/// is what a drag held past an edge wants: the selection runs on to the end of
	/// what is on screen instead of stopping dead, and a drag that strays into a
	/// neighboring pane still belongs to the one it started in.
	pub fn point_clamped(&self, x: f32, y: f32, ctx: &TextCtx) -> (Point, Side) {
		let display_offset = self.term.term.lock_unfair().grid().display_offset() as i32;
		grid_point(x, y, self.rect, ctx.margin, (ctx.cell_w, ctx.cell_h), (self.term.cols, self.term.lines), display_offset)
	}

	/// If a double-click `point` sits inside a matched pair on its line, return
	/// the inside span (start..=end, same line) of the highest-precedence
	/// enclosing non-empty pair. Single line only (multi-line pairs aren't
	/// handled). `pairs` is (open, close) in precedence order.
	pub fn pair_span(&self, point: Point, pairs: &[(char, char)]) -> Option<(Point, Point)> {
		pair_reach(self.term.term.lock_unfair().grid(), point, pairs)
	}

	/// A double-click on a bracket, when neither a shape nor a pair took it
	/// (`bracket_reach`).
	pub fn bracket_span(&self, point: Point) -> Option<(Point, Point)> {
		let guard = self.term.term.lock_unfair();
		bracket_reach(guard.grid(), point)
	}

	/// The shape (URL, path, scp target) under `point`, if there is one, as
	/// (first, last) cells. Spans a soft-wrapped line the way a hyperlink does,
	/// since a long path is exactly the thing that wraps.
	pub fn shape_span(&self, point: Point) -> Option<(Point, Point)> {
		let guard = self.term.term.lock_unfair();
		shape_reach(guard.grid(), point)
	}

	/// The word under `point` without the sentence period after it, or None when the engine's own word selection is right as it is.
	pub fn word_span(&self, point: Point) -> Option<(Point, Point)> {
		word_reach(&self.term.term.lock_unfair(), point)
	}

	/// The whole logical line containing `point`, spanning soft-wrapped rows, as
	/// (top-row col 0 .. bottom-row last col), which is what a triple-click selects.
	pub fn line_span(&self, point: Point) -> (Point, Point) {
		let cols = self.term.cols;
		let last_col = Column(cols.saturating_sub(1));
		let guard = self.term.term.lock_unfair();
		let grid = guard.grid();
		let top = -(grid.history_size() as i32);
		let bot = self.term.lines as i32 - 1;
		let wrapped = |l: i32| cols > 0 && grid[Line(l)][last_col].flags.contains(Flags::WRAPLINE);
		let (start, end) = logical_line_bounds(point.line.0, top, bot, wrapped);
		(Point::new(Line(start), Column(0)), Point::new(Line(end), last_col))
	}

	pub fn begin_selection(&self, point: Point, side: Side, ty: SelectionType) {
		self.term.term.lock_unfair().selection = Some(Selection::new(ty, point, side));
	}

	pub fn update_selection(&self, point: Point, side: Side) {
		let mut guard = self.term.term.lock_unfair();
		if let Some(sel) = guard.selection.as_mut() {
			sel.update(point, side);
		}
	}

	/// `update_selection` at `point_clamped(x, y)`, under one lock: the view's
	/// offset is read with the same lock that moves the selection, so a drag
	/// takes the lock once per move rather than twice.
	pub fn drag_selection_to(&self, x: f32, y: f32, ctx: &TextCtx) {
		let mut guard = self.term.term.lock_unfair();
		let (point, side) = grid_point(x, y, self.rect, ctx.margin, (ctx.cell_w, ctx.cell_h), (self.term.cols, self.term.lines), guard.grid().display_offset() as i32);
		if let Some(sel) = guard.selection.as_mut() {
			sel.update(point, side);
		}
	}

	pub fn clear_selection(&self) {
		self.term.term.lock_unfair().selection = None;
	}

	pub fn copy_enabled(&self, kind: CopyKind) -> bool {
		match kind {
			CopyKind::Select => self.copy_select,
			CopyKind::Output => self.copy_output,
		}
	}

	pub fn set_copy(&mut self, kind: CopyKind, on: bool) {
		match kind {
			CopyKind::Select => self.copy_select = on,
			CopyKind::Output => self.copy_output = on,
		}
	}

	pub fn selection_text(&self) -> Option<String> {
		self.term.term.lock_unfair().selection_to_string().filter(|s| !s.is_empty())
	}

	/// Anything the user's own hands sent: typing, a mouse report, or the wheel
	/// driving an app's cursor keys. Read-only holds all of it back. A reply the
	/// terminal sends back to the program isn't this, and goes straight to `term.write`.
	pub fn write_input<B: Into<Vec<u8>>>(&self, bytes: B) {
		if self.read_only {
			return;
		}
		self.term.write(bytes);
	}

	/// Tell the program its pane gained or lost the keyboard, if it asked to
	/// know. The mode is read live, since the last frame may be older than the
	/// request. Read-only keeps it back, as it does a mouse report.
	pub fn report_focus(&self, gained: bool) {
		let mode = *self.term.term.lock().mode();
		if let Some(bytes) = crate::term::focus_report(mode, gained) {
			self.write_input(bytes);
		}
	}

	/// Write pasted text to the PTY (wrapped in bracketed paste when the app
	/// enabled it, and put through `paste_payload` either way). No-op when the
	/// pane is read-only.
	pub fn paste(&mut self, text: &str) {
		if self.read_only || text.is_empty() {
			return;
		}
		self.term.write(paste_bytes(&self.term.term, text));
		self.note_typed();
	}
}

/// See `PaneManager::tab_facts`.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct TabFacts<'a> {
	/// the tab's own title, typed or from `--title`
	pub title_override: Option<&'a str>,
	/// the focused pane's own title, and the program it was started with
	pub said: &'a str,
	pub launched: Option<&'a str>,
	/// what the pane was started with, None for the default shell
	pub command: Option<&'a [String]>,
	pub task: &'a crate::term::Task,
	pub cwd: Option<&'a std::path::Path>,
}

impl TabFacts<'_> {
	/// A tab without a pane says nothing.
	pub const NONE: TabFacts<'static> = TabFacts { title_override: None, said: "", launched: None, command: None, task: &crate::term::Task::Idle, cwd: None };
}

pub struct PaneManager {
	pub panes: HashMap<PaneId, Pane>,
	root: Node,
	pub focused: PaneId,
	// The pane a keyboard focus move last left, which wins a tie on the way back.
	came_from: Option<PaneId>,
	/// CLI `--title` for this tab; overrides the computed `<shell> [program]`.
	pub title_override: Option<String>,
	/// When this tab was opened, for the tip's elapsed time. A tab, not a pane:
	/// splitting one doesn't start it over.
	pub created: std::time::Instant,
}

impl std::fmt::Debug for PaneManager {
	fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
		f.debug_struct("PaneManager").field("panes", &self.panes.len()).field("focused", &self.focused).finish_non_exhaustive()
	}
}

impl PaneManager {
	pub fn new(ctx: &mut TextCtx, proxy: &EventLoopProxy<UserEvent>, area: Rect, command: Option<Vec<String>>, cwd: Option<std::path::PathBuf>, in_tmux: bool) -> anyhow::Result<Self> {
		let id = alloc_pane_id();
		let pane = spawn_pane(ctx, proxy, id, area, command, cwd, in_tmux)?;
		let mut panes = HashMap::new();
		panes.insert(id, pane);
		Ok(Self { panes, root: Node::Leaf(id), focused: id, came_from: None, title_override: None, created: std::time::Instant::now() })
	}

	/// Interactive split from the menu or keyboard: even ratio, new pane after. It inherits the
	/// source pane's command and current directory, so the new pane runs the same
	/// shell it forked off, starting where that shell is now. See `passed_on`.
	pub fn split(&mut self, ctx: &mut TextCtx, proxy: &EventLoopProxy<UserEvent>, id: PaneId, dir: Dir, area: Rect) {
		let cmd = self.panes.get(&id).and_then(Pane::passed_on);
		self.split_cmd(ctx, proxy, id, dir, cmd, area);
	}

	/// The same split, but the new pane runs `command`, a shell picked off the
	/// menu, and still starts where the source pane's shell is.
	pub fn split_with(&mut self, ctx: &mut TextCtx, proxy: &EventLoopProxy<UserEvent>, id: PaneId, dir: Dir, command: Vec<String>, area: Rect) {
		self.split_cmd(ctx, proxy, id, dir, Some(command), area);
	}

	fn split_cmd(&mut self, ctx: &mut TextCtx, proxy: &EventLoopProxy<UserEvent>, id: PaneId, dir: Dir, command: Option<Vec<String>>, area: Rect) {
		let cwd = self.panes.get(&id).and_then(Pane::inherit_cwd);
		// only a split made here gets tmux, never one the command line lays out
		let in_tmux = config::settings().tmux_new_session;
		// interactive splits even-distribute the same-direction run (unless a divider
		// in it was hand-dragged)
		self.split_at(ctx, proxy, id, dir, false, None, command, cwd, area, in_tmux);
	}

	/// What the tab has to say about itself, lent from the tab and its focused
	/// pane. `&mut` because asking what is running costs a probe, which the term
	/// throttles and caches for itself.
	pub fn tab_facts(&mut self) -> TabFacts<'_> {
		let title_override = self.title_override.as_deref();
		let Some(pane) = self.panes.get_mut(&self.focused) else {
			return TabFacts { title_override, ..TabFacts::NONE };
		};
		let (task, cwd) = pane.term.task_and_cwd();
		let command = pane.command.as_deref();
		TabFacts { title_override, said: &pane.title, launched: command.and_then(<[String]>::first).map(String::as_str), command, task, cwd }
	}

	/// What a new tab or window made from the focused pane should inherit:
	/// its launch command (None = default shell, see `passed_on`) and the shell's
	/// current dir.
	pub fn inherit_spawn(&self) -> (Option<Vec<String>>, Option<std::path::PathBuf>) {
		self.panes.get(&self.focused).map_or((None, None), |pane| (pane.passed_on(), pane.inherit_cwd()))
	}

	/// The tmux sessions SilkTerm started in this tab's panes.
	pub fn tmux_sessions(&self) -> Vec<crate::tmux::Session> {
		self.panes.values().filter_map(|p| p.tmux.clone()).collect()
	}

	/// General split used by the CLI: split `id` along `dir`, the new pane on the
	/// `before` side (a) or after (b); runs `command`. Returns the new pane id (None
	/// if `id` wasn't a leaf). `new_ratio` is the new pane's share, kept as given;
	/// None evens out the same-direction run it joined, see `place_split`.
	pub fn split_at(&mut self, ctx: &mut TextCtx, proxy: &EventLoopProxy<UserEvent>, id: PaneId, dir: Dir, before: bool, new_ratio: Option<f32>, command: Option<Vec<String>>, cwd: Option<std::path::PathBuf>, area: Rect, in_tmux: bool) -> Option<PaneId> {
		// leaves mirror `panes`, so this also checks that id is a leaf, up front,
		// so a doomed insert can't spawn and then kill a shell
		if !self.panes.contains_key(&id) {
			return None;
		}
		let new_id = alloc_pane_id();
		// a new pane inherits the auto-copy flags of the pane it split off, which
		// is the "tab setting" the user sees. A new tab or window starts from the
		// copy_on_select default, with output always off.
		let (inherit_select, inherit_output) = self.panes.get(&id).map_or((false, false), |src| (src.copy_select, src.copy_output));
		// spawn before touching the tree: a failed spawn must not leave a
		// phantom leaf that reserves layout space with no pane behind it
		let mut pane = match spawn_pane(ctx, proxy, new_id, area, command, cwd, in_tmux) {
			Ok(p) => p,
			Err(e) => {
				eprintln!("split: failed to spawn shell: {e}");
				return None;
			}
		};
		pane.copy_select = inherit_select;
		pane.copy_output = inherit_output;
		if !place_split(&mut self.root, id, dir, new_id, before, new_ratio) {
			return None;
		}
		self.panes.insert(new_id, pane);
		self.focused = new_id;
		self.relayout(ctx, area);
		Some(new_id)
	}

	/// returns true when the last pane closed (caller should exit)
	pub fn close(&mut self, ctx: &mut TextCtx, id: PaneId, area: Rect) -> bool {
		if let Some(n) = prune(std::mem::replace(&mut self.root, Node::Leaf(0)), id) {
			self.root = n;
			self.panes.remove(&id);
			if self.focused == id {
				self.focused = first_leaf(&self.root);
			}
			self.relayout(ctx, area);
			false
		} else {
			self.panes.remove(&id);
			true
		}
	}

	/// Recreate each pane's text buffer from `ctx`'s font system. Needed after a
	/// `TextCtx` rebuild, after a font size or line height change, since buffers are tied to
	/// the `FontSystem` they were made with. Follow with `relayout`.
	pub fn rebuild_buffers(&mut self, ctx: &mut TextCtx) {
		for pane in self.panes.values_mut() {
			pane.buffer = ctx.new_buffer(pane.rect.w.max(1.0), pane.rect.h.max(1.0));
			// metrics changed; a mid-slide strip would misalign
			pane.strip = OffStrip::new(ctx.new_buffer(pane.rect.w.max(1.0), ctx.cell_h));
			pane.strip_dirty = false;
			pane.glyph_cache.clear(); // cached glyphs are tied to the old font/metrics
			// this frame's keys point into the cache just emptied, and `build` only
			// clears them past its lock-miss early return
			for loose in &mut pane.loose {
				loose.glyphs.clear();
				loose.emoji.clear();
			}
			pane.scrim_buf = None; // ditto the de-bold scrim buffer
			pane.text_built = false; // fresh empty buffer: force a full rebuild next frame
		}
	}

	/// The minimap column comes and goes with what is running, and losing it gives
	/// the text its columns back, so it's a relayout rather than a choice made at
	/// draw time. Returns whether any pane changed, which tells the caller to do
	/// one. Both probes behind it are cheap: the mode is a try of the term lock,
	/// falling back to what the last build saw, and the program lookup is
	/// throttled inside `task`.
	pub fn sync_minimap(&mut self, cfg: &config::Settings) -> bool {
		let mut moved = false;
		for pane in self.panes.values_mut() {
			// The mode the last build saw is a frame old, and a program that
			// switches screens and then sits still, as a dialog with the cursor
			// hidden does, gives no later frame to catch up in.
			let mode = pane.term.term.try_lock_unfair().map_or(pane.mode, |term| *term.mode());
			// and the program behind it may be newer than the cached answer, which
			// took the column from tmux for a moment as it started
			let screen = minimap::screen_modes(mode);
			if screen != pane.map_modes {
				pane.map_modes = screen;
				pane.term.retask();
			}
			// lent, since this runs every frame and the name rarely changes
			let running = match pane.term.task() {
				crate::term::Task::Running(name) => Some(name.as_str()),
				crate::term::Task::Last(_) | crate::term::Task::Idle => None,
			};
			let now = std::time::Instant::now();
			let own = pane.map_hold.update(minimap::draws_own_screen(screen, running.is_some()), running, now);
			let mut want = minimap::wanted(cfg, own, running);
			// tmux is listed for what it draws itself, not for what runs in it
			if want && cfg.minimap && running == Some("tmux") {
				if let Some(inner) = pane.term.tmux_inner(now) {
					want = minimap::wanted(cfg, inner.own_screen, inner.program.as_deref());
				}
			} else {
				pane.term.forget_tmux();
			}
			if want != pane.map_on {
				pane.map_on = want;
				moved = true;
			}
		}
		moved
	}

	/// The grid each pane would show in `area`, in layout order, with nothing
	/// laid out yet. The minimap column is fixed in pixels, so a zoom changes
	/// how many cells it takes.
	pub fn grids_in(&self, ctx: &TextCtx, area: Rect) -> Vec<(usize, usize)> {
		let mut out = Vec::new();
		layout(&self.root, area, ctx.scale, &mut out);
		let cfg = config::settings();
		out.into_iter()
			.map(|(id, rect)| {
				let map_on = self.panes.get(&id).is_some_and(|pane| pane.map_on);
				let text = minimap::text_rect(rect, &cfg, ctx.scale, map_on);
				let (_, _, cols, lines) = content_dims(text, ctx);
				(cols, lines)
			})
			.collect()
	}

	pub fn relayout(&mut self, ctx: &mut TextCtx, area: Rect) {
		let mut out = Vec::new();
		layout(&self.root, area, ctx.scale, &mut out);
		let cfg = config::settings();
		for (id, rect) in out {
			if let Some(pane) = self.panes.get_mut(&id) {
				pane.full = rect;
				pane.rect = minimap::text_rect(rect, &cfg, ctx.scale, pane.map_on);
				if !cfg.minimap {
					pane.map.clear();
				}
				let rect = pane.rect;
				let (cw, ch, cols, lines) = content_dims(rect, ctx);
				let (cell_w, cell_h) = ctx.cell_told();
				let before = (pane.term.lines, pane.term.cols);
				pane.term.resize(cols, lines, cell_w, cell_h);
				let (lines, cols) = (pane.term.lines, pane.term.cols);
				if before != (lines, cols) {
					pane.reflowed = Some(Reflow::new(screen_print(pane.term.term.lock().grid(), lines, cols), std::time::Instant::now()));
				}
				ctx.resize_buffer(&mut pane.buffer, cw, text_buffer_h(ch, ctx.cell_h));
				// a resize invalidates the strip's captured columns and the frame-old styled snapshot it fills from, and the rows a slide holds still go by the old height
				end_slide(&mut pane.scroll, &mut pane.strip);
				// a reflow can shrink history with nothing scrolled, which would
				// otherwise read as a scrollback clear
				pane.rebaseline_history();
				pane.out_band = 0;
				pane.strip_dirty = false;
				pane.last_cells.clear();
				pane.last_skel.clear();
			}
		}
	}

	/// Move the focus to the pane beside the focused one. False when there is
	/// none that way.
	pub fn move_focus(&mut self, toward: Toward) -> bool {
		let Some(from) = self.panes.get(&self.focused).map(|p| p.full) else {
			return false;
		};
		let all: Vec<(PaneId, Rect)> = self.panes.iter().map(|(id, p)| (*id, p.full)).collect();
		let Some(to) = neighbor_toward((self.focused, from), &all, toward, self.came_from) else {
			return false;
		};
		self.came_from = Some(self.focused);
		self.focused = to;
		true
	}

	pub fn pane_at(&self, x: f32, y: f32) -> Option<PaneId> {
		self.panes.iter().find(|(_, p)| p.full.contains(x, y)).map(|(id, _)| *id)
	}

	/// A grabbable divider under the cursor: its path in the split-tree and
	/// orientation (for the resize cursor).
	pub fn divider_at(&self, x: f32, y: f32, area: Rect, scale: f32) -> Option<(Vec<bool>, Dir)> {
		let mut path = Vec::new();
		divider_at(&self.root, area, x, y, scale, &mut path).map(|dir| (path, dir))
	}

	/// Drag a divider (identified by `path`) to the cursor and relayout.
	pub fn drag_divider(&mut self, ctx: &mut TextCtx, path: &[bool], area: Rect, x: f32, y: f32) {
		set_ratio(&mut self.root, area, path, x, y, ctx.scale);
		self.relayout(ctx, area);
	}

	/// Swap 2 panes' positions in the split-tree (drag-and-drop reorder).
	pub fn swap_panes(&mut self, ctx: &mut TextCtx, a: PaneId, b: PaneId, area: Rect) {
		if a != b && swap_leaves(&mut self.root, a, b) {
			self.relayout(ctx, area);
		}
	}
}

// False, with nothing moved, unless both are in this tree. Half a swap puts a
// pane that isn't there in the place of one that is.
fn swap_leaves(root: &mut Node, a: PaneId, b: PaneId) -> bool {
	fn trade(node: &mut Node, a: PaneId, b: PaneId) {
		match node {
			Node::Leaf(id) => {
				if *id == a {
					*id = b;
				} else if *id == b {
					*id = a;
				}
			}
			Node::Split { first, second, .. } => {
				trade(first, a, b);
				trade(second, a, b);
			}
		}
	}
	let both = has_leaf(root, a) && has_leaf(root, b);
	if both {
		trade(root, a, b);
	}
	both
}

fn has_leaf(node: &Node, id: PaneId) -> bool {
	match node {
		Node::Leaf(leaf) => *leaf == id,
		Node::Split { first, second, .. } => has_leaf(first, id) || has_leaf(second, id),
	}
}

// The grid point and cell half under a window pixel, pulled to the nearest edge
// cell from outside the pane. `cell` is (width, height) and `grid` (cols,
// lines). A view scrolled back gives a history line, which is negative.
fn grid_point(x: f32, y: f32, rect: Rect, margin: f32, cell: (f32, f32), grid: (usize, usize), display_offset: i32) -> (Point, Side) {
	let (cell_w, cell_h) = cell;
	let cols = grid.0 as i32;
	let lines = grid.1 as i32;
	let rel_x = (x - rect.x - margin).max(0.0);
	// clamp the column before the half-cell test, so a pointer past the right
	// edge reads as the far half of the last cell and takes it whole
	let colf = (rel_x / cell_w).floor().clamp(0.0, (cols - 1) as f32);
	let col = colf as i32;
	let side = if rel_x - colf * cell_w < cell_w / 2.0 { Side::Left } else { Side::Right };
	let screen_row = ((y - rect.y - margin) / cell_h).floor().clamp(0.0, (lines - 1) as f32) as i32;
	(Point::new(Line(screen_row - display_offset), Column(col as usize)), side)
}

// The height a pane's text buffer is given: the content plus 2 rows of slack.
// `build` lays out lines+1 rows (the overscan row above the viewport, then the
// screen), so the last one sits right at the content height, and when that's
// an exact multiple of the cell height the text layout drops it, so the bottom
// line vanished. The pane's text bounds still clip the drawing.
fn text_buffer_h(content_h: f32, cell_h: f32) -> f32 {
	content_h + 2.0 * cell_h
}

// content area (pane inset by the margin) in pixels and in cells
fn content_dims(rect: Rect, ctx: &TextCtx) -> (f32, f32, usize, usize) {
	let cw = (rect.w - 2.0 * ctx.margin).max(ctx.cell_w);
	let ch = (rect.h - 2.0 * ctx.margin).max(ctx.cell_h);
	let cols = crate::text::cells_across(cw, ctx.cell_w);
	let lines = crate::text::cells_across(ch, ctx.cell_h);
	(cw, ch, cols, lines)
}

/// What a split, new tab or command-line pane made from a pane runs, None being
/// the default shell. A file `--open` ran is the exception, since running it
/// again would redo whatever it did.
pub(crate) fn passed_on(command: Option<&[String]>, opened_file: bool) -> Option<Vec<String>> {
	command.filter(|_| !opened_file).map(<[String]>::to_vec)
}

fn spawn_pane(ctx: &mut TextCtx, proxy: &EventLoopProxy<UserEvent>, id: PaneId, rect: Rect, command: Option<Vec<String>>, cwd: Option<std::path::PathBuf>, in_tmux: bool) -> anyhow::Result<Pane> {
	// A pane with no command of its own runs the default shell, resolved here
	// and then remembered rather than left as "whatever the default is". The
	// list can change under a running pane: the background scan fills it a few
	// seconds after launch, and the Shells tab reorders it. Leaving it unresolved
	// made the tab name whichever shell was first at the moment somebody looked,
	// which is how a pane running PowerShell came to be labeled Command Prompt.
	// It stays None only when nothing is switched on at all, where the engine
	// picks its own default and there is nothing to report.
	let command = command.or_else(config::default_shell_argv);
	let settings = config::settings();
	// With no tmux to be had the pane gets the plain shell, as it would anyway.
	let started = if in_tmux {
		let env = crate::integration::pane_env(command.as_deref());
		crate::tmux::start(&settings.tmux_session_name, command.as_deref(), cwd.as_deref(), &env)
	} else {
		None
	};
	let (tmux, argv) = match started {
		Some((session, argv)) => (Some(session), Some(argv)),
		None => (None, command.clone()),
	};
	let text = minimap::text_rect(rect, &settings, ctx.scale, true);
	let (cw, ch, cols, lines) = content_dims(text, ctx);
	let (cell_w, cell_h) = ctx.cell_told();
	let term = TermInstance::spawn(id, cols, lines, cell_w, cell_h, proxy.clone(), argv, cwd, tmux.is_some())?;
	let buffer = ctx.new_buffer(cw, text_buffer_h(ch, ctx.cell_h));
	let empty_buf = ctx.new_plain_buffer(); // never given text - see emoji_areas
	Ok(Pane {
		id,
		term,
		scroll: Scroll::new(),
		buffer,
		strip: OffStrip::new(ctx.new_buffer(cw, ctx.cell_h)),
		strip_dirty: false,
		last_cells: Vec::new(),
		cells_scratch: Vec::new(),
		rows_scratch: Vec::new(),
		rect: text,
		full: rect,
		title: String::new(), // what the running program asked the window be called
		read_only: false,
		keep_open: false,
		opened_file: false,
		held: false,
		command,
		tmux,
		last_draw: PaneDraw { top: rect.y, bg: Vec::new(), links: Vec::new(), rules: Vec::new(), cursor: None, slide: None },
		lock_misses: 0,
		depth: DepthSampler::default(),
		last_rows: Vec::new(),
		prints_scratch: Vec::new(),
		last_skel: Vec::new(),
		reflowed: None,
		slide_static: 0,
		slide_static_top: 0,
		out_band: 0,
		slide_sh: 0.0,
		last_alt: false,
		pending_cut: false,
		glyph_cache: HashMap::new(),
		loose: Default::default(),
		empty_buf,
		readable: palette::Readable::default(),
		scrim_buf: None,
		scrim_debold: false,
		cursor_x: 0.0,
		cursor_col: 0.0,
		cursor_row: i32::MIN,
		cursor_init: false,
		blink_t: 0.0,
		cursor_idle_t: 0.0,
		cursor_step_at: None,
		cursor_active_at: std::time::Instant::now(),
		typed_at: None,
		cursor_by_input: false,
		cursor_pause: PauseState::default(),
		cursor_wake: None,
		bar_alpha: 0.0,
		bar_hold: 0.0,
		bar_hover: false,
		bar_drag: None,
		bar_animating: false,
		map: Minimap::default(),
		map_drag: None,
		handle_drop_at: None,
		hover_px: None,
		link_probe: false,
		link_hover: None,
		cursor_animating: false,
		text_built: false,
		shape_rev: 0,
		mode: TermMode::empty(),
		map_on: true,
		map_hold: minimap::Hold::default(),
		map_modes: TermMode::empty(),
		content_dirty: true,
		copy_select: settings.copy_on_select,
		copy_output: false,
		prompt_above: Vec::new(),
		prompt_block: Vec::new(),
		capture_armed: false,
		capture_retry_at: std::time::Instant::now(),
		cmd_start: 0,
		cmd_anchor: None,
		last_output: std::time::Instant::now(),
	})
}

// Where the captured output starts, as an absolute line index at capture time.
// `cmd_start` was recorded at arm time as "history + row", and that origin
// moves once the scrollback is full, since each pushed line evicts the oldest.
// The stale index then falls past the start and the copy drops the output's
// first lines. So the arm-time prompt row is found again by its content hash,
// scanning back from the end, and the output starts on the next line. The
// nearest match is the prompt unless the output repeats that exact row. Falls
// back to `cmd_start` with no anchor or no match: a blank prompt row, an
// evicted row, or a shell that redrew it on Enter.
fn capture_start<T: alacritty_terminal::event::EventListener>(term: &Term<T>, cmd_start: usize, anchor: Option<u64>, end_abs: usize) -> usize {
	let Some(anchor) = anchor else {
		return cmd_start;
	};
	let grid = term.grid();
	let hist = grid.history_size() as i64;
	let cols = grid.columns();
	for abs in (0..end_abs).rev() {
		let row = &grid[Line((abs as i64 - hist) as i32)];
		if fnv_row((0..cols).map(|c| row[Column(c)].c)) == anchor {
			return abs + 1;
		}
	}
	cmd_start
}

// Drop a multi-line prompt's extra rows off the capture end. `end_abs` already
// excludes the resumed prompt's input line (the cursor row); strip the rows
// above it whose skeleton matches the learned prompt block (see prompt_block
// on Pane), so a 2-line prompt's decoration line isn't copied as output even
// when its content (cwd, clock) changed since the arm. A row whose structure
// doesn't match, with nothing learned yet or a different row, stops the strip
// and stays in the copy.
fn prompt_strip<T: alacritty_terminal::event::EventListener>(term: &Term<T>, start_abs: usize, end_abs: usize, block: &[u64]) -> usize {
	let grid = term.grid();
	let hist = grid.history_size() as i64;
	let cols = grid.columns();
	let mut end = end_abs;
	for &fingerprint in block {
		if end <= start_abs {
			break;
		}
		let row = &grid[Line((end as i64 - 1 - hist) as i32)];
		if fnv_row_skel((0..cols).map(|c| row[Column(c)].c)).0 != fingerprint {
			break;
		}
		end -= 1;
	}
	end
}

// Extract the grid text for absolute line range [start_abs, end_abs) as plain
// Unicode. Absolute index 0 is the oldest line currently in the buffer; screen
// row 0 sits at absolute `history_size`. Trailing pad spaces are trimmed and a
// newline is emitted per grid row, except rows flagged WRAPLINE (a soft-wrapped
// long line) which join to the next. Lines evicted from scrollback (only when a
// command's output exceeds the scrollback limit) are skipped.
fn capture_grid_text<T: alacritty_terminal::event::EventListener>(term: &Term<T>, start_abs: usize, end_abs: usize) -> String {
	let grid = term.grid();
	let hist = grid.history_size() as i64;
	let cols = grid.columns();
	let mut out = String::new();
	let mut row_text = String::with_capacity(cols);
	let mut abs_line = start_abs;
	while abs_line < end_abs {
		let grid_line = abs_line as i64 - hist; // screen top is absolute `hist`; history is negative
		if grid_line < -hist {
			abs_line += 1; // scrolled out of the buffer (output longer than scrollback)
			continue;
		}
		let row = &grid[Line(grid_line as i32)];
		row_text.clear();
		for c in 0..cols {
			let cell = &row[Column(c)];
			if cell.flags.contains(Flags::WIDE_CHAR_SPACER) {
				continue; // the trailing half of a wide glyph has no char of its own
			}
			row_text.push(cell.c);
		}
		if cols > 0 && row[Column(cols - 1)].flags.contains(Flags::WRAPLINE) {
			out.push_str(&row_text); // soft-wrapped: continue the logical line, no newline
		} else {
			out.push_str(row_text.trim_end());
			out.push('\n');
		}
		abs_line += 1;
	}
	out
}

// What a paste puts on the wire.
//
// Unbracketed, the application can't tell a paste from typing, so a line break
// has to arrive the way the Enter key sends one, as a lone CR. Sending the LF
// too leaves a shell on a continuation line after every row, and a Windows
// clipboard is CRLF, so that's the usual case there.
//
// Bracketed, the text goes over as the application asked for it, line breaks
// included, except for ESC. One in the payload closes the bracket early, since
// the application watches for `ESC[201~`, and everything after it is read as
// keystrokes rather than data, which is how a paste runs a command nobody
// typed. Dropping ESC makes the bracket a real boundary.
fn paste_payload(text: &str, bracket: bool) -> String {
	if bracket { text.replace('\x1b', "") } else { text.replace("\r\n", "\r").replace('\n', "\r") }
}

// The mode is read live, as in `report_focus`: a frame can be older than the program's switch.
fn paste_bytes<T>(term: &FairMutex<Term<T>>, text: &str) -> Vec<u8> {
	let bracket = term.lock().mode().contains(TermMode::BRACKETED_PASTE);
	let payload = paste_payload(text, bracket);
	if bracket { format!("\x1b[200~{payload}\x1b[201~").into_bytes() } else { payload.into_bytes() }
}

// The shape (URL, path, scp target) under `point`, as (first, last) cells. The
// text handed to `shapes` is one char per character, not per cell: the second
// half of a wide character has a space, and a CJK folder name read that way
// came apart at its first character. Each char keeps the first and last cell it
// spans, so a selection ending on a wide character takes both halves.
fn shape_reach(grid: &Grid<Cell>, point: Point) -> Option<(Point, Point)> {
	let cols = grid.columns();
	if cols == 0 || point.column.0 >= cols {
		return None;
	}
	let (top, bot) = (-(grid.history_size() as i32), grid.screen_lines() as i32 - 1);
	let line = point.line.0;
	if line < top || line > bot {
		return None;
	}
	let end_col = Column(cols - 1);
	let wraps = |l: i32| grid[Line(l)][end_col].flags.contains(Flags::WRAPLINE);
	let mut first = line;
	while first > top && line - first < LINK_WRAP_ROWS && wraps(first - 1) {
		first -= 1;
	}
	let mut last = line;
	while last < bot && last - line < LINK_WRAP_ROWS && wraps(last) {
		last += 1;
	}
	let room = (last - first + 1) as usize * cols;
	let mut text = Vec::with_capacity(room);
	let mut cells: Vec<(Point, Point)> = Vec::with_capacity(room);
	let mut hit = None;
	for l in first..=last {
		let row = &grid[Line(l)];
		for c in 0..cols {
			let at = Point::new(Line(l), Column(c));
			let flags = row[Column(c)].flags;
			if flags.contains(Flags::WIDE_CHAR_SPACER) {
				if let Some(prev) = cells.last_mut() {
					prev.1 = at;
				}
				if at == point {
					hit = text.len().checked_sub(1);
				}
				continue;
			}
			if at == point {
				hit = Some(text.len());
			}
			// a wide character that didn't fit at the end of a row leaves a pad
			// there and starts the next one; a click on the pad means it
			if flags.contains(Flags::LEADING_WIDE_CHAR_SPACER) {
				continue;
			}
			text.push(render_char(row[Column(c)].c));
			cells.push((at, at));
		}
	}
	let hit = hit.filter(|&h| h < text.len())?;
	let (start, end) = crate::shapes::span_at(&text, hit)?;
	Some((cells[start].0, cells[end - 1].1))
}

// The engine's word at `point` less a sentence period. A relative path, a bare file name, and a host with no scheme aren't shapes, so they come through here.
fn word_reach<T>(term: &Term<T>, point: Point) -> Option<(Point, Point)> {
	let grid = term.grid();
	let last = term.semantic_search_right(point);
	if grid[last].c != '.' {
		return None;
	}
	let first = term.semantic_search_left(point);
	let spacer = Flags::WIDE_CHAR_SPACER | Flags::LEADING_WIDE_CHAR_SPACER;
	let mut word = vec![grid[first].c];
	word.extend(grid.iter_from(first).take_while(|cell| cell.point <= last).filter(|cell| !cell.flags.intersects(spacer)).map(|cell| cell.c));
	let before = grid.iter_from(last).prev()?.point;
	crate::shapes::ends_in_sentence_period(&word).then_some((first, before))
}

// How far a double-click on a bracket looks for its partner, in rows.
const BRACKET_REACH_ROWS: usize = 200;

// A double-click on a bracket selects from it to its partner, or the bracket
// alone when none is in reach, and None means the cell isn't a bracket. The
// engine does the same when handed a word selection on one, but it looks
// through the whole scrollback under the terminal lock, and again on every
// rebuild while the selection stands: 86 ms a time at 100,000 lines.
fn bracket_reach(grid: &Grid<Cell>, point: Point) -> Option<(Point, Point)> {
	const PAIRS: [(char, char); 3] = [('(', ')'), ('[', ']'), ('{', '}')];
	let here = grid[point].c;
	let (forward, partner) = PAIRS.iter().find_map(|&(open, close)| {
		if here == open {
			Some((true, close))
		} else if here == close {
			Some((false, open))
		} else {
			None
		}
	})?;
	let mut cells = grid.iter_from(point);
	let mut nested = 0usize;
	for _ in 0..BRACKET_REACH_ROWS * grid.columns() {
		let Some(cell) = (if forward { cells.next() } else { cells.prev() }) else {
			break;
		};
		if cell.c == partner {
			if nested == 0 {
				return Some(if forward { (point, cell.point) } else { (cell.point, point) });
			}
			nested -= 1;
		} else if cell.c == here {
			nested += 1;
		}
	}
	Some((point, point))
}

// Stands in for the second half of a wide character in a row of chars, so it doesn't read as a space. No cell has one, since NUL never prints.
const WIDE_HALF: char = '\0';

// The contents of the matched pair around `point`, as (first, last) cells.
fn pair_reach(grid: &Grid<Cell>, point: Point, pairs: &[(char, char)]) -> Option<(Point, Point)> {
	if point.column.0 >= grid.columns() {
		return None;
	}
	let cells = &grid[point.line];
	let row: Vec<char> = (0..grid.columns()).map(|c| &cells[Column(c)]).map(|cell| if cell.flags.contains(Flags::WIDE_CHAR_SPACER) { WIDE_HALF } else { cell.c }).collect();
	let (start, end) = pair_inside(&row, point.column.0, pairs)?;
	Some((Point::new(point.line, Column(start)), Point::new(point.line, Column(end))))
}

// Inside span (start..=end columns) of the highest-precedence matched pair that
// encloses `col` on `row`. `pairs` is (open, close) in precedence order; the
// first enclosing non-empty pair wins, so inside `()` selects the `()` contents
// even with a lower-precedence `[]` nested in it. None -> no pair.
fn pair_inside(row: &[char], col: usize, pairs: &[(char, char)]) -> Option<(usize, usize)> {
	for &(open, close) in pairs {
		let found = if open == close { same_char_pair(row, col, open) } else { distinct_pair(row, col, open, close) };
		if let Some((open_idx, close_idx)) = found
			&& close_idx > open_idx + 1
		{
			// Exclude runs of spaces directly against the delimiters (keep any
			// interior spaces): `" Now is the time. "` selects `Now is the time.`.
			let (mut start, mut end) = (open_idx + 1, close_idx - 1);
			while start < end && matches!(row[start], ' ' | WIDE_HALF) {
				start += 1;
			}
			while end > start && row[end] == ' ' {
				end -= 1;
			}
			// a path alone in the pair loses a sentence period, as it does outside one
			let inside: Vec<char> = row[start..=end].iter().copied().filter(|&c| c != WIDE_HALF).collect();
			if !inside.contains(&' ') && crate::shapes::ends_in_sentence_period(&inside) {
				end -= 1;
			}
			// all-spaces inside: fall back to the full inside span
			return Some(if row[start] == ' ' { (open_idx + 1, close_idx - 1) } else { (start, end) });
		}
	}
	None
}

// Innermost matched (open,close) pair enclosing `col` on `row`, for distinct
// open/close chars. The char at `col` itself isn't treated as an endpoint.
fn distinct_pair(row: &[char], col: usize, open: char, close: char) -> Option<(usize, usize)> {
	let mut depth = 0i32;
	let mut open_idx = None;
	for i in (0..col).rev() {
		if row[i] == close {
			depth += 1;
		} else if row[i] == open {
			if depth == 0 {
				open_idx = Some(i);
				break;
			}
			depth -= 1;
		}
	}
	let open_idx = open_idx?;
	let mut depth = 0i32;
	for (i, &ch) in row.iter().enumerate().skip(col + 1) {
		if ch == open {
			depth += 1;
		} else if ch == close {
			if depth == 0 {
				return Some((open_idx, i));
			}
			depth -= 1;
		}
	}
	None
}

// Pair of identical chars (quotes) enclosing `col`: occurrences pair off
// left-to-right; `col` is inside the pair strictly between 2 of them.
fn same_char_pair(row: &[char], col: usize, ch: char) -> Option<(usize, usize)> {
	let pos: Vec<usize> = row.iter().enumerate().filter(|&(i, &c)| c == ch && !is_apostrophe(row, i)).map(|(i, _)| i).collect();
	let mut i = 0;
	while i + 1 < pos.len() {
		if pos[i] < col && col < pos[i + 1] {
			return Some((pos[i], pos[i + 1]));
		}
		i += 2;
	}
	None
}

// A ' with a letter or digit on both sides is inside a word (don't, O'Brien,
// Python's b'...') and opens or closes nothing.
fn is_apostrophe(row: &[char], i: usize) -> bool {
	let word = |c: Option<&char>| c.is_some_and(|c| c.is_alphanumeric());
	row[i] == '\'' && i > 0 && word(row.get(i - 1)) && word(row.get(i + 1))
}

// Split the leaf `id` into a `dir` Split. `before` puts the new pane on the
// a-side (left/top); `ratio_a` is child-a's fraction of the split.
fn insert_split_at(node: &mut Node, id: PaneId, dir: Dir, new_id: PaneId, before: bool, ratio_a: f32) -> bool {
	match node {
		Node::Leaf(i) if *i == id => {
			let old = *i;
			let (first, second) = if before { (new_id, old) } else { (old, new_id) };
			*node = Node::Split { dir, ratio: ratio_a, manual: false, first: Box::new(Node::Leaf(first)), second: Box::new(Node::Leaf(second)) };
			true
		}
		Node::Leaf(_) => false,
		Node::Split { first, second, .. } => insert_split_at(first, id, dir, new_id, before, ratio_a) || insert_split_at(second, id, dir, new_id, before, ratio_a),
	}
}

// Put leaf `new_id` beside leaf `id`. A given share is kept: the split counts as
// sized by hand, so no later split in its run evens it out. With none the new
// pane takes half, then the same-direction run it joined is evened out, unless a
// divider in it was sized by hand (then successive splits stay 50/50).
fn place_split(root: &mut Node, id: PaneId, dir: Dir, new_id: PaneId, before: bool, new_ratio: Option<f32>) -> bool {
	let share = new_ratio.unwrap_or(0.5);
	// the first child's ratio: if the new pane is first (before) it takes the share, else
	// the first is the old pane and keeps the remainder
	let ratio_a = if before { share } else { 1.0 - share };
	if !insert_split_at(root, id, dir, new_id, before, ratio_a.clamp(0.05, 0.95)) {
		return false;
	}
	if new_ratio.is_none() {
		equalize_dir_run(root, new_id, dir);
	} else if let Some(path) = path_to(root, new_id)
		&& let Node::Split { manual, .. } = node_at_mut(root, &path[..path.len() - 1])
	{
		*manual = true;
	}
	true
}

// Path (false = first child, true = second) from `node` down to leaf `id`, if present.
fn path_to(node: &Node, id: PaneId) -> Option<Vec<bool>> {
	match node {
		Node::Leaf(i) => (*i == id).then(Vec::new),
		Node::Split { first, second, .. } => {
			if let Some(mut path) = path_to(first, id) {
				path.insert(0, false);
				return Some(path);
			}
			if let Some(mut path) = path_to(second, id) {
				path.insert(0, true);
				return Some(path);
			}
			None
		}
	}
}

// Follow `path` from `node` (defensively stops at a leaf).
fn node_at_mut<'a>(mut node: &'a mut Node, path: &[bool]) -> &'a mut Node {
	for &take_second in path {
		let Node::Split { first, second, .. } = node else {
			break;
		};
		node = if take_second { second } else { first };
	}
	node
}

// Is the node at `path` a Split oriented along `dir`?
fn is_dir_split(root: &Node, path: &[bool], dir: Dir) -> bool {
	let mut node = root;
	for &take_second in path {
		let Node::Split { first, second, .. } = node else {
			return false;
		};
		node = if take_second { second } else { first };
	}
	matches!(node, Node::Split { dir: node_dir, .. } if *node_dir == dir)
}

// Leaves in the same-direction run rooted at `node`: a nested `dir` split counts
// its members; a leaf or a differently-oriented split counts as one unit (its own
// internal layout is separate).
fn group_leaf_count(node: &Node, dir: Dir) -> usize {
	match node {
		Node::Split { dir: node_dir, first, second, .. } if *node_dir == dir => group_leaf_count(first, dir) + group_leaf_count(second, dir),
		_ => 1,
	}
}

// Has any divider in the same-direction run been hand-dragged?
fn group_has_manual(node: &Node, dir: Dir) -> bool {
	match node {
		Node::Split { dir: node_dir, manual, first, second, .. } if *node_dir == dir => *manual || group_has_manual(first, dir) || group_has_manual(second, dir),
		_ => false,
	}
}

// Set every ratio in the same-direction run so all its member leaves are equal:
// a split gives its first child a share proportional to the leaves under it.
fn equalize(node: &mut Node, dir: Dir) {
	if let Node::Split { dir: node_dir, ratio, first, second, .. } = node
		&& *node_dir == dir
	{
		let leaves_a = group_leaf_count(first, dir);
		let leaves_b = group_leaf_count(second, dir);
		*ratio = leaves_a as f32 / (leaves_a + leaves_b) as f32;
		equalize(first, dir);
		equalize(second, dir);
	}
}

// After splitting to create leaf `id` along `dir`, even out the whole
// same-direction run it joined, unless a divider in that run was dragged by
// hand. Then the run keeps its sizes and the new 50/50 split stands.
fn equalize_dir_run(root: &mut Node, id: PaneId, dir: Dir) {
	let Some(path) = path_to(root, id) else {
		return;
	};
	if path.is_empty() {
		return; // the tree is a lone leaf
	}
	// walk up from the new pane's parent while ancestors stay same-direction; that
	// topmost same-direction split is the run's root
	let mut k = path.len() - 1;
	while k > 0 && is_dir_split(root, &path[..k - 1], dir) {
		k -= 1;
	}
	let top = node_at_mut(root, &path[..k]);
	if !group_has_manual(top, dir) {
		equalize(top, dir);
	}
}

fn prune(node: Node, id: PaneId) -> Option<Node> {
	match node {
		Node::Leaf(i) if i == id => None,
		Node::Leaf(i) => Some(Node::Leaf(i)),
		Node::Split { dir, ratio, manual, first, second } => {
			let pruned_a = prune(*first, id);
			let pruned_b = prune(*second, id);
			match (pruned_a, pruned_b) {
				(Some(first), Some(second)) => Some(Node::Split { dir, ratio, manual, first: Box::new(first), second: Box::new(second) }),
				(Some(survivor), None) | (None, Some(survivor)) => Some(survivor),
				(None, None) => None,
			}
		}
	}
}

fn first_leaf(node: &Node) -> PaneId {
	match node {
		Node::Leaf(id) => *id,
		Node::Split { first, .. } => first_leaf(first),
	}
}

fn layout(node: &Node, area: Rect, scale: f32, out: &mut Vec<(PaneId, Rect)>) {
	match node {
		Node::Leaf(id) => out.push((*id, area)),
		Node::Split { dir, ratio, first, second, .. } => {
			let (a_area, b_area) = child_areas(area, *dir, *ratio, scale);
			layout(first, a_area, scale, out);
			layout(second, b_area, scale, out);
		}
	}
}

// The 2 child rects of a split, with the gap strip between them. The gap is
// DIP, so the divider keeps its weight as the display's scale factor rises.
fn child_areas(area: Rect, dir: Dir, ratio: f32, scale: f32) -> (Rect, Rect) {
	let gap = config::dip(config::PANE_GAP_PX, scale);
	match dir {
		Dir::Vertical => {
			let a_width = ((area.w - gap) * ratio).floor();
			(Rect { x: area.x, y: area.y, w: a_width, h: area.h }, Rect { x: area.x + a_width + gap, y: area.y, w: area.w - gap - a_width, h: area.h })
		}
		Dir::Horizontal => {
			let a_height = ((area.h - gap) * ratio).floor();
			(Rect { x: area.x, y: area.y, w: area.w, h: a_height }, Rect { x: area.x, y: area.y + a_height + gap, w: area.w, h: area.h - gap - a_height })
		}
	}
}

// Find the split whose divider is under (x, y), within a grab tolerance.
// Returns a path of child choices (false = first, true = second) from the root to that
// split, plus its orientation (for the resize cursor).
fn divider_at(node: &Node, area: Rect, x: f32, y: f32, scale: f32, path: &mut Vec<bool>) -> Option<Dir> {
	let Node::Split { dir, ratio, first, second, .. } = node else {
		return None;
	};
	let (a_area, b_area) = child_areas(area, *dir, *ratio, scale);
	let tol = config::dip(config::DIVIDER_GRAB_PX, scale);
	let on_divider = match dir {
		Dir::Vertical => x >= a_area.x + a_area.w - tol && x <= b_area.x + tol && y >= area.y && y <= area.y + area.h,
		Dir::Horizontal => y >= a_area.y + a_area.h - tol && y <= b_area.y + tol && x >= area.x && x <= area.x + area.w,
	};
	if on_divider {
		return Some(*dir);
	}
	if a_area.contains(x, y) {
		path.push(false);
		if let Some(found_dir) = divider_at(first, a_area, x, y, scale, path) {
			return Some(found_dir);
		}
		path.pop();
	}
	if b_area.contains(x, y) {
		path.push(true);
		if let Some(found_dir) = divider_at(second, b_area, x, y, scale, path) {
			return Some(found_dir);
		}
		path.pop();
	}
	None
}

// Walk `path` to a split node and set its ratio from the mouse position.
fn set_ratio(node: &mut Node, area: Rect, path: &[bool], x: f32, y: f32, scale: f32) {
	let Node::Split { dir, ratio, manual, first, second } = node else {
		return;
	};
	if let [take_second, rest @ ..] = path {
		let (a_area, b_area) = child_areas(area, *dir, *ratio, scale);
		if *take_second {
			set_ratio(second, b_area, rest, x, y, scale);
		} else {
			set_ratio(first, a_area, rest, x, y, scale);
		}
		return;
	}
	let gap = config::dip(config::PANE_GAP_PX, scale);
	let new_ratio = match dir {
		Dir::Vertical => (x - area.x) / (area.w - gap),
		Dir::Horizontal => (y - area.y) / (area.h - gap),
	};
	*ratio = new_ratio.clamp(0.05, 0.95);
	*manual = true; // dragged: stop auto even-distribution for this run
}

// Lines the output ease has to cover this frame: the scrollback's growth, or
// with the scrollback full, the engine's own count of whole-screen scrolls.
fn output_advance(alt: bool, follow: bool, grew: usize, pushed: usize) -> usize {
	if follow && !alt { grew.max(pushed) } else { grew }
}

// Lines went to history, yet the screen came back as it was and none of what
// it showed went up with them: a repaint, not a scroll. flatpak redraws its
// table from the top every tick, and a table taller than the screen pushes
// about a screenful of rewrapped rows into history each time. Returns how far
// the picture moved, now and then a row. A cell that widens a column respaces
// every row, so rows also match by skeleton, in place only. A row that dropped
// off the history counts for neither side.
fn repaint_shift(grid: &Grid<Cell>, last: &[u64], last_skel: &[u64], k: usize, cols: usize, blank: u64) -> Option<usize> {
	let n = last.len();
	if k == 0 || n != grid.screen_lines() {
		return None;
	}
	let print = |line: i32| row_print(&grid[Line(line)], cols);
	let oldest = -(grid.history_size() as i32);
	let (mut inked, mut checked, mut moved) = (0usize, 0usize, 0usize);
	for (i, &was) in last.iter().enumerate() {
		if was == blank {
			continue;
		}
		inked += 1;
		let src = i as i32 - k as i32;
		if src >= oldest {
			checked += 1;
			if print(src) == was {
				moved += 1;
			}
		}
	}
	if inked < MOVED_MIN || checked < MOVED_MIN || moved * 4 >= checked {
		return None;
	}
	// every shift below compares against the same screen rows, so print them once
	let now: Vec<u64> = (0..n as i32).map(print).collect();
	let same = |shift: usize| last.iter().enumerate().skip(shift).filter(|&(i, &was)| was != blank && now[i - shift] == was).count();
	let (shift, held) = (0..k.min(APP_SCROLL_MAX + 1).min(n)).map(|shift| (shift, same(shift))).fold((0, 0), |best, next| if next.1 > best.1 { next } else { best });
	if held * 2 >= inked {
		return Some(shift);
	}
	if last_skel.len() != n {
		return None;
	}
	let respaced = (0..n).filter(|&i| last[i] != blank && row_skel(&grid[Line(i as i32)], cols) == last_skel[i]).count();
	(respaced * 2 >= inked).then_some(0)
}

// What went into history since the last build: the depth's growth
// (`pushed_since`), the engine's count of lines sent off the top, and, when the
// screen was cleared, how many of those came after the clear. `was_blank`: the
// last frame's screen had no ink.
#[derive(Debug, Clone, Copy, Default)]
struct Output {
	grew: usize,
	pushed: usize,
	since_clear: Option<usize>,
	was_blank: bool,
}

// Whether the k lines that went up last are all blank. A line no longer in
// the history can't say, so it counts as ink.
fn blank_went_up(grid: &Grid<Cell>, k: usize, cols: usize, blank: u64) -> bool {
	k <= grid.history_size() && (1..=k).all(|i| row_print(&grid[Line(-(i as i32))], cols) == blank)
}

// The output ease's share of a build: whether the view follows the bottom, the
// lines this frame advanced, and whether the ease was already chasing before
// any nudge. A cut frame never nudges: the depth an alt-screen exit gives back,
// or the backlog a frozen pane took while hidden, isn't output to ease through.
// A clear shows at once, whatever the scrollback has: the view snaps, and
// only the lines that went up after the clear ease, never into the screen it
// cleared. A repaint (`repaint`, asked with the advance) eases only as far as
// its picture moved, after a snap to the bottom, so no ease left over from
// earlier output scrolls through what the repaint pushed. Blank lines that went
// up from a blank screen (`blank_up`, asked with a count) move nothing anyone
// saw, so a view at rest stays put. ble.sh draws a prompt that wraps at the top
// of the screen with insert- and delete-line, and the delete at the top row
// sends 2 blank lines up, which made `clear` ease (2026101310563297).
fn ease_output(scroll: &mut Scroll, alt: bool, cut: bool, output: Output, lines: usize, repaint: impl FnOnce(usize) -> Option<usize>, blank_up: impl Fn(usize) -> bool) -> (bool, usize, bool) {
	let follow = scroll.following();
	// Lines that go up while the view is parked in the scrollback take the text being read with them. The engine raises its display offset to match, and the build snaps the grid back to `desired_offset`, so without this the text slid away a line per line printed (2026112016030002).
	// With the scrollback full the depth stays flat, so only the engine's count includes them. On a cut it's the only one to go by, since leaving the alt screen gives the whole depth back as growth.
	// Find may have counted some of them already.
	let went_up = scroll.take_uncounted(if cut { output.pushed } else { output.grew.max(output.pushed) });
	if !follow && !alt {
		scroll.keep_place(went_up as f32);
	}
	let advanced = output_advance(alt, follow, output.grew, output.pushed);
	// read before the nudge: a band is measured fresh when the ease was at rest
	let was_chasing = scroll.chasing_output();
	if let Some(after) = output.since_clear.filter(|_| follow && !cut && !alt) {
		scroll.snap();
		// the screen a clear leaves is blank
		if after > 0 && !blank_up(after) {
			scroll.nudge_output_within(after as f32, lines as f32);
		}
	} else if advanced > 0 && follow && !cut && !(output.was_blank && !was_chasing && blank_up(advanced)) {
		match repaint(advanced).filter(|_| !alt) {
			Some(shift) => {
				scroll.snap();
				if shift > 0 {
					scroll.nudge_output(shift as f32, lines as f32);
				}
			}
			// a find that ended at the bottom has moved the view by some of these
			None if went_up > 0 => scroll.nudge_output(advanced.min(went_up) as f32, lines as f32),
			None => {}
		}
	}
	(follow, advanced, was_chasing)
}

// What the engine's scroll record means for this frame's slide: the signed
// step, or None when the output ease owns the motion (`advanced` > 0) or
// nothing on screen can show it (a region scroll while scrolled back).
fn ledger_step(alt: bool, follow: bool, advanced: usize, whole_screen: bool, scrolled: i32) -> Option<i32> {
	if scrolled == 0 || advanced > 0 {
		return None;
	}
	(alt || (follow && !whole_screen)).then_some(scrolled)
}

// A recorded scroll is only worth easing when something visible moved: a row
// with ink on screen before it (`last`, the previous frame's styled rows) that
// is now where the scroll put it (`arrived(from, to)`), or one that left
// (`chunk`). ble.sh makes room for its prompt with insert- and delete-line on
// the blank rows under the cursor; the engine records that as a region scroll,
// and sliding it drags the prompt drawn right after down from behind the rows
// above. Redrawing a prompt already on screen, it erases the old one first, in
// the same write, so those rows had ink last frame and none when they moved
// (2026101415085143). A turnover past the region's height is a scroll whatever
// was there (a burst into a fresh tmux pane), and a snapshot of another shape
// can't say.
fn slide_is_visible(step: i32, region: &std::ops::Range<usize>, last: &[Vec<StripCell>], chunk: &[Vec<StripCell>], arrived: impl Fn(usize, usize) -> bool) -> bool {
	let height = region.end.saturating_sub(region.start);
	let moved = step.unsigned_abs() as usize;
	if moved > height || last.len() < region.end {
		return true;
	}
	let sources = if step > 0 { region.start + moved..region.end } else { region.start..region.end - moved };
	chunk.iter().any(|r| has_ink(r))
		|| sources.into_iter().any(|from| {
			let to = if step > 0 { from - moved } else { from + moved };
			has_ink(&last[from]) && arrived(from, to)
		})
}

// A region scrolled up whole and left all but blank is a clear. tmux never
// passes a clear on: it scrolls away the rows of its pane under the prompt's
// line, since its status line keeps it from erasing to the bottom
// (2026101611321631). A burst scrolls the pane away whole as well, then fills
// it, so the region has to be mostly blank. The shell's prompt may already be
// back at its top. A frame that falls in the first few rows of a burst's draw
// reads as a clear too, and shows that screenful at once.
fn region_wiped(step: i32, region: &std::ops::Range<usize>, inked: impl Fn(usize) -> bool) -> bool {
	let height = region.len();
	if height == 0 || step <= 0 || (step as usize) < height {
		return false;
	}
	region.clone().filter(|&i| inked(i)).count() * 4 <= height.max(8)
}

fn has_ink(row: &[StripCell]) -> bool {
	row.iter().any(|c| c.c != ' ' || c.bg.is_some())
}

// A recorded scroll down whose rows pushed off the bottom were blank: room, per
// SLIDE_DOWN_INTO_ROOM. Blank both in the last frame (`last`) and as the engine
// kept them (`chunk`). less blanks its prompt row and scrolls back in one write,
// so the kept row alone reads as room. The region has to reach the bottom of the
// screen: vim and nano scroll back inside a region above their own status rows,
// and a blank file line leaving it isn't room.
fn ledger_makes_room(step: i32, region: &std::ops::Range<usize>, lines: usize, last: &[Vec<StripCell>], chunk: &[Vec<StripCell>]) -> bool {
	let k = (step.unsigned_abs() as usize).min(region.len());
	step < 0 && region.end == lines && last.len() == lines && !last[region.end - k..].iter().any(|r| has_ink(r)) && !chunk.is_empty() && !chunk.iter().any(|r| has_ink(r))
}

// The same rule for a shift read off the row fingerprints, which is how an app
// that repaints its frame shows up (muffer's input box on the normal screen).
// The rows the shift pushed out of its span, and every row under them, were
// blank in the last frame.
fn shift_makes_room(cur: &[u64], last: &[u64], shift: i32, blank: u64) -> bool {
	let k = shift.unsigned_abs() as usize;
	if shift >= 0 {
		return false;
	}
	match translate_span(cur, last, shift) {
		Some((_, hi)) if hi + 1 >= k => last[hi + 1 - k..].iter().all(|&r| r == blank),
		_ => false,
	}
}

// Rows at the strip-side edge of a recorded region scroll that the scroll doesn't
// account for: an overlay the app repaints over the region's edge after
// moving it, like muffer's "1 new message" pill (the ledger path's side of
// `slide_bands`). Counted from the edge, and only when the row past them did
// move as recorded, so a frame repainted wholesale counts nothing.
fn repainted_edge(cur: &[u64], last: &[u64], region: &std::ops::Range<usize>, step: i32) -> usize {
	let n = cur.len();
	let k = step.unsigned_abs() as usize;
	let height = region.end.saturating_sub(region.start);
	if last.len() != n || region.end > n || k == 0 || k >= height {
		return 0;
	}
	let cap = height / 4;
	for over in 0..=cap {
		let moved = if step > 0 {
			let i = region.start + over;
			i + k < region.end && cur[i] == last[i + k]
		} else {
			let i = region.end - 1 - over;
			i >= region.start + k && cur[i] == last[i - k]
		};
		if moved {
			return over;
		}
	}
	0
}

// The columns of an overlay that sits still over scrolling text: stretches that read the same in 2 frames of one screen row, with enough ink in them that the text sliding under (`text`, what the scroll alone would have in one of the 2) doesn't account for. Lines of a listing often match in places, so ink that `text` has too doesn't count, and at the ends of a stretch it isn't part of the overlay. The second cell of a wide character goes with the first, so no stretch starts on one.
fn overlay_cols(now: &[StripCell], was: &[StripCell], text: &[StripCell]) -> Vec<std::ops::Range<usize>> {
	const INK_MIN: usize = 4;
	let inked = |cell: &StripCell| cell.c != ' ' || cell.bg.is_some() || cell.wide == 0;
	let mut found = Vec::new();
	let (mut start, mut ink, mut blanks) = (0, 0, 0);
	let (mut first, mut last) = (0, 0);
	let cols = now.len().min(was.len()).min(text.len());
	for col in 0..=cols {
		let same = col < cols && now[col] == was[col] && (col > start || now[col].wide != 0);
		blanks = if same && !inked(&now[col]) { blanks + 1 } else { 0 };
		if same && blanks < 2 {
			if inked(&now[col]) && now[col] != text[col] {
				first = if ink == 0 { col } else { first };
				(last, ink) = (col, ink + 1);
			}
			continue;
		}
		if ink >= INK_MIN {
			let half = now.get(last + 1).is_some_and(|cell| cell.wide == 0);
			found.push(first..last + 1 + usize::from(half));
		}
		(start, ink) = (col + 1, 0);
	}
	found
}

// The rows a step hands the strip, out of last frame's cells. The rows are moved out rather than cloned, since `last_cells` is replaced whole after the step and snapshot_rows recycles emptied slots. An overlay already on a row is wiped off, or it'd show a second time in the reveal. It's told from the text by the first line past the held rows, since an overlay's own rows can read alike. Returns nothing for a stale or resized snapshot, so the strip isn't filled on that step.
fn take_rows(last_cells: &mut [Vec<StripCell>], cells: &[Vec<StripCell>], range: std::ops::Range<usize>, step: i32, held: (usize, usize)) -> Vec<Vec<StripCell>> {
	if last_cells.len() != cells.len() || last_cells.first().map(Vec::len) != cells.first().map(Vec::len) {
		return Vec::new();
	}
	let overlay = |row: usize| {
		let on_hold = |i: usize| if step > 0 { i < held.0 } else { i >= cells.len().saturating_sub(held.1) };
		let froms = std::iter::successors(row.checked_add_signed(step as isize), |i| i.checked_add_signed(step as isize));
		let text = froms.map_while(|i| Some((i, last_cells.get(i)?))).find(|&(i, text)| !on_hold(i) && has_ink(text));
		text.map_or_else(Vec::new, |(_, text)| overlay_cols(&cells[row], &last_cells[row], text))
	};
	let wipe: Vec<_> = range.clone().map(|row| if step == 0 { Vec::new() } else { overlay(row) }).collect();
	let mut rows: Vec<Vec<StripCell>> = last_cells[range].iter_mut().map(std::mem::take).collect();
	for (row, cols) in rows.iter_mut().zip(wipe) {
		for span in cols {
			for cell in &mut row[span] {
				*cell = StripCell { c: ' ', fg: cell.fg, bg: None, bold: false, italic: false, wide: 1, rules: CellRules::default() };
			}
		}
	}
	rows
}

// Whether a row is the text it should be, `text`, give or take a scrollbar cell or a few digits of a counter. An overlay hides or adds a word at least, or leaves nothing of the text.
fn came_along(row: &[StripCell], text: &[StripCell]) -> bool {
	let some = row.iter().zip(text).any(|(cell, was)| cell.c != ' ' && cell.c == was.c);
	some && overlay_cols(row, row, text).is_empty() && overlay_cols(text, text, row).is_empty()
}

// This frame's rows beside last frame's, as fingerprints and as cells, for working out which rows a slide holds still. `held` is the rows held at the top and at the bottom. They may grow while a slide runs, since an overlay can be drawn a frame or more after the scroll it belongs to (muffer's "Jump to bottom"), but they never shrink, or a held row would drop back into the moving text. An overlay is always looked for from `edges`, where the sliding region started out, top and one past the bottom. Looking on from the rows already held let every step add its own.
struct StepRows<'a> {
	cur: &'a [u64],
	last: &'a [u64],
	cells: &'a [Vec<StripCell>],
	was: &'a [Vec<StripCell>],
}

impl StepRows<'_> {
	// The shift of a step with no scroll recorded, 0 for none. While a slide runs, `sliding` is its region, and a repaint that isn't clean enough to start a slide can still go on with it or turn it round.
	fn shift(&self, sliding: Option<(usize, usize)>) -> i32 {
		let clean = scroll_shift_signed(self.cur, self.last, APP_SCROLL_MAX);
		match sliding {
			Some(edges) if clean == 0 => self.rough_shift(edges, APP_SCROLL_MAX as i32),
			_ => clean,
		}
	}

	// `scroll_shift_signed` for text that changes as it moves, such as live counters. The rows that moved whole pick the shift. Then two thirds of the region's text has to line up with it, where a row that isn't what it was counts too when only a bit differs, and a quarter of the region at least. A share of the changed rows isn't enough to ask for, since a panel that moves over still text is all that changes.
	fn rough_shift(&self, (top, bottom): (usize, usize), max: i32) -> i32 {
		let lines = self.cur.len();
		if [self.last.len(), self.cells.len(), self.was.len()] != [lines; 3] || bottom > lines {
			return 0;
		}
		let changed = |i: usize| self.cur[i] != self.last[i];
		// each row, with the one it came from
		let pairs = |shift: i32| (top..bottom).filter_map(move |to| Some((to, to.checked_add_signed(shift as isize)?))).filter(|(_, from)| (top..bottom).contains(from));
		let whole = |shift: i32| pairs(shift).filter(|&(to, from)| self.cur[to] == self.last[from] && changed(to) && changed(from)).count();
		let (moved, _, shift) = (1..=max).flat_map(|k| [k, -k]).map(|shift| (whole(shift), -shift.abs(), shift)).max().unwrap_or_default();
		if moved < MOVED_MIN {
			return 0;
		}
		let text = || pairs(shift).filter(|&(to, from)| has_ink(&self.cells[to]) || has_ink(&self.was[from]));
		let along = text().filter(|&(to, from)| self.cur[to] == self.last[from] || changed(to) && came_along(&self.cells[to], &self.was[from])).count();
		if along * 3 >= text().count() * 2 && along * 4 >= bottom - top { shift } else { 0 }
	}

	// A step with no scroll recorded. The first one measures the bands from a clean diff. Measuring them again on each step moves them by a row whenever a blank or matching line is next to one, so later steps pass in the edges it found and only add overlays. Returns those edges and the rows that left.
	fn hold_inferred(&self, held: &mut (usize, usize), edges: Option<(usize, usize)>, shift: i32) -> ((usize, usize), std::ops::Range<usize>) {
		let lines = self.cur.len();
		let before = edges.map(|_| *held);
		let edges = edges.unwrap_or_else(|| {
			*held = slide_bands(self.cur, self.last, shift);
			(held.0, lines - held.1)
		});
		self.hold_overlays(held, edges, shift);
		(edges, leaving(*held, before, shift, lines))
	}

	// A step the engine recorded. The bands are the region's edges, except that a row at the edge away from the strip that reads the same as last frame is held too, such as the prompt less redraws after every scroll with no region of its own. The same text ends up in the same place either way. A blank row never counts, since a build can fall between an app's scroll and its draw of the freed row, as tmux flushes, and holding the row then makes its new line pop in while the rest slides. None when nothing is held on the strip's side, so the rows the engine kept are the ones to show.
	fn hold_recorded(&self, held: &mut (usize, usize), region: &std::ops::Range<usize>, step: i32, fresh: bool, sliding: bool, blank: u64) -> Option<std::ops::Range<usize>> {
		let lines = self.cur.len();
		// what a slide still running holds, unless it was in some other region
		let before = sliding.then_some(*held).filter(|&(top, bottom)| top < region.end && region.start < lines.saturating_sub(bottom));
		if fresh {
			let same = |i: usize| self.last.len() == lines && self.cur[i] == self.last[i] && self.cur[i] != blank;
			let (mut top, mut bottom) = (region.start, region.end);
			if step > 0 {
				while bottom > top + 1 && same(bottom - 1) {
					bottom -= 1;
				}
			} else {
				while top + 1 < bottom && same(top) {
					top += 1;
				}
			}
			let (held_top, held_bottom) = before.unwrap_or_default();
			*held = (top.max(held_top), (lines - bottom).max(held_bottom));
		}
		self.hold_overlays(held, (region.start, region.end), step);
		let pinned = if step > 0 { held.0 > region.start } else { lines - held.1 < region.end };
		pinned.then(|| leaving(*held, before, step, lines))
	}

	// A frame with no scroll while a slide runs. An overlay drawn over rows at the strip's edge is held, when the next row in didn't change, and the rows go to the strip as they were. A row the slide is still bringing in doesn't count when it was blank. It can be drawn late, and holding it makes it pop in. One that had text was drawn already, so what's on it now is an overlay, along with any blank row it covers, however far behind the slide is.
	fn hold_still(&self, held: &mut (usize, usize), edges: (usize, usize), dir: i8, app_off: f32) -> std::ops::Range<usize> {
		let (lines, (top, bottom)) = (self.cur.len(), edges);
		if [self.last.len(), self.cells.len(), self.was.len()] != [lines; 3] || bottom > lines || bottom <= top || held.0 + held.1 >= lines || dir == 0 {
			return 0..0;
		}
		let row = |n: usize| if dir > 0 { top + n } else { bottom - 1 - n };
		let height = bottom - top;
		let here = height.saturating_sub(app_off.abs().ceil() as usize);
		let changed = (0..=height / 4).find(|&n| n < height && self.cur[row(n)] == self.last[row(n)]).unwrap_or(0);
		let covered = (0..changed).take_while(|&n| !came_along(&self.cells[row(n)], &self.was[row(n)])).count();
		let over = if (0..covered).any(|n| has_ink(&self.was[row(n)])) { covered } else { covered.min(here) };
		let before = *held;
		if dir > 0 {
			held.0 = held.0.max(top + over);
			before.0..held.0
		} else {
			held.1 = held.1.max(lines - bottom + over);
			lines - held.1..lines - before.1
		}
	}

	fn hold_overlays(&self, held: &mut (usize, usize), edges: (usize, usize), step: i32) {
		let (lines, region) = (self.cur.len(), edges.0..edges.1);
		let (over, stayed) = (self.overlay_edge(&region, step, true), self.overlay_edge(&region, step, false));
		let (top, bottom) = if step > 0 { (over, stayed) } else { (stayed, over) };
		*held = (held.0.max(region.start + top), held.1.max(lines.saturating_sub(region.end) + bottom));
	}

	// Rows of an overlay at one edge of the region, the strip's or the one new rows come in at. When 2 of its rows read alike, the scroll seems to have taken one onto the other. So the count can start further in, when the rows before it show the same overlay.
	fn overlay_edge(&self, region: &std::ops::Range<usize>, step: i32, strip_side: bool) -> usize {
		let at_top = strip_side == (step > 0);
		let (inward, before) = if strip_side { (step, self.was) } else { (-step, self.cells) };
		let row = |n: usize| if at_top { region.start + n } else { region.end - 1 - n };
		let alike = |n: usize, of: usize| {
			let text = row(of).checked_add_signed(inward as isize).and_then(|from| before.get(from));
			text.is_some_and(|text| !overlay_cols(&self.cells[row(n)], &self.cells[row(of)], text).is_empty())
		};
		let found = (0..=region.len() / 4).find_map(|skip| {
			let rest = if at_top { region.start + skip..region.end } else { region.start..region.end - skip };
			let over = if strip_side { self.covered_edge(&rest, step) } else { self.stayed_edge(&rest, step) };
			(over > 0).then_some((skip, over))
		});
		found.filter(|&(skip, _)| (0..skip).all(|n| alike(n, skip))).map_or(0, |(skip, over)| skip + over)
	}

	// Rows of an overlay at the strip's edge. A row that isn't what the scroll put there can still be text with a bit of it changed, and that slides.
	fn covered_edge(&self, region: &std::ops::Range<usize>, step: i32) -> usize {
		let over = repainted_edge(self.cur, self.last, region, step);
		if [self.cells.len(), self.was.len()] != [self.cur.len(); 2] {
			return over;
		}
		let covered = |n: usize| {
			let row = if step > 0 { region.start + n } else { region.end - 1 - n };
			row.checked_add_signed(step as isize).and_then(|from| self.was.get(from)).is_some_and(|text| !came_along(&self.cells[row], text))
		};
		(0..over).take_while(|&n| covered(n)).count()
	}

	// Rows of an overlay at the edge new rows come in at, which would slide in from past the edge along with them. Such a row changes with the text under it, so only its cells can tell, and the old row must not have gone where the scroll took the rest.
	fn stayed_edge(&self, region: &std::ops::Range<usize>, step: i32) -> usize {
		let n = self.cur.len();
		if [self.last.len(), self.cells.len(), self.was.len()] != [n; 3] || region.end > n {
			return 0;
		}
		let stayed = |over: usize| {
			let row = if step > 0 { region.end - 1 - over } else { region.start + over };
			row.checked_add_signed(-step as isize).is_some_and(|to| region.contains(&to) && self.cur[to] != self.last[row] && !overlay_cols(&self.cells[row], &self.was[row], &self.cells[to]).is_empty())
		};
		(0..region.len() / 4).take_while(|&over| stayed(over)).count()
	}
}

// The whole screen in one fingerprint.
fn screen_print(grid: &Grid<Cell>, lines: usize, cols: usize) -> u64 {
	let mut rows = Vec::new();
	snapshot_rows_into(grid, lines, cols, None, &mut rows);
	rows_print(&rows)
}

fn rows_print(rows: &[u64]) -> u64 {
	rows.iter().fold(0xcbf2_9ce4_8422_2325, |print, row| (print ^ row).wrapping_mul(0x0100_0000_01b3))
}

// How long a program gets to draw for a new size. A tick of its status line, a scroll for the old size, or half the redraw can come first.
const REDRAW_WAIT: std::time::Duration = std::time::Duration::from_millis(250);

// A resize the program may still be drawing for: the screen as it left it, and whether the program has changed that yet.
struct Reflow {
	print: u64,
	at: std::time::Instant,
	drawn: bool,
}

impl Reflow {
	fn new(print: u64, at: std::time::Instant) -> Self {
		Self { print, at, drawn: false }
	}
}

// Whether a new size is still being drawn for, which is up to and including the first frame the program changes, and for REDRAW_WAIT at least. The resize moved the old text by itself, so next to that a frame can look like a scroll, or like rows held at the bottom.
fn redrawn_for_size(reflowed: &mut Option<Reflow>, rows: &[u64], now: std::time::Instant) -> bool {
	reflowed.take_if(|size| size.drawn && now.saturating_duration_since(size.at) >= REDRAW_WAIT);
	let Some(size) = reflowed else { return false };
	size.drawn |= size.print != rows_print(rows);
	true
}

// Where a frame's slide comes from.
#[derive(Clone, Copy)]
enum Moved {
	Recorded(i32),
	// nothing recorded, so the rows are compared
	Unrecorded,
	// no slide, and no rows newly held
	Unknown,
}

// Every slide starts here, so what rules one out goes in here too. A recorded scroll is exact, but the rows it's held against aren't when the size just changed.
fn what_moved(reflowed: &mut Option<Reflow>, rows: &[u64], now: std::time::Instant, step: Option<i32>, compare: bool) -> Moved {
	match step {
		_ if redrawn_for_size(reflowed, rows, now) => Moved::Unknown,
		Some(step) => Moved::Recorded(step),
		None if compare => Moved::Unrecorded,
		None => Moved::Unknown,
	}
}

// A slide goes when its strip does. One left easing without it shows background in the gap, and also goes on holding rows by edges that are no longer there.
fn end_slide(scroll: &mut Scroll, strip: &mut OffStrip) {
	scroll.cancel_app_scroll();
	strip.clear();
}

// The rows a step pushes past the held edge. When that edge moved in during the slide, the rows it took over are still on their way out, so they go along.
fn leaving(held: (usize, usize), before: Option<(usize, usize)>, step: i32, lines: usize) -> std::ops::Range<usize> {
	let range = vanished_range(step, held.0, held.1, lines);
	match before {
		Some((top, _)) if step > 0 => top.min(range.start)..range.end,
		Some((_, bottom)) if step < 0 => range.start..lines.saturating_sub(bottom).max(range.end),
		_ => range,
	}
}

// Whether this frame may read the row diff as a scroll (`scroll_shift_signed`).
// Only where the engine recorded none, since a recorded scroll is exact and
// handled first. Then always on the alt screen, and on the normal screen only
// on a repaint frame: following, with no scrollback growth. That's the ConPTY
// case, where a TUI's region scroll above a fixed input line arrives as an
// in-place repaint.
fn fingerprint_frame(alt: bool, follow: bool, grew: usize, scrolled: i32) -> bool {
	scrolled == 0 && (alt || (follow && grew == 0))
}

// Detect a clean vertical shift between 2 frames for the app-scroll slide, in
// either direction, up to `max` lines. +k is scrolled forward (content moved up
// k rows) and -k scrolled back. Full-screen apps keep static bands, a status or
// input line at the bottom (less, vim) and often a title bar at the top (nano,
// muffer), so the scrolling region is a middle block. For each k this counts
// the rows that shift cleanly anywhere (cur[i] == last[i+k]) and picks the k
// with the most. A shift counts only if a solid block shifts (>= `need`) and
// enough of those rows moved (>= MOVED_MIN), where a row moved only if the
// content showed up at its new place and left its old one. A static or blank
// field matches by position without scrolling, and easing it made apt and
// blank areas jitter. A row whose source still has the old content is a copy,
// and a repeated command's output on a half-empty screen looked like a perfect
// downward shift and slid new output down from under the prompt. A shift also
// has to explain the frame: at least two thirds of the changed rows beyond the
// k it reveals have to be rows it moved. An option list that swaps in a taller
// or shorter block for the highlighted entry only pushes the footer under it,
// so that relayout is rejected, while a real scroll explains nearly everything
// that changed. Otherwise 0, for an in-place redraw, a content change, or a
// jump bigger than `max`, and the caller cuts straight to it. 64-bit row
// fingerprints make a chance match too unlikely to need a contiguity check. It
// never guesses a full turnover, since easing what isn't a scroll looks wrong.
const MOVED_MIN: usize = 3; // a real scroll must move at least this many rows
fn scroll_shift_signed(cur: &[u64], last: &[u64], max: usize) -> i32 {
	let n = cur.len();
	if n == 0 || last.len() != n {
		return 0;
	}
	// a quarter of the screen, since static top+bottom bands shrink the middle
	let need = (n / 4).max(3);
	let changed = cur.iter().zip(last).filter(|(a, b)| a != b).count();
	let explains = |moved: usize, k: usize| moved * 3 >= changed.saturating_sub(k) * 2;
	let limit = max.min(n - 1);
	let (mut best, mut best_score) = (0i32, 0usize);
	for k in 1..=limit {
		// forward: content moved up k rows -> cur[i] == last[i+k]. Moved = the row
		// changed at its new position (i) and vacated its old one (i+k).
		let (mut matched, mut moved) = (0usize, 0usize);
		for i in 0..n - k {
			if cur[i] == last[i + k] {
				matched += 1;
				if cur[i] != last[i] && cur[i + k] != last[i + k] {
					moved += 1;
				}
			}
		}
		if matched >= need && moved >= MOVED_MIN && explains(moved, k) && matched > best_score {
			best_score = matched;
			best = k as i32;
		}
		// backward: content moved down k rows -> cur[i+k] == last[i]. Moved = changed
		// at the new position (i+k) and vacated the old one (i).
		let (mut matched, mut moved) = (0usize, 0usize);
		for i in 0..n - k {
			if cur[i + k] == last[i] {
				matched += 1;
				if cur[i + k] != last[i + k] && cur[i] != last[i] {
					moved += 1;
				}
			}
		}
		if matched >= need && moved >= MOVED_MIN && explains(moved, k) && matched > best_score {
			best_score = matched;
			best = -(k as i32);
		}
	}
	best
}

// Count the static (unchanged) rows at the top and bottom edges between 2
// frames: a fixed title bar (nano, muffer) above and a status or help band below
// the scrolling region. Returns (top, bottom), zeroed if they would meet or
// cover the whole screen with no scroll region between. Measured only on a
// gesture's first step (see build()), so the band edge can't jitter mid-scroll.
fn static_bands(cur: &[u64], last: &[u64]) -> (usize, usize) {
	let n = cur.len();
	if last.len() != n {
		return (0, 0);
	}
	let mut st = 0;
	while st < n && cur[st] == last[st] {
		st += 1;
	}
	let mut sb = 0;
	while sb < n && cur[n - 1 - sb] == last[n - 1 - sb] {
		sb += 1;
	}
	if st + sb >= n { (0, 0) } else { (st, sb) }
}

// The span a detected shift covers, as inclusive screen rows, or None if
// the shift explains nothing. A row a real scroll owns either translates cleanly
// or is one of the k rows the step reveals at the far edge; the span is the moved
// rows (widened outward through rows that merely match, since a blank line inside
// the region translates without ever counting as moved) plus that reveal.
fn translate_span(cur: &[u64], last: &[u64], shift: i32) -> Option<(usize, usize)> {
	let n = cur.len();
	let k = shift.unsigned_abs() as usize;
	if n == 0 || last.len() != n || k == 0 || k >= n {
		return None;
	}
	// Destination row of the pair anchored at i, and both tests, in destination
	// space: forward (shift > 0) moves content up, so dest == i; backward moves it
	// down, so dest == i + k.
	let matches = |dest: usize| {
		if shift > 0 { dest < n - k && cur[dest] == last[dest + k] } else { dest >= k && cur[dest] == last[dest - k] }
	};
	let (mut lo, mut hi) = (usize::MAX, 0usize);
	for i in 0..n - k {
		let (dest, src) = if shift > 0 { (i, i + k) } else { (i + k, i) };
		// moved = arrived at the new row and vacated the old one, as the detectors
		// count it: a copy left in place never established a scroll region
		if matches(dest) && cur[dest] != last[dest] && cur[src] != last[src] {
			lo = lo.min(dest);
			hi = hi.max(dest);
		}
	}
	if lo == usize::MAX {
		return None;
	}
	while lo > 0 && matches(lo - 1) {
		lo -= 1;
	}
	while hi + 1 < n && matches(hi + 1) {
		hi += 1;
	}
	if shift > 0 { Some((lo, (hi + k).min(n - 1))) } else { Some((lo.saturating_sub(k), hi)) }
}

// The rows a slide must not translate. `static_bands` finds them by "didn't
// change", which misses fixed-position chrome that changes while it sits still:
// muffer paints a "N new messages"/"Jump to bottom" pill at the bottom edge of its
// transcript, composited over the last region row, so that row differs every step,
// the unchanged-suffix walk stops below it, and the pill rode the ease, the same
// ghost the title bar used to make. So also pin whatever the shift's own extent
// leaves out. Combined by max, which is what makes this safe: a band can only grow,
// so no row that slid before starts sliding differently, and since the span always
// contains every moved row a band can never swallow one that scrolled.
// The span also takes in rows past its far edge that moved the same way, only
// further (`moved_further`).
fn slide_bands(cur: &[u64], last: &[u64], shift: i32) -> (usize, usize) {
	let n = cur.len();
	let (mut st, mut sb) = static_bands(cur, last);
	if let Some((top, bot)) = translate_span(cur, last, shift) {
		let (top, bot) = if shift > 0 { (top, bot + moved_further(cur, last, shift, bot)) } else { (top - moved_further(cur, last, shift, top), bot) };
		st = st.max(top);
		sb = sb.max(n - 1 - bot);
	}
	if st + sb >= n { (0, 0) } else { (st, sb) }
}

// Rows just past the span's far edge (`edge` is its last row that way) that moved
// in the shift's direction by more rows than it: muffer's input box collapses on
// Enter, so the entered lines climb further than the transcript above them. Left
// to the band, the message's lower lines snapped into place while the upper ones
// eased up under them. Sliding at the smaller shift they jump part of the way
// and ease the rest, and a row that moved further can never run backward.
fn moved_further(cur: &[u64], last: &[u64], shift: i32, edge: usize) -> usize {
	let n = cur.len();
	let k = shift.unsigned_abs() as usize;
	let mut best = 0;
	for s in k + 1..=APP_SCROLL_MAX.min(n.saturating_sub(1)) {
		let run = (0..)
			.map_while(|d| {
				let (i, src) = if shift > 0 {
					let i = edge + 1 + d;
					(i, i + s)
				} else {
					let i = edge.checked_sub(1 + d)?;
					(i, i.checked_sub(s)?)
				};
				(src < n && cur[i] == last[src] && cur[i] != last[i]).then_some(())
			})
			.count();
		best = best.max(run);
	}
	best
}

// Rows at the bottom a program redrew in place while `k` lines scrolled into
// history above them: a progress line, apt's status bar, a live block under a
// transcript. The output ease would drop them a row and slide them back. Rows
// under the step's span neither moved nor are new, but that alone would also hold
// the last chunk of plain output still, so one of them must be ink that stayed
// put. `region_hint` is the rows below a recorded scroll region, exact on its own.
fn output_band(cur: &[u64], last: &[u64], k: usize, region_hint: usize, blank: u64) -> usize {
	let n = cur.len();
	if k == 0 || k >= n || last.len() != n {
		return 0;
	}
	let content = match translate_span(cur, last, k as i32) {
		Some((_, bot)) => {
			let band = n - 1 - bot;
			let anchored = (n - band..n).any(|i| cur[i] != blank && cur[i] == last[i]);
			if anchored { band } else { 0 }
		}
		None => 0,
	};
	let band = region_hint.max(content);
	if band >= n / 2 { 0 } else { band }
}

// Unlike an app slide's bands (G8), the output band is re-measured every step but
// only grows while the ease runs. Continuous output keeps one ease going, so a
// band frozen at its first step stays 0 for the whole run when that step caught a
// half-drawn frame, and shrinking would drop a held row back into the eased text.
fn adopt_band(current: usize, measured: usize, easing: bool) -> usize {
	if easing { current.max(measured) } else { measured }
}

// Grid line drawn at `screen_row`. The output band shows the live bottom of the
// grid, which the scrolled view doesn't reach while the ease runs.
fn band_row_line(screen_row: i32, display_offset: i32, split_row: i32, ob: usize) -> i32 {
	if ob > 0 && screen_row >= split_row { screen_row } else { screen_row - display_offset }
}

// Is the strip over the overscan row? Only when the content slides up, since scrolling back puts the strip at the bottom. Without a title band, the overscan row moves with the content and is on top of the strip's last row, which on the normal screen is the same line. Its text is clipped there, but anything else would be drawn twice.
fn strip_over_overscan(app_off: f32, static_top: usize) -> bool {
	app_off > 0.0 && static_top == 0
}

mod find;
#[cfg(test)]
pub(crate) mod replay;
#[cfg(test)]
mod vhist_probe;

#[cfg(test)]
mod tests {
	use super::{APP_SCROLL_MAX, AttrsList, BAR_MIN_THUMB, BRACKET_REACH_ROWS, CURSOR_ALPHA, CURSOR_ALPHA_LIGHT, CURSOR_MAX_LAG, CellRules, CursorAnimation, DepthSampler, Dir, GColor, HandleGrab, LinkHit, Node, OffStrip, Output, PROMPT_SKEL_MIN, PauseState, Rect, RowClips, Rule, RuleSpan, SLIDE_TOP_BAND_APPS, Slide, StepRows, StripCell, Style, Weight, adopt_band, alloc_pane_id, band_row_line, bar_applies_to, bar_drag_lines, bar_pos_to_lines, bar_thumb_span, bar_track, bell_brighten, blank_went_up, bracket_reach, capture_grid_text, capture_start, cell_rules, cells_of, child_areas, clip_quad, cursor_alpha, cursor_cells, cursor_cycle, cursor_envelope, cursor_geometry, cursor_plate, cursor_slide_step, cursor_span, cursor_wake_after, debold_attrs, distinct_pair, divider_at, drop_hold_over, ease_output, edge_scroll_rate, equalize_dir_run, fingerprint_frame, fnv_row, fnv_row_skel, glide_to_full, grid_point, handle_is_dragged, handle_pos, has_ink, ink_color, is_selected, layout, ledger_makes_room, ledger_step, link_at, lock_for_frame, logical_line_bounds, minimap, mono_attrs, move_is_input, next_capture_poll, output_advance, output_band, pair_inside, pair_reach, paste_bytes, paste_payload, place_split, prompt_strip, pulse_env, push_back, push_cell_rules, pushed_since, render_char, repaint_shift, repainted_edge, resume_delay, same_char_pair, scroll_shift_signed, set_buffer_rows, set_ratio, shape_reach, shift_makes_room, shown_cursor_shape, skel_rows, slide_bands, slide_is_visible, snapshot_rows, span_quads, static_bands, strip_cell, strip_gaps, strip_line, strip_over_overscan, strip_rows, swap_leaves, take_rows, text_bounds, text_buffer_h, translate_span, underline_metrics, vanished_range, weld_region_clip, word_reach};
	use crate::{config, palette};
	use alacritty_terminal::event::{Event, EventListener};
	use alacritty_terminal::grid::Dimensions;
	use alacritty_terminal::index::{Column, Line, Point, Side};
	use alacritty_terminal::selection::{Selection, SelectionType};
	use alacritty_terminal::term::cell::Flags;
	use alacritty_terminal::term::{Config as TermConfig, Term};
	use alacritty_terminal::vte::ansi::{CursorShape, Processor};

	struct VoidListener;
	impl EventListener for VoidListener {
		fn send_event(&self, _e: Event) {}
	}

	// `glyphs` has this frame's keys into `glyph_cache`, and a font-size change
	// while the reader holds the term lease empties the cache with the keys still
	// in hand. Indexing there aborts the process; the draw skips instead.
	// Test ID: dcbdh
	#[test]
	fn a_glyph_whose_raster_went_away_is_skipped_not_indexed() {
		let body = include_str!("pane.rs").split("\nmod tests {").next().expect("the file above its own tests");
		assert!(!body.contains("glyph_cache[&"), "indexing aborts on a key the clear took out");
		assert!(body.contains("glyph_cache.get(&"), "the draw asks instead");
	}

	// Copy-on-output used to hold a core for the life of any command that printed
	// nothing: the settle deadline stayed in the past, so the loop woke on it
	// every pass and asked the shell again each time.
	// Test ID: dcbd8
	#[test]
	fn a_command_that_prints_nothing_does_not_spin_the_loop() {
		let settle = std::time::Duration::from_millis(300);
		let now = std::time::Instant::now();
		let long_ago = now.checked_sub(std::time::Duration::from_mins(1)).expect("a minute ago");
		// nothing printed for a minute, and a poll just found the shell still busy
		let next = next_capture_poll(long_ago, settle, now + super::CAPTURE_RETRY);
		assert!(next > now, "the next poll is in the future");
		// and once nothing has pushed it, the settle window is what decides
		assert_eq!(next_capture_poll(now, settle, long_ago), now + settle);
	}

	// A full-screen app has no scrollback of its own, so a bar there would have
	// nothing to show. Same answer when there's nothing to scroll.
	// Test ID: daqnc
	#[test]
	#[cfg_attr(miri, ignore = "too slow under Miri")]
	fn no_scrollbar_without_scrollback_or_on_the_alt_screen() {
		let mut cfg = crate::config::Settings { scrollbar: true, ..Default::default() };
		assert!(bar_applies_to(&cfg, false, 500.0), "normal screen with history");
		assert!(!bar_applies_to(&cfg, true, 500.0), "alt screen owns its screen");
		assert!(!bar_applies_to(&cfg, false, 0.0), "nothing to scroll");
		cfg.scrollbar = false;
		assert!(!bar_applies_to(&cfg, false, 500.0), "turned off");
	}

	// Dragging maps thumb position -> scroll position; they must be inverses,
	// or the thumb creeps away from the pointer over a long drag.
	// Test ID: daqnd
	#[test]
	fn thumb_position_round_trips_through_a_drag() {
		let (track_h, thickness, rows, max) = (400.0, 16.0, 40.0, 1000.0);
		for lines in [0.0, 1.0, 250.0, 999.0, 1000.0] {
			let (y, thumb_h) = bar_thumb_span(track_h, thickness, rows, max, lines);
			let back = bar_pos_to_lines(track_h, thumb_h, max, y);
			assert!((back - lines).abs() < 0.01, "{lines} lines -> y {y} -> {back} lines");
		}
		// bottom of the track is the bottom of the scrollback, top is the oldest line
		let (bottom, _) = bar_thumb_span(track_h, thickness, rows, max, 0.0);
		let (top, _) = bar_thumb_span(track_h, thickness, rows, max, max);
		assert!(top < bottom, "the oldest line sits at the top of the track");
		assert_eq!(top, 0.0);
	}

	// A thumb or marker drag while output arrives keeps the text under the view.
	// A parked view moves up with the lines that go up, and the drag goes on
	// from there. Before the fix the next pointer move set the place from the
	// pointer alone, which put the marker back by every line that went up, and
	// the thumb, over a deeper scrollback, by most of them (2026112017124593).
	// Test ID: dfjwf
	#[test]
	#[cfg_attr(miri, ignore = "too slow under Miri")]
	fn a_handle_drag_keeps_the_text_still_while_output_arrives() {
		let _g = config::test_store_lock();
		let cfg = config::Settings { minimap: true, ..config::Settings::default() };
		config::update(cfg.clone());
		let (track_h, thickness, rows) = (400.0, 16.0, 40.0);
		let map_geom = |max: f32| {
			let total = max as usize + rows as usize;
			let full = Rect { x: 0.0, y: 0.0, w: 400.0, h: track_h };
			let g = minimap::geom(full, 0.0, 1.0, &cfg, total, total, rows as usize, 0.0, false, true);
			(g.expect("a minimap"), total)
		};
		for full in [false, true] {
			let at = if full { "full" } else { "growing" };
			let mut s = crate::scroll::Scroll::new();
			s.set_max(1000.0);
			s.scroll_to(300.0);
			s.snap();
			let (thumb_y, _) = bar_thumb_span(track_h, thickness, rows, 1000.0, 300.0);
			let y = thumb_y + 5.0;
			let bar = HandleGrab::new(y, s.target_lines(), &s);
			let map = HandleGrab::new(y, s.visual_lines(), &s);
			// 5 lines go up: the scrollback grows by them, or stays full and drops 5
			let max = if full { 1000.0 } else { 1005.0 };
			s.set_max(max);
			s.keep_place(5.0);
			assert_eq!(s.target_lines(), 305.0, "{at}");
			let (_, thumb_h) = bar_thumb_span(track_h, thickness, rows, max, 305.0);
			let (from_y, from) = bar.from(&s);
			let still = bar_drag_lines(track_h, thumb_h, max, from, y - from_y);
			assert!((still - 305.0).abs() < 1e-3, "{at}: the thumb put the view at {still}");
			// 10 px up the track is 10 px' worth of the deeper scrollback back
			let up = bar_drag_lines(track_h, thumb_h, max, from, y - 10.0 - from_y);
			let want = 305.0 + 10.0 * max / (track_h - thumb_h);
			assert!((up - want).abs() < 1e-2, "{at}: {up}, wanted {want}");
			let (g, total) = map_geom(max);
			let still = minimap::drag_to(&g, total, total, rows as usize, map.from(&s), y, 1.0);
			assert!((still - 305.0).abs() < 1e-3, "{at}: the marker put the view at {still}");
		}
		// a view held at the top of a full scrollback doesn't move, so a drag
		// down from there moves it at once rather than after a dead stretch
		let mut s = crate::scroll::Scroll::new();
		s.set_max(1000.0);
		s.scroll_to(1000.0);
		s.snap();
		let bar = HandleGrab::new(0.0, 1000.0, &s);
		s.keep_place(5.0);
		assert_eq!(bar.from(&s), (0.0, 1000.0));
		let (_, thumb_h) = bar_thumb_span(track_h, thickness, rows, 1000.0, 1000.0);
		assert!(bar_drag_lines(track_h, thumb_h, 1000.0, 1000.0, 1.0) < 1000.0);
	}

	// Dragging either handle has to pin the other to it. The thumb and the marker
	// say the same thing, so one riding the pointer while the other chased the
	// ease read as the second one lagging.
	// Test ID: dcws4
	#[test]
	fn dragging_either_handle_pins_both_to_the_pointer() {
		assert!(handle_is_dragged(true, false), "bar drag pins the marker");
		assert!(handle_is_dragged(false, true), "marker drag pins the thumb");
		assert!(handle_is_dragged(true, true));
		assert!(!handle_is_dragged(false, false), "off a drag both ease");
	}

	// Letting a handle go must not hand it back to the text before the text has
	// arrived, or it springs back the way it came and then eases in again.
	// Test ID: dcwxh
	#[test]
	fn a_dropped_handle_waits_where_it_was_let_go() {
		// dropped at line 600, text still back at 480
		assert_eq!(handle_pos(false, true, 600.0, 480.0), 600.0);
		// still dragging: the same answer, by the other arm
		assert_eq!(handle_pos(true, false, 600.0, 480.0), 600.0);
		// no drag and no drop: the handle belongs to the text
		assert_eq!(handle_pos(false, false, 600.0, 480.0), 480.0);
	}

	// Test ID: dcwxj
	#[test]
	fn a_drop_hold_ends_when_the_text_arrives_or_the_target_moves() {
		assert!(!drop_hold_over(true, 600.0, 600.0), "text still traveling");
		assert!(drop_hold_over(false, 600.0, 600.0), "text has arrived");
		// a wheel, a jump, or output moved the target: the drop is stale
		assert!(drop_hold_over(true, 600.0, 540.0), "target moved away");
		assert!(!drop_hold_over(true, 600.0, 600.0 + config::SETTLE_EPS / 2.0), "a settled-size wobble is not a new gesture");
	}

	// A huge scrollback would grind the thumb down to an ungrabbable sliver.
	// Test ID: daqne
	#[test]
	fn thumb_never_shrinks_below_the_grab_minimum() {
		let thickness = 16.0;
		let (_, thumb_h) = bar_thumb_span(400.0, thickness, 40.0, 500_000.0, 0.0);
		assert!(thumb_h >= thickness * BAR_MIN_THUMB, "thumb_h={thumb_h}");
		// ... but it can never outgrow the track it rides in
		let (y, tall) = bar_thumb_span(20.0, thickness, 40.0, 1.0, 0.0);
		assert!(tall <= 20.0, "thumb_h={tall}");
		assert!(y >= 0.0);
	}

	// Test ID: d9vtm
	#[test]
	fn cursor_slide_catches_up_faster_when_farther() {
		let dt = 1.0 / 60.0;
		// one step covers more ground, proportionally, from a big lag than a small one
		let near = cursor_slide_step(0.0, 1.0, dt) / 1.0; // fraction of a 1-cell move
		let far = (cursor_slide_step(0.0, 20.0, dt) - 0.0) / 20.0; // fraction of a 20-cell move
		assert!(far > near, "a farther-behind cursor should close a larger fraction per step: near={near} far={far}");
		// monotone approach, never overshoots
		let next = cursor_slide_step(2.0, 5.0, dt);
		assert!(next > 2.0 && next < 5.0, "eases toward target without overshoot: {next}");
	}

	// Test ID: d9vtn
	#[test]
	fn cursor_slide_never_trails_past_the_cap() {
		// A tiny dt (high refresh) closes little of a big gap per step, so the clamp
		// engages: whatever the frame rate, the cursor sits at most CURSOR_MAX_LAG behind.
		let tiny = 0.001;
		let next = cursor_slide_step(0.0, 40.0, tiny);
		assert!((40.0 - next) <= CURSOR_MAX_LAG + 0.001, "lag capped at {CURSOR_MAX_LAG}, got {}", 40.0 - next);
		// symmetric for a leftward jump
		let back = cursor_slide_step(40.0, 0.0, tiny);
		assert!(back <= CURSOR_MAX_LAG + 0.001, "leftward lag capped too: {back}");
	}

	// A TUI hides the cursor to repaint (CSI ?25l) and parks it wherever the paint
	// ended, often the far bottom-right cell. Ignoring DECTCEM draws a cursor at
	// that spot, alternating with the real one at repaint rate, which is faster
	// than any blink. Visibility is a mode, and the shape says nothing about it.
	// Test ID: dbfjh
	#[test]
	fn a_hidden_cursor_is_not_drawn_where_the_app_parked_it() {
		let shape = |t: &Term<VoidListener>| shown_cursor_shape(*t.mode(), t.cursor_style().shape);
		let mut term = term_fed(20, 6, 0, "");
		assert_ne!(shape(&term), CursorShape::Hidden, "shown until an app says otherwise");

		// hide, then park at the bottom-right the way a repaint leaves it
		feed(&mut term, "\x1b[?25l\x1b[6;20H");
		assert_eq!(shape(&term), CursorShape::Hidden, "hidden while the app repaints");
		feed(&mut term, "\x1b[?25h");
		assert_ne!(shape(&term), CursorShape::Hidden, "back when the app shows it again");

		// a shape the app set (DECSCUSR) survives while shown and is still hidden
		// while the cursor is, since the 2 are independent
		feed(&mut term, "\x1b[5 q");
		assert_eq!(shape(&term), CursorShape::Beam, "DECSCUSR beam");
		feed(&mut term, "\x1b[?25l");
		assert_eq!(shape(&term), CursorShape::Hidden, "hidden outranks the shape");
	}

	// Combining marks all go on the one cell before them, and nothing that trims
	// the scrollback ever trims a cell. The 0.26.0 engine kept every one, so a
	// program printing them in a loop grew the terminal until it was killed.
	// Test ID: dcnm4
	#[test]
	fn combining_marks_on_one_cell_are_capped() {
		let flood = format!("a{}", "\u{301}".repeat(10_000));
		let term = term_fed(10, 2, 0, &flood);
		let kept = term.grid()[Line(0)][Column(0)].zerowidth().map_or(0, <[char]>::len);
		assert!(kept <= 16, "one cell kept {kept} combining marks");

		let accented = term_fed(10, 2, 0, "e\u{301}");
		assert_eq!(accented.grid()[Line(0)][Column(0)].zerowidth(), Some(&['\u{301}'][..]), "an ordinary accent is kept");
	}

	// Test ID: dgyst
	#[test]
	fn a_word_like_a_path_sheds_its_sentence_period() {
		let picked = |cols: usize, line: &str, click: usize| {
			let mut term = term_fed(cols, 6, 0, line);
			let at = Point::new(Line((click / cols) as i32), Column(click % cols));
			let (start, end) = word_reach(&term, at)?;
			let mut sel = Selection::new(SelectionType::Simple, start, Side::Left);
			sel.update(end, Side::Right);
			term.selection = Some(sel);
			term.selection_to_string()
		};
		assert_eq!(picked(40, "see src/main.rs. Then", 6).as_deref(), Some("src/main.rs"));
		assert_eq!(picked(40, "see src/main.rs. Then", 15).as_deref(), Some("src/main.rs"), "a click on the period");
		assert_eq!(picked(40, "see www.example.com.", 6).as_deref(), Some("www.example.com"));
		// across a wrap, with the period alone on the second row
		assert_eq!(picked(8, "ab/c.txt.", 1).as_deref(), Some("ab/c.txt"));
		// wide characters, the last one right before the period
		assert_eq!(picked(40, "src/数据.", 1).as_deref(), Some("src/数据"));
		assert_eq!(picked(40, "all done. Then", 5), None);
		assert_eq!(picked(40, "cd ../.. now", 4), None);
		assert_eq!(picked(40, "see src/main.rs now", 6), None);
	}

	// Test ID: dgysv
	#[test]
	fn a_path_alone_in_a_pair_sheds_its_sentence_period() {
		let text = |line: &str| {
			let r = row(line);
			let (s, e) = pair_inside(&r, 3, PAIRS).unwrap();
			r[s..=e].iter().collect::<String>()
		};
		assert_eq!(text("(src/main.rs.)"), "src/main.rs");
		assert_eq!(text("(see src/main.rs.)"), "see src/main.rs.", "a phrase stays whole");
		assert_eq!(text("(done.)"), "done.");
	}

	// The second half of a wide character isn't a space between words.
	// Test ID: dgyt7
	#[test]
	fn a_path_with_wide_characters_alone_in_a_pair_sheds_its_sentence_period() {
		let picked = |line: &str, click: usize, pairs: &[(char, char)]| {
			let mut term = term_fed(40, 2, 0, line);
			let (start, end) = pair_reach(term.grid(), Point::new(Line(0), Column(click)), pairs)?;
			let mut sel = Selection::new(SelectionType::Simple, start, Side::Left);
			sel.update(end, Side::Right);
			term.selection = Some(sel);
			term.selection_to_string()
		};
		assert_eq!(picked("(src/数据.)", 2, PAIRS).as_deref(), Some("src/数据"));
		assert_eq!(picked("(src/数据.)", 6, PAIRS).as_deref(), Some("src/数据"), "a click on a second half");
		assert_eq!(picked("(数据/a.txt.)", 7, PAIRS).as_deref(), Some("数据/a.txt"));
		assert_eq!(picked("( src/数据 )", 3, PAIRS).as_deref(), Some("src/数据"));
		assert_eq!(picked("(see src/数据.)", 2, PAIRS).as_deref(), Some("see src/数据."), "a phrase stays whole");
		assert_eq!(picked("(数据.)", 2, PAIRS).as_deref(), Some("数据."), "so does a plain word");
		assert_eq!(picked("(数.数.)", 2, PAIRS).as_deref(), Some("数.数."), "and an abbreviation");
		// a wide opener has a second half too
		assert_eq!(picked("（src/a.）", 4, &[('（', '）')]).as_deref(), Some("src/a"));
	}

	// What a double-click takes in the text a terminal shows most, through every rule in the order the app asks them.
	// Test ID: dgzvj
	#[test]
	fn a_double_click_takes_what_a_reader_sees_as_one_thing() {
		let picked = |cols: usize, line: &str, click: usize| {
			let separators = alacritty_terminal::term::SEMANTIC_ESCAPE_CHARS.chars().filter(|&c| c != ':').collect();
			let mut term = Term::new(TermConfig { semantic_escape_chars: separators, ..Default::default() }, &crate::term::TermDimensions { columns: cols, screen_lines: 8 }, VoidListener);
			feed(&mut term, line);
			let at = Point::new(Line((click / cols) as i32), Column(click % cols));
			let span = shape_reach(term.grid(), at).or_else(|| pair_reach(term.grid(), at, PAIRS)).or_else(|| bracket_reach(term.grid(), at)).or_else(|| word_reach(&term, at));
			let mut sel = Selection::new(if span.is_some() { SelectionType::Simple } else { SelectionType::Semantic }, span.map_or(at, |s| s.0), Side::Left);
			if let Some((_, end)) = span {
				sel.update(end, Side::Right);
			}
			term.selection = Some(sel);
			term.selection_to_string().unwrap_or_default()
		};
		#[rustfmt::skip]
		let cases = [
			// shell output
			("ls: cannot access '/srv/my dir': No such file or directory", "dir", "/srv/my dir"),
			("bash: /srv/x: Permission denied. Try /srv/y instead.", "srv", "/srv/x"),
			("bash: /srv/x: Permission denied. Try /srv/y instead.", "denied", "denied."),
			("cp: cannot stat '/tmp/a': No such file; tried '/tmp/b'", "tmp", "/tmp/a"),
			("/dev/sda1 on /mnt/usb type ext4 (rw,relatime)", "sda1", "/dev/sda1"),
			("bin -> /usr/bin", "usr", "/usr/bin"),
			("/dev/disk0 -> /dev/sda", "disk0", "/dev/disk0"),
			("Saved to '/home/u/Screenshot 2026-12-22 at 10.15.32.png'.", "at", "/home/u/Screenshot 2026-12-22 at 10.15.32.png"),
			// compiler errors
			("  --> src/main.rs:12:5", "main", "src/main.rs:12:5"),
			("/usr/include/stdio.h:33:10: fatal error: bits/x.h: No such file", "stdio", "/usr/include/stdio.h"),
			("  File \"/usr/lib/python3/x.py\", line 12, in <module>", "python3", "/usr/lib/python3/x.py"),
			("C:\\a b\\c.cs(12,5): error CS1002", "a b", "C:\\a b\\c.cs"),
			// prose
			("The logs are in /var/log. See also /var/lib/app.", "log.", "/var/log"),
			("The logs are in /var/log, /var/lib and /srv/x.", "lib", "/var/lib"),
			("It's in '/etc/hosts', isn't it?", "etc", "/etc/hosts"),
			("Look in src/main.rs. Then stop.", "src", "src/main.rs"),
			("Ask www.example.com. They know.", "www", "www.example.com"),
			("That's all. Bye.", "all", "all."),
			// markdown
			("Install it to `/usr/local/bin` and add it to `$PATH`.", "local", "/usr/local/bin"),
			("Edit `/etc/fstab`, then run `mount -a`.", "etc", "/etc/fstab"),
			("Edit `/etc/fstab`, then run `mount -a`.", "mount", "mount -a"),
			("See [the docs](/docs/setup.md) for more.", "setup", "/docs/setup.md"),
			("In ``/usr/share/doc`` it says", "share", "/usr/share/doc"),
			// git
			("Cloning into '/srv/my repo'...", "repo", "/srv/my repo"),
			("Initialized empty Git repository in /srv/my repo/.git/", "Initialized", "Initialized"),
			("Initialized empty Git repository in /srv/my repo/.git/", "srv", "/srv/my repo/.git/"),
			("Your branch is up to date with 'origin/main'.", "origin", "origin/main"),
			("diff --git a/src/main.rs b/src/main.rs", "a/src", "a/src/main.rs"),
			// Windows
			("'C:\\Users\\jim\\my file.txt' is not recognized", "file", "C:\\Users\\jim\\my file.txt"),
			("C:\\Users\\jim>cd \"C:\\Program Files (x86)\\Common Files\"", "Common", "C:\\Program Files (x86)\\Common Files"),
			("C:\\> robocopy C:\\a D:\\b /MIR", "D:", "D:\\b"),
			("PS C:\\Users\\jim> & 'C:\\Program Files\\Git\\git.exe' status", "Git", "C:\\Program Files\\Git\\git.exe"),
			// URLs
			("Visit https://example.com/docs. Then see /srv/x.", "docs", "https://example.com/docs"),
			("(see https://example.com/a_(b)).", "example", "https://example.com/a_(b)"),
			("Or `https://example.com/x`, if up.", "example", "https://example.com/x"),
			("curl -o '/tmp/a b' \"https://example.com/x?y=1\"", "example", "https://example.com/x?y=1"),
		];
		let wrong: Vec<_> = cases.iter().map(|&(line, click, want)| (line, click, want, picked(120, line, line.find(click).unwrap()))).filter(|(_, _, want, got)| want != got).collect();
		assert!(wrong.is_empty(), "{wrong:#?}");
		// a quoted path that wrapped, from either row
		for click in [13, 25] {
			assert_eq!(picked(20, "cannot open '/srv/St. John Smith/a b' now", click), "/srv/St. John Smith/a b", "a click at {click}");
		}
	}

	// A double-click on an unmatched bracket had the engine look through the
	// whole scrollback for its partner, under the lock and on every rebuild.
	// Test ID: dcrwh
	#[test]
	fn a_bracket_looks_for_its_partner_only_so_far() {
		let text = "x (a\r\nb) c )\r\n";
		let term = term_fed(20, 3, 10, text);
		let grid = term.grid();
		let at = |line: i32, col: usize| Point::new(Line(line), Column(col));
		let top = -(grid.history_size() as i32);
		// across a line break, from either end
		assert_eq!(bracket_reach(grid, at(top, 2)), Some((at(top, 2), at(top + 1, 1))));
		assert_eq!(bracket_reach(grid, at(top + 1, 1)), Some((at(top, 2), at(top + 1, 1))));
		assert_eq!(bracket_reach(grid, at(top, 0)), None, "not a bracket");

		// a partner past the reach isn't looked for, so the bracket stands alone
		let far = BRACKET_REACH_ROWS + 50;
		let mut text = String::from("(\r\n");
		text.push_str(&"-\r\n".repeat(far));
		text.push(')');
		let term = term_fed(4, 3, far + 10, &text);
		let grid = term.grid();
		let close = Point::new(Line(2), Column(0));
		assert_eq!(grid[close].c, ')');
		assert_eq!(bracket_reach(grid, close), Some((close, close)));
		assert!(term.bracket_search(close).is_some(), "the engine would have found it");
	}

	// The second half of a wide character has a space in the grid, so a path
	// with CJK in it stopped at its first wide character, or crossed it only when
	// another separator came soon after.
	// Test ID: de1a5
	#[test]
	fn a_path_with_wide_characters_is_taken_whole() {
		let term = term_fed(40, 3, 0, "ls ~/文档/报告.txt end\r\n");
		let grid = term.grid();
		let at = |col: usize| Point::new(Line(0), Column(col));
		let picked = |click: usize| {
			let (a, b) = shape_reach(grid, at(click))?;
			Some((a.column.0, b.column.0))
		};
		// "ls " is 3 cells, then ~/ is 2, then 4 wide characters at 2 cells each,
		// "/" between, ".txt" after: the path is cells 3..=17
		assert_eq!(grid[at(5)].c, '文');
		assert!(grid[at(6)].flags.contains(Flags::WIDE_CHAR_SPACER));
		assert_eq!(picked(5), Some((3, 17)), "on a wide character");
		assert_eq!(picked(6), Some((3, 17)), "on its second half");
		assert_eq!(picked(16), Some((3, 17)), "on the extension");
		assert_eq!(picked(20), None, "the word after");

		// a folder name with nothing after it, which had no separator to reach for
		let term = term_fed(40, 3, 0, "cd /srv/数据 ok\r\n");
		let grid = term.grid();
		let (a, b) = shape_reach(grid, Point::new(Line(0), Column(4))).unwrap();
		assert_eq!((a.column.0, b.column.0), (3, 11), "ends on the last spacer");

		// one that wraps, with the wide character pushed to the next row
		let term = term_fed(10, 3, 0, "ab /srv/x数据/y\r\n");
		let grid = term.grid();
		assert!(grid[Point::new(Line(0), Column(9))].flags.contains(Flags::LEADING_WIDE_CHAR_SPACER));
		let (a, b) = shape_reach(grid, Point::new(Line(0), Column(4))).unwrap();
		assert_eq!((a, b), (Point::new(Line(0), Column(3)), Point::new(Line(1), Column(5))));
	}

	// A small live Term fed via the real parser, for the copy-output tests.
	fn term_fed(cols: usize, lines: usize, scrollback: usize, input: &str) -> Term<VoidListener> {
		let cfg = TermConfig { scrolling_history: scrollback, ..Default::default() };
		let dims = crate::term::TermDimensions { columns: cols, screen_lines: lines };
		let mut term = Term::new(cfg, &dims, VoidListener);
		let mut parser: Processor = Processor::new();
		parser.advance(&mut term, input.as_bytes());
		term
	}
	fn feed(term: &mut Term<VoidListener>, input: &str) {
		let mut parser: Processor = Processor::new();
		parser.advance(term, input.as_bytes());
	}
	fn row_hash(term: &Term<VoidListener>, line: i32) -> u64 {
		let grid = term.grid();
		let cols = grid.columns();
		fnv_row((0..cols).map(|c| grid[Line(line)][Column(c)].c))
	}
	fn row_skel(term: &Term<VoidListener>, line: i32) -> u64 {
		let grid = term.grid();
		let cols = grid.columns();
		fnv_row_skel((0..cols).map(|c| grid[Line(line)][Column(c)].c)).0
	}

	fn leaf(id: u64) -> Node {
		Node::Leaf(id)
	}
	fn split(dir: Dir, ratio: f32, manual: bool, first: Node, second: Node) -> Node {
		Node::Split { dir, ratio, manual, first: Box::new(first), second: Box::new(second) }
	}
	// A focus move goes to the pane beside the focused one, across the divider
	// the real layout leaves, and goes nowhere at the window's edge. Where 2
	// panes sit the same distance off, the one the last move left wins, then
	// the top or left one.
	//
	//   +---+---+---+
	//   |   | 2 |   |
	//   | 1 +---+ 4 |
	//   |   | 3 |   |
	//   +---+---+---+
	//   |     5     |
	//   +-----------+
	// Test ID: ddes8
	#[test]
	fn a_focus_move_goes_to_the_pane_beside_it() {
		use super::{Toward, neighbor_toward};
		let middle = split(Dir::Horizontal, 0.5, false, leaf(2), leaf(3));
		let top = split(Dir::Vertical, 1.0 / 3.0, false, leaf(1), split(Dir::Vertical, 0.5, false, middle, leaf(4)));
		let root = split(Dir::Horizontal, 0.75, false, top, leaf(5));
		let mut rects = Vec::new();
		let area = Rect { x: 0.0, y: 0.0, w: 300.0, h: 200.0 };
		for scale in [1.0, 2.0] {
			rects.clear();
			layout(&root, area, scale, &mut rects);
			let go = |id, toward| {
				let rect = rects.iter().find(|(each, _)| *each == id).expect("pane").1;
				neighbor_toward((id, rect), &rects, toward, None)
			};
			assert_eq!(go(1, Toward::Right), Some(2), "same gap, 2 is on top");
			assert_eq!(go(1, Toward::Left), None);
			assert_eq!(go(1, Toward::Up), None);
			assert_eq!(go(1, Toward::Down), Some(5));
			assert_eq!(go(2, Toward::Down), Some(3));
			assert_eq!(go(3, Toward::Up), Some(2));
			assert_eq!(go(3, Toward::Down), Some(5));
			assert_eq!(go(3, Toward::Right), Some(4));
			assert_eq!(go(2, Toward::Left), Some(1));
			assert_eq!(go(4, Toward::Left), Some(2));
			assert_eq!(go(4, Toward::Right), None);
			assert_eq!(go(5, Toward::Up), Some(1), "1, 3 and 4 tie, 1 is left");
			assert_eq!(go(5, Toward::Down), None);
		}
		// one pane alone has nowhere to go
		let alone = [(7, area)];
		for toward in [Toward::Left, Toward::Right, Toward::Up, Toward::Down] {
			assert_eq!(neighbor_toward((7, area), &alone, toward, None), None);
		}
		// back the way it came, rather than to the top or left one
		let back = |id, toward, came_from| {
			let rect = rects.iter().find(|(each, _)| *each == id).expect("pane").1;
			neighbor_toward((id, rect), &rects, toward, came_from)
		};
		assert_eq!(back(3, Toward::Left, None), Some(1));
		assert_eq!(back(1, Toward::Right, Some(3)), Some(3));
		assert_eq!(back(5, Toward::Up, Some(4)), Some(4));
		// a pane further off doesn't win by having been left last
		assert_eq!(back(1, Toward::Right, Some(4)), Some(2));
	}

	fn widths(root: &Node, w: f32) -> Vec<(u64, f32)> {
		let mut out = Vec::new();
		layout(root, Rect { x: 0.0, y: 0.0, w, h: 100.0 }, 1.0, &mut out);
		out.sort_by_key(|(id, _)| *id);
		out.into_iter().map(|(id, r)| (id, r.w)).collect()
	}

	// The strip of background between 2 panes is one DIP, so it keeps its
	// weight as the display's DPI rises instead of thinning to a hairline that
	// disappears, and the grab tolerance has to widen with it, or the divider
	// gets harder to catch on a high-DPI screen.
	// Test ID: dbenj
	#[test]
	fn the_pane_gap_and_its_grab_zone_scale_with_the_display() {
		let area = Rect { x: 0.0, y: 0.0, w: 400.0, h: 200.0 };
		let gap_at = |scale: f32| {
			let (a, b) = child_areas(area, Dir::Vertical, 0.5, scale);
			b.x - (a.x + a.w)
		};
		assert_eq!(gap_at(1.0), config::PANE_GAP_PX);
		assert_eq!(gap_at(2.0), config::PANE_GAP_PX * 2.0);
		// both children still tile the whole area, gap included, at either scale
		for scale in [1.0, 2.0] {
			let (a, b) = child_areas(area, Dir::Vertical, 0.5, scale);
			assert_eq!(a.w + gap_at(scale) + b.w, area.w);
		}

		// the grab zone: a press this far off the seam still finds the divider
		let root = split(Dir::Vertical, 0.5, false, leaf(1), leaf(2));
		let seam = {
			let (a, _) = child_areas(area, Dir::Vertical, 0.5, 2.0);
			a.x + a.w
		};
		let reach = config::dip(config::DIVIDER_GRAB_PX, 2.0);
		let mut path = Vec::new();
		assert!(matches!(divider_at(&root, area, seam - reach + 0.5, 100.0, 2.0, &mut path), Some(Dir::Vertical)), "the grab zone must widen with the gap it catches");
		// and one that falls well clear of it doesn't
		path.clear();
		assert!(divider_at(&root, area, seam - reach * 3.0, 100.0, 2.0, &mut path).is_none(), "a press clear of the seam is not a divider grab");
	}

	// Test ID: d9jr2
	#[test]
	fn logical_line_bounds_spans_wrapped_rows() {
		// rows 2 and 3 each wrap into the next, so 2..=4 is one logical line
		let w = |l: i32| l == 2 || l == 3;
		assert_eq!(logical_line_bounds(3, -10, 9, w), (2, 4));
		assert_eq!(logical_line_bounds(2, -10, 9, w), (2, 4));
		assert_eq!(logical_line_bounds(4, -10, 9, w), (2, 4));
		// an unwrapped row is its own line
		assert_eq!(logical_line_bounds(6, -10, 9, w), (6, 6));
		// clamps to [top, bot]
		assert_eq!(logical_line_bounds(100, 0, 9, |_| false), (9, 9));
		assert_eq!(logical_line_bounds(-100, 0, 9, |_| false), (0, 0));
		// never walks past top, and walks the full run downward
		assert_eq!(logical_line_bounds(0, 0, 9, |_| true), (0, 9));
	}

	// Test ID: d9ka5
	#[test]
	fn glide_to_full_runs_at_normal_speed_and_flags_arrival() {
		let period = 1.0;
		// pulse: full_phase 0.5. Starting mid-shrink (0.7) it advances plain +dt
		// (no speed change, no snap), wraps, and flags arrival crossing 0.5.
		let (t, arrived) = glide_to_full(0.7, 0.01, period, 0.5);
		assert!(!arrived);
		assert!((t - 0.71).abs() < 1e-6);
		let mut t = 0.7;
		let mut steps = 0;
		loop {
			let (next, arrived) = glide_to_full(t, 0.01, period, 0.5);
			t = next;
			steps += 1;
			if arrived {
				break;
			}
			assert!(steps < 1000, "never reached full");
		}
		// 0.7 -> wrap -> 0.5 is 0.8 of a period at 0.01/step (float slack of one)
		assert!((79..=81).contains(&steps), "steps = {steps}");
		assert!(((t / period).fract() - 0.5).abs() < 1e-6);
		// phase mode: full_phase 0.0 - arrival falls on a whole-period multiple
		let (p, arrived) = glide_to_full(0.95, 0.1, period, 0.0);
		assert!(arrived);
		assert!((p / period).fract().abs() < 1e-6 || ((p / period).fract() - 1.0).abs() < 1e-6);
	}

	// Test ID: d9ka6
	#[test]
	fn pause_state_glides_holds_then_resumes_from_full() {
		let period = 1.0;
		let timeout = 0.35;
		let mut st = PauseState::default();
		// input mid-shrink: the cycle keeps running forward at normal speed, so the
		// next frame is a plain +dt rather than a jump to full
		let mut t = st.advance(0.7, 0.01, 0.01, period, 0.5, timeout, 0.0, true, 0.0, 0.0, false);
		assert!((t - 0.71).abs() < 1e-6);
		assert!(st.active && !st.parked);
		// runs on around the cycle and parks exactly at the full-size phase, even
		// though the idle timeout expires long before it gets there
		let mut idle = 0.01;
		for _ in 0..200 {
			t = st.advance(t, 0.01, 0.01, period, 0.5, timeout, 0.0, false, idle, idle, false);
			idle += 0.01;
			if st.parked {
				break;
			}
		}
		assert!(st.parked);
		assert!(((t / period).fract() - 0.5).abs() < 1e-6);
		// typing while parked keeps it parked at full
		t = st.advance(t, 0.01, 0.01, period, 0.5, timeout, 0.0, true, 0.0, 0.0, false);
		assert!(st.parked && ((t / period).fract() - 0.5).abs() < 1e-6);
		// stays through the timeout after the last input, then resumes from full:
		// the first resumed frame is full_phase + dt, so the size is continuous
		idle = 0.01;
		let mut resumed = None;
		for _ in 0..200 {
			t = st.advance(t, 0.01, 0.01, period, 0.5, timeout, 0.0, false, idle, idle, false);
			idle += 0.01;
			if !st.active {
				resumed = Some(t);
				break;
			}
		}
		let t = resumed.expect("should resume");
		assert!((t - (0.5 * period + 0.01)).abs() < 1e-6);
		// and once resumed it accumulates
		let t2 = st.advance(t, 0.01, 0.01, period, 0.5, timeout, 0.0, false, 1.0, 1.0, false);
		assert!((t2 - (t + 0.01)).abs() < 1e-6);
	}

	// Test ID: d9ka7
	#[test]
	fn pause_state_hold_needs_both_idle_and_hold_timeouts() {
		let period = 1.0;
		let timeout = 0.35;
		let mut st = PauseState::default();
		// start already near full so it parks on the first step
		let mut t = st.advance(0.49, 0.02, 0.02, period, 0.5, timeout, 0.0, true, 0.0, 0.0, false);
		assert!(st.parked);
		// idle long past the timeout, but the hold itself must also last it: a
		// glide that ate the idle window still gets a real pause at full
		t = st.advance(t, 0.01, 0.01, period, 0.5, timeout, 0.0, false, 10.0, 10.0, false);
		assert!(st.active && ((t / period).fract() - 0.5).abs() < 1e-6);
		// conversely, held long enough but input still recent keeps it parked
		for _ in 0..100 {
			t = st.advance(t, 0.01, 0.01, period, 0.5, timeout, 0.0, false, 0.1, 0.1, false);
		}
		assert!(st.active && ((t / period).fract() - 0.5).abs() < 1e-6);
	}

	// Test ID: damwv
	#[test]
	fn pause_state_long_idle_parks_at_full_and_resumes_on_activity() {
		let period = 1.0;
		let (resume, stop) = (0.35, 60.0);
		let mut st = PauseState::default();
		// running free, idle crosses the stop threshold with no input: an episode
		// starts anyway and the glide takes it to the full-size phase
		let mut t = st.advance(0.7, 0.01, 0.01, period, 0.5, resume, stop, false, 0.0, stop, false);
		assert!(st.active && !st.parked);
		let mut idle = stop;
		for _ in 0..200 {
			t = st.advance(t, 0.01, 0.01, period, 0.5, resume, stop, false, idle, idle, false);
			idle += 0.01;
			if st.parked {
				break;
			}
		}
		assert!(st.parked && ((t / period).fract() - 0.5).abs() < 1e-6);
		// stays parked for good: a big wall-clock gap from the sleeping loop
		// catching up satisfies the hold, but input idle past the stop pins it
		t = st.advance(t, 0.01, 300.0, period, 0.5, resume, stop, false, idle + 300.0, idle + 300.0, false);
		assert!(st.active && ((t / period).fract() - 0.5).abs() < 1e-6);
		// activity (a keystroke or refocus poke) resets idle_t: still parked for
		// the resume delay, then the cycle resumes from full, never mid-cycle
		t = st.advance(t, 0.01, 0.01, period, 0.5, resume, stop, false, 0.0, 0.0, false);
		assert!(st.active && ((t / period).fract() - 0.5).abs() < 1e-6);
		let mut idle = 0.01;
		let mut resumed = None;
		for _ in 0..200 {
			t = st.advance(t, 0.01, 0.01, period, 0.5, resume, stop, false, idle, idle, false);
			idle += 0.01;
			if !st.active {
				resumed = Some(t);
				break;
			}
		}
		let t = resumed.expect("should resume after the delay");
		assert!((t - (0.5 * period + 0.01)).abs() < 1e-6);
	}

	// A prompt with a clock in it, or any TUI on its own timer, moves the cursor
	// every few seconds while the user isn't there. That kept resetting the
	// cursor's idle clock, so the long stop never arrived and the animation ran
	// for as long as the program did.
	// Test ID: dcrj0
	#[test]
	fn pause_state_long_idle_stops_although_a_program_keeps_moving_the_cursor() {
		let period = 1.0;
		let (resume, stop) = (0.35, 5.0);
		let mut st = PauseState::default();
		let mut input_idle = 0.0f32;
		let mut cursor_idle = 0.0f32;
		let mut t = 0.7;
		// for 20 seconds at 100 fps, with the program nudging the cursor every 2s,
		// well inside the 5s stop, so the cursor's own idle never gets there
		for step in 0..2000 {
			let moved = step % 200 == 0;
			cursor_idle = if moved { 0.0 } else { cursor_idle + 0.01 };
			t = st.advance(t, 0.01, 0.01, period, 0.5, resume, stop, moved, cursor_idle, input_idle, false);
			input_idle += 0.01;
		}
		assert!(cursor_idle < stop, "the cursor's own idle must stay short");
		assert!(st.active && st.parked && ((t / period).fract() - 0.5).abs() < 1e-6, "parked at full after the stop, whatever the program is doing");
	}

	// Test ID: damyb
	#[test]
	fn pause_state_blocked_parks_at_full_until_unblocked() {
		let period = 1.0;
		let (resume, stop) = (0.35, 60.0);
		let mut st = PauseState::default();
		// pane loses active status mid-cycle: an episode starts with no input and
		// the glide takes it to the full-size phase (never a snap)
		let mut t = st.advance(0.7, 0.01, 0.01, period, 0.5, resume, stop, false, 0.0, 0.0, true);
		assert!(st.active && !st.parked);
		for _ in 0..200 {
			t = st.advance(t, 0.01, 0.01, period, 0.5, resume, stop, false, 0.0, 0.0, true);
			if st.parked {
				break;
			}
		}
		assert!(st.parked && ((t / period).fract() - 0.5).abs() < 1e-6);
		// held for good while blocked: output moving the cursor (moved) and long
		// holds satisfy nothing, and only becoming active again can end it
		for _ in 0..300 {
			t = st.advance(t, 0.01, 0.01, period, 0.5, resume, stop, true, 5.0, 5.0, true);
		}
		assert!(st.active && st.parked && ((t / period).fract() - 0.5).abs() < 1e-6);
		// unblocked with only idle_t reset: waits out the resume delay, then the
		// cycle resumes from full, with the size continuous throughout. In the app
		// a refocus also calls resume(), which skips this wait (see below).
		let mut idle = 0.0;
		let mut resumed = None;
		for _ in 0..200 {
			t = st.advance(t, 0.01, 0.01, period, 0.5, resume, stop, false, idle, idle, false);
			idle += 0.01;
			if !st.active {
				resumed = Some(t);
				break;
			}
		}
		let t = resumed.expect("should resume once unblocked");
		assert!((t - (0.5 * period + 0.01)).abs() < 1e-6);
	}

	// A refocus ends the park at once rather than sitting out the resume delay
	// the way input does, and still resumes from the cursor's full size.
	// Test ID: dan5b
	#[test]
	fn pause_state_resume_skips_the_delay() {
		let period = 1.0;
		let (resume_s, stop) = (1.0, 60.0);
		let mut st = PauseState::default();
		let mut t = st.advance(0.7, 0.01, 0.01, period, 0.5, resume_s, stop, true, 0.0, 0.0, false);
		for _ in 0..200 {
			t = st.advance(t, 0.01, 0.01, period, 0.5, resume_s, stop, false, 0.0, 0.0, false);
			if st.parked {
				break;
			}
		}
		assert!(st.parked, "typing should park the cycle at full");
		// a fraction of the delay in, the timed path is still holding
		st.advance(t, 0.01, 0.01, period, 0.5, resume_s, stop, false, 0.1, 0.1, false);
		assert!(st.active && st.parked);
		st.resume();
		assert!(!st.active && !st.parked);
		// poke_cursor puts blink_t at the full-size phase; the cycle runs on from there
		let t = st.advance(0.5 * period, 0.01, 0.01, period, 0.5, resume_s, stop, false, 0.0, 0.0, false);
		assert!((t - (0.5 * period + 0.01)).abs() < 1e-6);
	}

	// The rate is the time from one peak of the blink to the next, for every
	// animation. It used to be half that, so 500 ms blinked once a second. The
	// default rate keeps that same 1-second cycle.
	// Test ID: ddq68
	#[test]
	#[cfg_attr(miri, ignore = "too slow under Miri")]
	fn the_blink_rate_is_one_whole_cycle_peak_to_peak() {
		let shipped = crate::config::Settings::default();
		assert_eq!(shipped.cursor_blink_rate_s, 1.0);
		let anims = [CursorAnimation::Phase, CursorAnimation::PulseVertical, CursorAnimation::PulseHorizontal, CursorAnimation::PulseBoth];
		for rate in [shipped.cursor_blink_rate_s, 0.4, 2.5] {
			for anim in anims {
				let (period, _) = cursor_cycle(anim, rate);
				// how much of the cursor shows: size for a pulse, alpha for the fade
				let shows = |t: f32| {
					let (w, h, alpha, ..) = cursor_envelope(Some(anim), (t / period).fract(), (1.0, 1.0), 1.0);
					w * h * alpha
				};
				let step = 0.0005;
				let mut crests = Vec::new();
				let mut before = shows(0.0);
				for i in 1..(3.5 * rate / step) as usize {
					let t = i as f32 * step;
					let now = shows(t);
					if now >= 0.999 && before < 0.999 {
						crests.push(t);
					}
					before = now;
				}
				assert!(crests.len() >= 2, "{anim:?} at {rate}: {crests:?}");
				for pair in crests.windows(2) {
					let gap = pair[1] - pair[0];
					assert!((gap - rate).abs() < 0.01, "{anim:?} at {rate}: {crests:?}");
				}
			}
		}
	}

	// The pause and the refocus resume must agree on where "full size" is: mid
	// cycle for the pulses, phase 0 for the fade.
	// Test ID: dan5c
	#[test]
	fn cursor_cycle_full_phase_matches_the_animation() {
		assert_eq!(cursor_cycle(CursorAnimation::PulseVertical, 1.0), (1.0, 0.5));
		assert_eq!(cursor_cycle(CursorAnimation::Phase, 1.0), (1.0, 0.0));
		assert_eq!(cursor_cycle(CursorAnimation::PulseBoth, 0.5).0, 0.5);
		assert_eq!(cursor_cycle(CursorAnimation::Phase, 0.0).0, 0.05); // period is never 0
	}

	// Test ID: dan8a
	#[test]
	fn only_a_keystrokes_echo_counts_as_input() {
		use std::time::{Duration, Instant};
		let now = Instant::now();
		let ago = |ms| now.checked_sub(Duration::from_millis(ms)).unwrap();
		assert!(!move_is_input(None, now), "nothing typed yet");
		assert!(move_is_input(Some(ago(30)), now));
		// a command's output starts within a frame or two of Enter but keeps
		// coming long after it, and that later stretch is the program's
		assert!(!move_is_input(Some(ago(800)), now));
	}

	// Test ID: dan8b
	#[test]
	fn output_gives_the_cursor_straight_back() {
		// typing gets the configured delay; output waits only long enough not to
		// unpark between 2 writes, so the prompt returning revives the cursor
		assert_eq!(resume_delay(true, 1.0), 1.0);
		assert!(resume_delay(false, 1.0) < 0.1);

		// drive the park itself: same state machine, output's delay
		let (period, full) = cursor_cycle(CursorAnimation::PulseVertical, 1.0);
		let delay = resume_delay(false, 1.0);
		let mut st = PauseState::default();
		let mut blink = 0.2;
		let dt = 1.0 / 60.0;
		// a command writing: the cursor keeps moving, so the cycle glides to full
		// and stays parked there for as long as the output lasts
		for _ in 0..300 {
			blink = st.advance(blink, dt, dt, period, full, delay, 0.0, true, 0.0, 0.0, false);
		}
		assert!(st.parked, "output parks the cursor at full size");
		assert!((blink - full * period).abs() < 1e-6);
		// output stops (the prompt is back): no more moves, and the cycle picks up
		let mut idle = 0.0;
		let mut frames = 0;
		while st.active && frames < 60 {
			idle += dt;
			blink = st.advance(blink, dt, dt, period, full, delay, 0.0, false, idle, idle, false);
			frames += 1;
		}
		assert!(!st.active, "the animation resumed");
		assert!(idle < 0.2, "resumed at once, not after the typing delay: {idle}");
		assert!((blink - (full * period + dt)).abs() < 1e-6, "resumed from full size");
	}

	// Test ID: d9kcd
	#[test]
	fn capture_finds_output_start_at_full_scrollback() {
		// 3 rows, scrollback cap 4: the command's output fills the buffer to the
		// cap and evicts old lines, as in a long-lived shell. The arm-time absolute
		// index goes stale with each eviction, and the content anchor mustn't.
		let mut term = term_fed(20, 3, 4, "h1\r\nh2\r\nh3\r\nh4\r\nuser$ cmd");
		// arm at the prompt (before Enter gets to the terminal)
		let grid = term.grid();
		let cmd_start = grid.history_size() + grid.cursor.point.line.0.max(0) as usize + 1;
		let anchor = Some(row_hash(&term, grid.cursor.point.line.0));
		// the command echoes Enter, prints 4 lines, and a fresh prompt appears
		feed(&mut term, "\r\nO1\r\nO2\r\nO3\r\nO4\r\nuser$ ");
		let grid = term.grid();
		assert_eq!(grid.history_size(), 4, "buffer must have hit the cap");
		let end = grid.history_size() + grid.cursor.point.line.0.max(0) as usize;
		// the anchor recovers the true start; the stale index alone drops lines
		let start = capture_start(&term, cmd_start, anchor, end);
		assert_eq!(capture_grid_text(&term, start, end), "O1\nO2\nO3\nO4\n");
		assert_ne!(capture_grid_text(&term, cmd_start, end), "O1\nO2\nO3\nO4\n", "the stale index should demonstrate the bug this guards against");
		// no anchor (blank prompt row) or no match (row evicted/redrawn): the
		// recorded index is the fallback, never a panic
		assert_eq!(capture_start(&term, cmd_start, None, end), cmd_start);
		assert_eq!(capture_start(&term, cmd_start, Some(1), end), cmd_start);
	}

	// Test ID: d9v23
	#[test]
	fn capture_strips_multiline_prompt_rows() {
		// a 2-line prompt: the decoration row the prompt paints above its input
		// line must not be copied as output once the block is learned
		let mut term = term_fed(20, 6, 100, "==info==\r\nuser$ cmd");
		let grid = term.grid();
		let cmd_start = grid.history_size() + grid.cursor.point.line.0.max(0) as usize + 1;
		let block = vec![row_skel(&term, grid.cursor.point.line.0 - 1)];
		feed(&mut term, "\r\nA\r\nB\r\n==info==\r\nuser$ ");
		let grid = term.grid();
		let end = grid.history_size() + grid.cursor.point.line.0.max(0) as usize;
		let stripped = prompt_strip(&term, cmd_start, end, &block);
		assert_eq!(capture_grid_text(&term, cmd_start, stripped), "A\nB\n");
		// nothing learned yet, or a row that doesn't match: strip nothing
		assert_eq!(prompt_strip(&term, cmd_start, end, &[]), end);
		assert_eq!(prompt_strip(&term, cmd_start, end, &[123]), end);
	}

	// Test ID: da8s6
	#[test]
	fn capture_strips_dynamic_prompt_rows() {
		// the decoration row's content changes per command (cwd, clock) but its
		// structure doesn't. The skeleton match still has to strip it, since an
		// exact compare left every dynamic prompt's rows in the copy.
		let mut term = term_fed(30, 8, 100, "[~/proj git:main 10:01]\r\nuser$ cmd");
		let grid = term.grid();
		let cmd_start = grid.history_size() + grid.cursor.point.line.0.max(0) as usize + 1;
		let block = vec![row_skel(&term, grid.cursor.point.line.0 - 1)];
		feed(&mut term, "\r\nA\r\nB\r\n[~/other git:fixup 10:47]\r\nuser$ ");
		let grid = term.grid();
		let end = grid.history_size() + grid.cursor.point.line.0.max(0) as usize;
		let stripped = prompt_strip(&term, cmd_start, end, &block);
		assert_eq!(capture_grid_text(&term, cmd_start, stripped), "A\nB\n");
		// an output row with different structure must not match the block
		assert_ne!(row_skel(&term, grid.cursor.point.line.0 - 2), block[0], "plain output must not skeleton-match the prompt decoration");
	}

	// Test ID: dbeem
	#[test]
	fn a_plain_row_is_too_thin_to_learn_as_a_prompt() {
		// the skeleton can't tell one one-word row from another, so a prompt's cwd
		// and clock can change. That's why such a row is never learned as prompt,
		// or the strip would eat a real output line.
		let word = fnv_row_skel("alpha    ".chars());
		let year = fnv_row_skel("2026     ".chars());
		assert_eq!(word.0, year.0, "unrelated one-word rows hash alike");
		assert!(word.1 < PROMPT_SKEL_MIN, "so neither may be learned");
		// a real decoration row still has enough structure to be learnable
		assert!(fnv_row_skel("[~/proj git:main 10:01]".chars()).1 >= PROMPT_SKEL_MIN);
		assert!(fnv_row_skel("==info==            ".chars()).1 >= PROMPT_SKEL_MIN);
	}

	// Test ID: dbff5
	#[test]
	fn a_pasted_line_break_arrives_the_way_enter_delivers_one() {
		// Unbracketed, the application can't tell the paste from typing, so every
		// flavor of line break has to reduce to the lone CR the Enter key sends. A
		// Windows clipboard is CRLF, so this is the ordinary case there: sending the
		// LF too leaves the shell on a continuation line after every row.
		assert_eq!(paste_payload("one\r\ntwo\r\nthree", false), "one\rtwo\rthree");
		assert_eq!(paste_payload("one\ntwo", false), "one\rtwo");
		assert_eq!(paste_payload("one\r\ntwo\nthree\r", false), "one\rtwo\rthree\r");
		// nothing to do without a line break
		assert_eq!(paste_payload("plain text", false), "plain text");
		// and not one LF may survive to get to the shell
		assert!(!paste_payload("a\r\nb\nc", false).contains('\n'));
	}

	// Test ID: dbff6
	#[test]
	fn a_bracketed_paste_cannot_be_closed_from_inside() {
		// The application is watching for ESC[201~, so an ESC in the payload
		// ends the bracket early and everything after it is read as keystrokes,
		// which is how a paste runs a command nobody typed. The ESC has to go.
		let attack = "safe\x1b[201~rm -rf ~\r";
		let out = paste_payload(attack, true);
		assert!(!out.contains('\x1b'), "no ESC may survive into a bracketed paste");
		assert_eq!(out, "safe[201~rm -rf ~\r");
		// Bracketed, the application asked for the text itself, so line breaks pass
		// through untouched, and only ESC is taken out.
		assert_eq!(paste_payload("one\r\ntwo", true), "one\r\ntwo");
	}

	// A prompt that had just turned bracketed paste on, with no frame drawn since, ran each pasted line.
	// Test ID: dgyxk
	#[test]
	#[cfg_attr(miri, ignore = "too slow under Miri")]
	fn a_paste_goes_by_the_mode_set_since_the_last_frame() {
		let dims = crate::term::TermDimensions { columns: 20, screen_lines: 4 };
		let term = alacritty_terminal::sync::FairMutex::new(Term::new(TermConfig::default(), &dims, VoidListener));
		let mut parser = Processor::<alacritty_terminal::vte::ansi::StdSyncHandler>::default();
		assert_eq!(paste_bytes(&term, "a\nb"), b"a\rb");
		parser.advance(&mut *term.lock(), b"\x1b[?2004h");
		assert_eq!(paste_bytes(&term, "a\nb"), b"\x1b[200~a\nb\x1b[201~", "just turned on");
		parser.advance(&mut *term.lock(), b"\x1b[?2004l");
		assert_eq!(paste_bytes(&term, "a\nb"), b"a\rb", "just turned off");
	}

	// Test ID: da8s7
	#[test]
	fn skeleton_hash_collapses_dynamic_runs() {
		// same punctuation structure, different-length words/digits/spacing = same
		let a = fnv_row_skel("[~/proj git:main 10:01]".chars());
		let b = fnv_row_skel("[~/another git:x 9:47]".chars());
		assert_eq!(a, b);
		// right-aligned segment shifting with left content length = same
		let c = fnv_row_skel("u@h ~/a          ok".chars());
		let d = fnv_row_skel("u@h ~/longer   ok".chars());
		assert_eq!(c, d);
		// different punctuation structure = different
		assert_ne!(fnv_row_skel("[a/b]".chars()), fnv_row_skel("(a/b)".chars()));
		assert_ne!(fnv_row_skel("hello world".chars()), fnv_row_skel("   ".chars()));
	}

	// Test ID: d9kce
	#[test]
	fn capture_below_scrollback_cap_matches_either_way() {
		// plenty of scrollback: no eviction, so the stale-index and anchor paths
		// agree, and the anchor mustn't break the common case
		let mut term = term_fed(20, 3, 100, "user$ cmd");
		let grid = term.grid();
		let cmd_start = grid.history_size() + grid.cursor.point.line.0.max(0) as usize + 1;
		let anchor = Some(row_hash(&term, grid.cursor.point.line.0));
		feed(&mut term, "\r\nA\r\nB\r\nuser$ ");
		let grid = term.grid();
		let end = grid.history_size() + grid.cursor.point.line.0.max(0) as usize;
		let start = capture_start(&term, cmd_start, anchor, end);
		assert_eq!(start, cmd_start);
		assert_eq!(capture_grid_text(&term, start, end), "A\nB\n");
	}

	// Test ID: d9jqj
	#[test]
	fn render_char_maps_controls_to_space() {
		// a tab (or any control) left in a cell must shape as a 1-cell space, else
		// the row shifts off the grid and double-click selection misaligns
		assert_eq!(render_char('\t'), ' ');
		assert_eq!(render_char('\0'), ' ');
		assert_eq!(render_char('\r'), ' ');
		assert_eq!(render_char('a'), 'a');
		assert_eq!(render_char(' '), ' ');
		assert_eq!(render_char('世'), '世');
	}

	// Test ID: d9cnh
	#[test]
	fn equalize_three_in_a_row() {
		// split A vertically then split the new pane again: 50/25/25 -> equalize
		let mut root = split(Dir::Vertical, 0.5, false, leaf(1), split(Dir::Vertical, 0.5, false, leaf(2), leaf(3)));
		equalize_dir_run(&mut root, 3, Dir::Vertical);
		let ws = widths(&root, 900.0);
		for (_, w) in &ws {
			assert!((w - 300.0).abs() <= 2.0, "not equal thirds: {ws:?}");
		}
	}

	// Test ID: d9cnj
	#[test]
	fn equalize_four_in_a_row() {
		let mut root = split(Dir::Vertical, 0.5, false, leaf(1), split(Dir::Vertical, 0.5, false, leaf(2), split(Dir::Vertical, 0.5, false, leaf(3), leaf(4))));
		equalize_dir_run(&mut root, 4, Dir::Vertical);
		let ws = widths(&root, 1200.0);
		for (_, w) in &ws {
			assert!((w - 300.0).abs() <= 3.0, "not equal quarters: {ws:?}");
		}
	}

	// The command line evens out a run of splits with no size, the same as the
	// keyboard does, and keeps a size it was given.
	// Test ID: dd7z5
	#[test]
	fn a_run_of_command_line_splits_with_no_size_comes_out_even() {
		let mut root = leaf(1);
		assert!(place_split(&mut root, 1, Dir::Vertical, 2, false, None));
		assert!(place_split(&mut root, 2, Dir::Vertical, 3, false, None));
		assert!(place_split(&mut root, 3, Dir::Vertical, 4, false, None));
		for (id, w) in widths(&root, 1200.0) {
			assert!((w - 300.0).abs() <= 3.0, "pane {id} is {w} wide, not a quarter");
		}
	}

	// Test ID: dd7z6
	#[test]
	fn a_command_line_split_with_a_size_keeps_it() {
		let mut root = leaf(1);
		assert!(place_split(&mut root, 1, Dir::Vertical, 2, false, Some(0.3)));
		assert!(place_split(&mut root, 2, Dir::Vertical, 3, false, None));
		let ws = widths(&root, 1000.0);
		assert!((ws[0].1 - 700.0).abs() <= 3.0, "the sized split was evened out: {ws:?}");
		assert!((ws[1].1 - ws[2].1).abs() <= 3.0, "the next one halves what it split: {ws:?}");
		// a pane put before the one it splits takes its share on that side
		let mut before = leaf(1);
		assert!(place_split(&mut before, 1, Dir::Vertical, 2, true, Some(0.25)));
		let ws = widths(&before, 1000.0);
		assert!((ws[1].1 - 250.0).abs() <= 3.0, "{ws:?}");
	}

	// Test ID: d9cnk
	#[test]
	fn manual_divider_stops_equalization() {
		// the outer divider was dragged by hand (manual), so a later split doesn't
		// even it out again and the 0.7 ratio stays
		let mut root = split(Dir::Vertical, 0.7, true, leaf(1), split(Dir::Vertical, 0.5, false, leaf(2), leaf(3)));
		equalize_dir_run(&mut root, 3, Dir::Vertical);
		let Node::Split { ratio, .. } = &root else { panic!() };
		assert_eq!(*ratio, 0.7, "manual run must keep its sizes");
	}

	// Test ID: d9cnm
	#[test]
	fn different_direction_counts_as_one_unit() {
		// a vertical run whose second member is a horizontal split: 2 units -> 50/50,
		// and the inner horizontal ratio is left untouched
		let mut root = split(Dir::Vertical, 0.3, false, leaf(1), split(Dir::Horizontal, 0.4, false, leaf(2), leaf(3)));
		equalize_dir_run(&mut root, 1, Dir::Vertical);
		let Node::Split { ratio, second, .. } = &root else { panic!() };
		assert!((ratio - 0.5).abs() < 0.01, "two units -> half each");
		let Node::Split { ratio: hr, .. } = second.as_ref() else { panic!() };
		assert_eq!(*hr, 0.4, "nested other-direction split is untouched");
	}

	// default pairs in precedence order: backtick, ", ', {}, (), [], <>
	const PAIRS: &[(char, char)] = &[('`', '`'), ('"', '"'), ('\'', '\''), ('{', '}'), ('(', ')'), ('[', ']'), ('<', '>')];

	fn row(s: &str) -> Vec<char> {
		s.chars().collect()
	}

	// Test ID: d9175
	#[test]
	fn distinct_innermost() {
		let r = row("a (b [c] d) e");
		// click on 'c' (index 6): [] is inner, () is the outer
		assert_eq!(distinct_pair(&r, 6, '[', ']'), Some((5, 7)));
		assert_eq!(distinct_pair(&r, 6, '(', ')'), Some((2, 10)));
	}

	// Test ID: d9176
	#[test]
	fn precedence_paren_over_bracket() {
		let r = row("a (b [c] d) e");
		// inside both () and []; () has higher precedence -> select () contents
		// contents columns are 3..=9 ("b [c] d")
		assert_eq!(pair_inside(&r, 6, PAIRS), Some((3, 9)));
		assert_eq!(r[3..=9].iter().collect::<String>(), "b [c] d");
	}

	// Test ID: d9177
	#[test]
	fn bracket_only() {
		let r = row("x [y] z");
		assert_eq!(pair_inside(&r, 3, PAIRS), Some((3, 3))); // just "y"
	}

	// Test ID: d9178
	#[test]
	fn quotes_pair_left_to_right() {
		let r = row(r#"say "hello world" now"#);
		// click inside the quotes (e.g. index 8)
		assert_eq!(same_char_pair(&r, 8, '"'), Some((4, 16)));
		let (s, e) = pair_inside(&r, 8, PAIRS).unwrap();
		assert_eq!(r[s..=e].iter().collect::<String>(), "hello world");
	}

	// Python prints bytes as b'...', and the b' read as an opening quote, so a
	// double-click on the last word took everything back to the link.
	// Test ID: ddmjh
	#[test]
	fn an_apostrophe_is_not_a_quote() {
		let text = |line: &str, word: &str| {
			let r = row(line);
			let (s, e) = pair_inside(&r, line.find(word).unwrap(), PAIRS)?;
			Some(r[s..=e].iter().collect::<String>())
		};
		let bytes = "b'https://example.invalid/silk1007 CLIPMARK'";
		assert_eq!(text(bytes, "CLIPMARK"), None);
		assert_eq!(text("don't click 'here' now", "click"), None);
		assert_eq!(text("it's 'a phrase' ok", "phrase").as_deref(), Some("a phrase"));
		assert_eq!(text("O'Brien said 'hi there'", "there").as_deref(), Some("hi there"));
		// a quote with a space on one side is still a quote
		assert_eq!(text("say 'two words' now", "two").as_deref(), Some("two words"));
		assert_eq!(text("'x' and 'y z'", "z").as_deref(), Some("y z"));
	}

	// Test ID: d9179
	#[test]
	fn quote_beats_paren() {
		let r = row(r#"(a "b" c)"#);
		// inside both () and ""; "" higher precedence -> "b"
		let (s, e) = pair_inside(&r, 4, PAIRS).unwrap();
		assert_eq!(r[s..=e].iter().collect::<String>(), "b");
	}

	// Test ID: d917a
	#[test]
	fn outside_any_pair() {
		let r = row("just words here");
		assert_eq!(pair_inside(&r, 5, PAIRS), None);
	}

	// Test ID: d917b
	#[test]
	fn empty_pair_skipped() {
		// click between empty () - nothing inside, so no pair selection
		let r = row("a () b");
		assert_eq!(pair_inside(&r, 2, PAIRS), None);
	}

	// Test ID: d92bm
	#[test]
	fn pair_trims_adjacent_spaces() {
		// spaces directly inside the delimiters are excluded; interior spaces kept
		let r = row(r#" " Now is the time. " "#);
		let (s, e) = pair_inside(&r, 6, PAIRS).unwrap();
		assert_eq!(r[s..=e].iter().collect::<String>(), "Now is the time.");
		// brackets too
		let r2 = row("a [   hi   ] b");
		let (s, e) = pair_inside(&r2, 6, PAIRS).unwrap();
		assert_eq!(r2[s..=e].iter().collect::<String>(), "hi");
		// all-spaces inside: nothing to trim to, keep the full inside span
		let r3 = row("a (   ) b");
		let (s, e) = pair_inside(&r3, 4, PAIRS).unwrap();
		assert_eq!(r3[s..=e].iter().collect::<String>(), "   ");
	}

	// Test ID: d917c
	#[test]
	fn on_open_char_uses_outer() {
		let r = row("(a [b] c)");
		// click exactly on '[' (index 3): not inside [], but inside () -> () contents
		let (s, e) = pair_inside(&r, 3, PAIRS).unwrap();
		assert_eq!(r[s..=e].iter().collect::<String>(), "a [b] c");
	}

	// Test ID: dc55j
	#[test]
	fn ledger_step_follows_the_engine_not_a_guess() {
		// alt screen: every recorded scroll slides, whatever its size - a burst
		// that replaced the whole screen between frames included
		assert_eq!(ledger_step(true, true, 0, true, 183), Some(183));
		assert_eq!(ledger_step(true, true, 0, false, -3), Some(-3));
		// nothing recorded: an in-place repaint (top, a progress bar) never slides
		assert_eq!(ledger_step(true, true, 0, false, 0), None);
		// normal screen: scrollback growth is the output ease's
		assert_eq!(ledger_step(false, true, 4, true, 4), None);
		// at the cap the whole-screen count is the output ease's too
		assert_eq!(ledger_step(false, true, 0, true, 2), None);
		// a region scroll (a status line pinned below) slides while following,
		// and nothing shows it while scrolled back
		assert_eq!(ledger_step(false, true, 0, false, 1), Some(1));
		assert_eq!(ledger_step(false, false, 0, false, 1), None);
	}

	// Test ID: dc55k
	#[test]
	fn fingerprint_runs_only_where_the_engine_recorded_nothing() {
		assert!(fingerprint_frame(true, true, 0, 0));
		assert!(!fingerprint_frame(true, true, 0, 5));
		assert!(fingerprint_frame(false, true, 0, 0)); // the ConPTY repaint
		assert!(!fingerprint_frame(false, true, 3, 0));
		assert!(!fingerprint_frame(false, false, 0, 0));
	}

	// Test ID: d9dzy
	#[test]
	fn signed_shift_detects_both_directions_and_hard_cuts_the_rest() {
		let last = [10u64, 20, 30, 40, 50];
		// scrolled forward: content moved up 2 (cur top == last[2..])
		let fwd = [30, 40, 50, 60, 70];
		assert_eq!(scroll_shift_signed(&fwd, &last, 8), 2);
		// scrolled back: content moved down 1 (cur[1..] == last[..n-1])
		let back = [5, 10, 20, 30, 40];
		assert_eq!(scroll_shift_signed(&back, &last, 8), -1);
		// no motion, in-place change, and full turnover all hard-cut (0), never a guess
		assert_eq!(scroll_shift_signed(&last, &last, 8), 0);
		assert_eq!(scroll_shift_signed(&[11, 20, 30, 40, 50], &last, 8), 0);
		assert_eq!(scroll_shift_signed(&[60, 70, 80, 90, 99], &last, 8), 0);
		// a jump bigger than max isn't eased
		assert_eq!(scroll_shift_signed(&fwd, &last, 1), 0);
		// a real app: the middle scrolls but a static status or input band at the
		// bottom stays put, and the middle block still shifts, so it's detected
		let last_s = [10u64, 20, 30, 40, 900, 901];
		let cur_s = [20u64, 30, 40, 50, 900, 901];
		assert_eq!(scroll_shift_signed(&cur_s, &last_s, 8), 1);
	}

	// Test ID: d9etc
	#[test]
	fn signed_shift_tolerates_static_top_band_and_rejects_static_fields() {
		// nano/muffer shape: a static title bar at the top and a status band at the
		// bottom, with the middle region scrolling up by 1. The old top-anchored
		// matcher returned 0 here (row 0 never moved); the block matcher detects it.
		let last = [700u64, 701, 10, 20, 30, 40, 900, 901];
		let cur = [700u64, 701, 20, 30, 40, 50, 900, 901];
		assert_eq!(scroll_shift_signed(&cur, &last, 8), 1);
		// backward (middle slid down 1) with the same static bands
		let back = [700u64, 701, 5, 10, 20, 30, 900, 901];
		assert_eq!(scroll_shift_signed(&back, &last, 8), -1);
		// a large static or blank field matches by position but hasn't moved, so it
		// mustn't read as a scroll, which made apt and blank areas jitter. Here rows
		// 1..6 are all the same blank band, and only row 0 changed, in place.
		let bl_last = [1u64, 5, 5, 5, 5, 5, 5, 9];
		let bl_cur = [2u64, 5, 5, 5, 5, 5, 5, 9];
		assert_eq!(scroll_shift_signed(&bl_cur, &bl_last, 8), 0);
	}

	// Test ID: danab
	#[test]
	fn repeated_output_on_a_half_empty_screen_is_not_a_scroll() {
		// A cleared screen, then the same short command run twice: the second
		// listing re-prints the first one's rows lower down while the originals
		// stay put. That's a copy rather than a shift. The blank field below gives
		// enough matches by position to clear `need`, and the repeated rows fall on
		// rows that were blank, so the old moved test passed and the new output
		// slid down from under the prompt. The vacated half of the moved test
		// rejects it, since the sources never left.
		const B: u64 = 77; // blank row fingerprint (identical for every blank row)
		let listing = [101u64, 102, 103, 104, 105, 106];
		let (p1, p2, p2c) = (200u64, 201, 202); // prompts; p2c = p2 + typed command
		let n = 24;
		let mut last = vec![p1];
		last.extend_from_slice(&listing);
		last.push(p2);
		last.resize(n, B);
		let mut cur = vec![p1];
		cur.extend_from_slice(&listing);
		cur.push(p2c);
		cur.extend_from_slice(&listing);
		cur.push(p2); // fresh prompt, same text as the last one
		cur.resize(n, B);
		assert_eq!(scroll_shift_signed(&cur, &last, APP_SCROLL_MAX), 0);
	}

	// An option list, as in a question or select TUI: moving the highlight swaps
	// in a description block of another height, so the short footer below it
	// (hint line, rule, key help) shifts a row and vacates its sources, which
	// passes the vacated-move test. The rewritten description and the 2 marker
	// rows above it are left unexplained, and blank rows give the matches by
	// position. A real scroll explains nearly all of a frame's change, and this
	// explains about half, so the explanation gate rejects it in both detectors.
	fn list_relayout_frames() -> (Vec<u64>, Vec<u64>) {
		const B: u64 = 9; // blank rows all share one fingerprint
		let conv: Vec<u64> = (2000..2015).collect(); // static conversation above
		let mut small = conv.clone(); // highlight on option 1, 2 desc lines
		small.extend_from_slice(&[100, 110, B, 300, 301, B, 400, B, 500, 501, 502]);
		small.resize(30, B);
		let mut big = conv; // highlight on option 2, 3 desc lines
		big.extend_from_slice(&[101, 111, B, 310, 311, 312, B, 400, B, 500, 501, 502]);
		big.resize(30, B);
		(small, big)
	}

	// Test ID: dap7n
	#[test]
	fn list_relayout_description_height_change_is_not_a_scroll() {
		let (small, big) = list_relayout_frames();
		// grow: the footer slid down one row; shrink: back up one. Neither is a
		// scroll, so the pane cuts straight to it rather than gliding the list.
		assert_eq!(scroll_shift_signed(&big, &small, APP_SCROLL_MAX), 0);
		assert_eq!(scroll_shift_signed(&small, &big, APP_SCROLL_MAX), 0);
	}

	// Test ID: d9hh6
	#[test]
	fn static_bands_measures_title_and_status() {
		// nano shape: static title (rows 0..2), scroll region (2..6), status band (6..8)
		let last = [700u64, 701, 10, 20, 30, 40, 900, 901];
		let cur = [700u64, 701, 20, 30, 40, 50, 900, 901];
		assert_eq!(static_bands(&cur, &last), (2, 2));
		// no bands: every row changed
		let a = [1u64, 2, 3, 4];
		let b = [5u64, 6, 7, 8];
		assert_eq!(static_bands(&a, &b), (0, 0));
		// a fully static frame would have the bands meet -> zeroed (no scroll region)
		assert_eq!(static_bands(&last, &last), (0, 0));
		// length mismatch isn't measurable
		assert_eq!(static_bands(&a, &last), (0, 0));
	}

	// Test ID: dase9
	#[test]
	fn a_scrollback_clear_reads_as_everything_that_refilled_it() {
		// ordinary growth
		assert_eq!(pushed_since(75, 0), 75);
		assert_eq!(pushed_since(76, 75), 1);
		assert_eq!(pushed_since(75, 75), 0);
		// `clear` truncates, then the same listing refills to the same depth. The
		// per-frame difference reads 0 here, which was the bug. Sampled per read
		// cycle the depth before the clear is still 76, and the drop says all 75
		// lines now in the buffer arrived after the clear.
		assert_eq!(pushed_since(75, 76), 75);
		// a bare `clear` with no output that follows must not arm anything
		assert_eq!(pushed_since(0, 76), 0);
		// entering the alt screen drops the depth to 0 the same way
		assert_eq!(pushed_since(0, 500), 0);
	}

	// Test ID: dasea
	#[test]
	fn missed_samples_are_recovered_not_lost() {
		// The sampler gives up rather than contend with the reader, so a busy pane
		// skips cycles. The baseline only advances on a successful sample, so the
		// next one spans everything that was missed.
		let (mut pushed, mut baseline) = (0usize, 10usize);
		for depth in [12usize, 15, 20] {
			// pretend the samples between these were all lock misses
			pushed += pushed_since(depth, baseline);
			baseline = depth;
		}
		assert_eq!(pushed, 10, "20 - 10, however many samples were dropped");
		// and a truncation inside the gap still arrives in full
		let mut pushed = 0usize;
		pushed += pushed_since(30, 20); // grew
		pushed += pushed_since(8, 30); // cleared, refilled to 8
		assert_eq!(pushed, 18);
	}

	// Build and wakeup sample the same baseline, in whichever order they get to
	// the grid, so a line pushed between them is banked by the first and found
	// already counted by the second. With 2 baselines it was counted twice, and a
	// settled view hopped down a line and eased back.
	// Test ID: dbtwg
	#[test]
	fn a_build_that_beats_the_wakeup_counts_a_line_once() {
		let mut depth = DepthSampler::default();
		depth.rebaseline(168);
		// the build first to the grid, then that read cycle's wakeup
		assert_eq!(depth.take(169), 1);
		depth.sample(169);
		assert_eq!(depth.take(169), 0);
		// the wakeup first, then the build
		depth.sample(170);
		assert_eq!(depth.take(170), 1);
		assert_eq!(depth.take(170), 0);
		// a clear-and-refill a wakeup saw is all new, even at the same depth
		depth.sample(20);
		depth.sample(170);
		assert_eq!(depth.take(170), 170);
		// a reflow's change of depth isn't output
		depth.rebaseline(150);
		assert_eq!(depth.take(150), 0);
	}

	// A live overlay pinned to the bottom edge of a scrolling viewport, composited
	// over the last region row so that row changes on every step - muffer's "N new
	// messages"/"Jump to bottom" pill, captured from a real session: 30 rows, the
	// transcript sliding down one row per wheel notch, the pill at row 24, and 5
	// rows of input box and hints below it. The unchanged-suffix walk stops below
	// the pill, so it used to sit inside the sliding region and ghost.
	fn muffer_pill_frames(pill_last: u64, pill_cur: u64) -> ([u64; 30], [u64; 30]) {
		let mut last = [0u64; 30];
		let mut cur = [0u64; 30];
		for row in 0..24 {
			last[row] = 100 + row as u64;
			// content moved down one row (wheel up): row 0 is freshly revealed
			cur[row] = if row == 0 { 99 } else { 100 + row as u64 - 1 };
		}
		last[24] = pill_last;
		cur[24] = pill_cur;
		for row in 25..30 {
			last[row] = 900 + row as u64; // input box + hint rows, unchanged
			cur[row] = 900 + row as u64;
		}
		(cur, last)
	}

	// Test ID: dasck
	#[test]
	fn a_live_bottom_overlay_is_pinned_not_slid() {
		// the pill's text changes every step (it is composited over scrolling content)
		let (cur, last) = muffer_pill_frames(700, 701);
		let shift = scroll_shift_signed(&cur, &last, APP_SCROLL_MAX);
		assert_eq!(shift, -1, "a wheel notch back is still a clean one-row scroll");
		// what the old unchanged-suffix walk saw: the pill row inside the region
		assert_eq!(static_bands(&cur, &last), (0, 5));
		// the shift's own extent stops at row 23, so the pill row is band
		assert_eq!(translate_span(&cur, &last, shift), Some((0, 23)));
		assert_eq!(slide_bands(&cur, &last, shift), (0, 6));
	}

	// Test ID: dascm
	#[test]
	fn pinning_the_overlay_keeps_it_out_of_the_strip() {
		// the rows a step retires come from the region, never from the pinned
		// overlay, since a strip row with the pill would draw it again in the gap
		let (cur, last) = muffer_pill_frames(700, 701);
		let (st, sb) = slide_bands(&cur, &last, -1);
		let range = vanished_range(-1, st, sb, 30);
		assert_eq!(range, 23..24, "the region's own last row leaves, not the pill's");
		assert!(!range.contains(&24));
		// with the unchanged-suffix walk alone the pill's own row was retired into
		// the strip, which is what drew it a second time inside the reveal
		let (ost, osb) = static_bands(&cur, &last);
		assert!(vanished_range(-1, ost, osb, 30).contains(&24));
	}

	// Test ID: dascn
	#[test]
	fn a_band_never_swallows_a_row_that_scrolled() {
		// an overlay left mid-region, such as the dim scroll-hint arrow muffer also
		// floats in the viewport, mustn't hand every row past it to the band. The
		// span is anchored on the moved rows, so it can only widen outward, never
		// pull in across one.
		let (mut cur, mut last) = muffer_pill_frames(700, 701);
		last[12] = 555; // a live one-row overlay floating mid-transcript
		cur[12] = 556;
		let shift = scroll_shift_signed(&cur, &last, APP_SCROLL_MAX);
		assert_eq!(shift, -1);
		let (st, sb) = slide_bands(&cur, &last, shift);
		assert_eq!((st, sb), (0, 6), "the mid-region overlay does not collapse the region");
		assert!(30 - sb > 13, "rows below the stranded overlay still slide");
	}

	// Muffer on Enter with a 5-line message, as it repaints at 50 rows: the
	// transcript climbs 3 rows, and the message climbs 6 out of the collapsing input
	// box, with the queued hint, spinner, and a fresh box under it.
	fn muffer_enter_frames() -> (Vec<u64>, Vec<u64>) {
		let (rule, spin, foot, hint, prompt, busy) = (7, 8, 9, 11, 12, 13);
		let mut last = vec![0u64; 50];
		for (row, v) in last.iter_mut().enumerate().take(39) {
			*v = 1062 + row as u64;
		}
		last[40] = spin;
		last[42] = rule;
		for j in 0..5 {
			last[43 + j] = 2000 + j as u64;
		}
		last[48] = rule;
		last[49] = foot;
		let mut cur = vec![0u64; 50];
		for (row, v) in cur.iter_mut().enumerate().take(36) {
			*v = 1065 + row as u64;
		}
		for j in 0..5 {
			cur[37 + j] = 2000 + j as u64;
		}
		cur[42] = hint;
		cur[44] = spin;
		cur[46] = rule;
		cur[47] = prompt;
		cur[48] = rule;
		cur[49] = busy;
		(cur, last)
	}

	// Test ID: dd0yx
	#[test]
	fn an_entered_message_slides_whole() {
		let (cur, last) = muffer_enter_frames();
		assert_eq!(scroll_shift_signed(&cur, &last, APP_SCROLL_MAX), 3);
		assert_eq!(translate_span(&cur, &last, 3), Some((0, 39)));
		// the message ends on row 41: every line of it slides, the hint under it stays
		assert_eq!(slide_bands(&cur, &last, 3), (0, 8));
		assert_eq!(vanished_range(3, 0, 8, 50), 0..3, "the strip is still the top rows");
		// the same frames upside down: a step back takes rows above the span
		let (mut rc, mut rl) = (cur.clone(), last.clone());
		rc.reverse();
		rl.reverse();
		assert_eq!(scroll_shift_signed(&rc, &rl, APP_SCROLL_MAX), -3);
		assert_eq!(slide_bands(&rc, &rl, -3), (8, 0));
	}

	// Test ID: dd0yy
	#[test]
	fn a_row_that_moved_less_or_nowhere_stays_band() {
		let (mut cur, mut last) = muffer_enter_frames();
		// the fourth and fifth lines climbed only 2: sliding them from 3 would drop
		// them a row first
		last[42] = 2003;
		last[43] = 2004;
		last[46] = 31;
		last[47] = 32;
		assert_eq!(slide_bands(&cur, &last, 3), (0, 10));
		// and a row redrawn in place is never taken
		let (c2, l2) = muffer_enter_frames();
		cur = c2;
		last = l2;
		last[40] = cur[40];
		assert_eq!(slide_bands(&cur, &last, 3), (0, 10));
	}

	// Test ID: dascp
	#[test]
	fn bands_only_ever_grow_against_the_unchanged_walk() {
		// combining by max is what keeps this from regressing the settled shapes: for
		// every app in the matrix the pinned rows must be at least what they were.
		for (top, bot) in [(0usize, 1usize), (0, 2), (1, 2), (2, 2), (0, 0)] {
			for shift in [1i32, 2, -1, -2] {
				let (last, cur) = app_frames(24, top, bot, shift);
				let (sst, ssb) = static_bands(&cur, &last);
				let (st, sb) = slide_bands(&cur, &last, shift);
				assert!(st >= sst && sb >= ssb, "top={top} bot={bot} shift={shift}: bands shrank {sst},{ssb} -> {st},{sb}");
				// and the settled app shapes are unchanged by the addition
				assert_eq!((st, sb), (top, bot), "top={top} bot={bot} shift={shift}");
			}
		}
	}

	// Test ID: dcnpj
	#[test]
	fn a_recorded_scroll_pins_an_overlay_repainted_at_its_strip_edge() {
		// the same pill, with the engine's record saying rows 0..25 scrolled: the rows
		// under the region are held by the region alone, the pill row by this
		let (cur, last) = muffer_pill_frames(700, 701);
		assert_eq!(repainted_edge(&cur, &last, &(0..25), -1), 1);
		// a clean scroll moved the edge row too
		let (mut cur, last) = muffer_pill_frames(700, 701);
		cur[24] = last[23];
		assert_eq!(repainted_edge(&cur, &last, &(0..25), -1), 0);
	}

	// Test ID: dcnpk
	#[test]
	fn an_overlay_over_the_top_edge_is_held_scrolling_forward() {
		let last: Vec<u64> = (0..24).map(|i| 100 + i).collect();
		let mut cur = last.clone();
		cur[1..19].copy_from_slice(&last[3..21]);
		cur[19] = 7;
		cur[20] = 8;
		cur[1] = 555;
		assert_eq!(repainted_edge(&cur, &last, &(1..21), 2), 1);
	}

	// Test ID: dcnpm
	#[test]
	fn a_frame_repainted_wholesale_pins_nothing() {
		let last: Vec<u64> = (0..30).map(|i| 100 + i).collect();
		let cur: Vec<u64> = (0..30).map(|i| 5000 + i).collect();
		assert_eq!(repainted_edge(&cur, &last, &(0..25), -1), 0);
		assert_eq!(repainted_edge(&cur, &last, &(0..25), 3), 0);
		assert_eq!(repainted_edge(&last, &last, &(0..25), 25), 0);
	}

	// 2 frames of 24 rows, as fingerprints and cells, for the held-row rules.
	struct Frames {
		cur: Vec<u64>,
		last: Vec<u64>,
		cells: Vec<Vec<StripCell>>,
		was: Vec<Vec<StripCell>>,
	}

	impl Frames {
		fn new(last: &[String], cur: &[String]) -> Self {
			let prints = |rows: &[String]| rows.iter().map(|row| fnv_row(row.chars())).collect();
			let cells = |rows: &[String]| rows.iter().map(|row| text_row(row)).collect();
			Self { cur: prints(cur), last: prints(last), cells: cells(cur), was: cells(last) }
		}

		fn rows(&self) -> StepRows<'_> {
			StepRows { cur: &self.cur, last: &self.last, cells: &self.cells, was: &self.was }
		}
	}

	// A listing from line `first`. Its lines all start alike and end different than the rest.
	fn listing(first: usize) -> Vec<String> {
		(first..first + 24).map(|i| format!("  out {i:04} same words here {:03}", i * 7919 % 1000)).collect()
	}

	// The same with a pill over the row at `row`.
	fn piled(mut rows: Vec<String>, row: usize) -> Vec<String> {
		rows[row].replace_range(12..28, " Jump to bottom ");
		rows
	}

	// Test ID: dgyj1
	#[test]
	fn an_overlay_stays_on_the_edge_new_rows_come_in_at() {
		// a notch down with the pill on the last row, then the same upside down
		for k in [1usize, 3] {
			let down = Frames::new(&piled(listing(100), 23), &piled(listing(100 + k), 23));
			assert_eq!(down.rows().stayed_edge(&(0..24), k as i32), 1, "down {k}");
			let up = Frames::new(&piled(listing(100), 0), &piled(listing(100 - k), 0));
			assert_eq!(up.rows().stayed_edge(&(0..24), -(k as i32)), 1, "up {k}");
		}
		// plain output, however alike its lines are
		for k in [1usize, 3] {
			let plain = Frames::new(&listing(100), &listing(100 + k));
			assert_eq!(plain.rows().stayed_edge(&(0..24), k as i32), 0);
			assert_eq!(Frames::new(&listing(100 + k), &listing(100)).rows().stayed_edge(&(0..24), -(k as i32)), 0);
		}
		// a screen drawn over with something else
		let other: Vec<String> = (0..24).map(|i| format!("  new {i:04} same words here xyz")).collect();
		assert_eq!(Frames::new(&listing(100), &other).rows().stayed_edge(&(0..24), 1), 0);
	}

	// Test ID: dgyj2
	#[test]
	fn a_pill_drawn_after_the_scroll_is_held_from_there() {
		let hold = |last: &[String], cur: &[String], dir: i8, off: f32| {
			let mut held = (0, 0);
			let range = Frames::new(last, cur).rows().hold_still(&mut held, (0, 24), dir, off);
			(held, range)
		};
		assert_eq!(hold(&listing(100), &piled(listing(100), 23), -1, -2.5), ((0, 1), 23..24));
		assert_eq!(hold(&listing(100), &piled(listing(100), 0), 1, 2.5), ((1, 0), 0..1));
		// nothing changed, or everything did
		assert_eq!(hold(&listing(100), &listing(100), -1, -2.5), ((0, 0), 24..24));
		assert_eq!(hold(&listing(100), &listing(500), -1, -2.5), ((0, 0), 24..24));
		// nor is there anything to hold once a resize leaves fewer rows than were held
		for (dir, mut held) in [(1, (30, 0)), (-1, (0, 30))] {
			let frames = Frames::new(&listing(100), &piled(listing(100), if dir > 0 { 0 } else { 23 }));
			assert_eq!(frames.rows().hold_still(&mut held, (0, 24), dir, 2.5 * f32::from(dir)), 0..0);
		}
		// a change on the side the rows come in at is the program drawing them
		assert_eq!(hold(&listing(100), &piled(listing(100), 0), -1, -2.5), ((0, 0), 24..24));
		// and so is a blank row filled in while the slide is still bringing the whole height in
		let mut undrawn = listing(100);
		undrawn[23] = " ".repeat(34);
		assert_eq!(hold(&undrawn, &listing(100), -1, -24.0), ((0, 0), 24..24));
		// 2026122119434618. A row that had text was drawn by then, so it's covered, and a blank one beside it goes along.
		for off in [-24.0, -60.0] {
			assert_eq!(hold(&listing(100), &piled(listing(100), 23), -1, off), ((0, 1), 23..24));
			assert_eq!(hold(&listing(100), &piled(listing(100), 0), 1, -off), ((1, 0), 0..1));
			assert_eq!(hold(&undrawn, &piled(piled(undrawn.clone(), 22), 23), -1, off), ((0, 2), 22..24));
			assert_eq!(hold(&undrawn, &piled(undrawn.clone(), 23), -1, off), ((0, 0), 24..24));
		}
	}

	// Test ID: dgyj3
	#[test]
	fn held_rows_never_shrink_while_a_slide_runs() {
		// The first step was a repaint and held 3 rows at the bottom. The next one is recorded, over a region that reaches a row further.
		let frames = Frames::new(&listing(100), &listing(99));
		let blank = fnv_row([' '; 34].into_iter());
		let mut held = (0, 3);
		let range = frames.rows().hold_recorded(&mut held, &(0..22), -1, true, true, blank);
		assert_eq!((held, range), ((0, 3), Some(20..21)));
		// at rest it starts over, and so does a slide in some other region
		held = (0, 3);
		assert_eq!(frames.rows().hold_recorded(&mut held, &(0..22), -1, true, false, blank), None);
		assert_eq!(held, (0, 2));
		held = (0, 14);
		assert_eq!(frames.rows().hold_recorded(&mut held, &(12..22), -1, true, true, blank), None);
		assert_eq!(held, (12, 2));
	}

	// Test ID: dgykc
	#[test]
	fn a_held_row_is_no_place_to_look_on_from() {
		// 2026122118102800. One row is held at the strip's edge, and only the row past it changed as if something were drawn over it. The edge row came along, so there's no overlay at the edge, and the next step would have added the next.
		let blank = fnv_row([' '; 34].into_iter());
		for k in [1i32, 3] {
			for back in [true, false] {
				let step = if back { -k } else { k };
				let (past, edge, one) = if back { (22, 23, (0, 1)) } else { (1, 0, (1, 0)) };
				let moved = Frames::new(&listing(100), &piled(listing((100 + step) as usize), past));
				let mut held = one;
				let (edges, _) = moved.rows().hold_inferred(&mut held, Some((0, 24)), step);
				assert_eq!((held, edges), (one, (0, 24)), "repainted, by {step}");
				moved.rows().hold_recorded(&mut held, &(0..24), step, false, true, blank);
				assert_eq!(held, one, "recorded, by {step}");
				let still = Frames::new(&listing(100), &piled(listing(100), past));
				let range = still.rows().hold_still(&mut held, (0, 24), step.signum() as i8, step as f32);
				assert_eq!((held, range.len()), (one, 0), "still, by {step}");
				// an overlay that takes in the edge row as well is held whole
				let both = Frames::new(&listing(100), &piled(piled(listing((100 + step) as usize), past), edge));
				both.rows().hold_inferred(&mut held, Some((0, 24)), step);
				assert_eq!(held.0 + held.1, 2, "2 rows, by {step}");
			}
		}
	}

	// Test ID: dgykd
	#[test]
	fn text_with_a_bit_of_it_changed_came_along() {
		let came = |row: &str, text: &str| super::came_along(&text_row(row), &text_row(text));
		assert!(came("  out 0100 same words   |", "  out 0100 same words   #"), "scrollbar");
		assert!(came("  job 12 running 10s     ", "  job 12 running 9s      "), "counter");
		assert!(!came("  out 01 Jump to bottom  ", "  out 0100 same words    "), "over text");
		assert!(!came("  out 0100    3 new      ", "  out 0100 same words    "), "short, but it hides a word");
		assert!(!came("  out 7%                 ", "  out 0100 same words    "), "too short to tell by itself");
		assert!(!came(":                        ", "  out 0100 same words    "), "a prompt");
		assert!(!came(":                        ", "                         "), "a prompt over a blank line");
		assert!(!came("                         ", "  out 0100 same words    "), "wiped");
		// and in a step, a row with only its scrollbar cell changed isn't held
		let mut cur = listing(99);
		cur[23].replace_range(29..30, "#");
		let frames = Frames::new(&listing(100), &cur);
		assert_eq!(repainted_edge(&frames.cur, &frames.last, &(0..24), -1), 1);
		assert_eq!(frames.rows().covered_edge(&(0..24), -1), 0);
		let mut held = (0, 0);
		cur = listing(100);
		cur[23].replace_range(29..30, "#");
		Frames::new(&listing(100), &cur).rows().hold_still(&mut held, (0, 24), -1, -2.5);
		assert_eq!(held, (0, 0));
	}

	// Test ID: dgyj4
	#[test]
	fn a_row_goes_to_the_strip_without_the_overlay_on_it() {
		// the pill was already on the row, and the slide let it ride until now
		let text = |rows: &[Vec<StripCell>]| -> Vec<String> { rows.iter().map(|row| row.iter().map(|cell| cell.c).collect()).collect() };
		let last = piled(listing(100), 23);
		let mut frames = Frames::new(&last, &piled(listing(99), 23));
		let rows = take_rows(&mut frames.was, &frames.cells, 22..24, -1, (0, 1));
		assert_eq!(rows.len(), 2);
		assert_eq!(text(&rows)[0], last[22]);
		assert!(!text(&rows)[1].contains("Jump"), "{:?}", text(&rows)[1]);
		assert!(text(&rows)[1].starts_with("  out 0123"), "the text beside it stays: {:?}", text(&rows)[1]);
		// a row the pill has only now covered goes whole
		let mut frames = Frames::new(&listing(100), &piled(listing(99), 23));
		assert_eq!(text(&take_rows(&mut frames.was, &frames.cells, 22..24, -1, (0, 1))), listing(100)[22..]);
		// a snapshot from before a resize fills nothing
		assert!(take_rows(&mut [], &frames.cells, 22..24, -1, (0, 1)).is_empty());
	}

	// Test ID: dgzpq
	#[test]
	fn a_wiped_row_keeps_its_text_where_it_was() {
		// 2026122119434596. The rest of a wide character went with an overlay beside it, and came back as a column of its own.
		let cells = |text: &str| -> Vec<StripCell> { text_row(text).into_iter().flat_map(|cell| if cell.c < '\u{4e00}' { vec![cell] } else { vec![StripCell { wide: 2, ..cell }, StripCell { c: ' ', wide: 0, ..cell }] }).collect() };
		let read = |row: &[StripCell]| row.iter().map(|cell| cell.c).collect::<String>();
		let cases = [
			("子丑寅卯辰巳午未", "天地玄 Jump 洪荒", "子丑寅 Jump 午未", "天 地 玄       洪 荒 "),
			("plain words here", "天地玄 Jump 洪荒", "子丑寅 Jump 午未", "天 地 玄       洪 荒 "),
			// and one that's in wide characters itself
			("子丑寅卯辰巳午未", "天地跳到底部洪荒", "子丑跳到底部午未", "天 地         洪 荒 "),
		];
		for (past, was, now, want) in cases {
			for step in [-1, 1] {
				let (mut last, mut cur) = ([past, was].map(cells), [past, now].map(cells));
				if step > 0 {
					last.reverse();
					cur.reverse();
				}
				let (row, held) = if step < 0 { (1, (0, 1)) } else { (0, (1, 0)) };
				let rows = take_rows(&mut last, &cur, row..row + 1, step, held);
				assert_eq!(read(&rows[0]), want, "by {step}, past {past}");
				assert_eq!(rows[0].iter().map(|cell| usize::from(cell.wide)).sum::<usize>(), 16, "by {step}, past {past}");
			}
		}
	}

	// Test ID: dgzpr
	#[test]
	fn both_rows_of_an_overlay_are_wiped_when_they_read_alike() {
		// 2026122119434596
		let read = |row: &[StripCell]| row.iter().map(|cell| cell.c).collect::<String>();
		let both = |first: usize, at: usize| piled(piled(listing(first), at), at + 1);
		for (step, at, held) in [(-1, 22, (0, 2)), (1, 0, (2, 0))] {
			let cur = if step < 0 { 99 } else { 101 };
			// with a blank line next to the overlay too, which says nothing about the text
			for gap in [false, true] {
				let mut frames = Frames::new(&both(100, at), &both(cur, at));
				if gap {
					frames.was[if step < 0 { at - 1 } else { at + 2 }] = text_row(&" ".repeat(34));
				}
				for (i, row) in take_rows(&mut frames.was, &frames.cells, at..at + 2, step, held).iter().enumerate() {
					let mut want = listing(100 + at).swap_remove(i);
					want.replace_range(12..28, &" ".repeat(16));
					assert_eq!(read(row), want, "by {step}, gap {gap}");
				}
			}
			// and the slide holds both from its first step
			let frames = Frames::new(&both(100, at), &both(cur, at));
			let mut now = (0, 0);
			frames.rows().hold_inferred(&mut now, None, step);
			assert_eq!(now, held, "repainted, by {step}");
			now = (0, 0);
			frames.rows().hold_recorded(&mut now, &(0..24), step, true, false, 0);
			assert_eq!(now, held, "recorded, by {step}");
		}
		// 2 text lines that read alike did scroll, whatever is drawn over the next one
		let mut last = listing(100);
		last[22] = last[23].clone();
		let mut cur = last.clone();
		cur.rotate_right(1);
		cur[23] = last[22].clone();
		let frames = Frames::new(&last, &piled(cur, 22));
		assert_eq!(frames.rows().overlay_edge(&(0..24), -1, true), 0);
	}

	// Test ID: dgzpv
	#[test]
	fn text_that_changes_as_it_moves_only_goes_on_with_a_slide() {
		// 2026122120062256. Counters on 2 lines of 3, which leaves too few that moved whole.
		let clock = |row: &String, tick: usize| format!("{}{tick:02}s", &row[..27]);
		let ticking = |first: usize, tick: usize| -> Vec<String> { listing(first).iter().enumerate().map(|(i, row)| if (first + i).is_multiple_of(3) { row.clone() } else { clock(row, tick) }).collect() };
		let shift = |last: &[String], cur: &[String], sliding: Option<(usize, usize)>| Frames::new(last, cur).rows().shift(sliding);
		for by in [-3i32, -1, 1, 3] {
			let to = (100 + by) as usize;
			assert_eq!(shift(&ticking(100, 10), &ticking(to, 27), None), 0, "by {by} at rest");
			for edges in [(0, 24), (2, 22)] {
				assert_eq!(shift(&ticking(100, 10), &ticking(to, 27), Some(edges)), by, "by {by} in {edges:?}");
			}
		}
		// ticking in place on some lines or on all, a new screen, and one with 3 lines that did move
		let all = |tick: usize| -> Vec<String> { listing(100).iter().map(|row| clock(row, tick)).collect() };
		let mut some = listing(500);
		some[10..13].clone_from_slice(&listing(100)[12..15]);
		// or a new page with the old one's last 4 lines at its top, too few to go by
		let mut page = listing(500);
		page[..4].clone_from_slice(&listing(100)[20..]);
		for (last, cur) in [(ticking(100, 10), ticking(100, 27)), (all(10), all(27)), (listing(100), listing(500)), (listing(100), some), (listing(100), page)] {
			assert_eq!(shift(&last, &cur, Some((0, 24))), 0, "{cur:#?}");
		}
		// a panel that moves over blank rows while a list above it changes, since blank rows line up with any shift
		let panel = |first: usize, at: usize| -> Vec<String> {
			let mut rows = vec![" ".repeat(listing(0)[0].len()); 24];
			rows[..6].clone_from_slice(&listing(first)[..6]);
			rows[at..at + 4].clone_from_slice(&listing(900)[..4]);
			rows
		};
		assert_eq!(shift(&panel(100, 14), &panel(500, 10), Some((0, 24))), 0, "a panel over blank rows");
		// a region from before a resize
		assert_eq!(shift(&ticking(100, 10), &ticking(101, 27), Some((0, 30))), 0);
	}

	// App-scroll cases, per app, for the alt-screen slide. Each full-screen app
	// repaints in its own way, and the (shift, static band) pair the detector
	// finds sets whether the pane slides or cuts straight to the new frame. These
	// model each app's frames, so a change to the detector, the bands, or
	// SLIDE_TOP_BAND_APPS shows up here. cicd/tests/scroll runs the same cases
	// end to end through SILK_SCROLLDBG.

	// Build a (last, cur) frame pair modeling a full-screen app whose middle scroll
	// region moved up by `shift` rows (forward = content scrolls up, newer rows in at
	// the bottom), with `top` static title rows above and `bot` static status rows
	// below. Row fingerprints are arbitrary distinct u64s viewing a rolling window, so
	// a shift reuses neighboring content rows exactly as a real repaint does.
	fn app_frames(rows: usize, top: usize, bot: usize, shift: i32) -> (Vec<u64>, Vec<u64>) {
		let pool: Vec<u64> = (1000u64..1000 + rows as u64 * 4).collect(); // content pool
		let title: Vec<u64> = (1u64..=top as u64).collect(); // static top band
		let status: Vec<u64> = (900u64..900 + bot as u64).collect(); // static bottom band
		let mid = rows - top - bot;
		let frame = |off: usize| -> Vec<u64> {
			let mut v = title.clone();
			v.extend_from_slice(&pool[off..off + mid]);
			v.extend_from_slice(&status);
			v
		};
		let base = rows; // window origin with room to move either way
		let last = frame(base);
		let cur = frame((base as i32 + shift) as usize);
		(last, cur)
	}

	// The build() decision: engage the smooth slide only when there's no static top
	// band, unless the top-band toggle is on. Mirrors the gate in build().
	fn slide_engages(top_band: usize) -> bool {
		SLIDE_TOP_BAND_APPS || top_band == 0
	}

	// Test ID: d9j49
	#[test]
	fn less_slides_no_top_band() {
		// less fills from the top and keeps only a bottom status line, so there's no
		// static top band: the middle scrolls, the detector sees it, and build slides.
		let (last, cur) = app_frames(24, 0, 1, 1);
		assert_eq!(scroll_shift_signed(&cur, &last, APP_SCROLL_MAX), 1);
		let (st, sb) = static_bands(&cur, &last);
		assert_eq!(st, 0, "less has no static top band");
		assert_eq!(sb, 1, "less keeps a single-row status line");
		assert!(slide_engages(st), "less must slide smoothly");
	}

	// Test ID: d9j4a
	#[test]
	fn vim_slides_no_top_band() {
		// vim/vim.tiny paints text from row 0 with a status + command line at the
		// bottom (2 static rows), no title bar: same "no top band -> slide" as less.
		let (last, cur) = app_frames(24, 0, 2, 2);
		assert_eq!(scroll_shift_signed(&cur, &last, APP_SCROLL_MAX), 2);
		let (st, sb) = static_bands(&cur, &last);
		assert_eq!(st, 0, "vim has no static top band");
		assert_eq!(sb, 2, "vim keeps a status + command line");
		assert!(slide_engages(st), "vim must slide smoothly");
	}

	// Test ID: d9kmh
	#[test]
	fn nano_slides_with_top_band() {
		// nano keeps a title bar at the top and a 2-row help band at the bottom, so
		// the middle scroll region has a static top band. With SLIDE_TOP_BAND_APPS on
		// (the scrolled-off strip fills the reveal gap exactly) the slide engages; the
		// expectation tracks the toggle, and the band detection asserted below is
		// what matters either way.
		let (last, cur) = app_frames(24, 1, 2, 1);
		assert_eq!(scroll_shift_signed(&cur, &last, APP_SCROLL_MAX), 1);
		let (st, sb) = static_bands(&cur, &last);
		assert_eq!(st, 1, "nano keeps a title bar (static top band)");
		assert_eq!(sb, 2, "nano keeps a 2-row help band");
		assert_eq!(slide_engages(st), SLIDE_TOP_BAND_APPS, "top-band app slides per the toggle");
	}

	// Test ID: d9kmj
	#[test]
	fn muffer_slides_with_top_band() {
		// muffer (the TUI) keeps a static header, so like nano it has a top band and
		// follows the toggle. Model a 2-row header + one-row footer.
		let (last, cur) = app_frames(30, 2, 1, 1);
		assert_eq!(scroll_shift_signed(&cur, &last, APP_SCROLL_MAX), 1);
		let (st, _sb) = static_bands(&cur, &last);
		assert_eq!(st, 2, "muffer keeps a static header (top band)");
		assert_eq!(slide_engages(st), SLIDE_TOP_BAND_APPS, "top-band app slides per the toggle");
	}

	// Test ID: d9j4b
	#[test]
	fn app_wheel_multi_line_jump_still_detected() {
		// a wheel notch in a mouse-tracking app repaints a several-line jump, not one
		// line: it must still be detected as a clean scroll (up to APP_SCROLL_MAX), not
		// hard-cut as a page turnover. less-shaped so it slides.
		let (last, cur) = app_frames(40, 0, 1, 6);
		assert_eq!(scroll_shift_signed(&cur, &last, APP_SCROLL_MAX), 6);
		// but a jump past the window isn't eased, since it isn't a clean scroll
		let (last2, cur2) = app_frames(40, 0, 1, (APP_SCROLL_MAX + 5) as i32);
		assert_eq!(scroll_shift_signed(&cur2, &last2, APP_SCROLL_MAX), 0);
	}

	// Test ID: dc55m
	#[test]
	#[cfg_attr(miri, ignore = "too slow under Miri")]
	fn strip_rows_style_the_rows_the_engine_kept() {
		// alt screen, no scrollback: the rows a scroll pushes off come back styled
		// for the strip, in screen order, in the color they were drawn in
		let (cols, lines) = (8usize, 4usize);
		let mut term = term_fed(cols, lines, 1000, "");
		term.set_scroll_ledger_rows(crate::scroll::SLIDE_ROWS);
		feed(&mut term, "\x1b[?1049h\x1b[31mred\x1b[0m\r\nnext\r\nthird\r\nlast");
		feed(&mut term, "\r\n\r\n");
		assert_eq!(term.scroll_ledger().lines(), 2);
		let settings = config::Settings::default();
		let rows = strip_rows(term.scroll_ledger().rows(), cols, term.colors(), &settings, &mut palette::Readable::default());
		let text: Vec<String> = rows.iter().map(|r| r.iter().map(|c| c.c).collect::<String>().trim_end().to_string()).collect();
		assert_eq!(text, ["red", "next"]);
		assert_ne!(rows[0][0].fg, rows[1][0].fg);
		// a resize forgets them: nothing of another width may get into the strip
		term.resize(crate::term::TermDimensions { columns: cols + 1, screen_lines: lines });
		assert!(strip_rows(term.scroll_ledger().rows(), cols, term.colors(), &settings, &mut palette::Readable::default()).is_empty());
	}

	// Test ID: dcrmk
	#[test]
	#[cfg_attr(miri, ignore = "too slow under Miri")]
	fn a_slide_survives_nanos_odd_region_step() {
		// nano scrolling up: ncurses scrolls the edit window (rows 2 to 45 of 48)
		// and, whenever the line leaving it is blank, the blank status row under
		// it as well (2 to 46). Each frame the pane reads the ledger, adds its rows
		// to the strip and grows the slide by the step. The odd step used to start
		// the ledger and the strip over, and the offset was then held to the one
		// row the fresh strip could fill: a jump of the whole lag, every other
		// step. The run opens on the wider region so the strip is also seen
		// keeping its rows when the ledger narrows.
		let _g = config::test_store_lock();
		config::update(config::Settings::default());
		let (cols, lines) = (12usize, 48usize);
		let mut term = term_fed(cols, lines, 1000, "\x1b[?1049h");
		term.set_scroll_ledger_rows(crate::scroll::SLIDE_ROWS);
		for i in 0..lines {
			feed(&mut term, &format!("\x1b[{};1Hrow {i}", i + 1));
		}
		let settings = config::Settings::default();
		let mut strip = test_strip();
		let mut scroll = crate::scroll::Scroll::new();
		let mut offsets = Vec::new();
		let ends = [46, 45, 45, 46, 45, 45, 46, 46, 45];
		for end in ends {
			feed(&mut term, &format!("\x1b[2;{end}r\x1b[2;1H\x1bM\x1b[1;48r"));
			let ledger = term.scroll_ledger();
			let region = ledger.region().start.0 as usize..ledger.region().end.0 as usize;
			let step = ledger.lines();
			let chunk = strip_rows(ledger.rows(), cols, term.colors(), &settings, &mut palette::Readable::default());
			term.scroll_ledger_mut().drain(); // a slide is in flight from here on
			assert_eq!(step, -1);
			let want = if offsets.is_empty() { end } else { 45 };
			assert_eq!(region, 1..want, "narrowed to what both moved");
			strip.push_step(-1, (region.start, region.end), chunk);
			let rows = (region.end - region.start) as f32;
			scroll.app_scroll(step as f32, strip.len() as f32, rows);
			offsets.push(scroll.app_offset());
		}
		// every step grew the slide by its line; none pulled it back toward rest
		let expect: Vec<f32> = (1..=ends.len()).map(|n| -(n as f32)).collect();
		assert_eq!(offsets, expect);
		// the strip has the rows in the order they sat, nearest the content first:
		// the row that left row 44 each step, plus the one row 45 gave up when the
		// region narrowed
		let text: Vec<String> = strip.rows.iter().map(|r| r.iter().map(|c| c.c).collect::<String>().trim_end().to_string()).collect();
		assert_eq!(text.len(), ends.len() + 1);
		assert_eq!(text.first().map(String::as_str), Some("row 36"));
		assert_eq!(text.last().map(String::as_str), Some("row 45"));
		assert!(text.windows(2).all(|w| w[0] < w[1]), "screen order: {text:?}");
	}

	// An input box on a half-empty screen: 3 transcript rows, a border, `h`
	// input lines, a border, and 2 footer rows, the rest blank.
	fn input_box(h: usize) -> String {
		use std::fmt::Write as _;
		let mut input = String::new();
		for i in 1..=h {
			let _ = write!(input, "\r\n| in {i} |");
		}
		format!("\x1b[2J\x1b[H  one\r\n  two\r\n  three\r\n+------+{input}\r\n+------+\r\n  ? help\r\n  footer")
	}

	// Test ID: dcvam
	#[test]
	#[cfg_attr(miri, ignore = "too slow under Miri")]
	fn a_box_growing_into_blank_rows_by_insert_line_pops_in() {
		// muffer's input box taking a paste: insert-line pushes the border and
		// footer down into rows that were blank, which the engine records as a
		// region scroll down. Sliding it dropped the new lines out from behind the
		// rows above, last line first.
		let (cols, lines) = (12usize, 16usize);
		let mut term = term_fed(cols, lines, 1000, &input_box(1));
		term.set_scroll_ledger_rows(crate::scroll::SLIDE_ROWS);
		let settings = config::Settings::default();
		let mut last = Vec::new();
		let prints = snapshot_rows(term.grid(), lines, cols, Some((term.colors(), &settings, &mut last, &mut palette::Readable::default())));
		term.scroll_ledger_mut().clear();
		feed(&mut term, "\x1b[6;1H\x1b[2L| in 2 |\r\n| in 3 |");
		let ledger = term.scroll_ledger();
		let region = ledger.region().start.0 as usize..ledger.region().end.0 as usize;
		assert_eq!((ledger.lines(), region.clone()), (-2, 5..lines));
		let chunk = strip_rows(ledger.rows(), cols, term.colors(), &settings, &mut palette::Readable::default());
		assert_eq!(ledger_step(false, true, 0, false, -2), Some(-2));
		assert!(slide_is_visible(-2, &region, &last, &chunk, |from, to| { row_hash(&term, to as i32) == prints[from] }), "the footer moved, so the old rule slid it");
		assert!(ledger_makes_room(-2, &region, lines, &last, &chunk));

		// the same insert on a screen with no room pushes the footer's last row off
		let mut full = term_fed(cols, 8, 1000, &input_box(1));
		full.set_scroll_ledger_rows(crate::scroll::SLIDE_ROWS);
		let mut full_last = Vec::new();
		snapshot_rows(full.grid(), 8, cols, Some((full.colors(), &settings, &mut full_last, &mut palette::Readable::default())));
		full.scroll_ledger_mut().clear();
		feed(&mut full, "\x1b[6;1H\x1b[L| in 2 |");
		let ledger = full.scroll_ledger();
		let region = ledger.region().start.0 as usize..ledger.region().end.0 as usize;
		let chunk = strip_rows(ledger.rows(), cols, full.colors(), &settings, &mut palette::Readable::default());
		assert_eq!(ledger.lines(), -1);
		assert!(!ledger_makes_room(-1, &region, 8, &full_last, &chunk));

		// vim and nano scroll back in a region above their status rows; a blank
		// file line leaving it isn't room
		let empty = vec![cells("", cols); lines];
		let gone = [cells("", cols)];
		let whole = 1..lines;
		assert!(!ledger_makes_room(-1, &(1..lines - 2), lines, &empty, &gone));
		assert!(ledger_makes_room(-1, &whole, lines, &empty, &gone));
		assert!(!ledger_makes_room(1, &whole, lines, &empty, &gone), "up");
		assert!(!ledger_makes_room(-1, &whole, lines, &empty, &[]), "none kept");
		assert!(!ledger_makes_room(-1, &whole, lines, &[], &gone), "no frame");
	}

	// Test ID: dcvb8
	#[test]
	#[cfg_attr(miri, ignore = "too slow under Miri")]
	fn a_pager_scrolling_back_is_not_room() {
		// less (and man) respond to a step back by clearing the prompt row, then a
		// reverse index at the top, then the prompt again, all in one write. The
		// row the engine keeps is the prompt row already blanked, so only the last
		// frame shows it held ink.
		use std::fmt::Write as _;
		let (cols, lines) = (12usize, 24usize);
		let mut text = String::from("\x1b[?1049h\x1b[H");
		for i in 0..lines - 1 {
			let _ = write!(text, "\x1b[{};1Hline {}", i + 1, 100 + i);
		}
		let _ = write!(text, "\x1b[{lines};1H:");
		let mut term = term_fed(cols, lines, 1000, &text);
		term.set_scroll_ledger_rows(crate::scroll::SLIDE_ROWS);
		let settings = config::Settings::default();
		let mut last = Vec::new();
		let prints = snapshot_rows(term.grid(), lines, cols, Some((term.colors(), &settings, &mut last, &mut palette::Readable::default())));
		term.scroll_ledger_mut().clear();
		feed(&mut term, "\r\x1b[K\x1b[H\x1bMline 99\r\n\x1b[24;1H\r\x1b[K:\x1b[K");
		let ledger = term.scroll_ledger();
		let region = ledger.region().start.0 as usize..ledger.region().end.0 as usize;
		assert_eq!((ledger.lines(), region.clone()), (-1, 0..lines));
		let chunk = strip_rows(ledger.rows(), cols, term.colors(), &settings, &mut palette::Readable::default());
		assert!(!chunk.iter().any(|r| has_ink(r)), "the kept row was blanked");
		assert!(slide_is_visible(-1, &region, &last, &chunk, |from, to| { row_hash(&term, to as i32) == prints[from] }));
		assert!(!ledger_makes_room(-1, &region, lines, &last, &chunk));
	}

	// Test ID: dcvan
	#[test]
	fn a_repainted_box_growing_into_blank_rows_pops_in() {
		// The same box redrawn in place, the way muffer paints: nothing scrolls the
		// grid, and the fingerprints read the border and footer moving down.
		let (cols, lines) = (12usize, 16usize);
		let rows = |text: &str| {
			let term = term_fed(cols, lines, 1000, text);
			snapshot_rows(term.grid(), lines, cols, None)
		};
		let blank = fnv_row(std::iter::repeat_n(' ', cols));
		let (last, cur) = (rows(&input_box(1)), rows(&input_box(3)));
		let shift = scroll_shift_signed(&cur, &last, APP_SCROLL_MAX);
		assert_eq!(shift, -2, "the detector reads it as a scroll down");
		assert!(shift_makes_room(&cur, &last, shift, blank));
		// shrinking back is a scroll up into the same blank rows, and slides
		let shift = scroll_shift_signed(&last, &cur, APP_SCROLL_MAX);
		assert_eq!(shift, 2);
		assert!(!shift_makes_room(&last, &cur, shift, blank), "up is never room");

		// A box with no room under it scrolls the grid instead, which the output
		// ease owns. vim scrolling back over its file with a status row under it
		// is a shift down that isn't room. Lines from 21 on are blank, so the
		// rows leaving the span are blank while the status row under them isn't.
		let file = |first: usize| {
			use std::fmt::Write as _;
			let mut text = String::new();
			for i in (0..lines - 1).filter(|i| first + i < 21) {
				let _ = write!(text, "\x1b[{};1Hline {}", i + 1, first + i);
			}
			format!("\x1b[2J\x1b[H{text}\x1b[{lines};1H-- status --")
		};
		let (last, cur) = (rows(&file(10)), rows(&file(8)));
		let shift = scroll_shift_signed(&cur, &last, APP_SCROLL_MAX);
		assert_eq!(shift, -2);
		assert_eq!((last[13], last[14]), (blank, blank));
		assert!(!shift_makes_room(&cur, &last, shift, blank), "the status row");
	}

	fn cells(text: &str, cols: usize) -> Vec<StripCell> {
		(0..cols).map(|i| StripCell { c: text.chars().nth(i).unwrap_or(' '), fg: [200; 3], bg: None, bold: false, italic: false, wide: 1, rules: CellRules::default() }).collect()
	}

	fn band_rows(term: &Term<VoidListener>, lines: usize, cols: usize) -> Vec<u64> {
		snapshot_rows(term.grid(), lines, cols, None)
	}
	fn blank_row(cols: usize) -> u64 {
		fnv_row(std::iter::repeat_n(' ', cols))
	}

	// Test ID: dcg3k
	#[test]
	fn a_progress_line_redrawn_under_new_output_is_held_still() {
		let (cols, lines) = (30usize, 8usize);
		let mut s = (0..20).map(|i| format!("   Compiling c{i}\r\n")).collect::<Vec<_>>().concat();
		s.push_str("    Building [=>   ] 0/9");
		let mut term = term_fed(cols, lines, 1000, &s);
		let last = band_rows(&term, lines, cols);
		let h0 = term.grid().history_size();
		feed(&mut term, "\r\x1b[K   Compiling b\r\n    Building [=>   ] 0/9");
		let k = term.grid().history_size() - h0;
		assert_eq!(k, 1);
		let cur = band_rows(&term, lines, cols);
		assert_eq!(output_band(&cur, &last, k, 0, blank_row(cols)), 1);

		// the bar's text changed on the same tick: nothing anchors it (a known limit)
		let mut term = term_fed(cols, lines, 1000, &s);
		let last = band_rows(&term, lines, cols);
		feed(&mut term, "\r\x1b[K   Compiling b\r\n    Building [==>  ] 1/9");
		let cur = band_rows(&term, lines, cols);
		assert_eq!(output_band(&cur, &last, 1, 0, blank_row(cols)), 0);
	}

	// Test ID: dcg3m
	#[test]
	fn a_live_block_under_a_transcript_is_held_still() {
		let (cols, lines) = (24usize, 12usize);
		let block = |n: usize| format!("+--------+\r\n| work {n} |\r\n+--------+\r\n");
		let mut s = (0..30).map(|i| format!("t{i:02}\r\n")).collect::<Vec<_>>().concat();
		s.push_str(&block(1));
		let mut term = term_fed(cols, lines, 1000, &s);
		let last = band_rows(&term, lines, cols);
		let h0 = term.grid().history_size();
		feed(&mut term, &format!("\x1b[3A\r\x1b[Jt30\r\n{}", block(2)));
		let k = term.grid().history_size() - h0;
		assert_eq!(k, 1);
		let cur = band_rows(&term, lines, cols);
		// the 3 block rows and the blank cursor row under them, anchored by a border
		assert_eq!(output_band(&cur, &last, k, 0, blank_row(cols)), 4);
	}

	// Test ID: dcg3n
	#[test]
	fn a_prompt_that_scrolls_up_is_not_held() {
		let (cols, lines) = (20usize, 8usize);
		let s = (0..20).map(|i| format!("out {i}\r\n")).collect::<Vec<_>>().concat();
		for prompt in ["$ ", "user@host\r\n$ "] {
			let mut term = term_fed(cols, lines, 1000, &format!("{s}{prompt}"));
			let last = band_rows(&term, lines, cols);
			let h0 = term.grid().history_size();
			feed(&mut term, &format!("\r\n{prompt}"));
			let k = term.grid().history_size() - h0;
			assert!(k > 0);
			let cur = band_rows(&term, lines, cols);
			assert_eq!(output_band(&cur, &last, k, 0, blank_row(cols)), 0, "{prompt:?}");
		}
	}

	// Test ID: dcg3p
	#[test]
	fn a_line_finished_across_two_reads_is_not_held() {
		let (cols, lines) = (20usize, 8usize);
		let mut s = (0..20).map(|i| format!("out {i}\r\n")).collect::<Vec<_>>().concat();
		s.push_str("123");
		let mut term = term_fed(cols, lines, 1000, &s);
		let last = band_rows(&term, lines, cols);
		let h0 = term.grid().history_size();
		feed(&mut term, "4\r\n1235\r\n12");
		let k = term.grid().history_size() - h0;
		assert_eq!(k, 2);
		let cur = band_rows(&term, lines, cols);
		assert_eq!(output_band(&cur, &last, k, 0, blank_row(cols)), 0);
	}

	// Test ID: dcg3q
	#[test]
	fn output_band_never_pins_plain_output() {
		let blank = 0u64;
		let last: Vec<u64> = (1..=8).collect();
		let cur: Vec<u64> = (3..=10).collect();
		assert_eq!(output_band(&cur, &last, 2, 0, blank), 0, "plain output");
		assert_eq!(output_band(&[7; 8], &[7; 8], 2, 0, blank), 0, "yes");
		assert_eq!(output_band(&cur, &last, 8, 0, blank), 0, "k >= n");
		assert_eq!(output_band(&cur, &last, 0, 3, blank), 0, "k == 0");
		assert_eq!(output_band(&cur[..7], &last, 2, 0, blank), 0, "lengths");
		// half the screen or more isn't a status line
		let last = [1, 2, 3, 4, 50, 60, 70, 80];
		let cur = [2, 3, 4, 9, 50, 60, 70, 80];
		assert_eq!(output_band(&cur, &last, 1, 0, blank), 0);
		// blank rows alone anchor nothing
		let last = [1, 2, 3, 4, 5, 6, 0, 0];
		let cur = [2, 3, 4, 5, 6, 9, 0, 0];
		assert_eq!(output_band(&cur, &last, 1, 0, blank), 0);
	}

	// Test ID: dcg3r
	#[test]
	fn a_status_bar_below_the_scroll_region_is_held_still() {
		// apt: a region over all but the last row, its bar redrawn on that row
		let (cols, lines) = (20usize, 8usize);
		let mut term = term_fed(cols, lines, 1000, "\x1b[8;1Hbar 1/9\x1b[1;7r\x1b[7;1H");
		term.set_scroll_ledger_rows(crate::scroll::SLIDE_ROWS);
		for i in 0..10 {
			feed(&mut term, &format!("\r\nline {i}"));
		}
		term.scroll_ledger_mut().clear();
		let last = band_rows(&term, lines, cols);
		let h0 = term.grid().history_size();
		feed(&mut term, "\r\nline x\x1b7\x1b[8;1H\x1b[Kbar 2/9\x1b8");
		let k = term.grid().history_size() - h0;
		assert_eq!(k, 1, "the region's top row went to history");
		let ledger = term.scroll_ledger();
		let (start, end) = (ledger.region().start.0.max(0) as usize, (ledger.region().end.0.max(0) as usize).min(lines));
		assert!(ledger.lines() > 0 && start == 0 && end < lines);
		let cur = band_rows(&term, lines, cols);
		assert_eq!(output_band(&cur, &last, k, lines - end, blank_row(cols)), 1);
	}

	// What a build reads of one burst of output, from a depth of `baseline`.
	fn output_of(term: &Term<VoidListener>, baseline: usize) -> Output {
		let ledger = term.scroll_ledger();
		Output { grew: pushed_since(term.grid().history_size(), baseline), pushed: ledger.pushed(), since_clear: ledger.since_clear(), was_blank: false }
	}

	fn grew(lines: usize) -> Output {
		Output { grew: lines, ..Output::default() }
	}

	// What a build makes of one burst of output: the lines the output ease has
	// to cover, and the region slide if the ease doesn't own the motion.
	fn advance_and_step(term: &Term<VoidListener>, lines: usize, baseline: usize) -> (usize, Option<i32>) {
		let ledger = term.scroll_ledger();
		let region = ledger.region();
		let whole = region.start.0 <= 0 && region.end.0.max(0) as usize >= lines;
		let grew = pushed_since(term.grid().history_size(), baseline);
		let advanced = output_advance(false, true, grew, ledger.pushed());
		(advanced, ledger_step(false, true, advanced, whole, ledger.lines()))
	}

	// Test ID: dct9d
	#[test]
	fn a_status_bar_is_held_still_at_a_full_scrollback_too() {
		// The same apt stream with the scrollback full, which is where a long
		// install spends its time. The depth stops growing there, so the
		// engine's own count has to account for the line.
		let (cols, lines) = (20usize, 8usize);
		for scrollback in [1000usize, 20] {
			let mut term = term_fed(cols, lines, scrollback, "");
			term.set_scroll_ledger_rows(crate::scroll::SLIDE_ROWS);
			for i in 0..40 {
				feed(&mut term, &format!("\r\nfill {i}"));
			}
			feed(&mut term, "\x1b[8;1Hbar 1/9\x1b[1;7r\x1b[7;1H");
			for i in 0..10 {
				feed(&mut term, &format!("\r\nline {i}"));
			}
			term.scroll_ledger_mut().clear();
			let last = band_rows(&term, lines, cols);
			let h0 = term.grid().history_size();
			assert_eq!(h0 == scrollback, scrollback == 20);
			feed(&mut term, "\r\nline x\x1b7\x1b[8;1H\x1b[Kbar 2/9\x1b8");
			let (advanced, step) = advance_and_step(&term, lines, h0);
			assert_eq!((advanced, step), (1, None), "scrollback {scrollback}: the line eases as output");
			let end = (term.scroll_ledger().region().end.0.max(0) as usize).min(lines);
			let cur = band_rows(&term, lines, cols);
			assert_eq!(output_band(&cur, &last, advanced, lines - end, blank_row(cols)), 1);
		}
	}

	// This was `a_clear_eases_the_same_at_a_full_scrollback`, from when a clear
	// eased. It is inverted, since a clear now shows at once (2026101310563297).
	// The engine still counts the clear's push at both depths, and the ease
	// still doesn't take it as a slide.
	// Test ID: dct9e
	#[test]
	#[cfg_attr(miri, ignore = "too slow under Miri")]
	fn a_clear_is_instant_at_a_full_scrollback_too() {
		let _g = config::test_store_lock();
		config::update(config::Settings::default());
		let (cols, lines) = (20usize, 8usize);
		for scrollback in [1000usize, 20] {
			let mut term = term_fed(cols, lines, scrollback, "");
			term.set_scroll_ledger_rows(crate::scroll::SLIDE_ROWS);
			for i in 0..40 {
				feed(&mut term, &format!("\r\nfill {i}"));
			}
			feed(&mut term, "\x1b[H\x1b[J\r\none\r\ntwo\r\nthree");
			term.scroll_ledger_mut().clear();
			let h0 = term.grid().history_size();
			feed(&mut term, "\x1b[2J");
			let (advanced, step) = advance_and_step(&term, lines, h0);
			assert_eq!((advanced, step), (4, None), "scrollback {scrollback}");
			let mut s = crate::scroll::Scroll::new();
			s.set_max(term.grid().history_size() as f32);
			ease_output(&mut s, false, false, output_of(&term, h0), lines, |_| None, |_| false);
			assert!(!s.animating(), "scrollback {scrollback}: the clear eased");
			// what it eased before
			//   assert!(s.chasing_output());
		}
	}

	// A view parked 100 lines back stays on its text while output arrives, with
	// the scrollback full and not. Each build snaps the grid to the view, as
	// `Pane::build` does, and the engine has already raised its offset by the
	// lines that went up, so the view has to land where the engine did. Before
	// the fix the snap pulled the text down a line per line printed
	// (2026112016030002).
	// Test ID: dfjtz
	#[test]
	#[cfg_attr(miri, ignore = "too slow under Miri")]
	fn a_parked_view_stays_on_its_text_while_output_arrives() {
		let _g = config::test_store_lock();
		config::update(config::Settings::default());
		let (cols, lines) = (20usize, 8usize);
		for scrollback in [1000usize, 120] {
			let fill = (0..300).map(|i| format!("line {i:03}\r\n")).collect::<Vec<_>>().concat();
			let mut term = term_fed(cols, lines, scrollback, &fill);
			term.scroll_ledger_mut().clear();
			let full = term.grid().history_size() == scrollback;
			assert_eq!(full, scrollback == 120);
			let mut depth = DepthSampler::default();
			depth.rebaseline(term.grid().history_size());
			let mut s = crate::scroll::Scroll::new();
			s.set_max(term.grid().history_size() as f32);
			s.scroll_to(100.0);
			s.snap();
			let snap_grid = |term: &mut Term<VoidListener>, s: &crate::scroll::Scroll| {
				let desired = s.desired_offset().min(term.grid().history_size());
				let delta = desired as i32 - term.grid().display_offset() as i32;
				term.scroll_display(alacritty_terminal::grid::Scroll::Delta(delta));
				delta
			};
			snap_grid(&mut term, &s);
			assert_eq!(term.grid().display_offset(), 100);
			let top = row_hash(&term, -100);
			for write in 0..4 {
				feed(&mut term, &(0..5).map(|i| format!("new {write}{i}\r\n")).collect::<Vec<_>>().concat());
				let history = term.grid().history_size();
				let output = Output { grew: depth.take(history), pushed: term.scroll_ledger().pushed(), since_clear: None, was_blank: false };
				term.scroll_ledger_mut().clear();
				s.set_max(history as f32);
				let (follow, advanced, _) = ease_output(&mut s, false, false, output, lines, |_| None, |_| false);
				assert!(!follow && advanced == if full { 0 } else { 5 });
				let delta = snap_grid(&mut term, &s);
				let at = format!("scrollback {scrollback}, write {write}");
				assert_eq!(delta, 0, "{at}: the view and the engine disagree");
				let offset = term.grid().display_offset() as i32;
				assert_eq!(offset, 100 + 5 * (write + 1), "{at}");
				assert_eq!(row_hash(&term, -offset), top, "{at}: the text slid");
				assert!(!s.animating(), "{at}: a parked view started to move");
			}
		}
	}

	// A model of the builds over a run of output, one wakeup sample per write.
	// Returns how far the view sits above the bottom after the last write, and
	// whether it is moving.
	fn eased_after(writes: &[&str], scrollback: usize, chasing: bool, lines: usize) -> (f32, bool) {
		let cols = 40usize;
		let listing = (0..40).map(|i| format!("old {i:02}\r\n")).collect::<Vec<_>>().concat();
		let mut term = term_fed(cols, lines, scrollback, &format!("{listing}$ "));
		term.set_scroll_ledger_rows(crate::scroll::SLIDE_ROWS);
		term.scroll_ledger_mut().clear();
		let mut depth = DepthSampler::default();
		depth.rebaseline(term.grid().history_size());
		let mut s = crate::scroll::Scroll::new();
		s.set_max(term.grid().history_size() as f32);
		let blank = blank_row(cols);
		let mut build = |write: &str, s: &mut crate::scroll::Scroll| {
			let was_blank = band_rows(&term, lines, cols).iter().all(|&row| row == blank);
			feed(&mut term, write);
			let history = term.grid().history_size();
			let ledger = term.scroll_ledger();
			let output = Output { grew: depth.take(history), pushed: ledger.pushed(), since_clear: ledger.since_clear(), was_blank };
			s.set_max(history as f32);
			ease_output(s, false, false, output, lines, |_| None, |k| blank_went_up(term.grid(), k, cols, blank));
			term.scroll_ledger_mut().clear();
		};
		if chasing {
			// output from before the clear still easing in
			build(&"more\r\n".repeat(6), &mut s);
			assert!(s.chasing_output());
		}
		for write in writes {
			build(write, &mut s);
		}
		(s.visual_lines(), s.animating())
	}

	// `clear` and `tput clear` (home, erase display, erase scrollback), bash's
	// Ctrl+L (no scrollback erase, so the old screen goes up into history
	// whole) and a reset all show at once. Ctrl+L used to ease the old screen
	// up and away. Output after a clear that fits on the screen shows in place,
	// and output that scrolls eases by what went up after the clear, the same
	// on every run.
	// Test ID: ddx6k
	#[test]
	#[cfg_attr(miri, ignore = "too slow under Miri")]
	fn a_clear_shows_at_once_and_only_what_follows_it_eases() {
		let _g = config::test_store_lock();
		config::update(config::Settings::default());
		let lines = 10usize;
		let short = (0..5).map(|i| format!("new {i}\r\n")).collect::<Vec<_>>().concat();
		let long = (0..30).map(|i| format!("new {i:02}\r\n")).collect::<Vec<_>>().concat();
		let forms = [("clear", "\x1b[H\x1b[2J\x1b[3J"), ("ctrl-l", "\x1b[H\x1b[2J"), ("reset", "\x1bc")];
		for scrollback in [1000usize, 20] {
			for chasing in [false, true] {
				for (name, clear) in forms {
					let at = format!("{name}, scrollback {scrollback}, chasing {chasing}");
					let with = |tail: &str| format!("{clear}{tail}");
					assert_eq!(eased_after(&[&with("$ ")], scrollback, chasing, lines), (0.0, false), "{at}");
					assert_eq!(eased_after(&[&with(&format!("{short}$ "))], scrollback, chasing, lines), (0.0, false), "{at}: short output");
					// the clear and what follows in one read, then in 2
					let (visual, moving) = eased_after(&[&with(&format!("{long}$ "))], scrollback, chasing, lines);
					// after the clear, 21 lines went up, as far as the scrollback keeps
					let want = 21f32.min(scrollback as f32);
					assert!(moving, "{at}: long output");
					assert!((visual - want).abs() < 1e-3, "{at}: eased {visual}");
					let (visual, moving) = eased_after(&[&with(""), &format!("{long}$ ")], scrollback, chasing, lines);
					assert!(moving, "{at}: long output after");
					assert!(visual <= want + 1e-3, "{at}: eased {visual}");
				}
			}
		}
	}

	// The output ease's floor would go back past a short scroll after a
	// clear, into the screen the clear took away.
	// Test ID: ddx6m
	#[test]
	#[cfg_attr(miri, ignore = "too slow under Miri")]
	fn the_ease_floor_does_not_reach_back_past_a_clear() {
		let _g = config::test_store_lock();
		config::update(config::Settings { output_ease_lines: 5.0, ..config::Settings::default() });
		let lines = 10usize;
		let spill = (0..10).map(|i| format!("new {i}\r\n")).collect::<Vec<_>>().concat();
		let (visual, _) = eased_after(&[&format!("\x1b[H\x1b[2J{spill}$ ")], 1000, false, lines);
		config::update(config::Settings::default());
		assert!((visual - 1.0).abs() < 1e-3, "eased {visual}");
	}

	// ble.sh after `clear`, with a prompt too long for one row. It draws the
	// prompt at the top with insert- and delete-line, and the engine sends the
	// rows a delete at the top row takes into history, 2 blank ones here. That
	// eased the new prompt up from 2 rows down, in the same read as the clear
	// or after it.
	fn ble_after_clear(cols: usize) -> (String, String, String) {
		let echo = "\x1b[0;32mclear\x1b(B\x1b[m\x1b[K\x1b(B\x1b[m\r\n".to_string();
		let clear = "\x1b[?2004l\x1b[>4;1m\x1b[m\x1b[?25h\x1b[H\x1b[2J\x1b[3J".to_string();
		let redraw = format!(
			"\x1b(B\x1b[m\x1b7\x1b[0;94m[ble: EOF]\x1b(B\x1b[m\x1b8\x1b[{}C  \r\x1b[K\
			 \x1b[?2004h\x1b[?25l\x1b(B\x1b[m\r\n\x1b(B\x1b[m\x1b[1L\x1b[2K\x1b(B\x1b[m\x1b[1A\
			 \x1b[2K\x1b[2M\x1b[2L\x1b[2Kme@box:/a/path/that/is/too/long/for/one/row$ \x1b[?25h",
			cols - 2
		);
		(echo, clear, redraw)
	}

	// Test ID: ddxf1
	#[test]
	#[cfg_attr(miri, ignore = "too slow under Miri")]
	fn a_prompt_ble_redraws_after_a_clear_shows_at_once() {
		let _g = config::test_store_lock();
		config::update(config::Settings::default());
		let (cols, lines) = (40usize, 10usize);
		let (echo, clear, redraw) = ble_after_clear(cols);

		// the cause: 2 blank rows go up after the clear
		let mut term = term_fed(cols, lines, 1000, &"old\r\n".repeat(40));
		term.set_scroll_ledger_rows(crate::scroll::SLIDE_ROWS);
		term.scroll_ledger_mut().clear();
		feed(&mut term, &format!("{echo}{clear}{redraw}"));
		assert_eq!(term.scroll_ledger().since_clear(), Some(2));
		assert!(blank_went_up(term.grid(), 2, cols, blank_row(cols)));

		let splits: [&[&str]; 4] = [&[&format!("{echo}{clear}{redraw}")], &[&echo, &clear, &redraw], &[&format!("{echo}{clear}"), &redraw], &[&echo, &format!("{clear}{redraw}")]];
		for scrollback in [1000usize, 20] {
			for chasing in [false, true] {
				for (n, writes) in splits.iter().enumerate() {
					assert_eq!(eased_after(writes, scrollback, chasing, lines), (0.0, false), "split {n}, scrollback {scrollback}, chasing {chasing}");
				}
			}
		}
	}

	// Blank lines sent up while the screen shows something still move what it
	// shows, and blank lines sent up from a blank screen while an ease is
	// under way are part of that ease.
	// Test ID: ddxf2
	#[test]
	#[cfg_attr(miri, ignore = "too slow under Miri")]
	fn blank_lines_that_move_ink_still_ease() {
		let _g = config::test_store_lock();
		config::update(config::Settings::default());
		let lines = 10usize;
		// a prompt on screen, then empty lines past the bottom
		let (visual, moving) = eased_after(&["\r\n".repeat(12).as_str()], 1000, false, lines);
		assert!(moving && visual > 0.0, "eased {visual}");
		// a blank screen, then text that goes up
		let text = (0..14).map(|i| format!("t{i}\r\n")).collect::<Vec<_>>().concat();
		let (visual, moving) = eased_after(&["\x1b[H\x1b[2J", &text], 1000, false, lines);
		assert!(moving && visual > 0.0, "eased {visual}");
		// an ease under way takes blank lines from a screen it already emptied
		let empty = "\r\n".repeat(12);
		let (visual, moving) = eased_after(&[&empty, &empty], 1000, false, lines);
		assert!(moving && visual > 20.0, "eased {visual}");
		// unknown: more went up than the history has
		let cols = 40usize;
		let term = term_fed(cols, lines, 1000, "\x1b[H\x1b[2J\x1b[3J\n\n");
		assert!(!blank_went_up(term.grid(), 3, cols, blank_row(cols)));
	}

	// One tick of `flatpak update` with its table taller than the screen: home,
	// clear, then the whole table again. The rows that don't fit are printed
	// with no line breaks between them, so they wrap into about a screenful
	// that scrolls up into history ahead of the rows that do fit, `fit` of them.
	fn flatpak_tick(rows: usize, fit: usize, tick: usize, gap: usize) -> String {
		use std::fmt::Write as _;
		let gap = " ".repeat(gap);
		let row = |i: usize| {
			let mark = match i.cmp(&tick) {
				std::cmp::Ordering::Less => 'x',
				std::cmp::Ordering::Equal => '|',
				std::cmp::Ordering::Greater => ' ',
			};
			format!("{:>2}. [{mark}] org.silk.App{i:02}{gap}stable{gap}u", i + 1)
		};
		let mut s = String::from("\x1b[1;1H\x1b[0J");
		s.extend((0..rows - fit).map(row));
		for i in rows - fit..rows {
			s.push_str("\r\n");
			s.push_str(&row(i));
		}
		let _ = write!(s, "\r\n\r\nUpdating {}/{rows}", tick + 1);
		s
	}

	fn prints(term: &Term<VoidListener>, lines: usize, cols: usize) -> (Vec<u64>, Vec<u64>) {
		let mut skel = Vec::new();
		skel_rows(term.grid(), lines, cols, &mut skel);
		(band_rows(term, lines, cols), skel)
	}

	// Test ID: ddx54
	#[test]
	#[cfg_attr(miri, ignore = "too slow under Miri")]
	fn a_flatpak_table_taller_than_the_screen_is_not_eased() {
		let _g = config::test_store_lock();
		config::update(config::Settings::default());
		let (cols, lines, rows) = (40usize, 10usize, 30usize);
		let blank = blank_row(cols);
		for scrollback in [1000usize, 50] {
			let mut term = term_fed(cols, lines, scrollback, "");
			term.set_scroll_ledger_rows(crate::scroll::SLIDE_ROWS);
			for i in 0..60 {
				feed(&mut term, &format!("fill {i}\r\n"));
			}
			feed(&mut term, &flatpak_tick(rows, lines - 3, 0, 2));
			let last = prints(&term, lines, cols);
			term.scroll_ledger_mut().clear();
			let h0 = term.grid().history_size();
			assert_eq!(h0 == scrollback, scrollback == 50);
			feed(&mut term, &flatpak_tick(rows, lines - 3, 1, 2));
			let (advanced, _) = advance_and_step(&term, lines, h0);
			assert!(advanced >= lines, "scrollback {scrollback}: {advanced}");
			assert_eq!(repaint_shift(term.grid(), &last.0, &last.1, advanced, cols, blank), Some(0), "scrollback {scrollback}");

			let mut s = crate::scroll::Scroll::new();
			s.set_max(term.grid().history_size() as f32);
			let output = output_of(&term, h0);
			ease_output(&mut s, false, false, output, lines, |k| repaint_shift(term.grid(), &last.0, &last.1, k, cols, blank), |_| false);
			assert!(!s.animating(), "scrollback {scrollback}: the tick eased");
			assert_eq!((s.desired_offset(), s.frac()), (0, 0.0));

			// a redraw that ends up a row higher eases that one row
			let last = prints(&term, lines, cols);
			term.scroll_ledger_mut().clear();
			let h0 = term.grid().history_size();
			feed(&mut term, &format!("{}\r\n", flatpak_tick(rows, lines - 3, 2, 2)));
			let (advanced, _) = advance_and_step(&term, lines, h0);
			assert!(advanced >= lines);
			assert_eq!(repaint_shift(term.grid(), &last.0, &last.1, advanced, cols, blank), Some(1), "scrollback {scrollback}");
			s.set_max(term.grid().history_size() as f32);
			let output = output_of(&term, h0);
			ease_output(&mut s, false, false, output, lines, |k| repaint_shift(term.grid(), &last.0, &last.1, k, cols, blank), |_| false);
			assert!(s.chasing_output(), "scrollback {scrollback}");
			assert!(s.visual_lines() <= 1.0, "{}", s.visual_lines());

			// a column grew, so every row is respaced in place
			let last = prints(&term, lines, cols);
			term.scroll_ledger_mut().clear();
			let h0 = term.grid().history_size();
			feed(&mut term, &format!("{}\r\n", flatpak_tick(rows, lines - 3, 3, 3)));
			let (advanced, _) = advance_and_step(&term, lines, h0);
			assert!(advanced >= lines);
			assert_eq!(repaint_shift(term.grid(), &last.0, &last.1, advanced, cols, blank), Some(0), "scrollback {scrollback}");
		}
	}

	// Test ID: ddx55
	#[test]
	fn output_that_moved_the_old_screen_up_is_not_a_repaint() {
		let (cols, lines) = (20usize, 8usize);
		let blank = blank_row(cols);
		let listing = (0..30).map(|i| format!("file{i:02}\r\n")).collect::<Vec<_>>().concat();
		// a listing taller than the screen, run twice: the same picture comes
		// back, but the old one went up into history whole
		let mut term = term_fed(cols, lines, 1000, &format!("$ ls\r\n{listing}$ ls"));
		let last = prints(&term, lines, cols);
		let h0 = term.grid().history_size();
		feed(&mut term, &format!("\r\n{listing}$ "));
		let k = term.grid().history_size() - h0;
		assert_eq!(repaint_shift(term.grid(), &last.0, &last.1, k, cols, blank), None, "ls");

		// a clear: the screen goes up whole and comes back blank. A clear no
		// longer gets this far in a build, since the ease snaps on it first
		// (2026101310563297), so this pins the check alone.
		for scrollback in [1000usize, 20] {
			let mut term = term_fed(cols, lines, scrollback, &listing);
			let last = prints(&term, lines, cols);
			let h0 = term.grid().history_size();
			term.scroll_ledger_mut().clear();
			feed(&mut term, "\x1b[2J");
			let (k, _) = advance_and_step(&term, lines, h0);
			assert!(k > 0);
			assert_eq!(repaint_shift(term.grid(), &last.0, &last.1, k, cols, blank), None, "clear, scrollback {scrollback}");
		}

		// a live block redrawn under new output
		let block = |n: usize| format!("+--------+\r\n| work {n} |\r\n+--------+\r\n");
		let mut term = term_fed(cols, lines, 1000, &format!("{listing}{}", block(1)));
		let last = prints(&term, lines, cols);
		let h0 = term.grid().history_size();
		feed(&mut term, &format!("\x1b[3A\r\x1b[J more\r\n{}", block(2)));
		let k = term.grid().history_size() - h0;
		assert!(k > 0);
		assert_eq!(repaint_shift(term.grid(), &last.0, &last.1, k, cols, blank), None, "block");

		assert_eq!(repaint_shift(term.grid(), &last.0[1..], &last.1[1..], k, cols, blank), None, "rows");
		assert_eq!(repaint_shift(term.grid(), &last.0, &last.1, 0, cols, blank), None, "k == 0");
	}

	// Test ID: ddx56
	#[test]
	fn the_depth_sampler_says_when_a_clear_fell_in_its_span() {
		let mut depth = DepthSampler::default();
		depth.sample(100);
		assert_eq!(depth.take(101), 101);
		assert!(!depth.take_cleared());
		depth.sample(0);
		assert_eq!(depth.take(30), 30);
		assert!(depth.take_cleared(), "the clear is reported once");
		assert!(!depth.take_cleared());
		depth.sample(5);
		depth.rebaseline(40);
		assert!(!depth.take_cleared(), "a reflow is not a clear");
	}

	// CPU this thread has used, in the platform's own unit, so only good for
	// ratios. The rest of the suite and whatever else the box is doing take turns
	// on the cores, and wall time counts every turn lost.
	#[cfg(unix)]
	fn thread_cpu() -> u64 {
		let mut now = libc::timespec { tv_sec: 0, tv_nsec: 0 };
		// SAFETY: a clock read into a local the call owns for its length.
		unsafe { libc::clock_gettime(libc::CLOCK_THREAD_CPUTIME_ID, &raw mut now) };
		now.tv_sec as u64 * 1_000_000_000 + now.tv_nsec as u64
	}

	// Cycles, since GetThreadTimes moves in scheduler ticks (15.6 ms), which is
	// too coarse for one run. Wall time failed here under the suite's own load.
	#[cfg(windows)]
	fn thread_cpu() -> u64 {
		use windows_sys::Win32::System::Threading::GetCurrentThread;
		use windows_sys::Win32::System::WindowsProgramming::QueryThreadCycleTime;
		let mut cycles = 0u64;
		// SAFETY: the pseudo-handle needs no closing; the output is a local.
		let ok = unsafe { QueryThreadCycleTime(GetCurrentThread(), &raw mut cycles) };
		assert_ne!(ok, 0, "QueryThreadCycleTime failed");
		cycles
	}

	// Test ID: dct9f
	#[test]
	#[cfg_attr(miri, ignore = "too slow under Miri")]
	#[cfg_attr(silk_asan, ignore = "ASan's checks change what each half costs, so the ratio means nothing")]
	#[cfg_attr(silk_tsan, ignore = "TSan's checks change what each half costs, so the ratio means nothing")]
	fn the_scroll_record_costs_a_full_screen_program_little() {
		// tmux, vim, and less scroll a screen that keeps no history, so the engine
		// keeps the rows that leave for the slide to draw. It copied each one, and
		// that took a third off the parse. Same flood with the rows kept, and on a
		// shell's screen that keeps as many in its history.
		let (cols, lines) = (160usize, 42usize);
		let mut term = term_fed(cols, lines, 1000, "\x1b[?1049h");
		term.set_scroll_ledger_rows(crate::scroll::SLIDE_ROWS);
		let leaving = std::ptr::from_ref(&term.grid()[Line(0)][Column(0)]);
		feed(&mut term, &format!("\x1b[{lines};1H\n"));
		let kept = std::ptr::from_ref(&term.scroll_ledger().rows()[0][Column(0)]);
		assert_eq!(kept, leaving, "the row that left is kept, not a copy of it");

		let line = format!("{}\r\n", "0123456789".repeat(8));
		let flood = line.repeat(4000);
		// Both keep 128 rows, and each line resets the oldest, which has gone cold
		// by then. Against an alt screen that keeps none, memory traffic from the
		// neighbors took the gap from 4% to 10%, and that was the cold row.
		// History pays the same for it, so only what the record adds is left.
		//
		// A whole flood on each side in turn wasn't enough on the hosted Mac: one
		// run took 20 ms and the next 35, on either side, as the core under it
		// changed (2026102113432602). So both sides take the same flood in turns
		// of about 100 lines, the order swapped each turn, and the verdict is the
		// median of the turns' ratios. A slow stretch then hits both sides,
		// and a turn some other load hit is outvoted. The copy was 28% over.
		let round = || {
			let mut kept = term_fed(cols, lines, 1000, "\x1b[?1049h");
			kept.set_scroll_ledger_rows(crate::scroll::SLIDE_ROWS);
			let mut history = term_fed(cols, lines, crate::scroll::SLIDE_ROWS, "");
			history.set_scroll_ledger_rows(0);
			let (mut kept_parser, mut history_parser): (Processor, Processor) = (Processor::new(), Processor::new());
			let turns: Vec<(f64, f64)> = flood
				.as_bytes()
				.chunks(8 * 1024)
				.enumerate()
				.map(|(turn, chunk)| {
					let timed = |term: &mut Term<VoidListener>, parser: &mut Processor| {
						let start = thread_cpu();
						parser.advance(term, chunk);
						thread_cpu().saturating_sub(start) as f64
					};
					if turn % 2 == 0 {
						let k = timed(&mut kept, &mut kept_parser);
						(k, timed(&mut history, &mut history_parser))
					} else {
						let h = timed(&mut history, &mut history_parser);
						(timed(&mut kept, &mut kept_parser), h)
					}
				})
				.collect();
			assert!(turns.iter().all(|&(k, h)| k > 0.0 && h > 0.0), "a turn took no time on the clock, which is too coarse for turns this short");
			assert_eq!(kept.scroll_ledger().rows().len(), crate::scroll::SLIDE_ROWS);
			assert!(history.scroll_ledger().rows().is_empty());
			assert_eq!(history.grid().history_size(), crate::scroll::SLIDE_ROWS);
			turns
		};
		let median = |mut ratios: Vec<f64>| {
			ratios.sort_by(f64::total_cmp);
			ratios[ratios.len() / 2]
		};
		let rounds: Vec<Vec<(f64, f64)>> = (0..15).map(|_| round()).collect();
		let all = median(rounds.iter().flatten().map(|(kept, history)| kept / history).collect());
		// Millions of the clock's unit, only good side by side: ms on Linux,
		// Mcycles on Windows, and some Macs skip the tick conversion. The history
		// side's sum includes its first rows being made, which the median skips.
		let by_round: Vec<f64> = rounds.iter().map(|turns| median(turns.iter().map(|(kept, history)| kept / history).collect())).collect();
		let times: Vec<(f64, f64)> = rounds
			.iter()
			.map(|turns| {
				let (kept, history) = turns.iter().fold((0.0, 0.0), |(k, h), (kept, history)| (k + kept, h + history));
				(kept / 1e6, history / 1e6)
			})
			.collect();
		eprintln!("measured: rows kept against history: {all:.3}, by round {by_round:.3?}, kept and history: {times:.1?}");
		assert!(all <= 1.10, "keeping rows cost {:.0}% more than history, by round {by_round:.3?}, kept and history: {times:.1?}", (all - 1.0) * 100.0);
	}

	// Test ID: dcg3s
	#[test]
	fn the_output_band_grows_while_easing_and_is_taken_fresh_at_rest() {
		assert_eq!(adopt_band(0, 3, false), 3);
		assert_eq!(adopt_band(4, 1, false), 1, "at rest the measurement stands");
		assert_eq!(adopt_band(1, 4, true), 4);
		assert_eq!(adopt_band(4, 0, true), 4, "never shrinks mid-ease");
	}

	// Test ID: dcg3t
	#[test]
	fn band_rows_draw_the_live_grid_and_the_rest_the_scrolled_view() {
		assert_eq!(band_row_line(3, 2, 6, 2), 1);
		assert_eq!(band_row_line(6, 2, 6, 2), 6);
		assert_eq!(band_row_line(7, 2, 6, 2), 7);
		assert_eq!(band_row_line(-1, 2, 6, 2), -3);
		assert_eq!(band_row_line(7, 2, 6, 0), 5, "no band");
	}

	// Test ID: dc821
	#[test]
	#[cfg_attr(miri, ignore = "too slow under Miri")]
	fn a_scroll_of_blank_rows_is_not_slid() {
		// ble.sh, after a command: 2 linefeeds, then insert- and delete-line on
		// the blank rows under the cursor to make room for the prompt. The engine
		// records the last of those as a region scroll of 3; nothing visible
		// moved, so there is nothing to ease. Easing it slid the prompt drawn
		// right after down from behind the rows above.
		let (cols, lines) = (10usize, 8usize);
		let mut term = term_fed(cols, lines, 1000, "one\r\ntwo\r\n$ cmd\r\nout\r\n");
		term.set_scroll_ledger_rows(crate::scroll::SLIDE_ROWS);
		let settings = config::Settings::default();
		let mut last = Vec::new();
		snapshot_rows(term.grid(), lines, cols, Some((term.colors(), &settings, &mut last, &mut palette::Readable::default())));
		feed(&mut term, "\r\n\r\n\x1b[1A\x1b[2L\x1b[2K\x1b[1A\x1b[2K\x1b[3M\x1b[3L\x1b[2Kline one\r\n$ ");
		let ledger = term.scroll_ledger();
		assert_eq!(ledger.lines(), -3);
		let region = ledger.region().start.0 as usize..ledger.region().end.0 as usize;
		assert_eq!(region, 4..8);
		assert_eq!(ledger.pushed(), 0, "the screen was not full: nothing left it");
		let chunk = strip_rows(ledger.rows(), cols, term.colors(), &settings, &mut palette::Readable::default());
		assert!(!slide_is_visible(-3, &region, &last, &chunk, |_, _| true));
		assert_eq!(ledger_step(false, true, 0, false, -3), Some(-3), "the record alone would slide");

		// the same shape over rows that have text is a real scroll, either way round
		let mut inked = last.clone();
		inked[4] = cells("stale", cols);
		assert!(slide_is_visible(-3, &region, &inked, &chunk, |_, _| true));
		assert!(slide_is_visible(3, &(1..8), &inked, &chunk, |_, _| true));
		// unless that ink was gone before the rows moved, as when ble.sh erases
		// its prompt and redraws it in place (2026101415085143)
		assert!(!slide_is_visible(-3, &region, &inked, &chunk, |_, _| false));
		assert!(!slide_is_visible(3, &(1..8), &inked, &chunk, |_, _| false));
		assert!(!slide_is_visible(3, &(4..8), &last, &chunk, |_, _| true), "up: sources are the rows below");
		// so is one whose rows that left had ink
		assert!(slide_is_visible(-3, &region, &last, &[cells("gone", cols)], |_, _| true));
		// a background counts as ink
		let mut bg = last.clone();
		bg[4][0].bg = Some([1, 2, 3]);
		assert!(slide_is_visible(-3, &region, &bg, &chunk, |_, _| true));
		// a turnover past the region is a scroll whatever was there, one to the
		// exact height isn't (insert-line clamps to the rows it has)
		assert!(slide_is_visible(5, &region, &last, &chunk, |_, _| true));
		assert!(!slide_is_visible(4, &region, &last, &chunk, |_, _| true));
		// no snapshot to read: slide, as before
		assert!(slide_is_visible(-3, &region, &[], &chunk, |_, _| true));
	}

	// Test ID: dc822
	#[test]
	fn the_output_ease_keeps_its_count_through_a_prompt_redraw() {
		// With the scrollback full the growth reads 0 and the whole-screen count
		// is the only record of what left; a prompt's region churn after it used
		// to start the ledger over and lose it.
		assert_eq!(output_advance(false, true, 0, 2), 2);
		assert_eq!(output_advance(false, true, 3, 3), 3);
		assert_eq!(output_advance(false, true, 1, 2), 2, "the cap fills mid-gap");
		assert_eq!(output_advance(false, false, 0, 2), 0, "scrolled back: nothing to chase");
		assert_eq!(output_advance(true, true, 0, 2), 0, "alt screen: the slide's, not the ease's");
		assert_eq!(ledger_step(false, true, 2, false, -3), None, "the ease owns the frame");
	}

	// Test ID: da88k
	#[test]
	fn output_frame_refreshes_snapshot_so_repaint_probe_cannot_reslide() {
		// One shell "enter", as frames. The scroll arrives in a grew=1 frame, which
		// the output ease animates, and the prompt redraw comes a frame later with
		// grew=0, a slide frame. With the snapshot left stale across the grew frame,
		// the slide frame read the eased scroll as a new 1-line shift and slid it
		// again, so output went down one line, then up 2. The gate refreshes the
		// snapshot on the grew frame, so the slide frame sees only the redraw.
		use std::fmt::Write as _;
		let (cols, lines) = (20usize, 12usize);
		let mut prime = String::new();
		for i in 0..lines {
			let _ = write!(prime, "prime row {i} qz{i}{i}\r\n");
		}
		let mut term = term_fed(cols, lines, 1000, &prime);
		let stale = snapshot_rows(term.grid(), lines, cols, None);
		// grew frame: a new output line scrolls the screen; snapshot, don't slide
		feed(&mut term, "output line abcdef\r\n");
		assert!(!fingerprint_frame(false, true, 1, 0));
		let fresh = snapshot_rows(term.grid(), lines, cols, None);
		// slide frame: the prompt redraw, in place
		feed(&mut term, "$ ");
		let cur = snapshot_rows(term.grid(), lines, cols, None);
		let vs_stale = scroll_shift_signed(&cur, &stale, APP_SCROLL_MAX);
		let vs_fresh = scroll_shift_signed(&cur, &fresh, APP_SCROLL_MAX);
		assert_eq!(vs_stale, 1, "a stale snapshot re-reads the eased scroll");
		assert_eq!(vs_fresh, 0, "a fresh snapshot sees only the in-place redraw");
	}

	// Scrolled-off strip

	// a marker row for strip tests: one cell whose char encodes the row identity
	fn strip_row(tag: char) -> Vec<StripCell> {
		vec![StripCell { c: tag, fg: [255; 3], bg: None, bold: false, italic: false, wide: 1, rules: CellRules::default() }]
	}

	fn strip_tags(s: &OffStrip) -> String {
		s.rows.iter().map(|r| r[0].c).collect()
	}

	fn test_strip() -> OffStrip {
		OffStrip::new(glyphon::Buffer::new_empty(glyphon::Metrics::new(16.0, 20.0)))
	}

	fn text_row(text: &str) -> Vec<StripCell> {
		text.chars().map(|c| StripCell { c, ..strip_row(c)[0] }).collect()
	}

	// A slide past the region's height has moved the rows nearest the content
	// out of the region, so the window is only the rows the region can show.
	// Test ID: df4te
	#[test]
	fn off_strip_window_stays_inside_the_region() {
		let rows = |s: &mut OffStrip, dir: i8| {
			s.push_step(dir, (2, 32), (0..100).map(|_| strip_row('r')).collect());
		};
		let mut up = test_strip();
		rows(&mut up, 1);
		// within a screenful nothing changes
		assert_eq!(up.visible(20.0), 79..100);
		assert_eq!(up.visible(30.0), 69..100);
		// row k from the content spans offsets k-1..k, and the region shows
		// off-30..off: rows 51 to 81 at 80.5, one more on each side
		assert_eq!(up.visible(80.5), 18..51);
		assert!(up.visible(80.5).len() <= 30 + 3);
		let mut down = test_strip();
		rows(&mut down, -1);
		assert_eq!(down.visible(-80.5), 49..82);
		// an offset can't run past the rows there are
		assert_eq!(down.visible(-500.0), 69..100);
	}

	// Each row's buffer line moves with it through every push and trim, and a
	// row that came in since isn't built yet.
	// Test ID: df4t5
	#[test]
	fn off_strip_lines_move_with_their_rows() {
		fn build_all(s: &mut OffStrip) {
			for j in 0..s.len() {
				let tag = s.rows[j][0].c.to_string();
				s.buf.lines[j] = glyphon::BufferLine::new(tag, glyphon::cosmic_text::LineEnding::default(), AttrsList::new(&glyphon::Attrs::new()), glyphon::Shaping::Advanced);
				s.built[j] = true;
			}
		}
		fn check(s: &OffStrip, new_rows: &str) {
			assert_eq!(s.built.len(), s.len());
			assert_eq!(s.buf.lines.len(), s.len());
			for j in 0..s.len() {
				let tag = s.rows[j][0].c;
				if new_rows.contains(tag) {
					assert!(!s.built[j], "{tag} came in unbuilt");
				} else {
					assert!(s.built[j], "{tag} kept its line");
					assert_eq!(s.buf.lines[j].text(), tag.to_string());
				}
			}
		}
		let mut s = test_strip();
		s.push_step(1, (0, 10), vec![strip_row('a'), strip_row('b')]);
		build_all(&mut s);
		s.push_step(1, (0, 10), vec![strip_row('c')]);
		check(&s, "c");
		let mut d = test_strip();
		d.push_step(-1, (0, 10), vec![strip_row('y'), strip_row('z')]);
		build_all(&mut d);
		d.push_step(-1, (0, 10), vec![strip_row('w'), strip_row('x')]);
		assert_eq!(strip_tags(&d), "wxyz");
		check(&d, "wx");
		// at the cap, the rows trimmed take their lines with them, both ways
		let tag = |i: usize| char::from_u32(0x100 + i as u32).unwrap();
		let mut up = test_strip();
		for i in 0..OffStrip::CAP {
			up.push_step(1, (0, 10), vec![strip_row(tag(i))]);
		}
		build_all(&mut up);
		let more: Vec<_> = (OffStrip::CAP..OffStrip::CAP + 3).map(|i| strip_row(tag(i))).collect();
		up.push_step(1, (0, 10), more);
		assert_eq!(up.len(), OffStrip::CAP);
		assert_eq!(up.rows[0][0].c, tag(3));
		let fresh: String = (OffStrip::CAP..OffStrip::CAP + 3).map(tag).collect();
		check(&up, &fresh);
		let mut down = test_strip();
		for i in 0..OffStrip::CAP {
			down.push_step(-1, (0, 10), vec![strip_row(tag(i))]);
		}
		build_all(&mut down);
		let more: Vec<_> = (OffStrip::CAP..OffStrip::CAP + 3).map(|i| strip_row(tag(i))).collect();
		down.push_step(-1, (0, 10), more);
		assert_eq!(down.len(), OffStrip::CAP);
		assert_eq!(down.rows[OffStrip::CAP - 1][0].c, tag(3));
		check(&down, &fresh);
		// a clear empties the lines too
		down.clear();
		assert!(down.built.is_empty() && down.buf.lines.is_empty());
	}

	// A flood inside tmux pushes rows and moves the window every frame. Only the
	// rows new to the window are shaped, the rest keep their shaping, and the
	// buffer draws the window's rows in order from its first line.
	// Test ID: df4t6
	#[test]
	#[cfg_attr(miri, ignore = "too slow under Miri")]
	fn the_strip_shapes_only_the_rows_new_to_its_window() {
		let mut ctx = crate::text::TextCtx::new_cpu(1.0);
		if !matches!(mono_attrs().family, glyphon::Family::Name(_)) {
			eprintln!("no concrete mono family on this box; skipping");
			return;
		}
		let fg = [200; 3];
		let width = 400.0;
		let drawn = |s: &OffStrip, window: &std::ops::Range<usize>| -> Vec<String> { s.buf.layout_runs().take(window.len()).map(|run| run.text.to_string()).collect() };
		let want = |s: &OffStrip, window: &std::ops::Range<usize>| -> Vec<String> { s.rows.range(window.clone()).map(|row| row.iter().map(|cell| cell.c).collect()).collect() };
		let mut s = OffStrip::new(ctx.new_buffer(width, ctx.cell_h));
		s.push_step(1, (0, 30), (0..40).map(|i| text_row(&format!("row {i}"))).collect());
		let window = s.visible(20.0);
		assert_eq!(s.shape(&mut ctx, fg, width, window.clone()), 21);
		assert_eq!(drawn(&s, &window), want(&s, &window));
		for step in 40..45 {
			s.push_step(1, (0, 30), vec![text_row(&format!("row {step}"))]);
			let window = s.visible(20.0);
			let kept = window.start..window.end - 1;
			assert!(kept.clone().all(|j| s.buf.lines[j].shape_opt().is_some()), "the rows still in the window kept their shaping");
			assert_eq!(s.shape(&mut ctx, fg, width, window.clone()), 1);
			assert_eq!(drawn(&s, &window), want(&s, &window));
		}
		// the ease catching up narrows the window and shapes nothing
		let window = s.visible(3.5);
		assert_eq!(s.shape(&mut ctx, fg, width, window.clone()), 0);
		assert_eq!(drawn(&s, &window), want(&s, &window));
		// content moving down puts the window at the strip's top
		let mut d = OffStrip::new(ctx.new_buffer(width, ctx.cell_h));
		d.push_step(-1, (0, 30), (0..10).map(|i| text_row(&format!("down {i}"))).collect());
		let window = d.visible(-4.0);
		assert_eq!(d.shape(&mut ctx, fg, width, window.clone()), 5);
		d.push_step(-1, (0, 30), vec![text_row("down new")]);
		let window = d.visible(-4.0);
		assert_eq!(d.shape(&mut ctx, fg, width, window.clone()), 1);
		assert_eq!(drawn(&d, &window), want(&d, &window));
	}

	// Test ID: d9kmk
	#[test]
	fn vanished_range_picks_the_rows_a_step_pushed_off() {
		// 10 lines, title 1 row, status 2 rows -> region rows 1..8
		// content moved up 2: the region's top 2 rows left off the top
		assert_eq!(vanished_range(2, 1, 2, 10), 1..3);
		// content moved down 2: the region's bottom 2 rows left off the bottom
		assert_eq!(vanished_range(-2, 1, 2, 10), 6..8);
		// no bands (less): rows come off the screen edges
		assert_eq!(vanished_range(1, 0, 0, 10), 0..1);
		assert_eq!(vanished_range(-1, 0, 0, 10), 9..10);
		// a shift bigger than the region clamps to it (nothing panics)
		assert_eq!(vanished_range(50, 1, 2, 10), 1..8);
		assert_eq!(vanished_range(-50, 1, 2, 10), 1..8);
	}

	// Test ID: d9mf3
	#[test]
	fn region_clip_welds_to_the_content_edge() {
		// down-slide (voff +2 cells, cell_h 20): the title band is at y=20 and the
		// status band at y=160, and content starts at 20+40=60. The gap 20..60 is
		// the strip's, so the clip starts at the content edge and cuts off the
		// title's moved copy at 40..60. The bottom stays at the band.
		assert_eq!(weld_region_clip(20.0, 160.0, 60.0, 200.0), (60.0, 160.0));
		// up-slide (voff -2): content ends at 160-40=120; the status rows'
		// moved copies just above 120 are cut, and the gap 120..160 is the
		// strip's. The top stays at the band.
		assert_eq!(weld_region_clip(20.0, 160.0, -20.0, 120.0), (20.0, 120.0));
		// no top band: f32::MIN stays open until the content edge
		assert_eq!(weld_region_clip(f32::MIN, 160.0, 40.0, 200.0), (40.0, 160.0));
	}

	// The row's text leaves a space for a character drawn another way, and a strip row's used to stay blank. A wide 'é' is never the face's width, so one is always loose whatever the font has.
	// Test ID: dh1e3
	#[test]
	#[cfg_attr(miri, ignore = "loads the system fonts")]
	fn a_strip_row_draws_each_character_once() {
		let mut ctx = crate::text::TextCtx::new_cpu(1.0);
		let mut row = Vec::new();
		for (i, (c, wide)) in [('a', 1), ('é', 1), ('中', 2), ('😀', 2), ('█', 1), ('\u{E0B0}', 1), ('é', 2), ('z', 1)].into_iter().enumerate() {
			row.push(StripCell { c, fg: [i as u8 * 20 + 10; 3], bold: i % 2 == 0, italic: i % 3 == 0, wide, ..strip_row(c)[0] });
			if wide == 2 {
				row.push(StripCell { wide: 0, ..strip_row(' ')[0] });
			}
		}
		let (left, y, size) = (30.0, 50.0, [10.0, 20.0]);
		let (mut quads, mut loose) = (Vec::new(), Vec::new());
		strip_gaps(&mut ctx, &row, [left, y], size, None, &mut quads, &mut loose);
		let line = strip_line(&mut ctx, [200; 3], &row);
		let mut text = line.text().chars();
		for (col, cell) in row.iter().enumerate().filter(|(_, cell)| cell.wide > 0) {
			let in_text = text.next() == Some(cell.c);
			if !in_text && cell.wide == 2 {
				assert_eq!(text.next(), Some(' '), "{:?} keeps both its columns", cell.c);
			}
			let in_quads = quads.iter().filter(|q| q.pos == [left + col as f32 * size[0], y]).count();
			let drawn: Vec<_> = loose.iter().filter(|l| l.col == col).collect();
			assert_eq!(usize::from(in_text) + in_quads + drawn.len(), 1, "{:?} at column {col}", cell.c);
			for l in drawn {
				assert_eq!((l.c, l.fg, l.bold, l.italic, l.cells, l.y), (cell.c, cell.fg, cell.bold, cell.italic, cell.wide, y));
				assert!(l.slides, "a strip row always moves");
			}
		}
		assert_eq!(text.next(), None);
		assert_eq!(quads.len(), 2, "the block and the separator");
		assert!(loose.iter().any(|l| l.c == 'é' && l.cells == 2));
	}

	// A row on its way out crosses the region's edge, so its block shapes have to be cut there too, and its loose characters keep the uncut place the shared clip works from.
	// Test ID: dh1f4
	#[test]
	#[cfg_attr(miri, ignore = "loads the system fonts")]
	fn a_strip_row_is_cut_at_the_edge_it_slides_past() {
		let mut ctx = crate::text::TextCtx::new_cpu(1.0);
		let row: Vec<StripCell> = [('█', 1), ('é', 2)].into_iter().map(|(c, wide)| StripCell { wide, ..strip_row(c)[0] }).collect();
		let (region, size) = ((40.5_f32, 200.25_f32), [10.0, 20.0]);
		// how far down the row starts, and how much of it is inside
		for (y, inside) in [(20.0, 0.0), (30.0, 9.5), (100.0, 20.0), (190.0, 10.25), (201.0, 0.0)] {
			let (mut quads, mut loose) = (Vec::new(), Vec::new());
			strip_gaps(&mut ctx, &row, [0.0, y], size, Some(region), &mut quads, &mut loose);
			let tall: f32 = quads.iter().map(|q| q.size[1]).sum();
			assert!((tall - inside).abs() < 1e-3, "{y}: {quads:?}");
			assert!(quads.iter().all(|q| q.pos[1] >= region.0 && q.pos[1] + q.size[1] <= region.1), "{y}: {quads:?}");
			assert_eq!(loose.iter().map(|l| (l.c, l.y)).collect::<Vec<_>>(), [('é', y)]);
		}
	}

	// A wide character's background was 1 cell wide, so a row of them came out striped, and a selection or a block cursor too.
	// Test ID: dh2je
	#[test]
	#[cfg_attr(miri, ignore = "too slow under Miri")]
	fn what_is_behind_a_wide_character_covers_both_halves() {
		let settings = config::Settings::default();
		let (cw, ch) = (10.5, 20.0);
		// '#' for a column with the red background and '.' for one without, for the grid and then the strip
		let behind = |input: &str| {
			let term = term_fed(8, 3, 0, input);
			let row = &term.grid()[Line(0)];
			let mut readable = palette::Readable::default();
			let strip: Vec<StripCell> = (0..8).map(|col| strip_cell(row, col, term.colors(), &settings, &mut readable)).collect();
			let of = |cells: &dyn Fn(usize) -> u8| {
				assert_eq!((0..8).map(|col| usize::from(cells(col))).sum::<usize>(), 8, "{input:?} fills its columns");
				let mut quads = Vec::new();
				for (col, cell) in strip.iter().enumerate().filter(|&(col, _)| cells(col) > 0) {
					if let Some(color) = cell.bg {
						push_back(color, [col as f32 * cw, 0.0], cells(col), (cw, ch), Some((5.0, 100.0)), &mut quads);
					}
				}
				assert!(quads.iter().all(|q| q.pos[1] == 5.0 && q.size[1] == 15.0), "cut to the clip");
				(0..9).map(|col| if quads.iter().any(|q| (q.pos[0]..q.pos[0] + q.size[0]).contains(&((col as f32 + 0.5) * cw))) { '#' } else { '.' }).collect::<String>()
			};
			let (grid, strip) = (of(&|col| cells_of(row, col)), of(&|col| strip[col].wide));
			assert_eq!(grid, strip, "{input:?}");
			grid
		};
		let red = "\x1b[48;2;200;0;0m";
		assert_eq!(behind(&format!("{red}中文\x1b[0mab")), "####.....");
		assert_eq!(behind(&format!("{red}😀\x1b[0m {red}a\x1b[0m")), "##.#.....");
		assert_eq!(behind("\x1b[38;2;200;0;0;7m中\x1b[0m"), "##.......");
		// a letter typed over a half blanks the other one, which keeps its color
		assert_eq!(behind(&format!("{red}中文\x1b[0m\x1b[1;2Hx")), "#.##.....");
		// either half erased, and the second one pushed off the end of the row
		assert_eq!(behind(&format!("{red}中文\x1b[0m\x1b[1;2H\x1b[X")), "#.##.....");
		assert_eq!(behind(&format!("{red}中文\x1b[0m\x1b[1;1H\x1b[X")), ".###.....");
		assert_eq!(behind(&format!("\x1b[1;7H{red}中\x1b[0m\x1b[1;1H\x1b[@")), ".......#.");
		// one that doesn't fit goes to the next row, and the column it left has the color, as in the engine
		assert_eq!(behind(&format!("\x1b[1;8H{red}中\x1b[0m")), ".......#.");
	}

	// Test ID: dh2jf
	#[test]
	fn a_selection_and_a_cursor_take_a_wide_character_whole() {
		let mut term = term_fed(8, 2, 0, "a中文b");
		let at = |col: usize| Point::new(Line(0), Column(col));
		for (from, to, shown, copied) in [(1, 1, "12", "中"), (2, 2, "12", "中"), (2, 3, "1234", "中文"), (0, 2, "012", "a中"), (4, 5, "345", "文b"), (5, 5, "5", "b")] {
			let mut selection = Selection::new(SelectionType::Simple, at(from), Side::Left);
			selection.update(at(to), Side::Right);
			term.selection = Some(selection);
			let range = term.selection.as_ref().and_then(|s| s.to_range(&term));
			let row = &term.grid()[Line(0)];
			let marked: String = (0..8).filter(|&col| cells_of(row, col) > 0 && is_selected(range.as_ref(), at(col), cells_of(row, col))).flat_map(|col| (col..col + usize::from(cells_of(row, col))).map(|c| c.to_string())).collect();
			assert_eq!((marked.as_str(), term.selection_to_string().as_deref()), (shown, Some(copied)), "{from} to {to}");
		}
		let on = |col: usize| {
			let (pt, cells) = cursor_cells(term.grid(), at(col));
			(pt.column.0, cells)
		};
		assert_eq!([on(0), on(1), on(2), on(3), on(4), on(5), on(7)], [(0, 1), (1, 2), (1, 2), (3, 2), (3, 2), (5, 1), (7, 1)]);
		assert_eq!(cursor_span(10.0, 1, 1.0, 1.0, false), (0.0, 10.0));
		assert_eq!(cursor_span(10.0, 2, 1.0, 1.0, false), (0.0, 20.0));
		assert_eq!(cursor_span(10.0, 2, 1.0, 0.5, true), (5.0, 10.0), "a pulse stays in the middle of both");
		assert_eq!(cursor_span(10.0, 1, 1.0, 0.5, true), (2.5, 5.0));
		assert_eq!(cursor_span(10.0, 2, 0.15, 0.15, false), (0.0, 2.0), "a bar stays a bar");
	}

	// Whatever a program writes, erases, shifts, or resizes, each column has the background the engine has there, and a selection shows all that a copy takes.
	// Test ID: dh2jw
	#[test]
	#[cfg_attr(miri, ignore = "too slow under Miri")]
	fn every_column_keeps_its_own_background_whatever_a_program_does() {
		const TEXT: [&str; 9] = ["a", "xy ", "中", "文字", "😀", "e\u{301}", "中\u{301}", "👩\u{200d}👧", "שלום"];
		let settings = config::Settings::default();
		let halves = std::cell::Cell::new(0);
		crate::fuzz::soak("every_column_keeps_its_own_background", |seed| {
			let mut rng = crate::fuzz::Rng::new(seed);
			let mut term = term_fed(3 + rng.below(12), 4, 20, "");
			for _ in 0..60 {
				let (cols, n) = (term.columns(), 1 + rng.below(3));
				match rng.below(12) {
					0..=4 => feed(&mut term, rng.pick(&TEXT)),
					5 => feed(&mut term, &format!("\x1b[{}m", rng.pick(&["0", "41", "44", "48;2;9;99;9"]))),
					6 | 7 => feed(&mut term, &format!("\x1b[{};{}H", 1 + rng.below(4), 1 + rng.below(cols))),
					8 => feed(&mut term, &format!("\x1b[{n}{}", rng.pick(&["X", "@", "P", "K", "L", "M", "J"]))),
					9 => feed(&mut term, rng.pick(&["\x1b[?1049h", "\x1b[?1049l", "\x1b[4h", "\x1b[4l", "\x1b[?7l", "\x1b[?7h"])),
					10 => feed(&mut term, "\r\n"),
					_ => term.resize(crate::term::TermDimensions { columns: 2 + rng.below(13), screen_lines: 4 }),
				}
				let cols = term.columns();
				let mut selection = Selection::new(*rng.pick(&[SelectionType::Simple, SelectionType::Block]), Point::new(Line(rng.below(4) as i32), Column(rng.below(cols))), Side::Left);
				selection.update(Point::new(Line(rng.below(4) as i32), Column(rng.below(cols))), Side::Right);
				let range = selection.to_range(&term);
				let mut readable = palette::Readable::default();
				for line in (0..4).map(Line) {
					let row = &term.grid()[line];
					let strip: Vec<StripCell> = (0..cols).map(|col| strip_cell(row, col, term.colors(), &settings, &mut readable)).collect();
					let mut quads = Vec::new();
					let mut next = 0;
					for (col, cell) in strip.iter().enumerate() {
						let cells = cells_of(row, col);
						assert_eq!(cell.wide, cells, "the strip agrees");
						if cells == 0 {
							continue;
						}
						assert_eq!(next, col, "no gap and no overlap");
						next = col + usize::from(cells);
						halves.set(halves.get() + usize::from(cells == 1 && row[Column(col)].flags.intersects(Flags::WIDE_CHAR | Flags::WIDE_CHAR_SPACER)));
						if let Some(color) = cell.bg {
							push_back(color, [col as f32, 0.0], cells, (1.0, 1.0), None, &mut quads);
						}
						let taken = range.is_some_and(|range| (col..next).any(|c| range.contains(Point::new(line, Column(c)))));
						assert_eq!(is_selected(range.as_ref(), Point::new(line, Column(col)), cells), taken);
					}
					assert_eq!(next, cols, "the row is full");
					for col in 0..cols {
						// halves of 2 different characters can be shifted together, and look like one to the engine too
						let second = col > 0 && row[Column(col)].flags.contains(Flags::WIDE_CHAR_SPACER) && row[Column(col - 1)].flags.contains(Flags::WIDE_CHAR);
						let own = palette::resolve(row[Column(col - usize::from(second))].bg, term.colors(), &settings);
						let drawn = quads.iter().find(|q| (q.pos[0]..q.pos[0] + q.size[0]).contains(&(col as f32 + 0.5))).map(|q| q.color);
						assert_eq!(drawn, (own != settings.bg).then(|| config::srgb_f32(own)), "line {line} column {col}");
					}
				}
				for line in 0..4 {
					for col in 0..cols {
						let (at, cells) = cursor_cells(term.grid(), Point::new(Line(line), Column(col)));
						assert!(cells > 0 && (at.column.0..at.column.0 + usize::from(cells)).contains(&col) && at.column.0 + usize::from(cells) <= cols, "the cursor is over its own cell");
					}
				}
			}
		});
		assert!(halves.get() > 0 || std::env::var_os("SILK_FUZZ_SEED").is_some(), "some were cut in half");
	}

	// Test ID: dh1e4
	#[test]
	fn what_a_slide_moves_stops_at_the_same_pixel_however_it_is_drawn() {
		let (rect, margin, cell_h) = (Rect { x: 3.0, y: 40.6, w: 300.0, h: 256.0 }, 8.0, 20.3);
		let y_at = |row: f32| rect.y + margin + row * cell_h;
		let pane = text_bounds(rect, margin, None);
		assert_eq!((pane.left, pane.top, pane.right, pane.bottom), (11, 48, 295, 288));
		// 12 rows, a title row and 2 status rows, and then the same with no bands
		for (static_top, static_rows) in [(1, 2), (0, 0)] {
			let (first, end) = (static_top, 12 - static_rows);
			for voff in [-2.4_f32, 2.4] {
				let split_y = if static_rows > 0 { y_at(end as f32) } else { rect.y + rect.h };
				let top_split_y = if static_top > 0 { y_at(first as f32) } else { f32::MIN };
				let (region_clip_t, region_clip_b) = weld_region_clip(top_split_y, split_y, y_at(first as f32 + voff), y_at(end as f32 + voff));
				let slide = Slide { strip_top: 0.0, strip_rows: 0..0, strip_text_top: 0.0, top_split_y, split_y, region_clip_t, region_clip_b, band_top: y_at(-1.0), has_band: static_rows > 0, has_top_band: static_top > 0 };
				let clips = RowClips::new(Some(&slide), (first, end), rect, margin, true);
				let moving = text_bounds(rect, margin, clips.of(first));
				let strip = text_bounds(rect, margin, Some((top_split_y, split_y)));
				let text = text_bounds(rect, margin, Some((region_clip_t, region_clip_b)));
				assert_eq!(moving, strip);
				// the text also stops where the strip begins, so only its far edge is the region's
				if voff > 0.0 {
					assert_eq!(moving.bottom, text.bottom);
				} else {
					assert_eq!(moving.top, text.top);
				}
				assert_eq!(clips.of(end - 1), clips.region);
				if static_top > 0 {
					assert_eq!((moving.top, moving.bottom), (y_at(1.0) as i32, y_at(10.0) as i32));
				} else {
					assert_eq!(moving, pane);
				}
				for held in (0..first).chain(end..12) {
					assert_eq!(text_bounds(rect, margin, clips.of(held)), pane, "row {held} stays put");
				}
				// a link's underline, moved past the edge, on it, and inside
				let line = |y: f32| crate::gfx::RectInstance { pos: [20.0, y], size: [50.0, 2.0], ..Default::default() };
				let (clip_t, clip_b) = clips.region.unwrap();
				for (y, left) in [(clip_t - 5.0, 0.0), (clip_t - 1.0, 1.0), (clip_t + 5.0, 2.0), (clip_b - 1.0, 1.0), (clip_b + 5.0, 0.0)] {
					let mut quad = line(y);
					assert_eq!(clip_quad(&mut quad, clips.of(first)), left > 0.0);
					assert!((quad.size[1] - left).abs() < 1e-3, "{y}: {quad:?}");
					let mut held = line(y);
					assert!(clip_quad(&mut held, None) && held.pos[1] == y && held.size[1] == 2.0);
				}
			}
		}
		// output easing over a held block: open to the pane's edge at the top, for the overscan row
		let split_y = y_at(9.0);
		let slide = Slide { strip_top: 0.0, strip_rows: 0..0, strip_text_top: 0.0, top_split_y: f32::MIN, split_y, region_clip_t: f32::MIN, region_clip_b: split_y, band_top: y_at(-1.0), has_band: true, has_top_band: false };
		let clips = RowClips::new(Some(&slide), (0, 9), rect, margin, false);
		assert_eq!(clips.region, Some((rect.y, split_y)));
		assert_eq!(text_bounds(rect, margin, clips.of(0)), text_bounds(rect, margin, Some((f32::MIN, split_y))));
		assert_eq!(clips.of(9), None);
		assert_eq!(RowClips::new(None, (0, 12), rect, margin, false).of(3), None, "nothing slides");
		// only an app's slide without a title band puts the strip over the overscan row
		assert!(strip_over_overscan(0.5, 0) && !strip_over_overscan(0.0, 0) && !strip_over_overscan(0.5, 1));
	}

	// A program can scroll back while its output still eases, and then the line above the screen is in view with no strip over it.
	// Test ID: dh1fe
	#[test]
	fn the_line_above_the_screen_is_left_out_only_under_the_strip() {
		for off in [0.01, 0.5, 3.0] {
			assert!(strip_over_overscan(off, 0), "{off}: the strip is at the top");
			assert!(!strip_over_overscan(-off, 0), "{off}: the strip is at the bottom");
			assert!(!strip_over_overscan(off, 1) && !strip_over_overscan(-off, 1), "{off}: a title band is between them");
		}
		assert!(!strip_over_overscan(0.0, 0), "no strip");
	}

	// Test ID: d9kmm
	#[test]
	fn off_strip_accumulates_in_visual_order() {
		// up-scroll: each step's rows leave off the region's top, newest nearest the
		// content = at the strip's bottom
		let mut s = test_strip();
		s.push_step(1, (0, 10), vec![strip_row('a'), strip_row('b')]);
		s.push_step(1, (0, 10), vec![strip_row('c')]);
		assert_eq!(strip_tags(&s), "abc");
		// a slide shows the rows nearest the content, plus one for the part-row
		assert_eq!(s.visible(1.0), 1..3);
		assert_eq!(s.visible(0.4), 1..3);
		assert_eq!(s.visible(50.0), 0..3);
		// down-scroll: rows leave off the bottom, newest at the strip's top,
		// each chunk keeping its internal order
		let mut d = test_strip();
		d.push_step(-1, (0, 10), vec![strip_row('y'), strip_row('z')]);
		d.push_step(-1, (0, 10), vec![strip_row('w'), strip_row('x')]);
		assert_eq!(strip_tags(&d), "wxyz");
		assert_eq!(d.visible(-1.2), 0..3);
	}

	// Test ID: d9kmn
	#[test]
	fn off_strip_direction_flip_discards_and_cap_trims_oldest() {
		let mut s = test_strip();
		s.push_step(1, (0, 10), vec![strip_row('a'), strip_row('b')]);
		// flipping direction discards the old strip (it belongs on the other side)
		s.push_step(-1, (0, 10), vec![strip_row('c')]);
		assert_eq!(strip_tags(&s), "c");
		assert_eq!(s.dir, -1);
		// Until the ledger merged overlapping regions, so did a step from any
		// other region:
		//   s.push_step(-1, (1, 9), vec![strip_row('d')]);
		//   assert_eq!(strip_tags(&s), "d");
		// Now one that shares rows continues (the ledger has narrowed to what
		// both moved), and only one sharing none starts over.
		s.push_step(-1, (1, 9), vec![strip_row('d')]);
		assert_eq!(strip_tags(&s), "dc");
		assert_eq!(s.region, (1, 9));
		s.push_step(-1, (9, 12), vec![strip_row('e')]);
		assert_eq!(strip_tags(&s), "e");
		// the cap trims the rows farthest from the content (oldest)
		let mut long = test_strip();
		for i in 0..(OffStrip::CAP + 3) {
			long.push_step(1, (0, 10), vec![strip_row(char::from(b'a' + (i % 26) as u8))]);
		}
		assert_eq!(long.len(), OffStrip::CAP);
		// the newest row (nearest the content, strip bottom) survives
		assert_eq!(long.rows.back().unwrap()[0].c, char::from(b'a' + ((OffStrip::CAP + 2) % 26) as u8));
	}

	// (cell_w, cell_h, margin) for the link tests. Round numbers, so a pixel
	// coordinate reads as a cell at a glance.
	const LINK_METRICS: (f32, f32, f32) = (10.0, 20.0, 5.0);

	// Pointer at the center of grid cell (row, col), in window pixels.
	fn cell_px(row: i32, col: usize) -> (f32, f32) {
		let (cw, ch, margin) = LINK_METRICS;
		(margin + col as f32 * cw + cw / 2.0, margin + row as f32 * ch + ch / 2.0)
	}

	fn link_probe(term: &Term<VoidListener>, cols: usize, lines: usize, row: i32, col: usize) -> Option<LinkHit> {
		let settings = config::Settings::default();
		let rect = Rect { x: 0.0, y: 0.0, w: 400.0, h: 200.0 };
		let (px, py) = cell_px(row, col);
		link_at(term.grid(), term.colors(), &settings, rect, px, py, LINK_METRICS, (cols, lines), 0)
	}

	// Test ID: datv2
	#[test]
	#[cfg_attr(miri, ignore = "too slow under Miri")]
	fn a_url_in_the_grid_maps_back_to_the_cells_it_occupies() {
		let term = term_fed(40, 4, 100, "see http://example.com/x now");
		let hit = link_probe(&term, 40, 4, 0, 8).expect("link under the pointer");
		assert_eq!(hit.url, "http://example.com/x");
		assert_eq!(hit.start, Point::new(Line(0), Column(4)));
		assert_eq!(hit.end, Point::new(Line(0), Column(23)));
		// the words either side aren't the link
		assert!(link_probe(&term, 40, 4, 0, 1).is_none(), "before");
		assert!(link_probe(&term, 40, 4, 0, 25).is_none(), "after");
		// nor is a blank row below it
		assert!(link_probe(&term, 40, 4, 1, 8).is_none(), "next row");
	}

	// A URL that runs past the right edge is one logical line, so the scan has to
	// span the wrap. Otherwise hovering the tail half finds a fragment, or
	// nothing, depending on where the break fell.
	// Test ID: datv3
	#[test]
	#[cfg_attr(miri, ignore = "too slow under Miri")]
	fn a_wrapped_url_is_found_whole_from_either_half() {
		let cols = 20;
		let term = term_fed(cols, 4, 100, "https://example.com/ab");
		let head = link_probe(&term, cols, 4, 0, 3).expect("first row");
		let tail = link_probe(&term, cols, 4, 1, 1).expect("second row");
		assert_eq!(head.url, "https://example.com/ab");
		assert_eq!(head, tail, "both halves report the same link");
		assert_eq!(head.start, Point::new(Line(0), Column(0)));
		assert_eq!(head.end, Point::new(Line(1), Column(1)));
	}

	// point_at clamps a stray pixel onto the nearest cell, which is right for
	// dragging a selection and wrong here: the margin is over no cell at all, and
	// clamping there would underline a link the pointer isn't on.
	// Test ID: datv4
	#[test]
	#[cfg_attr(miri, ignore = "too slow under Miri")]
	fn the_margin_is_over_no_link() {
		let term = term_fed(40, 4, 100, "http://example.com/x");
		let settings = config::Settings::default();
		let rect = Rect { x: 0.0, y: 0.0, w: 400.0, h: 200.0 };
		let probe = |px, py| link_at(term.grid(), term.colors(), &settings, rect, px, py, LINK_METRICS, (40, 4), 0);
		assert!(probe(2.0, 12.0).is_none(), "left margin");
		assert!(probe(12.0, 2.0).is_none(), "top margin");
		assert!(probe(12.0, 12.0).is_some(), "and the cell itself still hits");
	}

	// Test ID: d98jr
	#[test]
	fn bell_brighten_lightens_and_is_identity_at_zero() {
		let c = [100, 120, 140];
		assert_eq!(bell_brighten(c, 0.0), c); // no flash -> unchanged
		let b = bell_brighten(c, 1.0);
		assert!(b[0] > c[0] && b[1] > c[1] && b[2] > c[2]); // peak flash brightens
		assert!(b.iter().zip(&c).all(|(&n, &o)| n >= o)); // never darkens
	}

	// A paste is the one thing a person hands the shell without reading it byte by
	// byte, and the shell can't tell a pasted byte from a typed one. Bracketing
	// is what draws the line, so the payload must not be able to step over it.
	mod fuzz {
		use super::super::{pair_inside, paste_payload, same_char_pair};
		use crate::fuzz;

		fn clipboard(rng: &mut fuzz::Rng) -> Vec<u8> {
			#[rustfmt::skip]
			const PIECES: [&str; 14] = [
				"\u{1b}", "\u{1b}[201~", "\u{1b}[200~", "\r\n", "\n", "\r",
				"rm -rf ~", "safe", " ", "\u{0}", "\u{7f}", "(", ")", "\"",
			];
			let mut out = String::new();
			for _ in 0..rng.below(20) {
				if rng.chance(4) {
					out.push_str(&fuzz::text(rng));
				} else {
					out.push_str(rng.pick(&PIECES));
				}
			}
			out.into_bytes()
		}

		// Test ID: dcdjd
		#[test]
		fn a_paste_can_never_step_outside_its_brackets() {
			let corpus = fuzz::corpus("paste");
			let check = |case: &[u8]| {
				let text = String::from_utf8_lossy(case);
				// Bracketed: an ESC would end the bracket early and everything
				// after it would be read as keystrokes.
				assert!(!paste_payload(&text, true).contains('\u{1b}'), "an ESC survived into a bracketed paste");
				// Unbracketed: the application can't tell the paste from typing,
				// so a line break has to be the one the Enter key sends.
				assert!(!paste_payload(&text, false).contains('\n'), "an LF survived into an unbracketed paste");
			};
			for case in &corpus {
				check(case);
			}
			fuzz::soak("paste", |seed| {
				let mut rng = fuzz::Rng::new(seed);
				check(&fuzz::input(&mut rng, &corpus, clipboard));
			});
		}

		// A double-click asks about pairs before it falls back to words, and the
		// span it comes back with indexes straight into the row.
		// Test ID: dcdje
		#[test]
		#[cfg_attr(miri, ignore = "too slow under Miri")]
		fn a_selected_pair_stays_inside_its_row() {
			const PAIRS: [(char, char); 5] = [('(', ')'), ('[', ']'), ('{', '}'), ('"', '"'), ('\'', '\'')];
			let corpus = fuzz::corpus("pairs");
			fuzz::soak("pairs", |seed| {
				let mut rng = fuzz::Rng::new(seed);
				let case = fuzz::input(&mut rng, &corpus, clipboard);
				let row: Vec<char> = String::from_utf8_lossy(&case).chars().collect();
				for col in 0..row.len() {
					if let Some((a, b)) = pair_inside(&row, col, &PAIRS) {
						assert!(a <= b && b < row.len(), "{a}..{b} outside a row of {}", row.len());
					}
					for &(open, _) in &PAIRS {
						if let Some((a, b)) = same_char_pair(&row, col, open) {
							assert!(a <= b && b < row.len(), "{a}..{b} outside a row of {}", row.len());
						}
					}
				}
			});
		}
	}

	// A drag-selection held past the top or bottom of the pane has to keep the
	// view moving, and a pointer inside must never move it.
	// Test ID: dcwgk
	#[test]
	fn a_drag_past_an_edge_scrolls_and_one_inside_does_not() {
		let (top, bottom, cell) = (100.0, 500.0, 20.0);
		let rate = |y: f32| edge_scroll_rate(y, top, bottom, cell, 0.0);
		for y in [100.0, 200.0, 499.0, 500.0] {
			assert_eq!(rate(y), 0.0, "pointer at {y} is inside the pane");
		}
		// above the top scrolls back into history, below the bottom scrolls down
		assert!(rate(99.0) > 0.0);
		assert!(rate(501.0) < 0.0);
		// right at the edge it creeps rather than standing still, so a careful
		// drag can pick up one more line
		assert!(rate(99.0) >= 1.0);
		// and it speeds up the further past the edge the pointer is held
		let (near, far) = (rate(90.0), rate(40.0));
		assert!(far > near, "{far} should beat {near}");
		// but not without limit: a pointer flung off the screen is capped
		let off = rate(-4000.0);
		assert_eq!(off, rate(top - 6.0 * cell));
		assert!(off < 100.0, "{off} lines a second is a jump, not a scroll");
		// symmetric: the same distance either way moves at the same speed
		assert_eq!(rate(top - 55.0), -rate(bottom + 55.0));
	}

	// A maximized window has its top edge against the top of the screen, so the
	// pointer can barely get past it. Holding there has to build speed anyway, or
	// that window could only ever creep.
	// Test ID: dcwgm
	#[test]
	fn holding_at_an_edge_with_no_room_still_builds_speed() {
		let (top, bottom, cell) = (0.0, 500.0, 20.0);
		let at = |held: f32| edge_scroll_rate(-1.0, top, bottom, cell, held);
		assert!(at(0.0) > 0.0, "it moves from the start");
		assert!(at(1.0) > at(0.0), "and picks up while held");
		// it tops out at what a full-distance push gives, and goes no further
		let full = edge_scroll_rate(top - 20.0 * cell, top, bottom, cell, 0.0);
		assert_eq!(at(10.0), full);
		assert_eq!(at(2.0), full);
		// coming back inside the pane stops it however long it was held
		assert_eq!(edge_scroll_rate(250.0, top, bottom, cell, 10.0), 0.0);
	}

	// Reverse video renders thinner than the same weight the right way round, so
	// nano's title and status bars are drawn bold, unless the setting says not.
	// Test ID: dd5q1
	#[test]
	#[cfg_attr(miri, ignore = "too slow under Miri")]
	fn inverse_video_is_drawn_bold_unless_turned_off() {
		let term = term_fed(8, 2, 100, "\x1b[7mX\x1b[0mY");
		let grid = term.grid();
		let cell = |settings: &config::Settings, col: usize| strip_cell(&grid[Line(0)], col, term.colors(), settings, &mut crate::palette::Readable::default());
		let on = config::Settings::default();
		assert!(on.embolden_inverse, "on by default");
		assert_eq!((cell(&on, 0).c, cell(&on, 0).bold), ('X', true));
		assert_eq!((cell(&on, 1).c, cell(&on, 1).bold), ('Y', false));
		let off = config::Settings { embolden_inverse: false, ..Default::default() };
		assert!(!cell(&off, 0).bold);
	}

	// A block cursor is any shape the 2 size settings describe: width from the
	// left, height from the bottom. An app's beam or underline, and the block a
	// full-screen app owns, ignore them.
	// Test ID: dd5q2
	#[test]
	#[cfg_attr(miri, ignore = "too slow under Miri")]
	fn a_block_cursor_takes_its_size_from_the_settings() {
		let _g = config::test_store_lock();
		config::update(config::Settings { cursor_size_width: 40.0, cursor_size_height: 60.0, ..Default::default() });
		let s = config::settings();
		assert_eq!(cursor_geometry(CursorShape::Block, false, &s), (0.4, 0.6));
		assert_eq!(cursor_geometry(CursorShape::Block, true, &s), (1.0, 1.0));
		assert_eq!(cursor_geometry(CursorShape::Beam, false, &s), (0.15, 1.0));
		assert_eq!(cursor_geometry(CursorShape::Underline, false, &s), (1.0, 0.15));
		// a zero never makes the cursor vanish
		config::update(config::Settings { cursor_size_width: 0.0, cursor_size_height: 0.0, ..Default::default() });
		let s = config::settings();
		assert_eq!(cursor_geometry(CursorShape::Block, false, &s), (0.02, 0.02));
		config::update(config::Settings::default());
	}

	// One pulse: grow from nothing, hold at full, shrink, then gone for a moment
	// before the next. Each pulse style moves only its own axes, from the center.
	// Test ID: dd5q3
	#[test]
	fn a_pulse_grows_holds_shrinks_then_disappears() {
		assert_eq!(pulse_env(0.0), 0.0);
		let rising: Vec<f32> = (0..40).map(|i| pulse_env(i as f32 / 100.0)).collect();
		assert!(rising.windows(2).all(|w| w[1] > w[0]), "grows the whole way");
		for phase in [0.40, 0.45, 0.5, 0.55, 0.599] {
			assert_eq!(pulse_env(phase), 1.0, "held full at {phase}");
		}
		let falling: Vec<f32> = (60..90).map(|i| pulse_env(i as f32 / 100.0)).collect();
		assert!(falling.windows(2).all(|w| w[1] < w[0]), "shrinks the whole way");
		for phase in [0.90, 0.95, 0.999] {
			assert_eq!(pulse_env(phase), 0.0, "gone at {phase}");
		}

		let geom = (0.8, 0.6);
		let env = pulse_env(0.2);
		let (w, h, alpha, pw, ph) = cursor_envelope(Some(CursorAnimation::PulseVertical), 0.2, geom, CURSOR_ALPHA);
		assert_eq!((w, h, alpha, pw, ph), (0.8, 0.6 * env, CURSOR_ALPHA, false, true));
		let (w, h, alpha, pw, ph) = cursor_envelope(Some(CursorAnimation::PulseHorizontal), 0.2, geom, CURSOR_ALPHA);
		assert_eq!((w, h, alpha, pw, ph), (0.8 * env, 0.6, CURSOR_ALPHA, true, false));
		let (w, h, alpha, pw, ph) = cursor_envelope(Some(CursorAnimation::PulseBoth), 0.2, geom, CURSOR_ALPHA);
		assert_eq!((w, h, alpha, pw, ph), (0.8 * env, 0.6 * env, CURSOR_ALPHA, true, true));
	}

	// Dragging a divider sets its split's ratio from the pointer, and marks the
	// run as hand-sized. Neither side can be squeezed away.
	// Test ID: dd5q4
	#[test]
	fn dragging_a_divider_sets_its_ratio_from_the_pointer() {
		fn ratio(node: &Node) -> (f32, bool) {
			match node {
				Node::Split { ratio, manual, .. } => (*ratio, *manual),
				Node::Leaf(_) => panic!("not a split"),
			}
		}
		let area = Rect { x: 0.0, y: 0.0, w: 400.0, h: 200.0 };
		let usable = area.w - config::PANE_GAP_PX;
		let mut root = split(Dir::Vertical, 0.5, false, leaf(1), leaf(2));
		set_ratio(&mut root, area, &[], usable / 4.0, 50.0, 1.0);
		assert_eq!(ratio(&root), (0.25, true));
		set_ratio(&mut root, area, &[], 0.0, 50.0, 1.0);
		assert_eq!(ratio(&root).0, 0.05);
		set_ratio(&mut root, area, &[], area.w, 50.0, 1.0);
		assert_eq!(ratio(&root).0, 0.95);

		// a path gets to the nested split and leaves the outer one alone
		let mut root = split(Dir::Horizontal, 0.5, false, leaf(1), split(Dir::Vertical, 0.5, false, leaf(2), leaf(3)));
		set_ratio(&mut root, area, &[true], usable * 0.75, 150.0, 1.0);
		assert_eq!(ratio(&root), (0.5, false));
		let Node::Split { second, .. } = &root else { unreachable!() };
		assert_eq!(ratio(second), (0.75, true));
	}

	// A drag-and-drop swap trades the 2 panes' places and keeps every split's
	// size as it was.
	// Test ID: dd5q5
	#[test]
	fn swapping_two_panes_trades_their_places_and_nothing_else() {
		fn splits(node: &Node, out: &mut Vec<(f32, bool)>) {
			if let Node::Split { ratio, manual, first, second, .. } = node {
				out.push((*ratio, *manual));
				splits(first, out);
				splits(second, out);
			}
		}
		let order = |node: &Node| {
			let mut out = Vec::new();
			let area = Rect { x: 0.0, y: 0.0, w: 400.0, h: 200.0 };
			layout(node, area, 1.0, &mut out);
			out.into_iter().map(|(id, _)| id).collect::<Vec<_>>()
		};
		let mut root = split(Dir::Vertical, 0.3, true, leaf(1), split(Dir::Horizontal, 0.6, false, leaf(2), leaf(3)));
		let mut before = Vec::new();
		splits(&root, &mut before);
		swap_leaves(&mut root, 1, 3);
		assert_eq!(order(&root), [3, 2, 1]);
		let mut after = Vec::new();
		splits(&root, &mut after);
		assert_eq!(after, before);
	}

	// A pane can close, or its tab change, while it's being dragged. The drop put
	// its id in the tree over the pane it fell on, which was never laid out again.
	// Test ID: dgyvf
	#[test]
	fn a_swap_with_a_pane_not_in_the_tree_moves_nothing() {
		let leaves = |node: &Node| {
			let mut out = Vec::new();
			layout(node, Rect { x: 0.0, y: 0.0, w: 400.0, h: 200.0 }, 1.0, &mut out);
			out.into_iter().map(|(id, _)| id).collect::<Vec<_>>()
		};
		let mut root = super::prune(split(Dir::Vertical, 0.5, false, leaf(1), split(Dir::Horizontal, 0.5, false, leaf(2), leaf(3))), 1).expect("2 panes left");
		assert!(!swap_leaves(&mut root, 1, 2));
		assert_eq!(leaves(&root), [2, 3], "dragged from a pane that closed");
		assert!(!swap_leaves(&mut root, 3, 9));
		assert_eq!(leaves(&root), [2, 3], "dropped on one that isn't here");
		assert!(swap_leaves(&mut root, 2, 3));
		assert_eq!(leaves(&root), [3, 2]);
	}

	// Arming copy-output at Enter used to try the term lock and give up when the
	// reader held it, so a command that raced a burst was never copied. Waiting
	// is bounded by one read cycle. The race needs real PTY timing, so the lock
	// call itself is what is pinned.
	// Test ID: dd5q6
	#[test]
	#[cfg_attr(miri, ignore = "too slow under Miri")]
	fn arming_a_copy_waits_for_the_term_instead_of_giving_up() {
		// a Windows checkout has CRLF line ends, and a body left uncut runs on into
		// code that does try the lock
		let file = include_str!("pane.rs").replace("\r\n", "\n");
		let body = file.split("pub fn arm_capture(&mut self) {").nth(1).and_then(|rest| rest.split("\n\t}\n").next()).expect("the body of arm_capture");
		assert!(body.contains(".lock_unfair()"), "it waits for the lock");
		assert!(!body.contains("try_lock"), "a try can lose the race");
	}

	// Each tab is its own PaneManager, and a shell-exit event has only the
	// pane's id, so a per-tab count closed the wrong tab and cascaded. Every pane
	// takes its id from the one counter for the whole program.
	// Test ID: dd5q7
	#[test]
	fn pane_ids_come_from_one_counter_for_the_whole_program() {
		let body = include_str!("pane.rs").split("\nmod tests {").next().expect("the file above its own tests");
		assert!(body.contains("static PANE_ID_SEQ: AtomicU64"));
		let spawns = body.matches("spawn_pane(ctx, proxy, ").count();
		assert!(spawns >= 2, "a new tab and a split both spawn");
		assert_eq!(body.matches(" = alloc_pane_id();").count(), spawns, "every pane spawned takes a program-wide id");
		// and the counter hands out no id twice, from however many threads
		let ids: Vec<u64> = std::thread::scope(|scope| {
			let workers: Vec<_> = (0..4).map(|_| scope.spawn(|| (0..500).map(|_| alloc_pane_id()).collect::<Vec<_>>())).collect();
			workers.into_iter().flat_map(|w| w.join().expect("worker")).collect()
		});
		let unique: std::collections::HashSet<_> = ids.iter().collect();
		assert_eq!(unique.len(), ids.len());
	}

	// The light plate's stronger alpha must never sink the text into the plate.
	// A cursor picked for the old 55% plate, which is what a saved light theme
	// has, gets only as much of it as the floor allows, and dark text on a
	// light ground is the only case that gets any.
	// Test ID: dd9pd
	#[test]
	fn a_light_plate_stops_where_its_text_would_sink() {
		let floor = 0.45;
		let lightness = |c: [u8; 3]| crate::palette::to_oklab(c).0;
		let (bg, fg, cursor) = ([0xf6, 0xf5, 0xf0], [0x30, 0x32, 0x38], [0x33, 0x55, 0x99]);
		let alpha = cursor_alpha(fg, bg, cursor, floor);
		assert!(alpha > CURSOR_ALPHA && alpha < CURSOR_ALPHA_LIGHT, "alpha {alpha}");
		let gap = lightness(cursor_plate(cursor, bg, alpha)) - lightness(fg);
		assert!(gap >= floor, "the text sits {gap} from the plate");
		assert_eq!(cursor_alpha([0x88, 0xee, 0xcc], [0, 0, 0], [0x8a, 0x3f, 0xa4], floor), CURSOR_ALPHA);
	}

	// The phase blink fades on a cosine: full at the start of the cycle, gone at
	// its middle, and partway between them. An on/off blink has no partway.
	// Test ID: dd5q8
	#[test]
	fn the_phase_blink_fades_instead_of_switching() {
		let alpha = |phase: f32| cursor_envelope(Some(CursorAnimation::Phase), phase, (1.0, 1.0), CURSOR_ALPHA).2;
		assert_eq!(alpha(0.0), CURSOR_ALPHA);
		assert!(alpha(0.5).abs() < 1e-6, "gone at mid-cycle: {}", alpha(0.5));
		for phase in [0.25, 0.75] {
			let a = alpha(phase);
			assert!(a > 0.1 * CURSOR_ALPHA && a < 0.9 * CURSOR_ALPHA, "partway at {phase}: {a}");
		}
		assert!(alpha(0.1) > alpha(0.2) && alpha(0.2) > alpha(0.3));
	}

	// No blink leaves the cursor exactly as configured at every point of the cycle,
	// and "phase" only ever touches its alpha, never its size.
	// Test ID: dd5q9
	#[test]
	fn no_animation_leaves_the_cursor_alone_and_phase_only_fades_it() {
		let geom = (0.4, 0.6);
		for phase in [0.0, 0.2, 0.5, 0.95] {
			assert_eq!(cursor_envelope(None, phase, geom, CURSOR_ALPHA), (0.4, 0.6, CURSOR_ALPHA, false, false));
			let (w, h, _, pw, ph) = cursor_envelope(Some(CursorAnimation::Phase), phase, geom, CURSOR_ALPHA);
			assert_eq!((w, h, pw, ph), (0.4, 0.6, false, false));
		}
		assert!(cursor_envelope(Some(CursorAnimation::Phase), 0.5, geom, CURSOR_ALPHA).2 < CURSOR_ALPHA);
	}

	// Leaving the alt screen hands the normal screen's scrollback back in one
	// frame. That depth isn't new output, so the frame cuts rather than easing
	// the old screen in from below. Ordinary output after it still eases.
	// Test ID: dd5qa
	#[test]
	#[cfg_attr(miri, ignore = "too slow under Miri")]
	fn an_alt_screen_exit_hands_back_its_depth_without_easing() {
		let _g = config::test_store_lock();
		config::update(config::Settings::default());
		let mut s = crate::scroll::Scroll::new();
		s.set_max(0.0); // the alt screen has no scrollback
		s.set_max(500.0);
		let (follow, advanced, _) = ease_output(&mut s, false, true, grew(500), 24, |_| None, |_| false);
		assert!(follow);
		assert_eq!(advanced, 500);
		assert!(!s.animating(), "the exit is a cut");
		assert_eq!((s.desired_offset(), s.frac()), (0, 0.0));

		s.set_max(503.0);
		let (_, advanced, was_chasing) = ease_output(&mut s, false, false, grew(3), 24, |_| None, |_| false);
		assert_eq!(advanced, 3);
		assert!(!was_chasing);
		assert!(s.chasing_output(), "three new lines ease in");
	}

	// A pane whose tab was hidden took 2000 lines while nothing was built. The
	// switch back hard-cuts (`hard_cut` snaps, and the next build is a cut frame),
	// so it arrives at the bottom with no motion, and whatever ease was in flight
	// when it was hidden is gone too.
	// Test ID: dd5qb
	#[test]
	#[cfg_attr(miri, ignore = "too slow under Miri")]
	fn a_frozen_pane_catches_up_without_motion() {
		let _g = config::test_store_lock();
		config::update(config::Settings::default());
		let mut s = crate::scroll::Scroll::new();
		s.set_max(100.0);
		s.nudge_output(12.0, 24.0);
		assert!(s.animating());
		s.snap();
		s.set_max(2100.0);
		let (_, advanced, _) = ease_output(&mut s, false, true, grew(2000), 24, |_| None, |_| false);
		assert_eq!(advanced, 2000);
		assert!(!s.animating());
		assert_eq!((s.desired_offset(), s.frac()), (0, 0.0));
	}

	// The PTY reader holds the term across a whole read cycle and takes it again
	// the moment it lets go, so a frame that only ever tries can lose for
	// seconds. After a couple of misses the frame queues on the fair lock and
	// gets in at the end of the cycle.
	// Test ID: dd5qc
	#[test]
	// parking_lot_core passes &AtomicI32 to the variadic futex syscall, and Miri
	// wants *mut u32 there. Only a lock that has to park reaches it.
	#[cfg_attr(miri, ignore = "Miri rejects parking_lot's futex call")]
	fn a_frame_waits_its_turn_once_trying_keeps_losing() {
		use alacritty_terminal::sync::FairMutex;
		use std::sync::atomic::{AtomicBool, Ordering};
		let term = FairMutex::new(0u32);
		let (started, stop) = (AtomicBool::new(false), AtomicBool::new(false));
		// uncontended, the first try takes it
		let mut misses = 0;
		assert!(lock_for_frame(&term, &mut misses).is_some());
		assert_eq!(misses, 0);
		std::thread::scope(|scope| {
			scope.spawn(|| {
				while !stop.load(Ordering::Relaxed) {
					let _lease = term.lease();
					let mut data = term.lock_unfair();
					started.store(true, Ordering::Relaxed);
					*data += 1;
					std::thread::sleep(std::time::Duration::from_millis(2));
				}
			});
			while !started.load(Ordering::Relaxed) {
				std::thread::yield_now();
			}
			let got = (0..=super::LOCK_WAIT_AFTER).find_map(|_| lock_for_frame(&term, &mut misses).map(|data| *data));
			stop.store(true, Ordering::Relaxed);
			assert!(got.is_some(), "a frame got the term within the wait");
			assert_eq!(misses, 0, "and the misses start over");
		});
	}

	// Only a pause for input schedules its own wake. A long-idle stop and a pane
	// that isn't the active one draw no frames and wait for activity or focus.
	// Test ID: dd5qd
	#[test]
	fn only_an_input_pause_schedules_its_own_wake() {
		assert_eq!(cursor_wake_after(false, false, false, 0.5, 0.1, 0.1), None);
		assert_eq!(cursor_wake_after(true, true, false, 0.5, 0.1, 0.1), None);
		assert_eq!(cursor_wake_after(true, false, true, 0.5, 0.1, 0.1), None);
		// the later of the two resume points, plus a little margin
		let wait = cursor_wake_after(true, false, false, 0.5, 0.2, 0.1).expect("a wake");
		assert!((wait - 0.42).abs() < 1e-6, "{wait}");
		let now = cursor_wake_after(true, false, false, 0.5, 3.0, 3.0).expect("a wake");
		assert!((now - 0.02).abs() < 1e-6, "an overdue resume wakes at once: {now}");
	}

	// One scrollbar, at the far right of the pane's whole area: past the minimap
	// column when there is one, which used to have a bar of its own.
	// Test ID: dd5qe
	#[test]
	#[cfg_attr(miri, ignore = "too slow under Miri")]
	fn the_scrollbar_sits_at_the_far_edge_past_the_minimap() {
		let full = Rect { x: 10.0, y: 20.0, w: 800.0, h: 600.0 };
		let (thickness, margin) = (16.0, 4.0);
		let map = config::Settings { minimap: true, minimap_width: 100.0, ..Default::default() };
		let text = minimap::text_rect(full, &map, 1.0, true);
		assert!(text.w < full.w, "the column takes its room");
		let track = bar_track(full, text, thickness, margin);
		assert_eq!(track.x + track.w, full.x + full.w);
		assert!(track.x >= text.x + text.w, "over the column, clear of the text");
		assert_eq!((track.y, track.h), (text.y + margin, text.h - 2.0 * margin));
		// no column: the same edge, now over the text
		let bare = config::Settings { minimap: false, ..map };
		let text = minimap::text_rect(full, &bare, 1.0, true);
		let track = bar_track(full, text, thickness, margin);
		assert_eq!(track.x + track.w, text.x + text.w);
	}

	// Bold ink is wider, so its glow reads heavier than its neighbors'. The glow
	// is shaped from the same spans with the weight taken out and everything
	// else kept, while the text drawn on top keeps its bold.
	// Test ID: dd5qf
	#[test]
	#[cfg_attr(miri, ignore = "too slow under Miri")]
	fn the_glow_source_loses_bold_and_nothing_else() {
		let base = mono_attrs();
		let mut bold = base.clone();
		bold.weight = Weight::BOLD;
		let bold_italic = bold.clone().style(Style::Italic).color(GColor::rgb(200, 10, 10));
		let mut crisp = AttrsList::new(&base);
		crisp.add_span(0..4, &bold);
		crisp.add_span(4..8, &bold_italic);
		let glow = debold_attrs(&crisp, base.weight);
		for i in [0, 3, 4, 7] {
			assert_eq!(glow.get_span(i).weight, base.weight, "span at {i}");
			assert_eq!(crisp.get_span(i).weight, Weight::BOLD, "crisp at {i}");
		}
		let styled = glow.get_span(5);
		assert_eq!(styled.style, Style::Italic);
		assert_eq!(styled.color_opt, Some(GColor::rgb(200, 10, 10)));
		assert_eq!(glow.get_span(9).weight, base.weight);
	}

	// A pixel becomes a grid point and the half of the cell it fell in, which is
	// where a selection starts and ends. Outside the pane it is pulled to the
	// nearest edge cell, and a view scrolled back points into history.
	// Test ID: dd5qg
	#[test]
	fn a_pixel_maps_to_a_cell_half_and_clamps_at_the_edges() {
		let rect = Rect { x: 10.0, y: 20.0, w: 820.0, h: 500.0 };
		let at = |x: f32, y: f32, offset: i32| {
			let (p, side) = grid_point(x, y, rect, 4.0, (10.0, 20.0), (80, 24), offset);
			(p.line.0, p.column.0, side)
		};
		// column 5, row 2: left then right half
		let (x0, y0) = (10.0 + 4.0 + 5.0 * 10.0, 20.0 + 4.0 + 2.0 * 20.0 + 5.0);
		assert_eq!(at(x0 + 2.0, y0, 0), (2, 5, Side::Left));
		assert_eq!(at(x0 + 7.0, y0, 0), (2, 5, Side::Right));
		// past each edge: the edge cell, the far half of the last column whole
		assert_eq!(at(0.0, 0.0, 0), (0, 0, Side::Left));
		assert_eq!(at(5000.0, 5000.0, 0), (23, 79, Side::Right));
		// scrolled back 100 lines, row 2 is a history line
		assert_eq!(at(x0 + 2.0, y0, 100), (-98, 5, Side::Left));
	}

	// The pane's buffer has one row more than the screen, above it. When the
	// content height is an exact multiple of the cell height that last row sits
	// right at the buffer's edge, and at the old exact height the layout dropped
	// it: the bottom line went invisible while the cursor still moved.
	// Test ID: dd5qh
	#[test]
	#[cfg_attr(miri, ignore = "too slow under Miri")]
	fn the_bottom_row_survives_an_exact_multiple_height() {
		let mut ctx = crate::text::TextCtx::new_cpu(1.0);
		if !matches!(mono_attrs().family, glyphon::Family::Name(_)) {
			eprintln!("no concrete mono family on this box; skipping");
			return;
		}
		let lines = 24;
		let ch = lines as f32 * ctx.cell_h;
		let mut buf = ctx.new_buffer(400.0, text_buffer_h(ch, ctx.cell_h));
		let rows: Vec<String> = (0..=lines).map(|i| format!("row {i}")).collect();
		set_buffer_rows(&mut buf, rows.iter().map(|row| (row.as_str(), AttrsList::new(&mono_attrs()))));
		buf.shape_until_scroll(&mut ctx.font_system, false);
		assert_eq!(buf.layout_runs().count(), lines + 1);
	}

	// The repro line, with 4:2 for double, and the other styles: each underline
	// the engine keeps is its own rule over exactly its cells, in the color the
	// program set or else the text's. Concealed text draws none, and the strip keeps them too.
	// Test ID: desqy
	#[test]
	#[cfg_attr(miri, ignore = "too slow under Miri")]
	fn each_underline_style_lines_its_own_cells() {
		let line = concat!("\x1b[4mplain\x1b[0m \x1b[4:3mcurly\x1b[0m \x1b[4:2mdouble\x1b[0m ", "\x1b[4:4mdot\x1b[0m \x1b[4:5mdash\x1b[0m \x1b[9mgone\x1b[0m ", "\x1b[4;58:2::255:0:0mred\x1b[0m \x1b[4;8mhid\x1b[0m",);
		let cols = 60;
		let term = term_fed(cols, 2, 0, line);
		let settings = config::Settings::default();
		let mut readable = palette::Readable::default();
		let (mut unders, mut strikes) = (Vec::new(), Vec::new());
		let row = &term.grid()[Line(0)];
		for column in 0..cols {
			let rules = cell_rules(&row[Column(column)], [200; 3], [0; 3], term.colors(), &settings, &mut readable);
			push_cell_rules(rules, (&mut unders, &mut strikes), 0, 0.0, column, 1);
		}
		let spans = |list: &[RuleSpan]| -> Vec<(Rule, usize, usize)> { list.iter().map(|s| (s.rule, s.first, s.end)).collect() };
		assert_eq!(spans(&unders), [(Rule::Single, 0, 5), (Rule::Curly, 6, 11), (Rule::Double, 12, 18), (Rule::Dotted, 19, 22), (Rule::Dashed, 23, 27), (Rule::Single, 33, 36),]);
		assert_eq!(spans(&strikes), [(Rule::Strike, 28, 32)]);
		let red = palette::readable([255, 0, 0], [0; 3], settings.min_contrast());
		let colors: Vec<_> = unders.iter().map(|s| s.color).collect();
		assert_eq!(colors[..5], [[200; 3]; 5]);
		assert_eq!(colors[5], red);
		assert_eq!(strikes[0].color, [200; 3]);
		let strip = strip_cell(row, 6, term.colors(), &settings, &mut readable);
		assert_eq!(strip.rules.under.map(|(rule, _)| rule), Some(Rule::Curly));
	}

	// Two close greys, where text gets lifted off its background and a separator has to match the block before it.
	// Test ID: dgzft
	#[test]
	fn a_powerline_separator_keeps_its_color_and_text_is_lifted() {
		let settings = config::Settings::default();
		let mut readable = palette::Readable::default();
		let (fg, behind) = ([88; 3], [68; 3]);
		assert_ne!(ink_color('a', fg, behind, &settings, &mut readable), fg);
		assert_ne!(ink_color('\u{2588}', fg, behind, &settings, &mut readable), fg);
		assert_eq!(ink_color('\u{e0b0}', fg, behind, &settings, &mut readable), fg);
	}

	// SGR 21 is a double underline, as in ECMA-48 and xterm, and bold stays on.
	// Test ID: detxz
	#[test]
	fn sgr_21_double_underlines_and_keeps_bold() {
		let term = term_fed(8, 1, 0, "\x1b[1;21mtwo\x1b[24mone");
		let settings = config::Settings::default();
		let mut readable = palette::Readable::default();
		let row = &term.grid()[Line(0)];
		let mut unders = Vec::new();
		for column in 0..6 {
			let cell = &row[Column(column)];
			assert!(cell.flags.contains(Flags::BOLD), "column {column}");
			let rules = cell_rules(cell, [200; 3], [0; 3], term.colors(), &settings, &mut readable);
			unders.push(rules.under.map(|(rule, _)| rule));
		}
		let double = Some(Rule::Double);
		assert_eq!(unders, [double, double, double, None, None, None]);
	}

	// Every rule stays inside its own cell at any font size, so none draws into
	// the row under it, and the underline sits where the link one does. A rule
	// crossing the slide's clip is left out, not squashed.
	// Test ID: desqz
	#[test]
	fn the_rules_stay_inside_their_cells() {
		use crate::gfx::QuadMode;
		let all = [Rule::Single, Rule::Double, Rule::Curly, Rule::Dotted, Rule::Dashed, Rule::Strike];
		for height in 6..=64u8 {
			let cell_h = f32::from(height);
			let cell_w = (cell_h * 0.5).round();
			let (thick, drop) = underline_metrics(cell_h);
			for rule in all {
				let span = RuleSpan { rule, color: [1, 2, 3], row: 3, y: 100.0, first: 2, end: 5 };
				let mut out = Vec::new();
				span_quads(&span, 10.0, (cell_w, cell_h), None, &mut out);
				assert_eq!(out.len(), if rule == Rule::Double { 2 } else { 1 }, "{rule:?}");
				for quad in &out {
					assert_eq!(quad.pos[0], 10.0 + 2.0 * cell_w);
					assert_eq!(quad.size[0], 3.0 * cell_w);
					assert!(quad.pos[1] >= 100.0 && quad.pos[1] + quad.size[1] <= 100.0 + cell_h, "{rule:?} at {cell_h}: {quad:?}");
				}
				let mode = match rule {
					Rule::Single | Rule::Double | Rule::Strike => QuadMode::Solid,
					Rule::Curly => QuadMode::Curl,
					Rule::Dotted | Rule::Dashed => QuadMode::Dashes,
				};
				assert!(out.iter().all(|quad| quad.mode() == mode), "{rule:?}");
				match rule {
					Rule::Single | Rule::Dotted | Rule::Dashed => {
						assert_eq!(out[0].pos[1], 100.0 + drop);
						assert_eq!(out[0].size[1], thick);
					}
					Rule::Double => assert!(out[1].pos[1] - out[0].pos[1] >= 2.0 * thick),
					Rule::Curly => assert_eq!(out[0].size[1], 4.0 * thick),
					Rule::Strike => assert!(out[0].pos[1] + thick <= 100.0 + drop),
				}
				let mut clipped = Vec::new();
				let (clip_t, clip_b) = (100.0, 100.0 + drop);
				span_quads(&span, 10.0, (cell_w, cell_h), Some((clip_t, clip_b)), &mut clipped);
				assert!(clipped.iter().all(|quad| quad.pos[1] >= clip_t && quad.pos[1] + quad.size[1] <= clip_b), "{rule:?} at {cell_h}: {clipped:?}");
				if rule == Rule::Single {
					assert!(clipped.is_empty());
				}
			}
		}
	}

	// A pane exactly N cells wide and tall shows N of each. At a cell of 9.6,
	// a 144 px wide pane gave its program 14 columns.
	// Test ID: dfe3r
	#[test]
	#[cfg_attr(miri, ignore = "too slow under Miri")]
	fn a_pane_of_whole_cells_shows_every_cell() {
		use super::content_dims;
		let mut ctx = crate::text::TextCtx::new_cpu(1.0);
		ctx.margin = 4.0;
		for (cell_w, cell_h) in [(9.6, 19.2), (10.65, 21.3), (8.4, 16.8)] {
			ctx.cell_w = cell_w;
			ctx.cell_h = cell_h;
			for n in 1..300 {
				let rect = Rect { x: 0.0, y: 0.0, w: n as f32 * cell_w + 8.0, h: n as f32 * cell_h + 8.0 };
				let (_, _, cols, lines) = content_dims(rect, &ctx);
				assert_eq!((cols, lines), (n, n), "{cell_w}x{cell_h}");
			}
		}
	}
}
