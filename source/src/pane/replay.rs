// SPDX-License-Identifier: GPL-2.0-or-later
// Copyright © 2026 Jim Collier [ID: 2უNაɘ«҂թȹɤξπ๙¿ձϖ]

//! The scroll half of `Pane::build`, frame by frame over fed bytes, with no
//! window: the output ease, the engine's scroll record, the row-print
//! detector, and the rows a slide holds still or hands its strip, each through
//! the helpers build calls, in build's order. A change to that order in build
//! needs the same change here.
//!
//! The tests pin the prompt-slide class (2026101415085143 and the items it
//! names) on bytes ble.sh and bash wrote, with the prompt text made up.
//! `replay_a_recorded_session` runs a `script --log-out/--log-timing`
//! recording through it, one frame per read.

use alacritty_terminal::event::{Event, EventListener};
use alacritty_terminal::grid::Dimensions;
use alacritty_terminal::index::{Column, Line};
use alacritty_terminal::term::{Config as TermConfig, Term, TermMode};
use alacritty_terminal::vte::ansi::Processor;

use super::{DepthSampler, Moved, OffStrip, Output, REDRAW_WAIT, Reflow, SLIDE_DOWN_INTO_ROOM, StepRows, StripCell, WIPE_MAX_SLIDE, blank_went_up, ease_output, end_slide, fingerprint_frame, fnv_row, ledger_makes_room, ledger_step, region_wiped, repaint_shift, row_print, screen_print, shift_makes_room, skel_rows, slide_is_visible, snapshot_rows, strip_rows, take_rows, what_moved};
use crate::scroll::Scroll;
use crate::{config, palette};

struct Quiet;
impl EventListener for Quiet {
	fn send_event(&self, _: Event) {}
}

// What happened in one frame.
#[derive(Debug, Clone, Copy, Default)]
struct Frame {
	// the signed step a region slide took this frame, 0 for none
	slid: i32,
	// lines the output ease took on
	advanced: usize,
	alt: bool,
}

struct Replay {
	term: Term<Quiet>,
	parser: Processor,
	scroll: Scroll,
	depth: DepthSampler,
	last_rows: Vec<u64>,
	last_cells: Vec<Vec<StripCell>>,
	last_skel: Vec<u64>,
	reflowed: Option<Reflow>,
	now: std::time::Instant,
	last_alt: bool,
	// rows the slide holds still at the top and at the bottom
	held: (usize, usize),
	strip: OffStrip,
	cols: usize,
	lines: usize,
	slides: Vec<(usize, i32)>,
	frames: usize,
}

/// Frames over fed bytes, with the slides they saw thrown away, for a run that
/// wants only the frames (`heap_growth.rs`).
pub(crate) fn frames(cols: usize, lines: usize, scrollback: usize) -> impl FnMut(&str) {
	let mut replay = Replay::new(cols, lines, scrollback);
	move |bytes| {
		replay.frame(bytes);
		replay.slides.clear();
	}
}

impl Replay {
	fn new(cols: usize, lines: usize, scrollback: usize) -> Self {
		let dims = crate::term::TermDimensions { columns: cols, screen_lines: lines };
		let cfg = TermConfig { scrolling_history: scrollback, ..Default::default() };
		let mut term = Term::new(cfg, &dims, Quiet);
		term.set_scroll_ledger_rows(crate::scroll::SLIDE_ROWS);
		Self { term, parser: Processor::new(), scroll: Scroll::new(), depth: DepthSampler::default(), last_rows: Vec::new(), last_cells: Vec::new(), last_skel: Vec::new(), reflowed: None, now: std::time::Instant::now(), last_alt: false, held: (0, 0), strip: OffStrip::new(glyphon::Buffer::new_empty(glyphon::Metrics::new(16.0, 20.0))), cols, lines, slides: Vec::new(), frames: 0 }
	}

	// Bytes in with no frame drawn, as when a read comes in mid-build.
	fn feed(&mut self, bytes: &[u8]) {
		self.parser.advance(&mut self.term, bytes);
	}

	// Bytes in, then one frame. Every frame here has new content, so each one
	// takes a snapshot, the way a forced build does.
	fn frame(&mut self, bytes: &str) -> Frame {
		self.feed(bytes.as_bytes());
		self.build()
	}

	fn build(&mut self) -> Frame {
		let settings = config::settings();
		let (cols, lines) = (self.cols, self.lines);
		let alt = self.term.mode().contains(TermMode::ALT_SCREEN);
		let cut = alt != self.last_alt;
		self.last_alt = alt;
		let gesture_active = self.scroll.app_offset() != 0.0;
		let history = self.term.grid().history_size();
		let grew = self.depth.take(history);
		let cleared = self.depth.take_cleared();
		self.scroll.set_max(history as f32);
		let (region, scrolled, pushed, since_clear) = {
			let ledger = self.term.scroll_ledger();
			let clamp = |line: Line| (line.0.max(0) as usize).min(lines);
			let r = ledger.region();
			(clamp(r.start)..clamp(r.end), ledger.lines(), ledger.pushed(), ledger.since_clear())
		};
		if cut {
			end_slide(&mut self.scroll, &mut self.strip);
		}
		let blank = fnv_row(std::iter::repeat_n(' ', cols));
		let output = Output { grew, pushed, since_clear, was_blank: self.last_rows.iter().all(|&row| row == blank) };
		let term = &self.term;
		let (last_rows, last_skel) = (&self.last_rows, &self.last_skel);
		let (follow, advanced, _) = ease_output(&mut self.scroll, alt, cut, output, lines, |k| repaint_shift(term.grid(), last_rows, last_skel, k, cols, blank).filter(|_| !cleared), |k| blank_went_up(term.grid(), k, cols, blank));
		let whole = region == (0..lines);
		let step = ledger_step(alt, follow, advanced, whole, scrolled);
		let kept = step.map(|_| strip_rows(self.term.scroll_ledger().rows(), cols, self.term.colors(), &settings, &mut palette::Readable::default()));
		let wiped = self.scroll.app_offset().abs() < WIPE_MAX_SLIDE && step.is_some_and(|step| region_wiped(step, &region, |i| row_print(&self.term.grid()[Line(i as i32)], cols) != blank));
		if wiped {
			end_slide(&mut self.scroll, &mut self.strip);
		}
		let step = step.filter(|&step| {
			let kept = kept.as_deref().unwrap_or_default();
			let room = !SLIDE_DOWN_INTO_ROOM && ledger_makes_room(step, &region, lines, &self.last_cells, kept);
			let arrived = |from: usize, to: usize| self.last_rows.len() == lines && row_print(&self.term.grid()[Line(to as i32)], cols) == self.last_rows[from];
			let unknown = !alt && self.last_cells.len() != lines;
			!unknown && !wiped && slide_is_visible(step, &region, &self.last_cells, kept, arrived) && !room
		});
		let mut cells = Vec::new();
		let rows = snapshot_rows(self.term.grid(), lines, cols, Some((self.term.colors(), &settings, &mut cells, &mut palette::Readable::default())));
		let moved = what_moved(&mut self.reflowed, &rows, self.now, step, fingerprint_frame(alt, follow, grew, scrolled));
		let mut slid = 0;
		let mut in_flight = gesture_active;
		if !cut {
			let step_rows = StepRows { cur: &rows, last: &self.last_rows, cells: &cells, was: &self.last_cells };
			if let Moved::Recorded(step) = moved {
				slid = step;
				in_flight = true;
				let edges = (region.start, region.end);
				let fresh = !gesture_active || self.strip.region != edges;
				let chunk = match step_rows.hold_recorded(&mut self.held, &region, step, fresh, gesture_active, blank) {
					None => kept.unwrap_or_default(),
					Some(range) => take_rows(&mut self.last_cells, &cells, range, step, self.held),
				};
				if !chunk.is_empty() {
					self.strip.push_step(step.signum() as i8, edges, chunk);
				}
				self.scroll.app_scroll(step as f32, self.strip.len() as f32, region.len() as f32);
			} else if let Moved::Unrecorded = moved {
				let shift = step_rows.shift(gesture_active.then_some(self.strip.region));
				if shift != 0 && (SLIDE_DOWN_INTO_ROOM || !shift_makes_room(&rows, &self.last_rows, shift, blank)) {
					slid = shift;
					let (edges, range) = step_rows.hold_inferred(&mut self.held, gesture_active.then_some(self.strip.region), shift);
					let chunk = take_rows(&mut self.last_cells, &cells, range, shift, self.held);
					if !chunk.is_empty() {
						self.strip.push_step(shift.signum() as i8, edges, chunk);
					}
					self.scroll.app_scroll(shift as f32, self.strip.len() as f32, lines as f32);
				} else if shift == 0 && gesture_active {
					let range = step_rows.hold_still(&mut self.held, self.strip.region, self.strip.dir, self.scroll.app_offset());
					let chunk = take_rows(&mut self.last_cells, &cells, range, 0, self.held);
					if !chunk.is_empty() {
						self.strip.push_step(self.strip.dir, self.strip.region, chunk);
					}
				}
			}
		}
		if !cut && !wiped && in_flight {
			self.term.scroll_ledger_mut().drain();
		} else {
			self.term.scroll_ledger_mut().clear();
		}
		assert!(self.scroll.app_offset().abs() <= self.strip.len() as f32, "a slide of {} over a strip of {}", self.scroll.app_offset(), self.strip.len());
		if slid != 0 && !alt {
			self.slides.push((self.frames, slid));
		}
		self.last_rows = rows;
		self.last_cells = cells;
		skel_rows(self.term.grid(), lines, cols, &mut self.last_skel);
		self.scroll.advance(1.0 / 60.0);
		self.now += std::time::Duration::from_micros(16_667);
		self.frames += 1;
		Frame { slid, advanced, alt }
	}

