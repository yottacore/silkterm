// SPDX-License-Identifier: GPL-2.0-or-later
// Copyright © 2026 Jim Collier [ID: 2უNაɘ«҂թȹɤξπ๙¿ձϖ]

//! Finding text in a pane's screen and scrollback. The grid is searched one
//! unwrapped line at a time, up or down from a point, and the first line with a
//! match ends it. No window and no pane here; `pane/find.rs` moves the view.

use alacritty_terminal::Term;
use alacritty_terminal::grid::Dimensions;
use alacritty_terminal::index::{Column, Line, Point};
use alacritty_terminal::term::cell::{Cell, Flags};
use regex::{Regex, RegexBuilder};

/// What Find looks for, as its dialog has it.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Query {
	pub text: String,
	pub case: bool,
	pub regex: bool,
	pub word: bool,
	pub wrap: bool,
}

impl Default for Query {
	fn default() -> Self {
		Self { text: String::new(), case: false, regex: false, word: false, wrap: true }
	}
}

/// Why a query can't be searched for.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum BadQuery {
	Unreadable,
	TooBig,
}

/// A query ready to search with.
#[derive(Debug)]
pub struct Needle {
	re: Regex,
	// `$` has to match where the text ends, not where the grid does
	trim: bool,
	pub wrap: bool,
}

impl Query {
	pub fn compile(&self) -> Result<Needle, BadQuery> {
		let build = |pattern: &str| {
			RegexBuilder::new(pattern).case_insensitive(!self.case).build().map_err(|e| match e {
				regex::Error::CompiledTooBig(_) => BadQuery::TooBig,
				_ => BadQuery::Unreadable,
			})
		};
		let pattern = if self.regex { self.text.clone() } else { regex::escape(&self.text) };
		// On its own first: "a)(b" would read fine inside the group below.
		let mut re = build(&pattern)?;
		if self.word {
			// The half forms let "-foo" count as a word, where \b wants a letter first.
			let whole = |end: &str| build(&format!(r"\b{{start-half}}(?:{pattern}{end})\b{{end-half}}"));
			// It read fine alone, so what broke it is a (?x) comment at the end that ran on over the bracket. A line break ends one.
			re = whole("").or_else(|e| if e == BadQuery::TooBig { Err(e) } else { whole("\n") })?;
		}
		Ok(Needle { re, trim: self.regex, wrap: self.wrap })
	}
}

/// Which way to look, and from where. `Before` leaves its own point out and
/// `From` takes it in.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Seek {
	Before(Point),
	From(Point),
}

/// The nearest match that way, as its first and last cells. A wide character's
/// second cell isn't counted.
pub fn find<T>(term: &Term<T>, needle: &Needle, seek: Seek) -> Option<(Point, Point)> {
	let (top, bottom) = (term.topmost_line().0, term.bottommost_line().0);
	if term.columns() == 0 {
		return None;
	}
	let mut text = LineText::default();
	match seek {
		Seek::Before(limit) => {
			let home = limit.line.0.clamp(top, bottom);
			if let Some(hit) = up(term, needle, &mut text, home, top, |at| at < limit) {
				return Some(hit);
			}
			// round to the bottom, the line it began on last of all
			if needle.wrap { up(term, needle, &mut text, bottom, line_start(term, home, top), |_| true) } else { None }
		}
		Seek::From(limit) => {
			let home = limit.line.0.clamp(top, bottom);
			if let Some(hit) = down(term, needle, &mut text, home, bottom, |at| at >= limit) {
				return Some(hit);
			}
			if needle.wrap { down(term, needle, &mut text, top, home, |_| true) } else { None }
		}
	}
}

// Every unwrapped line from the one `row` is on up to the one `last` is on, and
// the last match in each that starts where `ok` allows.
fn up<T>(term: &Term<T>, needle: &Needle, text: &mut LineText, mut row: i32, last: i32, ok: impl Fn(Point) -> bool) -> Option<(Point, Point)> {
	let top = term.topmost_line().0;
	loop {
		let start = line_start(term, row, top);
		text.read(term, start, needle);
		if let Some(hit) = text.matches(needle).take_while(|hit| ok(hit.0)).last() {
			return Some(hit);
		}
		if start <= last {
			return None;
		}
		row = start - 1;
	}
}

