// SPDX-License-Identifier: GPL-2.0-or-later
// Copyright © 2026 Jim Collier [ID: 2უNაɘ«҂թȹɤξπ๙¿ձϖ]

//! Find in a pane: where a search starts, and selecting what it finds.

use alacritty_terminal::Term;
use alacritty_terminal::grid::Dimensions;
use alacritty_terminal::index::{Column, Line, Point, Side};
use alacritty_terminal::selection::{Selection, SelectionType};
use alacritty_terminal::term::cell::Flags;

use super::Pane;
use crate::find::{Needle, Seek, find};
use crate::scroll::Scroll;

impl Pane {
	/// Select the next match up or down and bring it into view. False, with
	/// nothing changed, when there isn't one.
	pub fn find(&mut self, needle: &Needle, back: bool) -> bool {
		let found = find_step(&mut self.term.term.lock_unfair(), &mut self.scroll, needle, back);
		if found == Some(Moved::View) {
			self.poke_scrollbar();
		}
		found.is_some()
	}
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum Moved {
	View,
	Selection,
}

fn find_step<T>(term: &mut Term<T>, scroll: &mut Scroll, needle: &Needle, back: bool) -> Option<Moved> {
	let rows = term.screen_lines() as i32;
	// The grid can be ahead of the last frame. A parked view goes up with the lines that came in since, and one at the bottom stays there.
	scroll.set_max(term.history_size() as f32);
	let waiting = term.scroll_ledger().pushed();
	let unseen = if scroll.following() { 0 } else { scroll.uncounted(waiting) };
	// where the view is headed, so a second press mid-ease goes on from there
	let above = (scroll.target_lines() + unseen as f32).min(scroll.max_lines()).round() as i32;
	let selected = term.selection.as_ref().and_then(|sel| sel.to_range(term)).map(|range| range.start);
	let seek = match (selected, back) {
		(Some(at), true) => Seek::Before(at),
		// one past it
		(Some(at), false) => Seek::From(Point::new(at.line, at.column + 1)),
		(None, true) => Seek::Before(Point::new(Line(rows - above), Column(0))),
		(None, false) => Seek::From(Point::new(Line(-above), Column(0))),
	};
	let (start, mut end) = find(term, needle, seek)?;
	if term.grid()[end].flags.contains(Flags::WIDE_CHAR) {
		end.column += 1;
	}
	let mut selection = Selection::new(SelectionType::Simple, start, Side::Left);
	selection.update(end, Side::Right);
	term.selection = Some(selection);
	// a match taller than the view only has to show where it starts
	let last = if end.line.0 - start.line.0 < rows { end.line.0 } else { start.line.0 };
	if start.line.0 + above >= 0 && last + above < rows {
		return Some(Moved::Selection);
	}
	// two thirds down, clear of the dialog at the top
	let row = (rows * 2 / 3).min(rows - 1 - (last - start.line.0)).max(0);
	scroll.scroll_past((row - start.line.0) as f32, waiting);
	Some(Moved::View)
}

#[cfg(test)]
mod tests {
	use super::{Column, Moved, Term, find_step};
	use crate::find::tests::{plain, term};
	use crate::scroll::Scroll;
	use alacritty_terminal::grid::Dimensions;

	// 60 numbered lines on 10 rows, with "mark" on some.
	fn printed(marks: &[usize]) -> String {
		(0..60).map(|n| format!("line {n}{}", if marks.contains(&n) { " mark" } else { "" })).collect::<Vec<_>>().join("\r\n")
	}

	fn scroll(max: f32) -> Scroll {
		let mut scroll = Scroll::new();
		scroll.set_max(max);
		scroll
	}