	// What `PaneManager::relayout` does to a pane: a new size, an empty strip, the depth re-baselined, and no snapshot until the next build takes one.
	fn relayout(&mut self, cols: usize, lines: usize) {
		let dims = crate::term::TermDimensions { columns: cols, screen_lines: lines };
		self.term.resize(dims);
		if (self.cols, self.lines) != (cols, lines) {
			self.reflowed = Some(Reflow::new(screen_print(self.term.grid(), lines, cols), self.now));
		}
		(self.cols, self.lines) = (cols, lines);
		end_slide(&mut self.scroll, &mut self.strip);
		self.depth.rebaseline(self.term.grid().history_size());
		self.last_cells.clear();
		self.last_skel.clear();
	}

	// Time passes with nothing written, enough for a program to have drawn for a new size.
	fn wait_for_redraw(&mut self) {
		self.now += REDRAW_WAIT;
	}

	// The screen as it's drawn, with the slide's offset taken to a whole row. A row of the gap the strip can't fill is None.
	fn drawn(&self) -> Vec<Option<String>> {
		let text = |row: &Vec<StripCell>| row.iter().map(|cell| cell.c).collect::<String>().trim_end().to_string();
		let off = self.scroll.app_offset().round() as isize;
		let sliding = self.held.0..self.lines - self.held.1;
		let show = |y: usize| {
			if off == 0 || !sliding.contains(&y) {
				return self.last_cells.get(y).map(text);
			}
			let from = y as isize - off;
			if from >= sliding.start as isize && from < sliding.end as isize {
				return self.last_cells.get(from as usize).map(text);
			}
			let at = if off > 0 { self.strip.len() as isize + from - sliding.start as isize } else { from - sliding.end as isize };
			usize::try_from(at).ok().and_then(|at| self.strip.rows.get(at)).map(text)
		};
		(0..self.lines).map(show).collect()
	}

	// Frames until both eases are at rest.
	fn settle(&mut self) {
		for _ in 0..240 {
			if !self.scroll.animating() && self.scroll.app_offset() == 0.0 {
				return;
			}
			self.scroll.advance(1.0 / 60.0);
		}
	}

	fn row(&self, line: i32) -> String {
		let grid = self.term.grid();
		(0..grid.columns()).map(|c| grid[Line(line)][Column(c)].c).collect::<String>().trim_end().to_string()
	}

	fn cursor_line(&self) -> usize {
		self.term.grid().cursor.point.line.0.max(0) as usize
	}
}

// The x9ps1-git prompt in a git repo, as ble.sh draws it, on 2 rows.
const TOP: &str = "\x1b[0;36m12:00:00\x1b(B\x1b[m user@host:~/repo [ main ]";
const BOTTOM: &str = "-> $ ";

// Enter: ble.sh rewrites the command line from the prompt's first row, then
// moves off it.
fn accept(cmd: &str) -> String {
	format!("\x1b[1A\r{TOP}\r\r\r\n{BOTTOM}{cmd}\r\n\x1b[?2004l")
}

// What ble.sh writes once a command is done: the end-of-output mark, put up
// and wiped, then room for the prompt made with insert- and delete-line on the
// rows under the cursor, then the prompt.
fn prompt_after(cols: usize) -> String {
	format!("\x1b7[ble: EOF]\x1b8\x1b[{}C  \r\x1b[K\x1b[?2004h\r\n\x1b[1L\x1b[2K\x1b[1A\x1b[2K\x1b[2M\x1b[2L\x1b[2K{TOP}\r\r\r\n{BOTTOM}", cols - 2)
}

// ble.sh's redraw of a prompt already on screen, after a resize or a program
// that drew its own screen: up to its first row, erase down, then the same
// insert- and delete-line steps.
const REDRAW: &str = "\x1b[1A\r\r\x1b[J\r\n\x1b[1A\x1b[2L\x1b[2K\x1b[2K\x1b[2M\x1b[2L\x1b[2K";

fn redraw() -> String {
	format!("{REDRAW}{TOP}\r\r\r\n{BOTTOM}")
}

fn lines_of(n: usize, tag: &str) -> String {
	use std::fmt::Write as _;
	(1..=n).fold(String::new(), |mut out, i| {
		let _ = write!(out, "{tag} {i}\r\n");
		out
	})
}

// One command the way the 2 reads usually fall: Enter and the output in one
// frame, ble.sh's prompt in the next.
fn run(r: &mut Replay, cmd: &str, out: &str) -> (Frame, Frame) {
	let first = r.frame(&format!("{}{out}", accept(cmd)));
	let cols = r.cols;
	let second = r.frame(&prompt_after(cols));
	(first, second)
}

// Test ID: ddynt
#[test]
#[cfg_attr(miri, ignore = "too slow under Miri")]
fn a_prompt_coming_back_under_blesh_pops_in() {
	let _g = config::test_store_lock();
	config::update(config::Settings::default());
	let (cols, lines) = (60usize, 30usize);
	for scrollback in [10_000usize, 30] {
		let mut r = Replay::new(cols, lines, scrollback);
		r.frame(&format!("{TOP}\r\r\r\n{BOTTOM}"));
		// a half-empty screen: the prompt is drawn in place
		for (cmd, n) in [("echo hi", 1), ("seq 3", 3), ("ls", 5), ("echo hi", 1)] {
			let (_, prompt) = run(&mut r, cmd, &lines_of(n, "out"));
			assert_eq!(prompt.advanced, 0, "{cmd}: nothing went up yet");
			r.settle();
		}
		assert!(r.cursor_line() < lines - 2, "still half empty");
		assert!(r.slides.is_empty(), "sb {scrollback}: slid {:?}", r.slides);
		// a full screen: the prompt comes up from the bottom with the output,
		// and never slides out of the rows above it
		run(&mut r, "seq 40", &lines_of(40, "row"));
		r.settle();
		for (cmd, n) in [("echo hi", 1), ("seq 3", 3), ("printf x", 0), ("ls", 5)] {
			let out = if n == 0 { "x".to_string() } else { lines_of(n, "out") };
			let (_, prompt) = run(&mut r, cmd, &out);
			assert!(prompt.advanced > 0 && r.scroll.chasing_output(), "sb {scrollback}, {cmd}: the prompt eases up from the bottom");
			r.settle();
		}
		assert_eq!(r.row(lines as i32 - 1), BOTTOM.trim_end());
		assert!(r.slides.is_empty(), "sb {scrollback}: slid {:?}", r.slides);
	}
}

// Test ID: ddynv
#[test]
#[cfg_attr(miri, ignore = "too slow under Miri")]
fn blesh_redrawing_its_prompt_pops_in() {
	let _g = config::test_store_lock();
	config::update(config::Settings::default());
	let (cols, lines) = (60usize, 20usize);
	// half empty, the prompt 2 rows and one row above the bottom, and full,
	// each redrawn in place and after a program that drew on the alt screen.
	// One row above the bottom is the case 2026101415085143 found: the old
	// prompt is erased before the rows move, and the row under it isn't room.
	for filled in [3usize, lines - 4, lines - 3, lines + 10] {
		let mut r = Replay::new(cols, lines, 10_000);
		r.frame(&format!("{}{TOP}\r\r\r\n{BOTTOM}", lines_of(filled, "row")));
		r.settle();
		r.frame(&redraw());
		r.settle();
		r.frame(&format!("{}\x1b[?1049h\x1b[H\x1b[2J  GNU nano", accept("nano")));
		r.frame("\x1b[?1049l\r");
		r.frame(&prompt_after(cols));
		r.settle();
		r.frame(&redraw());
		r.settle();
		assert!(r.slides.is_empty(), "{filled} rows: slid {:?}", r.slides);
		// the command line grew a row and shrank back, with insert- and
		// delete-line under it
		r.frame("\r\r\n\x1b[1L\x1b[2K\x1b[1A\x1b[5Ca long command that wraps onto the next row of the screen ok\x1b[K");
		r.frame("\x1b[1B\r\x1b[2K\x1b[1M\x1b[1A\x1b[5Cls\x1b[K");
		r.settle();
		assert!(r.slides.is_empty(), "{filled} rows, editing: slid {:?}", r.slides);
	}
}