fn down<T>(term: &Term<T>, needle: &Needle, text: &mut LineText, row: i32, last: i32, ok: impl Fn(Point) -> bool) -> Option<(Point, Point)> {
	let mut start = line_start(term, row, term.topmost_line().0);
	while start <= last {
		let end = text.read(term, start, needle);
		if let Some(hit) = text.matches(needle).find(|hit| ok(hit.0)) {
			return Some(hit);
		}
		start = end + 1;
	}
	None
}

fn wraps<T>(term: &Term<T>, row: i32) -> bool {
	term.grid()[Line(row)][term.last_column()].flags.contains(Flags::WRAPLINE)
}

fn line_start<T>(term: &Term<T>, mut row: i32, top: i32) -> i32 {
	while row > top && wraps(term, row - 1) {
		row -= 1;
	}
	row
}

// One unwrapped line's text as it's drawn, and the cell each part came from.
#[derive(Default)]
struct LineText {
	text: String,
	// where each cell's text begins, worked out only for a line with a match
	cells: Vec<(usize, Point)>,
}

impl LineText {
	// Reads the line that starts at `row`, and returns its last row.
	fn read<T>(&mut self, term: &Term<T>, row: i32, needle: &Needle) -> i32 {
		self.text.clear();
		self.cells.clear();
		let last = each_cell(term, row, |_, cell| push_drawn(&mut self.text, cell));
		if needle.trim {
			self.text.truncate(self.text.trim_end_matches(' ').len());
		}
		if needle.re.is_match(&self.text) {
			let mut at = String::with_capacity(self.text.len());
			each_cell(term, row, |point, cell| {
				self.cells.push((at.len(), point));
				push_drawn(&mut at, cell);
			});
		}
		last
	}

	fn matches<'a>(&'a self, needle: &'a Needle) -> impl Iterator<Item = (Point, Point)> + 'a {
		// no cells, no match
		let text = if self.cells.is_empty() { "" } else { &self.text };
		needle.re.find_iter(text).filter(|m| !m.is_empty()).map(|m| (self.cell_at(m.start()), self.cell_at(m.end() - 1)))
	}

	fn cell_at(&self, byte: usize) -> Point {
		self.cells[self.cells.partition_point(|(at, _)| *at <= byte) - 1].1
	}
}

// Every cell of the unwrapped line that starts at `row`, less the second halves
// of wide ones. Returns the line's last row.
fn each_cell<T>(term: &Term<T>, mut row: i32, mut visit: impl FnMut(Point, &Cell)) -> i32 {
	let bottom = term.bottommost_line().0;
	loop {
		for (column, cell) in term.grid()[Line(row)][..].iter().enumerate() {
			if !cell.flags.intersects(Flags::WIDE_CHAR_SPACER | Flags::LEADING_WIDE_CHAR_SPACER) {
				visit(Point::new(Line(row), Column(column)), cell);
			}
		}
		if row >= bottom || !wraps(term, row) {
			return row;
		}
		row += 1;
	}
}

fn push_drawn(text: &mut String, cell: &Cell) {
	if cell.flags.contains(Flags::HIDDEN) {
		text.push(' ');
		return;
	}
	text.push(crate::pane::render_char(cell.c));
	if let Some(marks) = cell.zerowidth() {
		text.extend(marks);
	}
}

#[cfg(test)]
pub mod tests {
	use super::*;
	use alacritty_terminal::event::VoidListener;
	use alacritty_terminal::term::Config;
	use alacritty_terminal::vte::ansi::Processor;

	pub fn term(columns: usize, screen_lines: usize, scrollback: usize, input: &str) -> Term<VoidListener> {
		let mut term = Term::new(Config { scrolling_history: scrollback, ..Config::default() }, &crate::term::TermDimensions { columns, screen_lines }, VoidListener);
		Processor::<alacritty_terminal::vte::ansi::StdSyncHandler>::new().advance(&mut term, input.as_bytes());
		term
	}