	// A match on screen is selected where it is. One that isn't comes in two
	// thirds down, clear of the dialog.
	// Test ID: dgyn2
	#[test]
	#[cfg_attr(miri, ignore = "too slow under Miri")]
	fn only_a_match_out_of_view_scrolls() {
		let mut term = term(20, 10, 100, &printed(&[5, 30, 55]));
		let mut view = scroll(50.0);
		let needle = plain("mark").compile().unwrap();
		assert_eq!(find_step(&mut term, &mut view, &needle, true), Some(Moved::Selection));
		assert_eq!(term.selection_to_string().as_deref(), Some("mark"));
		assert_eq!(view.target_lines(), 0.0);
		// line 30 is 20 up from the top row, and row 6 is two thirds down
		assert_eq!(find_step(&mut term, &mut view, &needle, true), Some(Moved::View));
		assert_eq!(view.target_lines(), 26.0);
		// before the ease has moved anything, the next goes on from there
		assert_eq!(find_step(&mut term, &mut view, &needle, true), Some(Moved::View));
		assert_eq!(view.target_lines(), 50.0, "no further than the oldest line");
		assert_eq!(find_step(&mut term, &mut view, &needle, false), Some(Moved::View));
		assert_eq!(view.target_lines(), 26.0);
	}

	// With nothing selected, a search starts from what's in view.
	// Test ID: dgyn3
	#[test]
	#[cfg_attr(miri, ignore = "too slow under Miri")]
	fn a_first_search_starts_from_the_view() {
		let needle = plain("mark").compile().unwrap();
		let selected = |back| {
			let mut term = term(20, 10, 100, &printed(&[5, 24, 26, 55]));
			// already drawn, so none of it is still waiting
			term.scroll_ledger_mut().clear();
			let mut view = scroll(50.0);
			// rows 20 to 29
			view.scroll_to(30.0);
			assert_eq!(find_step(&mut term, &mut view, &needle, back), Some(Moved::Selection));
			term.selection.as_ref().and_then(|sel| sel.to_range(&term)).map(|range| range.start.line.0 + 50)
		};
		assert_eq!(selected(true), Some(26));
		assert_eq!(selected(false), Some(24));
	}

	// Test ID: dgyn4
	#[test]
	#[cfg_attr(miri, ignore = "too slow under Miri")]
	fn no_match_moves_nothing() {
		let mut term = term(20, 10, 100, &printed(&[5]));
		let mut view = scroll(50.0);
		assert!(find_step(&mut term, &mut view, &plain("line 3").compile().unwrap(), true).is_some());
		let (at, selected) = (view.target_lines(), term.selection_to_string());
		assert_eq!(find_step(&mut term, &mut view, &plain("nowhere").compile().unwrap(), true), None);
		assert_eq!((view.target_lines(), term.selection_to_string()), (at, selected));
	}

	// The selection takes in the second half of a wide last character, and a
	// match taller than the view shows its start.
	// Test ID: dgyn5
	#[test]
	#[cfg_attr(miri, ignore = "too slow under Miri")]
	fn a_match_is_selected_whole() {
		let mut wide = term(20, 3, 0, "a\u{4e16}\u{754c}b");
		assert!(find_step(&mut wide, &mut scroll(0.0), &plain("\u{4e16}\u{754c}").compile().unwrap(), true).is_some());
		assert_eq!(wide.selection.as_ref().and_then(|sel| sel.to_range(&wide)).map(|range| range.end.column.0), Some(4));
		assert_eq!(wide.selection_to_string().as_deref(), Some("\u{4e16}\u{754c}"));

		let long = "z".repeat(50);
		let mut tall = term(10, 3, 100, &format!("{long}\r\n1\r\n2\r\n3\r\n4"));
		let mut view = scroll(6.0);
		assert_eq!(find_step(&mut tall, &mut view, &plain(&long).compile().unwrap(), true), Some(Moved::View));
		assert_eq!(tall.selection_to_string(), Some(long));
		assert_eq!(view.target_lines(), 6.0);
	}