// Test ID: ddynw
#[test]
#[cfg_attr(miri, ignore = "too slow under Miri")]
fn a_listing_repeated_under_a_plain_prompt_pops_in() {
	let _g = config::test_store_lock();
	config::update(config::Settings::default());
	let (cols, lines) = (40usize, 24usize);
	let mut r = Replay::new(cols, lines, 10_000);
	let listing = lines_of(4, "file");
	r.frame("$ ");
	for _ in 0..3 {
		r.frame("ls\r\n");
		r.frame(&listing);
		r.frame("$ ");
		r.settle();
	}
	assert!(r.slides.is_empty(), "slid {:?}", r.slides);
}

// Test ID: ddynx
#[test]
#[cfg_attr(miri, ignore = "too slow under Miri")]
fn a_table_redraw_snaps_and_a_prompt_still_eases() {
	let _g = config::test_store_lock();
	config::update(config::Settings::default());
	let (cols, lines) = (40usize, 10usize);
	for scrollback in [1000usize, 50] {
		let mut r = Replay::new(cols, lines, scrollback);
		r.frame(&lines_of(60, "fill"));
		r.settle();
		// flatpak's table taller than the screen, redrawn: a repaint
		let tick = |t: usize| {
			let row = |i: usize| {
				let mark = if i < t { 'x' } else { ' ' };
				format!("{:>2}. [{mark}] org.silk.App{i:02}  stable  u", i + 1)
			};
			let mut s = String::from("\x1b[1;1H\x1b[0J");
			s.extend((0..23).map(row));
			for i in 23..30 {
				s.push_str("\r\n");
				s.push_str(&row(i));
			}
			s + &format!("\r\n\r\nUpdating {}/30", t + 1)
		};
		r.frame(&tick(0));
		r.settle();
		let f = r.frame(&tick(1));
		assert!(f.advanced >= lines, "sb {scrollback}: {}", f.advanced);
		assert!(!r.scroll.animating(), "sb {scrollback}: the redraw eased");
		// and the shell's prompt after it still eases
		r.frame("\r\n");
		r.settle();
		let f = r.frame("done\r\n$ ");
		assert!(f.advanced > 0 && r.scroll.chasing_output(), "sb {scrollback}");
		assert!(r.slides.is_empty(), "sb {scrollback}: slid {:?}", r.slides);
	}
}

// Test ID: ddyny
#[test]
#[cfg_attr(miri, ignore = "too slow under Miri")]
fn a_burst_still_easing_is_at_rest_on_the_alt_screen() {
	let _g = config::test_store_lock();
	config::update(config::Settings::default());
	let (cols, lines) = (40usize, 20usize);
	let mut r = Replay::new(cols, lines, 10_000);
	r.frame(&lines_of(400, "burst"));
	r.frame(&lines_of(50, "more"));
	assert!(r.scroll.animating(), "nothing was easing, so nothing was tested");
	// git commit opening nano mid-ease
	let f = r.frame("\x1b[?1049h\x1b[H\x1b[2J  GNU nano");
	assert!(f.alt);
	for _ in 0..5 {
		assert_eq!((r.scroll.desired_offset(), r.scroll.frac()), (0, 0.0), "the view moved on the alt screen");
		r.frame("\x1b[2;1Htyping");
	}
}

// Test ID: ddypr
#[test]
#[cfg_attr(miri, ignore = "too slow under Miri")]
fn a_prompt_drawn_across_two_reads_pops_in() {
	// A read can end anywhere in what ble.sh writes, and a frame can fall in
	// between, so every split of the prompt and of its redraw is tried, with the
	// prompt at each row from half-empty to full.
	let _g = config::test_store_lock();
	config::update(config::Settings::default());
	let (cols, lines) = (60usize, 12usize);
	for (what, bytes) in [("prompt", prompt_after(cols)), ("redraw", redraw())] {
		for filled in 2..lines + 3 {
			for cut in 1..bytes.len() {
				let mut r = Replay::new(cols, lines, 1000);
				r.frame(&format!("{}{TOP}\r\r\r\n{BOTTOM}", lines_of(filled, "row")));
				r.settle();
				if what == "prompt" {
					r.frame(&format!("{}out\r\n", accept("ls")));
				}
				r.feed(&bytes.as_bytes()[..cut]);
				r.build();
				r.feed(&bytes.as_bytes()[cut..]);
				r.build();
				assert!(r.slides.is_empty(), "{what}, {filled} rows, split at {cut} {:?}: slid {:?}", String::from_utf8_lossy(&bytes.as_bytes()[..cut]), r.slides);
			}
		}
	}
}

// Test ID: ddyps
#[test]
#[cfg_attr(miri, ignore = "too slow under Miri")]
fn a_prompt_redrawn_right_after_a_resize_pops_in() {
	// The minimap column coming back as a program exits is a relayout, which
	// drops the snapshot a slide is judged against. ble.sh redraws its prompt
	// for the new width; if the frame after the relayout lost the term lock to
	// the reader, the redraw arrives with nothing to compare.
	let _g = config::test_store_lock();
	config::update(config::Settings::default());
	let lines = 12usize;
	for filled in 2..lines + 3 {
		let mut r = Replay::new(70, lines, 1000);
		r.frame(&format!("{}{TOP}\r\r\r\n{BOTTOM}", lines_of(filled, "row")));
		r.settle();
		r.relayout(60, lines);
		r.frame(&redraw());
		r.settle();
		assert!(r.slides.is_empty(), "{filled} rows: slid {:?}", r.slides);
	}
}

// tmux on the outer terminal, as tmux 3.6b writes it with its status line on:
// the alt screen, the status line on the last row, and the pane above it as
// the scroll region. `pane` is the pane's height, a row less than the screen.
fn tmux_open(lines: usize) -> String {
	let pane = lines - 1;
	format!("\x1b[?1049h\x1b[H\x1b[2J\x1b[1;{lines}r\x1b[{lines};1H\x1b[30m\x1b[42m[0] 0:bash*\x1b(B\x1b[m\x1b[1;{pane}r\x1b[1;{lines}r\x1b[1;1H")
}

// A burst the way tmux passes it on: the pane scrolled away whole, then drawn.
fn tmux_burst(lines: usize, from: usize) -> String {
	let pane = lines - 1;
	let rows = (from..from + pane).map(|i| format!("{i}\x1b[K")).collect::<Vec<_>>().join("\r\n");
	format!("\x1b[1;{pane}r\x1b[1;1H\x1b[{pane}S{rows}\x1b[1;{lines}r\x1b[{pane};1H")
}

// Enter on the pane's last row: tmux scrolls the pane a line and writes the
// command line again on the row above.
fn tmux_enter(lines: usize, cmd: &str) -> String {
	let pane = lines - 1;
	format!("\x1b[1;{pane}r\x1b[{pane};1H\n\x1b[{};3H{cmd}\r\n\x1b[K\x1b[1;{lines}r\x1b[{pane};1H", pane - 1)
}

// What tmux sends for a clear inside the pane, by how the shell clears and
// what it draws next. tmux never passes the clear on. It scrolls away the
// rows under the prompt's first line, which the status line keeps it from
// erasing to the bottom, and erases that line.
fn tmux_clear(lines: usize, how: &str) -> String {
	let pane = lines - 1;
	let wipe = format!("\x1b[1;{pane}r\x1b[1;1H\x1b[2;{pane}r\x1b[{}S\x1b[1;1H\x1b[K", pane - 1);
	let ble = format!("\x1b[1;1H\x1b[2M\x1b[1;1H\x1b[2L\x1b[1;1H{TOP}\r\n{BOTTOM}");
	match how {
		"clear" => format!("{wipe}\x1b[1;{lines}r\x1b[1;1H$ "),
		"ctrl-l" => format!("{wipe}$ \x1b[1;{lines}r\x1b[1;3H"),
		"ble clear" => format!("{wipe}\x1b[1;{lines}r\x1b[1;1H\x1b[K\x1b[1;{pane}r\x1b[2;1H\x1b[1L{ble}\x1b[1;{lines}r\x1b[2;6H"),
		"ble ctrl-l" => format!("{wipe}\x1b[1;{pane}r{ble}\x1b[1;{lines}r\x1b[2;6H"),
		// a reset makes tmux scroll the whole pane away and redraw every row
		"reset" => format!("\x1b[1;{pane}r\x1b[{pane}S\x1b[1;1H\x1b[1;{lines}r\x1b[1;1H$ {}\x1b[K\x1b[1;3H", "\x1b[K\r\n".repeat(pane - 1)),
		_ => unreachable!("{how}"),
	}
}