	pub fn plain(text: &str) -> Query {
		Query { text: text.into(), ..Query::default() }
	}

	fn regex(text: &str) -> Query {
		Query { regex: true, ..plain(text) }
	}

	fn at(line: i32, column: usize) -> Point {
		Point::new(Line(line), Column(column))
	}

	// Every match from the top down, as (line, first column, last line, last column).
	fn all<T>(term: &Term<T>, query: &Query) -> Vec<(i32, usize, i32, usize)> {
		let needle = Query { wrap: false, ..query.clone() }.compile().expect("the query reads");
		let mut seek = Seek::From(Point::new(term.topmost_line(), Column(0)));
		let mut out = Vec::new();
		while let Some((start, end)) = find(term, &needle, seek) {
			out.push((start.line.0, start.column.0, end.line.0, end.column.0));
			seek = Seek::From(Point::new(start.line, start.column + 1));
		}
		out
	}

	// Test ID: dgymt
	#[test]
	fn a_new_query_only_wraps_around() {
		let query = Query::default();
		assert!(query.wrap);
		assert!(!query.case && !query.regex && !query.word);
	}

	// Each option on its own, then together. Without the regex one the text is
	// taken as typed.
	// Test ID: dgymv
	#[test]
	#[cfg_attr(miri, ignore = "too slow under Miri")]
	fn each_option_does_what_it_says() {
		let term = term(40, 4, 10, "cat Cat concat a.c -cat- abc\r\n\u{c9}t\u{e9} \u{e9}t\u{e9}s cat_x");
		let starts = |query: &Query| all(&term, query).iter().map(|hit| (hit.0, hit.1)).collect::<Vec<_>>();
		assert_eq!(starts(&plain("cat")), [(0, 0), (0, 4), (0, 11), (0, 20), (1, 9)]);
		assert_eq!(starts(&Query { case: true, ..plain("Cat") }), [(0, 4)]);
		assert_eq!(starts(&Query { word: true, ..plain("cat") }), [(0, 0), (0, 4), (0, 20)]);
		assert_eq!(starts(&Query { word: true, case: true, ..plain("cat") }), [(0, 0), (0, 20)]);
		assert_eq!(starts(&plain("a.c")), [(0, 15)], "a dot is a dot");
		assert_eq!(starts(&regex("a.c")), [(0, 15), (0, 25)]);
		assert_eq!(starts(&Query { word: true, ..plain("-cat-") }), [(0, 19)], "a word needn't start with a letter");
		assert_eq!(starts(&Query { word: true, ..regex("cat|a") }), [(0, 0), (0, 4), (0, 15), (0, 20)], "the word test covers both halves");
		// words and case go past ASCII
		assert_eq!(starts(&Query { word: true, ..plain("\u{e9}t\u{e9}") }), [(1, 0)]);
		assert_eq!(starts(&Query { word: true, case: true, ..plain("\u{e9}t\u{e9}") }), []);
	}

	// Text the terminal wrapped is one line, so a match can cross the edge, and
	// ^ and $ mean the ends of what was printed rather than of a row.
	// Test ID: dgymw
	#[test]
	#[cfg_attr(miri, ignore = "too slow under Miri")]
	fn a_wrapped_line_is_searched_as_one() {
		let term = term(10, 6, 10, "0123456789abcdef\r\nsecond  \r\n\r\nend");
		assert_eq!(all(&term, &plain("89ab")), [(0, 8, 1, 1)]);
		assert_eq!(all(&term, &regex("^0.*f$")), [(0, 0, 1, 5)]);
		assert_eq!(all(&term, &regex("^a")), []);
		assert_eq!(all(&term, &regex("d$")), [(2, 5, 2, 5), (4, 2, 4, 2)], "blanks after the text don't count");
		assert_eq!(all(&term, &plain("second  ")), [(2, 0, 2, 7)], "but can be looked for as typed");
		assert_eq!(all(&term, &plain("fsecond")), [], "a line break isn't crossed");
	}