	// Output that came in since the last frame hasn't moved the view yet, and the
	// next frame moves it by those lines. The match has to be on screen after
	// that, whether the view was at the bottom or parked, scrollback full or not.
	// Test ID: dgyp4
	#[test]
	#[cfg_attr(miri, ignore = "too slow under Miri")]
	fn a_match_is_in_view_with_output_still_coming() {
		use crate::pane::{DepthSampler, Output, ease_output};
		use alacritty_terminal::vte::ansi::{Processor, StdSyncHandler};
		let _g = crate::config::test_store_lock();
		crate::config::update(crate::config::Settings::default());
		let needle = plain("mark").compile().unwrap();
		let mut missed = Vec::new();
		for scrollback in [1000, 50] {
			for parked in [0.0, 24.0] {
				for waiting in [0usize, 1, 5, 12] {
					let mut term = term(20, 10, scrollback, &printed(&[30]));
					let mut depth = DepthSampler::default();
					depth.rebaseline(term.history_size());
					term.scroll_ledger_mut().clear();
					let mut view = scroll(term.history_size() as f32);
					view.scroll_to(parked);
					let more = "\r\nnew".repeat(waiting);
					Processor::<StdSyncHandler>::new().advance(&mut term, more.as_bytes());
					assert!(find_step(&mut term, &mut view, &needle, true).is_some());
					// what the next build does with the lines that came in
					let history = term.history_size();
					let output = Output { grew: depth.take(history), pushed: term.scroll_ledger().pushed(), since_clear: None, was_blank: false };
					view.set_max(history as f32);
					ease_output(&mut view, false, false, output, 10, |_| None, |_| false);
					let at = term.selection.as_ref().and_then(|sel| sel.to_range(&term)).map(|range| range.start.line.0).expect("selected");
					let row = at + view.target_lines().round() as i32;
					if !(0..10).contains(&row) {
						missed.push(format!("scrollback {scrollback}, parked {parked}, {waiting} lines waiting: row {row}"));
					}
				}
			}
		}
		assert!(missed.is_empty(), "off screen: {missed:#?}");
	}

	// A pane without the window: output, searches and builds in any order.
	struct Rig {
		term: Term<alacritty_terminal::event::VoidListener>,
		view: Scroll,
		depth: crate::pane::DepthSampler,
	}

	impl Rig {
		fn new(scrollback: usize, marks: &[usize]) -> Self {
			let mut rig = Self { term: term(20, 10, scrollback, &printed(marks)), view: Scroll::new(), depth: crate::pane::DepthSampler::default() };
			rig.build(true);
			rig
		}

		fn print(&mut self, text: &str) {
			use alacritty_terminal::vte::ansi::{Processor, StdSyncHandler};
			Processor::<StdSyncHandler>::new().advance(&mut self.term, text.as_bytes());
		}

		fn find(&mut self, back: bool) -> Option<Moved> {
			find_step(&mut self.term, &mut self.view, &plain("mark").compile().unwrap(), back)
		}

		fn build(&mut self, cut: bool) {
			let history = self.term.history_size();
			let output = crate::pane::Output { grew: self.depth.take(history), pushed: self.term.scroll_ledger().pushed(), since_clear: None, was_blank: false };
			self.view.set_max(history as f32);
			crate::pane::ease_output(&mut self.view, false, cut, output, 10, |_| None, |_| false);
			self.term.scroll_ledger_mut().clear();
		}

		// the selected line's text, and its row in the view
		fn at(&self) -> (String, i32) {
			let start = self.term.selection.as_ref().and_then(|sel| sel.to_range(&self.term)).expect("selected").start;
			let text = (0..8).map(|column| self.term.grid()[start.line][Column(column)].c).collect::<String>();
			(text.trim().into(), start.line.0 + self.view.target_lines().round() as i32)
		}
	}

	// A first search starts from the text on screen, however much came in below it
	// since the last frame. A match among those lines counts as out of view.
	// Test ID: dgypm
	#[test]
	#[cfg_attr(miri, ignore = "too slow under Miri")]
	fn a_search_counts_the_lines_no_frame_has_shown() {
		let _g = crate::config::test_store_lock();
		crate::config::update(crate::config::Settings::default());
		for waiting in [0, 1, 5, 12] {
			for (back, line) in [(true, "line 26"), (false, "line 24")] {
				let mut rig = Rig::new(1000, &[5, 24, 26, 55]);
				// rows 20 to 29
				rig.view.scroll_to(30.0);
				rig.print(&"\r\nnew".repeat(waiting));
				assert_eq!(rig.find(back), Some(Moved::Selection), "{waiting} waiting");
				rig.build(false);
				assert_eq!(rig.at(), (line.into(), if back { 6 } else { 4 }), "{waiting} waiting");
			}
			// on the last frame, and gone up since
			let mut rig = Rig::new(1000, &[51]);
			rig.print(&"\r\nnew".repeat(waiting));
			let moved = rig.find(true);
			assert_eq!(moved, Some(if waiting < 2 { Moved::Selection } else { Moved::View }), "{waiting} waiting");
			rig.build(false);
			let row = rig.at().1;
			assert!((0..10).contains(&row), "{waiting} waiting: row {row}");
		}
	}