// Test ID: de18w
#[test]
#[cfg_attr(miri, ignore = "too slow under Miri")]
fn a_clear_inside_tmux_shows_at_once() {
	// 2026101611321631. tmux keeps the outer terminal on the alt screen and
	// redraws its pane itself, so the clear arrives as a region scrolled away
	// whole. The shell's next draw can fall in the same frame or the next. The
	// Enter that ran the clear is usually still sliding when it comes.
	let _g = config::test_store_lock();
	config::update(config::Settings::default());
	let (cols, lines) = (100usize, 30usize);
	for how in ["clear", "ctrl-l", "ble clear", "ble ctrl-l", "reset"] {
		let bytes = tmux_clear(lines, how);
		for rested in [false, true] {
			for cut in std::iter::once(bytes.len()).chain(1..bytes.len()) {
				let mut r = Replay::new(cols, lines, 10_000);
				r.frame(&tmux_open(lines));
				r.frame(&tmux_burst(lines, 1));
				r.frame(&tmux_burst(lines, 30));
				r.settle();
				if !how.ends_with("ctrl-l") {
					r.frame(&tmux_enter(lines, how));
					if rested {
						r.settle();
					} else {
						assert!(r.scroll.app_offset() != 0.0, "the Enter slides");
					}
				}
				// the Enter's own slide may run out, never grow
				let left = r.scroll.app_offset();
				r.feed(&bytes.as_bytes()[..cut]);
				let first = r.build();
				let moved = r.scroll.app_offset();
				r.feed(&bytes.as_bytes()[cut..]);
				let second = r.build();
				assert!(first.alt, "tmux keeps the alt screen");
				assert!((first.slid, second.slid) == (0, 0) && moved <= left && r.scroll.app_offset() <= left, "{how}, rested {rested}, split at {cut} {:?}: slid {} then {}", String::from_utf8_lossy(&bytes.as_bytes()[..cut]), first.slid, second.slid);
			}
		}
	}
}

// Test ID: de18x
#[test]
#[cfg_attr(miri, ignore = "too slow under Miri")]
fn output_inside_tmux_still_slides() {
	// What had to keep working after 2026101611321631: a burst scrolls the
	// pane away whole too, and a line at a time scrolls it by one.
	let _g = config::test_store_lock();
	config::update(config::Settings::default());
	let (cols, lines) = (100usize, 30usize);
	let pane = lines - 1;
	let mut r = Replay::new(cols, lines, 10_000);
	r.frame(&tmux_open(lines));
	r.frame(&tmux_burst(lines, 1));
	r.settle();
	let f = r.frame(&tmux_burst(lines, 30));
	assert_eq!(f.slid, pane as i32, "a burst slides");
	assert!(r.scroll.app_offset() != 0.0);
	r.settle();
	let f = r.frame(&tmux_enter(lines, "ls"));
	assert_eq!(f.slid, 1, "Enter slides a line");
	r.settle();
	// a frame that falls part way through drawing a burst still slides
	let burst = tmux_burst(lines, 60);
	let half = burst.find("75").expect("row 75");
	r.feed(&burst.as_bytes()[..half]);
	let f = r.build();
	assert_eq!(f.slid, pane as i32, "half drawn");
	r.feed(&burst.as_bytes()[half..]);
	r.build();
	assert!(r.scroll.app_offset() != 0.0);
	// a flood, with each frame falling just after a burst's scroll, while the
	// last one is still easing
	let mut next = 90;
	for _ in 0..6 {
		let burst = tmux_burst(lines, next);
		let early = burst.find(&format!("{}\x1b", next + 2)).expect("third row");
		r.feed(&burst.as_bytes()[..early]);
		let f = r.build();
		assert_eq!(f.slid, pane as i32, "flood from {next}");
		r.feed(&burst.as_bytes()[early..]);
		next += pane;
	}
}

fn chunks(dir: &str) -> Vec<Vec<u8>> {
	let data = std::fs::read(format!("{dir}/out.bin")).expect("out.bin");
	let timing = std::fs::read_to_string(format!("{dir}/timing.txt")).expect("timing.txt");
	let mut pos = data.iter().position(|&b| b == b'\n').map_or(0, |i| i + 1);
	let mut out = Vec::new();
	for line in timing.lines() {
		let mut it = line.split_whitespace();
		let (Some(_), Some(n), None) = (it.next(), it.next(), it.next()) else {
			continue;
		};
		let n: usize = n.parse().unwrap_or(0);
		let end = (pos + n).min(data.len());
		out.push(data[pos..end].to_vec());
		pos = end;
	}
	out
}

// SILK_REPLAY=<dir with out.bin and timing.txt>, SILK_REPLAY_SIZE=120x42 (the
// size the session ran at), SILK_REPLAY_SB (scrollback), SILK_REPLAY_EVERY=n
// (a frame per n reads). Prints each frame that slid on the normal screen.
// Test ID: ddynz
#[test]
#[ignore = "needs a recording"]
fn replay_a_recorded_session() {
	let Ok(dir) = std::env::var("SILK_REPLAY") else {
		return;
	};
	let env = |name: &str, default: usize| std::env::var(name).ok().and_then(|s| s.parse().ok()).unwrap_or(default);
	let size = std::env::var("SILK_REPLAY_SIZE").unwrap_or_else(|_| "120x42".into());
	let (cols, lines) = size.split_once('x').expect("WxH");
	let (cols, lines): (usize, usize) = (cols.parse().unwrap(), lines.parse().unwrap());
	let every = env("SILK_REPLAY_EVERY", 1).max(1);
	let _g = config::test_store_lock();
	config::update(config::Settings::default());
	let mut r = Replay::new(cols, lines, env("SILK_REPLAY_SB", 10_000));
	let reads = chunks(&dir);
	for (i, read) in reads.iter().enumerate() {
		r.feed(read);
		if i % every != 0 {
			continue;
		}
		let f = r.build();
		if f.slid != 0 && !f.alt {
			println!("read {i}: slid {} adv {}", f.slid, f.advanced);
			println!("   bytes {:?}", String::from_utf8_lossy(read));
			let at = r.cursor_line();
			for l in at.saturating_sub(4)..(at + 3).min(lines) {
				println!("   {l:3} {}", r.row(l as i32));
			}
		}
	}
	println!("normal-screen slides: {}", r.slides.len());
}

// How muffer's transcript moves when the wheel turns.
#[derive(Clone, Copy, Debug, PartialEq)]
enum Paint {
	// a region scroll, then the rows it brought in
	Region,
	// every row written again
	Whole,
	// the first notch one way and the rest the other
	RegionThenWhole,
	WholeThenRegion,
}

// What the transcript's lines are made of.
#[derive(Clone, Copy, Debug)]
enum Text {
	Plain,
	// Chinese, 2 columns to a character
	Wide,
	// A counter on every third line and a scrollbar. The counters start up on the fifth notch, and too few lines move whole from there.
	Ticking,
}

// One wheel gesture over a transcript with a pill over its last rows.
#[derive(Clone, Debug)]
struct Wheel {
	// lines per notch, negative for back
	notches: Vec<i32>,
	paint: Paint,
	// The pill was up before the first notch. It goes away on the last one, as muffer drops it at the bottom.
	up: bool,
	// the notch the pill first shows on, and whether in a write of its own
	from: usize,
	apart: bool,
	// rows the pill takes
	tall: usize,
	// Every fourth transcript line is blank. A step of 4 would leave a blank edge row reading the same, and that can't be told from a band.
	blanks: bool,
	// frames drawn between notches
	frames: usize,
	text: Text,
	// both rows of a 2-row pill say the same
	alike: bool,
	// a notch the window changes size right before, and its rows from then on
	resize: Option<(usize, usize)>,
}

const PILL: &str = "Jump to bottom";