	// A wide character is one character in 2 cells, whether it fits the row or
	// goes over to the next. A combining mark is part of its cell.
	// Test ID: dgymx
	#[test]
	#[cfg_attr(miri, ignore = "too slow under Miri")]
	fn wide_and_combining_characters_match_as_text() {
		let term = term(6, 5, 10, "a\u{4e16}\u{754c}b\r\nabcde\u{4e16}x\r\ncafe\u{301}s");
		assert_eq!(all(&term, &plain("\u{4e16}\u{754c}")), [(0, 1, 0, 3)]);
		assert_eq!(all(&term, &plain("\u{754c}b")), [(0, 3, 0, 5)]);
		assert_eq!(all(&term, &plain("e\u{4e16}x")), [(1, 4, 2, 2)], "past the blank cell it left at the edge");
		assert_eq!(all(&term, &plain("fe\u{301}s")), [(3, 2, 3, 4)]);
		assert_eq!(all(&term, &plain("\u{301}")), [(3, 3, 3, 3)]);
	}

	// Test ID: dgymy
	#[test]
	#[cfg_attr(miri, ignore = "too slow under Miri")]
	fn what_isnt_drawn_isnt_found() {
		let term = term(30, 3, 10, "a\tb \x1b[8msecret\x1b[0m end");
		assert_eq!(all(&term, &plain("secret")), []);
		assert_eq!(all(&term, &plain("a       b")), [(0, 0, 0, 8)], "a tab is the blanks it shows as");
	}

	// Up and down from a point, round either end, and off with no wrap.
	// Test ID: dgymz
	#[test]
	#[cfg_attr(miri, ignore = "too slow under Miri")]
	fn a_search_goes_both_ways_and_round_the_ends() {
		// 6 lines in 3 rows, so the first 3 are in the scrollback
		let term = term(10, 3, 10, "x1 x2\r\n-\r\nx3\r\n-\r\nx4\r\n-");
		assert_eq!(term.topmost_line(), Line(-3));
		let go = |wrap, seek| find(&term, &Query { wrap, ..plain("x") }.compile().unwrap(), seek).map(|hit| hit.0);
		assert_eq!(go(true, Seek::Before(at(3, 0))), Some(at(1, 0)));
		assert_eq!(go(true, Seek::Before(at(1, 0))), Some(at(-1, 0)));
		assert_eq!(go(true, Seek::Before(at(-1, 0))), Some(at(-3, 3)), "the last on its line first");
		assert_eq!(go(true, Seek::Before(at(-3, 3))), Some(at(-3, 0)), "the oldest line");
		assert_eq!(go(true, Seek::Before(at(-3, 0))), Some(at(1, 0)), "round to the newest");
		assert_eq!(go(false, Seek::Before(at(-3, 0))), None);
		assert_eq!(go(true, Seek::From(at(-3, 1))), Some(at(-3, 3)));
		assert_eq!(go(true, Seek::From(at(-3, 4))), Some(at(-1, 0)));
		assert_eq!(go(true, Seek::From(at(1, 1))), Some(at(-3, 0)), "round to the oldest");
		assert_eq!(go(false, Seek::From(at(1, 1))), None);
		// the only match there is comes round to itself
		let one = plain("x4").compile().unwrap();
		assert_eq!(find(&term, &one, Seek::Before(at(1, 0))).map(|hit| hit.0), Some(at(1, 0)));
		assert_eq!(find(&term, &one, Seek::From(at(1, 1))).map(|hit| hit.0), Some(at(1, 0)));
	}