	// Lines a search has counted aren't counted again by the next search or the next build, but the ones after it are.
	// Test ID: dgypn
	#[test]
	#[cfg_attr(miri, ignore = "too slow under Miri")]
	fn output_between_searches_is_counted_once() {
		let _g = crate::config::test_store_lock();
		crate::config::update(crate::config::Settings::default());
		for scrollback in [1000, 90] {
			for (first, second, third) in [(5, 0, 0), (0, 5, 0), (0, 0, 5), (3, 4, 5), (12, 12, 12)] {
				let what = format!("scrollback {scrollback}, {first}, {second}, {third} lines");
				let mut rig = Rig::new(scrollback, &[20, 40]);
				rig.print(&"\r\nnew".repeat(first));
				assert_eq!(rig.find(true), Some(Moved::View), "{what}");
				rig.print(&"\r\nnew".repeat(second));
				assert_eq!(rig.find(true), Some(Moved::View), "{what}");
				rig.print(&"\r\nnew".repeat(third));
				rig.build(false);
				assert_eq!(rig.at(), ("line 20".into(), 6), "{what}");
				// the next frames move it only by what comes after
				rig.print("\r\nnew\r\nnew");
				rig.build(false);
				assert_eq!(rig.at(), ("line 20".into(), 6), "{what}");
			}
		}
	}

	// Leaving the alt screen gives the scrollback back all at once, and none of
	// that is output the view has to move by.
	// Test ID: dgypp
	#[test]
	#[cfg_attr(miri, ignore = "too slow under Miri")]
	fn a_match_found_right_after_the_alt_screen_is_in_view() {
		let _g = crate::config::test_store_lock();
		crate::config::update(crate::config::Settings::default());
		let mut rig = Rig::new(1000, &[30]);
		rig.print("\x1b[?1049h");
		rig.build(true);
		assert_eq!(rig.view.max_lines(), 0.0);
		rig.print("\x1b[?1049l\r\nnew\r\nnew");
		assert_eq!(rig.find(true), Some(Moved::View));
		rig.build(true);
		assert_eq!(rig.at(), ("line 30".into(), 6));
	}

	// The jump to a match eases from the text on screen, so that has to stay put
	// until the ease moves it, with a handle drag told how far it went up.
	// Test ID: dgyq8
	#[test]
	#[cfg_attr(miri, ignore = "too slow under Miri")]
	fn a_search_jumps_from_the_text_on_screen() {
		let _g = crate::config::test_store_lock();
		crate::config::update(crate::config::Settings::default());
		for waiting in [0, 1, 5, 12] {
			let mut rig = Rig::new(1000, &[5]);
			rig.view.scroll_to(30.0);
			rig.view.snap();
			let kept = rig.view.kept();
			let gone_up = |rig: &Rig| (rig.view.visual_lines() - 30.0, (rig.view.kept() - kept) as f32);
			rig.print(&"\r\nnew".repeat(waiting));
			assert_eq!(rig.find(true), Some(Moved::View));
			assert_eq!(gone_up(&rig), (waiting as f32, waiting as f32), "{waiting} waiting");
			rig.build(false);
			assert_eq!(gone_up(&rig), (waiting as f32, waiting as f32), "{waiting} waiting, counted twice");
			rig.print("\r\nnew\r\nnew");
			rig.build(false);
			assert_eq!(gone_up(&rig), (waiting as f32 + 2.0, waiting as f32 + 2.0), "{waiting} waiting, then 2");
		}
	}