// Plays one gesture and returns what went wrong in any frame: a pill that's missing, repeated or off its row, and rows of the sliding text that aren't the next line of the transcript.
fn play(w: &Wheel) -> (Vec<String>, Vec<String>) {
	use std::fmt::Write as _;
	let (cols, top, foot) = (80usize, 2usize, 6usize);
	let mut lines = 34usize;
	// a line as it's drawn, where a wide character's second column is a space
	let line = |n: i32, row: i32, tick: usize| match w.text {
		Text::Ticking => {
			let text = if n % 3 == 0 { format!("  M{n:05} running {}s", tick.max(4) * 7 + 13) } else { format!("  M{n:05} line {}", n * 7919 % 1000) };
			let thumb = n - row - 4920;
			format!("{text:<79}{}", if (thumb / 6..thumb / 6 + 2).contains(&row) { '#' } else { '|' })
		}
		_ if w.blanks && n % 4 == 0 => String::new(),
		Text::Plain => format!("  M{n:05} line {}", n * 7919 % 1000),
		Text::Wide => (0..14).fold(format!("  M{n:05} "), |mut out, i| {
			out.extend(char::from_u32(0x4e00 + ((n * 7919 + i * 10_473) % 3000) as u32));
			out + if i < 13 { " " } else { "" }
		}),
	};
	let body = |lines: usize, first: i32, tick: usize, pill: bool, only: &dyn Fn(usize) -> bool| {
		let bot = lines - foot;
		let mut out = String::new();
		for i in (0..bot - top).filter(|&i| only(i)) {
			let mut wide = false;
			let typed: String = line(first + i as i32, i as i32, tick).chars().filter(|&c| !std::mem::replace(&mut wide, c >= '\u{4e00}')).collect();
			let _ = write!(out, "\x1b[{};1H{typed}\x1b[K", top + i + 1);
		}
		for i in 0..if pill { w.tall } else { 0 } {
			let _ = write!(out, "\x1b[{};30H\x1b[7m {} \x1b[0m", bot - i, if i == 0 || w.alike { PILL } else { "1 new message" });
		}
		out
	};
	let screen = |lines: usize, first: i32, tick: usize, pill: bool| format!("\x1b[2J\x1b[1;1Hheader\x1b[2;1Hsession\x1b[{};1H> input\x1b[{lines};1Hfooter{}", lines - 1, body(lines, first, tick, pill, &|_| true));
	let mut r = Replay::new(cols, lines, 1000);
	let mut first = 5000;
	r.frame("\x1b[?1049h");
	r.frame(&screen(lines, first, 0, w.up));
	r.frame("");
	let (mut pills, mut text) = (Vec::new(), Vec::new());
	let mut look = |r: &Replay, notch: usize, shown: bool| {
		let (drawn, bot) = (r.drawn(), r.lines - foot);
		let at: Vec<usize> = (0..r.lines).filter(|&y| drawn[y].as_ref().is_some_and(|row| row.contains(PILL))).collect();
		let own = if w.alike { w.tall } else { 1 };
		if at != if shown { (bot - own..bot).collect() } else { vec![] } {
			pills.push(format!("notch {notch}, off {:.2}: pill on {at:?}, shown {shown}", r.scroll.app_offset()));
		}
		if let Some(row) = r.strip.rows.iter().find(|row| row.iter().map(|cell| usize::from(cell.wide)).sum::<usize>() != cols) {
			text.push(format!("notch {notch}: a strip row is off its width, {:?}", row.iter().map(|cell| cell.c).collect::<String>()));
		}
		// the pill's own rows show where they are, ahead of the rest
		let rows = &drawn[top..bot - w.tall];
		let number = |row: &Option<String>| row.as_ref()?.trim().strip_prefix('M')?.get(..5)?.parse::<i32>().ok();
		let start = rows.iter().enumerate().find_map(|(i, row)| Some(number(row)? - i as i32));
		for (i, row) in rows.iter().enumerate() {
			let mut want = line(start.unwrap_or_default() + i as i32, i as i32, 0);
			if matches!(w.text, Text::Ticking) {
				// the number is all of it that stays the same
				want.truncate(8);
			}
			if row.as_ref().is_none_or(|row| if matches!(w.text, Text::Ticking) { !row.starts_with(&want) } else { *row != want }) {
				text.push(format!("notch {notch}, off {:.2}, row {}: {row:?} for {want:?}", r.scroll.app_offset(), top + i));
			}
		}
	};
	let mut shown = w.up;
	for (notch, &by) in w.notches.iter().enumerate() {
		if let Some((_, to)) = w.resize.filter(|&(at, _)| at == notch) {
			assert_ne!(r.scroll.app_offset(), 0.0, "{w:?}: nothing was sliding, so the resize cut nothing short");
			lines = to;
			r.relayout(cols, lines);
			r.frame(&screen(lines, first, notch, shown));
			look(&r, notch, shown);
			r.wait_for_redraw();
		}
		let (bot, height) = (lines - foot, lines - foot - top);
		first += by;
		let k = by.unsigned_abs() as usize;
		let region = match w.paint {
			Paint::Region => true,
			Paint::Whole => false,
			Paint::RegionThenWhole => notch == 0,
			Paint::WholeThenRegion => notch > 0,
		};
		let paint = |pill: bool| {
			if !region {
				return body(lines, first, notch + 1, pill, &|_| true);
			}
			// what the scroll brought in, and what the pill was or will be on
			let fresh = |i: usize| matches!(w.text, Text::Ticking) || i + w.tall >= height || if by < 0 { i < k } else { i + k + w.tall >= height };
			format!("\x1b[{};{bot}r\x1b[{};1H\x1b[{k}{}\x1b[r{}", top + 1, top + 1, if by < 0 { 'T' } else { 'S' }, body(lines, first, notch + 1, pill, &fresh))
		};
		let pill = if w.up { notch + 1 < w.notches.len() } else { notch >= w.from };
		if pill && !shown && w.apart {
			r.frame(&paint(false));
			look(&r, notch, false);
			r.frame(&body(lines, first, notch + 1, true, &|i| i + w.tall >= height));
		} else {
			r.frame(&paint(pill));
		}
		shown = pill;
		look(&r, notch, shown);
		for _ in 1..w.frames {
			r.scroll.advance(1.0 / 60.0);
			look(&r, notch, shown);
		}
	}
	while r.scroll.app_offset() != 0.0 {
		r.scroll.advance(1.0 / 60.0);
		look(&r, w.notches.len(), shown);
	}
	assert_eq!(r.row(top as i32), line(first, 0, w.notches.len()), "{w:?}: the replay lost its place");
	(pills, text)
}

const PAINTS: [Paint; 4] = [Paint::Region, Paint::Whole, Paint::RegionThenWhole, Paint::WholeThenRegion];

// Wheeling back from the bottom, where the pill first shows: with the first scroll, in a write after it, and a few notches on.
fn wheels_back() -> Vec<Wheel> {
	let mut all = Vec::new();
	for (i, paint) in PAINTS.into_iter().enumerate() {
		for (from, apart) in [(0, false), (0, true), (3, false), (3, true)] {
			// steps, height, blank lines and pace go round, so each paint sees each
			let n = all.len() + i;
			all.push(Wheel { notches: vec![if n % 2 == 0 { -3 } else { -1 }; 8], paint, up: false, from, apart, tall: 1 + n / 2 % 2, blanks: n % 3 == 0, frames: [1, 2, 4][n / 3 % 3], text: Text::Plain, alike: false, resize: None });
		}
	}
	all
}

// The pill already up: on down, and turning round mid-slide both ways.
fn wheels_turning() -> Vec<Wheel> {
	let mut all = Vec::new();
	for (i, paint) in PAINTS.into_iter().enumerate() {
		for (j, notches) in [vec![3; 6], vec![1; 6], vec![3, 3, -3, -3, -3, 3, 3], [vec![-3; 4], vec![3; 5]].concat()].into_iter().enumerate() {
			let n = i + j;
			all.push(Wheel { notches, paint, up: true, from: 0, apart: false, tall: 1 + n % 2, blanks: n % 3 == 0, frames: [1, 2, 4][n / 3 % 3], text: Text::Plain, alike: false, resize: None });
		}
	}
	all
}

// Test ID: dgyhy
#[test]
#[cfg_attr(miri, ignore = "too slow under Miri")]
fn a_pill_that_shows_late_is_drawn_once_in_place() {
	// 2026122118102800. muffer puts its pill up after the first scroll back, so the first step had none to hold and every later one smeared it.
	let _g = config::test_store_lock();
	config::update(config::Settings::default());
	for w in wheels_back() {
		let (pills, _) = play(&w);
		assert!(pills.is_empty(), "{w:?}: {} frames, {}", pills.len(), pills[0]);
	}
}

// Test ID: dgyhz
#[test]
#[cfg_attr(miri, ignore = "too slow under Miri")]
fn a_pill_stays_put_on_notches_down_and_turns() {
	let _g = config::test_store_lock();
	config::update(config::Settings::default());
	for w in wheels_turning() {
		let (pills, _) = play(&w);
		assert!(pills.is_empty(), "{w:?}: {} frames, {}", pills.len(), pills[0]);
	}
}

// Test ID: dgyj0
#[test]
#[cfg_attr(miri, ignore = "too slow under Miri")]
fn no_line_is_lost_as_a_slide_takes_on_held_rows() {
	let _g = config::test_store_lock();
	config::update(config::Settings::default());
	for w in wheels_back().into_iter().chain(wheels_turning()) {
		let (_, text) = play(&w);
		assert!(text.is_empty(), "{w:?}: {} rows, {}", text.len(), text[0]);
	}
}

// Test ID: dgzpp
#[test]
#[cfg_attr(miri, ignore = "too slow under Miri")]
fn a_pill_with_2_alike_rows_is_drawn_once() {
	// 2026122119434596. A step of 1 puts the text of one pill row under the other, so the pill's last row reads as if it had scrolled there.
	let _g = config::test_store_lock();
	config::update(config::Settings::default());
	for paint in PAINTS {
		for notches in [vec![-1; 6], vec![1; 6], vec![-1, -1, 1, 1, -3, -1]] {
			for (text, resize) in [(Text::Plain, None), (Text::Wide, None), (Text::Plain, Some((3, 44))), (Text::Wide, Some((3, 28)))] {
				let w = Wheel { notches: notches.clone(), paint, up: true, from: 0, apart: false, tall: 2, blanks: false, frames: 2, text, alike: true, resize };
				let (pills, text) = play(&w);
				assert!(pills.is_empty(), "{w:?}: {} frames, {}", pills.len(), pills[0]);
				assert!(text.is_empty(), "{w:?}: {} rows, {}", text.len(), text[0]);
			}
		}
	}
}