	// Test ID: dgyn0
	#[test]
	#[cfg_attr(miri, ignore = "too slow under Miri")]
	fn a_bad_expression_is_told_apart_from_no_match() {
		let bad = |query: Query| query.compile().err();
		assert_eq!(bad(regex("a(")), Some(BadQuery::Unreadable));
		assert_eq!(bad(Query { word: true, ..regex("a)(b") }), Some(BadQuery::Unreadable), "not even inside the word test's group");
		assert_eq!(bad(regex(r"(\w{500}){500}")), Some(BadQuery::TooBig));
		assert_eq!(bad(plain("a(")), None);
		let term = term(10, 2, 0, "aaxxb");
		assert_eq!(all(&term, &regex("x*")), [(0, 2, 0, 3)], "an empty match isn't one");
	}

	// A comment at the end of an expression ran on over the word test's bracket.
	// Test ID: dgypq
	#[test]
	#[cfg_attr(miri, ignore = "too slow under Miri")]
	fn whole_word_takes_any_expression_that_reads() {
		let term = term(40, 3, 0, "mark marks a mark\r\nmark # note");
		let word = |text: &str| Query { word: true, ..regex(text) };
		let starts = |query: &Query| all(&term, query).iter().map(|hit| (hit.0, hit.1)).collect::<Vec<_>>();
		for text in ["(?x)mark # note", "(?x) mark # note)", "(?x: ma )(?x)rk #", "(?x)mark # one\n # two", "(?x)mark"] {
			assert_eq!(starts(&word(text)), [(0, 0), (0, 13), (1, 0)], "{text:?}");
		}
		assert_eq!(starts(&word("mark # note")), [(1, 0)], "not a comment without the x");
		assert_eq!(word("(?x)a( # note").compile().err(), Some(BadQuery::Unreadable));
	}

	mod fuzz {
		use super::*;
		use crate::fuzz::{self, Rng};

		#[rustfmt::skip]
		const PIECES: [&str; 14] = ["a", "b", "ab", "A", " ", "  ", "-", "_", "\u{4e16}", "e\u{301}", "\r\n", "\r\n", "\t", "\u{1f600}"];
		const QUERIES: [&str; 14] = ["a", "ab", "b a", "\u{4e16}", "e", "a*", "a|b", "^a", "b$", ".", r"\w+", "[^ ]+", "(a", r"\b"];

		// Every point is on the grid, up finds what down finds in reverse, and
		// with 2 matches or more a step up and one down is no step at all.
		fn check(rng: &mut Rng) {
			let (columns, lines) = (2 + rng.below(12), 1 + rng.below(5));
			let printed: String = (0..rng.below(80)).map(|_| *rng.pick(&PIECES)).collect();
			let term = term(columns, lines, rng.below(12), &printed);
			let query = Query { text: (*rng.pick(&QUERIES)).into(), case: rng.chance(2), regex: rng.chance(2), word: rng.chance(3), wrap: true };
			let Ok(needle) = query.compile() else {
				return;
			};
			let down = all(&term, &query);
			for &(first, from, last, to) in &down {
				assert!(term.topmost_line().0 <= first && last <= term.bottommost_line().0 && from < columns && to < columns, "{query:?} in {printed:?}");
				assert!((first, from) <= (last, to));
			}
			let once = Query { wrap: false, ..query.clone() }.compile().unwrap();
			let mut up = Vec::new();
			let mut seek = Seek::Before(at(term.screen_lines() as i32, 0));
			while let Some((start, end)) = find(&term, &once, seek) {
				up.insert(0, (start.line.0, start.column.0, end.line.0, end.column.0));
				seek = Seek::Before(start);
			}
			assert_eq!(up, down, "{query:?} in {printed:?}");
			if down.len() < 2 {
				return;
			}
			let here = rng.pick(&down);
			let here = at(here.0, here.1);
			let back = find(&term, &needle, Seek::Before(here)).expect("wraps").0;
			assert_ne!(back, here);
			assert_eq!(find(&term, &needle, Seek::From(at(back.line.0, back.column.0 + 1))).map(|hit| hit.0), Some(here), "{query:?} in {printed:?}");
		}

		// Test ID: dgyn1
		#[test]
		#[cfg_attr(miri, ignore = "too slow under Miri")]
		fn up_and_down_find_the_same_matches() {
			fuzz::soak("find", |seed| check(&mut Rng::new(seed)));
		}
	}
}