	// A jump can end at the bottom, where the view follows the output again. The lines the search counted on the way aren't new to that either, or the text hops up before it eases down. Same when a key or the wheel gets there before the next frame.
	// Test ID: dgz39
	#[test]
	#[cfg_attr(miri, ignore = "too slow under Miri")]
	fn a_jump_to_the_bottom_starts_from_the_text_on_screen() {
		let _g = crate::config::test_store_lock();
		crate::config::update(crate::config::Settings::default());
		for scrollback in [1000, 90] {
			for waiting in [0, 1, 5, 12] {
				for way in ["find", "key", "wheel"] {
					let what = format!("scrollback {scrollback}, {waiting} waiting, {way}");
					// the last screen is lines 50 to 59, and what's waiting goes below that
					let mut rig = Rig::new(scrollback, if way == "find" { &[] } else { &[5] });
					rig.view.scroll_to(30.0);
					rig.view.snap();
					rig.print(&"\r\nnew".repeat(waiting));
					if way == "find" {
						rig.print("\r\x1b[Kmark");
					}
					assert_eq!(rig.find(way != "find"), Some(Moved::View), "{what}");
					match way {
						"key" => rig.view.jump_bottom(),
						"wheel" => _ = rig.view.wheel(-200.0),
						_ => {}
					}
					assert!(rig.view.following(), "{what}");
					let up = 30.0 + waiting as f32;
					rig.build(false);
					assert_eq!(rig.view.visual_lines(), up, "{what}");
					// only what comes after moves it, and it still gets to the bottom
					rig.print("\r\nnew\r\nnew");
					rig.build(false);
					assert_eq!(rig.view.visual_lines(), up + 2.0, "{what}, then 2");
					for _ in 0..2000 {
						rig.view.advance(0.016);
					}
					assert_eq!(rig.view.visual_lines(), 0.0, "{what}");
				}
			}
		}
	}

	mod fuzz {
		use super::*;
		use crate::fuzz::{self, Rng};

		// Output, searches, wheels, clears and frames in any order. While the view is parked a match just found is in it, and a frame leaves it on its row.
		// Parked or on its way to the bottom, a frame moves the view by the lines it hasn't moved by yet and no more.
		fn check(rng: &mut Rng) {
			let mut rig = Rig::new(*rng.pick(&[1000, 200, 80]), &[5, 12, 24, 26, 40, 55]);
			let row = |rig: &Rig, waiting: usize| {
				let start = rig.term.selection.as_ref().and_then(|sel| sel.to_range(&rig.term))?.start;
				let above = (rig.view.target_lines() + waiting as f32).min(rig.term.history_size() as f32);
				Some(start.line.0 + above.round() as i32)
			};
			// lines gone up that the view hasn't moved by yet
			let mut waiting = 0;
			rig.view.scroll_to(rng.below(50) as f32);
			rig.view.snap();
			for _ in 0..12 {
				match rng.below(11) {
					0..4 => {
						let pushed = rig.term.scroll_ledger().pushed();
						rig.print(&if rng.chance(8) { "\x1b[H\x1b[2J".into() } else { "\r\nnew".repeat(rng.below(14)) });
						waiting += rig.term.scroll_ledger().pushed() - pushed;
					}
					4..6 => {
						let moved = rig.find(rng.chance(2));
						if moved == Some(Moved::View) {
							waiting = 0;
						}
						if moved.is_some() && !rig.view.following() {
							let row = row(&rig, waiting).expect("selected");
							assert!((0..10).contains(&row), "found on row {row}");
						}
					}
					6..8 => _ = rig.view.wheel(rng.below(81) as f32 - 40.0),
					_ => {
						let before = row(&rig, waiting).filter(|_| !rig.view.following());
						let visual = rig.view.visual_lines();
						rig.build(false);
						// close to the bottom the output ease has a floor of its own
						if visual >= 1.0 {
							assert_eq!(rig.view.visual_lines(), (visual + waiting as f32).min(rig.view.max_lines()), "{waiting} waiting");
						}
						waiting = 0;
						if before.is_some() {
							assert_eq!(row(&rig, 0), before, "a frame moved the match");
						}
					}
				}
			}
		}

		// Test ID: dgyq9
		#[test]
		#[cfg_attr(miri, ignore = "too slow under Miri")]
		fn a_match_stays_in_view_whatever_comes_between() {
			let _g = crate::config::test_store_lock();
			crate::config::update(crate::config::Settings::default());
			fuzz::soak("a_match_stays_in_view", |seed| check(&mut Rng::new(seed)));
		}
	}
}