// Test ID: dgzps
#[test]
#[cfg_attr(miri, ignore = "too slow under Miri")]
fn a_pill_that_shows_when_a_slide_lags_by_the_whole_region_is_held() {
	// 2026122119434618. Every row on screen is still sliding in by then, and none of those were held.
	let _g = config::test_store_lock();
	config::update(config::Settings::default());
	for paint in PAINTS {
		for (by, from) in [(-3, 11), (-5, 6), (-5, 11)] {
			for (tall, text, resize) in [(1, Text::Plain, None), (2, Text::Plain, None), (2, Text::Wide, None), (2, Text::Plain, Some((2, 38))), (1, Text::Plain, Some((2, 30)))] {
				let w = Wheel { notches: vec![by; 13], paint, up: false, from, apart: true, tall, blanks: false, frames: 1, text, alike: false, resize };
				let (pills, text) = play(&w);
				assert!(pills.is_empty(), "{w:?}: {} frames, {}", pills.len(), pills[0]);
				assert!(text.is_empty(), "{w:?}: {} rows, {}", text.len(), text[0]);
			}
		}
	}
}

// Test ID: dgzpt
#[test]
#[cfg_attr(miri, ignore = "too slow under Miri")]
fn a_pill_in_a_repaint_too_changed_to_read_as_a_scroll_is_held() {
	// 2026122120062256. Counters and a scrollbar left too few rows that moved whole, so nothing looked for the the pill.
	let _g = config::test_store_lock();
	config::update(config::Settings::default());
	for paint in PAINTS {
		for notches in [vec![-1; 8], vec![-3; 8], vec![-3, -3, 3, 3, -3, -3, -3], vec![1, 1, 1, 1, -3, -3]] {
			for (tall, resize) in [(1, None), (2, None), (2, Some((2, 40))), (1, Some((2, 30)))] {
				let w = Wheel { notches: notches.clone(), paint, up: false, from: 4, apart: false, tall, blanks: false, frames: 2, text: Text::Ticking, alike: false, resize };
				let (pills, text) = play(&w);
				assert!(pills.is_empty(), "{w:?}: {} frames, {}", pills.len(), pills[0]);
				assert!(text.is_empty(), "{w:?}: {} rows, {}", text.len(), text[0]);
			}
		}
	}
}

// Wheels 60 notches through text over a fixed header and footer, 6 rows in all, with no overlay anywhere. `line` draws a line from its number, its row and the notch. Returns the rows held after each notch.
fn held_through(line: &dyn Fn(i32, i32, i32) -> String, by: i32, whole: bool) -> Vec<usize> {
	use std::fmt::Write as _;
	let body = |first: i32, notch: i32| {
		(0..28).fold(String::new(), |mut out, row| {
			let _ = write!(out, "\x1b[{};1H\x1b[K{}", row + 3, line(first + row, row, notch));
			out
		})
	};
	let mut r = Replay::new(80, 34, 1000);
	let mut first = if by < 0 { 272 } else { 0 };
	r.frame("\x1b[?1049h");
	r.frame(&format!("\x1b[1;1Hheader\x1b[2;1Hsession\x1b[33;1H> input\x1b[34;1Hfooter{}", body(first, 0)));
	r.frame("");
	let scroll = if whole { String::new() } else { format!("\x1b[3;30r\x1b[3;1H\x1b[{}{}\x1b[r", by.abs(), if by < 0 { 'T' } else { 'S' }) };
	(1..=60)
		.map(|notch| {
			first += by;
			r.frame(&format!("{scroll}{}", body(first, notch)));
			for _ in 0..3 {
				r.scroll.advance(1.0 / 60.0);
			}
			assert_ne!(r.scroll.app_offset(), 0.0, "the slide ended, so it held nothing over");
			r.held.0 + r.held.1
		})
		.collect()
}

// Test ID: dgyjy
#[test]
#[cfg_attr(miri, ignore = "too slow under Miri")]
fn a_long_slide_does_not_hold_more_and_more_rows() {
	// 2026122118102800. Rows that change as they scroll aren't an overlay. Held one after another, they stopped most of the screen from sliding.
	let _g = config::test_store_lock();
	config::update(config::Settings::default());
	let text = |n: i32| format!("  M{n:05} line {}", n * 7919 % 1000);
	// a 2-row thumb in the last column, over 300 lines
	let bar = |n: i32, row: i32, _: i32| {
		let at = ((n - row) * 26 + 136) / 272;
		format!("{}\x1b[80G{}", text(n), if (at..at + 2).contains(&row) { '#' } else { '|' })
	};
	// a counter on every fifth line
	let ticking = |n: i32, _: i32, notch: i32| if n % 5 == 0 { format!("  M{n:05} running {}s", notch * 7 + 13) } else { text(n) };
	// the 6 fixed rows, and a quarter of the 28 that scroll
	let most = 6 + 28 / 4;
	let mut wrong = Vec::new();
	for by in [-1, -3, 1, 3] {
		for whole in [true, false] {
			let held = held_through(&bar, by, whole);
			// with nothing recorded, the first step's bands are all there is to hold
			let limit = if whole { held[0] } else { most };
			if held[59] > limit {
				wrong.push(format!("scrollbar, by {by}, whole {whole}: {} rows held, then {}, over {limit}", held[0], held[59]));
			}
			let held = held_through(&ticking, by, whole);
			if held[59] > most {
				wrong.push(format!("counters, by {by}, whole {whole}: {} rows held, then {}, over {most}", held[0], held[59]));
			}
		}
	}
	assert!(wrong.is_empty(), "{wrong:#?}");
}

// A header, numbered text from line `first`, and a footer of `foot` rows, drawn whole or as a scroll of the text's region by `by`. The pill goes over the text's last row.
fn numbered(first: i32, lines: usize, foot: usize, pill: bool, by: Option<i32>) -> String {
	use std::fmt::Write as _;
	let bot = lines - foot;
	let k = by.map_or(0, |by| by.unsigned_abs() as usize);
	let mut out = match by {
		Some(by) => format!("\x1b[3;{bot}r\x1b[3;1H\x1b[{k}{}\x1b[r", if by < 0 { 'T' } else { 'S' }),
		None => String::new(),
	};
	out.push_str("\x1b[1;1H\x1b[Kheader\x1b[2;1H\x1b[Ksession");
	// after a scroll, what it brought in and the row the pill was or will be on
	let fresh = |row: usize| by.is_none_or(|by| row == bot || if by < 0 { row < 3 + k } else { row + k >= bot });
	for row in (3..=bot).filter(|&row| fresh(row)) {
		let n = first + row as i32;
		let _ = write!(out, "\x1b[{row};1H\x1b[K  M{n:05} line {}", n * 7919 % 1000);
	}
	if pill {
		let _ = write!(out, "\x1b[{bot};30H\x1b[7m {PILL} \x1b[0m");
	}
	for row in bot + 1..=lines {
		let _ = write!(out, "\x1b[{row};1H\x1b[K");
	}
	let _ = write!(out, "\x1b[{};1H> input\x1b[{lines};1Hfooter", lines - 1);
	out
}

// Wheels a few notches through text, changes the window's size while that slide still runs, once for each of `sizes` in rows and columns, and wheels on. `foot` is the footer's rows before and after. The pill shows from the second notch after. Returns what went wrong: rows held past the header, the footer and the pill, a row with nothing to show, a line drawn twice, or a pill off its row.
fn resized_mid_slide(lines: usize, sizes: &[(usize, usize)], by: i32, foot: (usize, usize), region: bool, late_pill: bool) -> Vec<String> {
	let scroll = region.then_some(by);
	let mut r = Replay::new(80, lines, 1000);
	let mut first = 5000;
	r.frame("\x1b[?1049h");
	r.frame(&numbered(first, lines, foot.0, false, None));
	r.frame("");
	for _ in 0..3 {
		first += by;
		r.frame(&numbered(first, lines, foot.0, false, scroll));
	}
	assert_eq!(r.held, (2, foot.0), "before the resize");
	assert_ne!(r.scroll.app_offset(), 0.0, "nothing was sliding, so the resize cut nothing short");
	let mut wrong = Vec::new();
	let mut to = lines;
	for &(rows, cols) in sizes {
		to = rows;
		r.relayout(cols, to);
		r.frame(&format!("\x1b[2J{}", numbered(first, to, foot.1, false, None)));
		if r.drawn().contains(&None) {
			wrong.push(format!("at {rows} rows: a gap right after the resize"));
		}
	}
	r.wait_for_redraw();
	// A repaint that changes nothing can't be told from none, so the first notch after it counts as the redraw and shows at once.
	let unread = usize::from(foot.0 == foot.1 && sizes.iter().all(|&(rows, cols)| rows == lines && cols != 80));
	for notch in 0..6 {
		if notch > unread && r.scroll.app_offset() == 0.0 {
			wrong.push(format!("notch {notch}: the slide ended between notches"));
		}
		first += by;
		let pill = late_pill && notch > 0;
		r.frame(&numbered(first, to, foot.1, pill, scroll));
		if r.held != (2, foot.1 + usize::from(pill)) {
			wrong.push(format!("notch {notch}: held {:?}", r.held));
		}
		let drawn = r.drawn();
		let gaps = drawn.iter().filter(|row| row.is_none()).count();
		if gaps > 0 {
			wrong.push(format!("notch {notch}: {gaps} rows with nothing to show"));
		}
		// the pill's own row shows where it is, ahead of the rest
		let mut seen: Vec<&str> = drawn.iter().flatten().filter(|row| !row.contains(PILL)).filter_map(|row| row.trim().get(..6).filter(|n| n.starts_with('M'))).collect();
		let all = seen.len();
		seen.sort_unstable();
		seen.dedup();
		if seen.len() < all {
			wrong.push(format!("notch {notch}: {} lines drawn twice", all - seen.len()));
		}
		let at: Vec<usize> = (0..to).filter(|&y| drawn[y].as_ref().is_some_and(|row| row.contains(PILL))).collect();
		if at != if pill { vec![to - foot.1 - 1] } else { vec![] } {
			wrong.push(format!("notch {notch}: pill on {at:?}"));
		}
	}
	wrong
}

// Test ID: dgymb
#[test]
#[cfg_attr(miri, ignore = "too slow under Miri")]
fn a_window_made_taller_mid_slide_still_slides_whole() {
	// 2026122118102800. The region the slide began with was kept through the resize, so the rows past its old bottom were all held.
	let _g = config::test_store_lock();
	config::update(config::Settings::default());
	for (to, by) in [(50, -1), (50, -3), (50, 3), (36, -1)] {
		let wrong = resized_mid_slide(34, &[(to, 80)], by, (4, 4), false, false);
		assert!(wrong.is_empty(), "34 rows to {to}, by {by}: {wrong:#?}");
	}
}

// Test ID: dgymc
#[test]
#[cfg_attr(miri, ignore = "too slow under Miri")]
fn a_pill_that_shows_after_a_window_is_made_shorter_is_held() {
	// The same with the old bottom off the screen, where no overlay was looked for.
	let _g = config::test_store_lock();
	config::update(config::Settings::default());
	for (to, by) in [(34, -1), (34, -3), (48, -1)] {
		let wrong = resized_mid_slide(50, &[(to, 80)], by, (4, 4), false, true);
		assert!(wrong.is_empty(), "50 rows to {to}, by {by}: {wrong:#?}");
	}
}

// Test ID: dgzk9
#[test]
#[cfg_attr(miri, ignore = "too slow under Miri")]
fn a_resize_mid_slide_leaves_only_the_fixed_rows_held() {
	// 2026122120333443. The resize emptied the strip and left the slide running over it.
	let _g = config::test_store_lock();
	config::update(config::Settings::default());
	let drag: Vec<(usize, usize)> = (35..39).map(|rows| (rows, 80)).collect();
	let sizes: [(usize, &[(usize, usize)]); 6] = [(34, &[(50, 80)]), (50, &[(34, 80)]), (50, &[(16, 80)]), (34, &[(34, 60)]), (34, &[(34, 80)]), (34, &drag)];
	let mut wrong = Vec::new();
	for (lines, sizes) in sizes {
		for foot in [(4, 4), (6, 4), (4, 6)] {
			for (by, region) in [(-1, false), (-3, true), (-3, false), (3, false), (1, true)] {
				let found = resized_mid_slide(lines, sizes, by, foot, region, by < 0);
				if let Some(first) = found.first() {
					wrong.push(format!("{lines} rows to {sizes:?}, footer {foot:?}, by {by}, region {region}: {} wrong, {first}", found.len()));
				}
			}
		}
	}
	assert!(wrong.is_empty(), "{wrong:#?}");
}

// Test ID: dgzka
#[test]
#[cfg_attr(miri, ignore = "too slow under Miri")]
fn the_first_repaint_for_a_new_size_is_not_a_scroll() {
	// 2026122120333443. A frame is drawn with the old text where the resize left it, and only then does the program repaint, with or without a notch in the same write.
	let _g = config::test_store_lock();
	config::update(config::Settings::default());
	for (from, to) in [(48, 37), (37, 48), (48, 26), (26, 48)] {
		for notch in [0, -3, 3] {
			let what = format!("{from} rows to {to}, notch {notch}");
			let mut r = Replay::new(80, from, 1000);
			let mut first = 5000;
			r.frame("\x1b[?1049h");
			r.frame(&numbered(first, from, 4, true, None));
			for _ in 0..3 {
				first -= 3;
				r.frame(&numbered(first, from, 4, true, None));
			}
			r.relayout(80, to);
			assert_eq!(r.frame("").slid, 0, "{what}: slid on the resize alone");
			first += notch;
			assert_eq!(r.frame(&numbered(first, to, 4, true, None)).slid, 0, "{what}: the repaint slid");
			assert_eq!(r.scroll.app_offset(), 0.0, "{what}");
			r.wait_for_redraw();
			for _ in 0..3 {
				first -= 3;
				assert_eq!(r.frame(&numbered(first, to, 4, true, None)).slid, -3, "{what}: a notch after it");
				assert_eq!(r.held, (2, 5), "{what}");
			}
		}
	}
}

// Test ID: dgzmg
#[test]
#[cfg_attr(miri, ignore = "too slow under Miri")]
fn a_recorded_scroll_in_the_first_draw_for_a_new_size_does_not_slide() {
	// 2026122120333443. The engine's own record of a scroll is exact, but the rows it's held against are still the ones the resize moved.
	let _g = config::test_store_lock();
	config::update(config::Settings::default());
	let mut wrong = Vec::new();
	for (from, to) in [(34usize, 50usize), (50, 34), (34, 36), (36, 34)] {
		for by in [-3, -1, 3] {
			// The program repaints and scrolls in one write, with and without a frame of the moved text before it. Or it scrolls for the old size first, and repaints after.
			for (what, between, late) in [("one write", true, false), ("one write, no frame before", false, false), ("old size first", true, true)] {
				let pill = by < 0;
				let mut r = Replay::new(80, from, 1000);
				let mut first = 5000;
				r.frame("\x1b[?1049h");
				r.frame(&numbered(first, from, 4, pill, None));
				for _ in 0..3 {
					first += by;
					r.frame(&numbered(first, from, 4, pill, Some(by)));
				}
				r.relayout(80, to);
				if between {
					r.frame("");
				}
				first += by;
				let slid = if late {
					let slid = r.frame(&numbered(first, from, 4, pill, Some(by))).slid;
					r.frame(&numbered(first, to, 4, pill, None));
					slid
				} else {
					r.frame(&format!("{}{}", numbered(first - by, to, 4, pill, None), numbered(first, to, 4, pill, Some(by)))).slid
				};
				r.wait_for_redraw();
				let mut bad = Vec::new();
				if slid != 0 {
					bad.push(format!("slid {slid}"));
				}
				for notch in 0..4 {
					if notch > 0 {
						first += by;
						r.frame(&numbered(first, to, 4, pill, Some(by)));
					}
					let at: Vec<usize> = r.drawn().iter().enumerate().filter(|(_, row)| row.as_ref().is_some_and(|row| row.contains(PILL))).map(|(y, _)| y).collect();
					if at != if pill { vec![to - 5] } else { vec![] } {
						bad.push(format!("notch {notch}: pill on {at:?}"));
					}
					if notch > 0 && r.held != (2, 4 + usize::from(pill)) {
						bad.push(format!("notch {notch}: held {:?}", r.held));
					}
				}
				if !bad.is_empty() {
					wrong.push(format!("{what}, {from} rows to {to}, by {by}: {}", bad.join(", ")));
				}
			}
		}
	}
	assert!(wrong.is_empty(), "{wrong:#?}");
}

// Test ID: dgzmn
#[test]
#[cfg_attr(miri, ignore = "too slow under Miri")]
fn a_window_dragged_away_and_back_between_frames_does_not_slide() {
	// 2026122120333443. The size ends up as it was, so the rows compare with the last frame's, but the resize moved the text.
	let _g = config::test_store_lock();
	config::update(config::Settings::default());
	for by in [None, Some(-3), Some(3)] {
		let mut r = Replay::new(80, 40, 1000);
		r.frame("\x1b[?1049h");
		r.frame(&numbered(5000, 40, 4, true, None));
		r.relayout(80, 36);
		r.relayout(80, 40);
		assert_eq!(r.frame("").slid, 0, "{by:?}: slid on the resize alone");
		assert_eq!(r.frame(&numbered(5000 + by.unwrap_or(0), 40, 4, true, by)).slid, 0, "{by:?}: the first draw slid");
		assert_eq!(r.scroll.app_offset(), 0.0, "{by:?}");
	}
}

// Test ID: dgznt
#[test]
#[cfg_attr(miri, ignore = "too slow under Miri")]
fn a_program_that_ignores_a_resize_slides_again_from_its_second_notch() {
	// 2026122120333443. The first change after a resize shows at once, and here it's a scroll. Only that one may.
	let _g = config::test_store_lock();
	config::update(config::Settings::default());
	for alt in [true, false] {
		for (from, to) in [(34usize, 50usize), (34, 36), (50, 34), (36, 34)] {
			for (by, region) in [(-3, true), (3, true), (-3, false), (3, false)] {
				let mut r = Replay::new(80, from, 1000);
				let mut first = 5000;
				r.frame(if alt { "\x1b[?1049h" } else { "" });
				r.frame(&numbered(first, from, 4, false, None));
				r.relayout(80, to);
				// frames with nothing new don't use it up
				let mut slid = vec![r.frame("").slid, r.frame("").slid];
				r.wait_for_redraw();
				for _ in 0..3 {
					first += by;
					slid.push(r.frame(&numbered(first, from, 4, false, region.then_some(by))).slid);
				}
				assert_eq!(slid, [0, 0, 0, by, by], "alt {alt}, {from} rows to {to}, by {by}, region {region}");
			}
		}
	}
}

// Test ID: dgzkb
#[test]
#[cfg_attr(miri, ignore = "too slow under Miri")]
fn a_repainted_scroll_never_slides_past_its_strip() {
	// 2026122120333443. An ease set to start 3 lines out has 1 row to show after a step of 1.
	let _g = config::test_store_lock();
	config::update(config::Settings { output_ease_lines: 3.0, ..Default::default() });
	for by in [-1, 1] {
		let mut r = Replay::new(80, 34, 1000);
		let mut first = 5000;
		r.frame("\x1b[?1049h");
		r.frame(&numbered(first, 34, 4, false, None));
		for notch in 0..4 {
			first += by;
			assert_eq!(r.frame(&numbered(first, 34, 4, false, None)).slid, by);
			assert!(!r.drawn().contains(&None), "by {by}, notch {notch}: a row with nothing to show");
		}
	}
}

// Test ID: dgzsa
#[test]
#[cfg_attr(miri, ignore = "too slow under Miri")]
fn whatever_comes_before_the_redraw_for_a_new_size_does_not_slide() {
	// 2026122213385827. A status line that ticks, a scroll or 2 for the old size, or half the redraw was the first change, and what came next slid.
	let _g = config::test_store_lock();
	config::update(config::Settings::default());
	let mut wrong = Vec::new();
	for (from, to) in [(34usize, 50usize), (34, 36), (50, 34), (36, 34)] {
		for by in [-3, -1, 3] {
			for (first_up, half) in [("a tick", false), ("2 ticks", false), ("a scroll", false), ("2 scrolls", false), ("nothing", true), ("a tick", true)] {
				for region in [true, false] {
					let pill = by < 0;
					let mut r = Replay::new(80, from, 1000);
					let mut first = 5000;
					r.frame("\x1b[?1049h");
					r.frame(&numbered(first, from, 4, pill, None));
					for _ in 0..3 {
						first += by;
						r.frame(&numbered(first, from, 4, pill, region.then_some(by)));
					}
					r.relayout(80, to);
					let mut slid = Vec::new();
					for n in 0..if first_up.starts_with('2') { 2 } else { 1 } {
						let bytes = if first_up.contains("tick") {
							format!("\x1b[1;20Hworking {}s", n * 21 + 1)
						} else if first_up.contains("scroll") {
							first += by;
							numbered(first, from, 4, pill, Some(by))
						} else {
							String::new()
						};
						slid.push(r.frame(&bytes).slid);
					}
					let redraw = numbered(first, to, 4, pill, None);
					let cut = if half { redraw.match_indices("\x1b[").nth(to).unwrap().0 } else { 0 };
					if half {
						slid.push(r.frame(&redraw[..cut]).slid);
					}
					slid.push(r.frame(&redraw[cut..]).slid);
					let mut bad = Vec::new();
					if slid.iter().any(|&by| by != 0) {
						bad.push(format!("slid {slid:?}"));
					}
					r.wait_for_redraw();
					for notch in 0..3 {
						first += by;
						let slid = r.frame(&numbered(first, to, 4, pill, region.then_some(by))).slid;
						if slid != by || r.held != (2, 4 + usize::from(pill)) {
							bad.push(format!("notch {notch}: slid {slid}, held {:?}", r.held));
						}
					}
					if !bad.is_empty() {
						wrong.push(format!("{first_up}, half {half}, {from} rows to {to}, by {by}, region {region}: {}", bad.join(", ")));
					}
				}
			}
		}
	}
	assert!(wrong.is_empty(), "{wrong:#?}");
}

// Test ID: dgzsb
#[test]
#[cfg_attr(miri, ignore = "too slow under Miri")]
fn a_scroll_that_does_not_slide_leaves_the_next_one_its_whole_region() {
	// 2026122214205996. The engine's record stayed open after it, so the next scroll was narrowed to the rows both had.
	let _g = config::test_store_lock();
	config::update(config::Settings::default());
	for (from, to) in [(34usize, 50usize), (34, 36)] {
		for by in [-3, -1, 1, 3] {
			let mut r = Replay::new(80, from, 1000);
			let mut first = 5000;
			r.frame("\x1b[?1049h");
			r.frame(&numbered(first, from, 4, true, None));
			r.relayout(80, to);
			first += by;
			assert_eq!(r.frame(&numbered(first, from, 4, true, Some(by))).slid, 0, "{from} rows to {to}, by {by}: the scroll for the old size");
			r.wait_for_redraw();
			let redraw = numbered(first, to, 4, true, None);
			first += by;
			assert_eq!(r.frame(&(redraw + &numbered(first, to, 4, true, Some(by)))).slid, by, "{from} rows to {to}, by {by}");
			assert_eq!(r.strip.region, (2, to - 4), "{from} rows to {to}, by {by}");
		}
	}
	// the same after one that only moved blank rows
	for by in [-1, 1] {
		let way = if by < 0 { 'T' } else { 'S' };
		let mut r = Replay::new(80, 34, 1000);
		r.frame("\x1b[?1049h");
		r.frame(&format!("{}\x1b[34;1Hfooter", lines_of(12, "row")));
		assert_eq!(r.frame(&format!("\x1b[20;28r\x1b[20;1H\x1b[1{way}\x1b[r")).slid, 0, "by {by}: blank rows");
		assert_eq!(r.frame(&format!("\x1b[3;30r\x1b[3;1H\x1b[1{way}\x1b[r")).slid, by);
		assert_eq!(r.strip.region, (2, 30), "by {by}");
	}
}

// Test ID: dgzsc
#[test]
#[cfg_attr(miri, ignore = "too slow under Miri")]
fn a_block_of_rows_that_moves_during_a_slide_does_not_slide_the_screen() {
	// 2026122215551035. A few rows that moved whole were enough for a second look at the repaint, however much text stayed where it was.
	use std::fmt::Write as _;
	let _g = config::test_store_lock();
	config::update(config::Settings::default());
	let line = |n: usize| if n.is_multiple_of(2) { format!("item {n:05} of the list") } else { format!("  note {}", n * 31) };
	let draw = |rows: &[String]| {
		rows.iter().enumerate().fold(String::new(), |mut out, (y, row)| {
			let _ = write!(out, "\x1b[{};1H\x1b[K{row}", y + 1);
			out
		})
	};
	let panel = ["+--------------+", "| Save it?     |", "|  yes    no   |", "| (esc to go)  |", "+--------------+"];
	for lines in [24usize, 34, 50] {
		for (from, to) in [(3usize, 9usize), (4, 16), (16, 4)] {
			// a panel over the text, and 5 lines of it that trade places with 5 others
			for over in [true, false] {
				let page = |first: usize, moved: bool| -> Vec<String> {
					let mut rows: Vec<String> = (first..first + lines - 1).map(line).collect();
					for (i, side) in panel.iter().enumerate() {
						if over {
							rows[if moved { to } else { from } + i] = side.to_string();
						} else if moved {
							rows.swap(from + i, to + i);
						}
					}
					rows
				};
				let what = format!("{lines} rows, {from} to {to}, a panel {over}");
				let mut r = Replay::new(80, lines, 1000);
				r.frame("\x1b[?1049h");
				r.frame(&format!("\x1b[{lines};1H:status{}", draw(&page(101, false))));
				r.frame("");
				assert_eq!(r.frame(&draw(&page(100, false))).slid, -1, "{what}");
				let (off, held) = (r.scroll.app_offset(), r.held);
				assert_eq!(r.frame(&draw(&page(100, true))).slid, 0, "{what}");
				assert!(r.scroll.app_offset().abs() < off.abs(), "{what}: {off} to {}", r.scroll.app_offset());
				assert!(r.held.0 <= held.0 + 5 && r.held.1 <= held.1 + 5, "{what}: held {held:?} to {:?}", r.held);
			}
		}
	}
}
