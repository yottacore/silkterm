// SPDX-License-Identifier: GPL-2.0-or-later
// Copyright © 2026 Jim Collier [ID: 2უNაɘ«҂թȹɤξπ๙¿ձϖ]

//! Characters drawn as quads rather than taken from a font: the block elements and the 4 powerline separators.
//!
//! They only look right when they meet the next cell exactly. A cell is a fraction of a pixel wide in most fonts, so a font's own blocks get a soft edge at each join, which shows as a faint line. Quads share their edges with the cell backgrounds. The separators also need no patched font this way.
//!
//! The shades (U+2591 to U+2593) stay with the font, since they're a pattern rather than a solid.

use crate::gfx::{QuadMode, RectInstance};

/// Is `c` drawn here, so the text run leaves a space for it?
pub fn drawn(c: char) -> bool {
	matches!(c, '\u{2580}'..='\u{2590}' | '\u{2594}'..='\u{259F}') || separator(c).is_some()
}

/// A separator joins 2 backgrounds, so its color has to match the one beside it. The contrast floor for text would change it.
pub fn keeps_color(c: char) -> bool {
	separator(c).is_some()
}

// What the shader's separator mode takes in params.y.
fn separator(c: char) -> Option<f32> {
	match c {
		'\u{E0B0}' => Some(0.0), // solid, pointing right
		'\u{E0B1}' => Some(1.0), // line, pointing right
		'\u{E0B2}' => Some(2.0), // solid, pointing left
		'\u{E0B3}' => Some(3.0), // line, pointing left
		_ => None,
	}
}

// The parts of a cell a block element fills, in eighths: left, top, right, bottom.
fn parts(c: char) -> ([[u8; 4]; 2], usize) {
	const UPPER_LEFT: [u8; 4] = [0, 0, 4, 4];
	const UPPER_RIGHT: [u8; 4] = [4, 0, 8, 4];
	const LOWER_LEFT: [u8; 4] = [0, 4, 4, 8];
	const LOWER_RIGHT: [u8; 4] = [4, 4, 8, 8];
	const UPPER: [u8; 4] = [0, 0, 8, 4];
	const LOWER: [u8; 4] = [0, 4, 8, 8];
	const NONE: [u8; 4] = [0; 4];
	let one = |part| ([part, NONE], 1);
	match c {
		'\u{2580}' => one(UPPER),
		// lower 1/8 up to the full block
		'\u{2581}'..='\u{2588}' => one([0, 8 - (c as u32 - 0x2580) as u8, 8, 8]),
		// left 7/8 down to 1/8
		'\u{2589}'..='\u{258F}' => one([0, 0, (0x2590 - c as u32) as u8, 8]),
		'\u{2590}' => one([4, 0, 8, 8]),
		'\u{2594}' => one([0, 0, 8, 1]),
		'\u{2595}' => one([7, 0, 8, 8]),
		'\u{2596}' => one(LOWER_LEFT),
		'\u{2597}' => one(LOWER_RIGHT),
		'\u{2598}' => one(UPPER_LEFT),
		'\u{2599}' => ([UPPER_LEFT, LOWER], 2),
		'\u{259A}' => ([UPPER_LEFT, LOWER_RIGHT], 2),
		'\u{259B}' => ([UPPER, LOWER_LEFT], 2),
		'\u{259C}' => ([UPPER, LOWER_RIGHT], 2),
		'\u{259D}' => one(UPPER_RIGHT),
		'\u{259E}' => ([UPPER_RIGHT, LOWER_LEFT], 2),
		'\u{259F}' => ([UPPER_RIGHT, LOWER], 2),
		_ => ([NONE, NONE], 0),
	}
}

// An edge `eighths` of the way along a cell side of `len`, on a whole pixel from its start. The far side stays exact, since the next cell starts there. A thin part never rounds away to nothing.
fn edge(eighths: u8, len: f32) -> f32 {
	match eighths {
		0 => 0.0,
		8 => len,
		_ => (len * f32::from(eighths) / 8.0).round().clamp(1.0, (len - 1.0).max(1.0)),
	}
}

/// Add the quads for `c` in the cell at `pos`. `clip` is the top and bottom a sliding region may draw between. A block is cut to it, and a separator that crosses it is left out, since a cut one would be squashed into what's left.
pub fn push(c: char, color: [f32; 4], pos: [f32; 2], size: [f32; 2], clip: Option<(f32, f32)>, out: &mut Vec<RectInstance>) {
	let (clip_t, clip_b) = clip.unwrap_or((f32::MIN, f32::MAX));
	if let Some(kind) = separator(c) {
		if pos[1] >= clip_t && pos[1] + size[1] <= clip_b {
			out.push(RectInstance { pos, size, color, params: [QuadMode::Separator.code(), kind] });
		}
		return;
	}
	let (list, count) = parts(c);
	for part in &list[..count] {
		let (left, right) = (pos[0] + edge(part[0], size[0]), pos[0] + edge(part[2], size[0]));
		let top = (pos[1] + edge(part[1], size[1])).max(clip_t);
		let bottom = (pos[1] + edge(part[3], size[1])).min(clip_b);
		if bottom > top {
			out.push(RectInstance { pos: [left, top], size: [right - left, bottom - top], color, ..Default::default() });
		}
	}
}

#[cfg(test)]
mod tests {
	use super::*;

	const CELL: [f32; 2] = [8.4, 17.0];

	fn quads(c: char, clip: Option<(f32, f32)>) -> Vec<RectInstance> {
		let mut out = Vec::new();
		push(c, [1.0; 4], [0.0, 0.0], CELL, clip, &mut out);
		out
	}

	// Test ID: dgzfe
	#[test]
	fn every_drawn_character_has_a_quad_inside_its_cell_and_no_other_does() {
		for c in ('\u{2500}'..='\u{2600}').chain('\u{E0A0}'..='\u{E0D4}') {
			let made = quads(c, None);
			assert_eq!(!made.is_empty(), drawn(c), "{c:?}");
			for quad in made {
				assert!(quad.size[0] >= 1.0 && quad.size[1] >= 1.0, "{c:?} is too thin: {:?}", quad.size);
				assert!(quad.pos[0] >= 0.0 && quad.pos[0] + quad.size[0] <= CELL[0] + 1e-4, "{c:?}: {quad:?}");
				assert!(quad.pos[1] >= 0.0 && quad.pos[1] + quad.size[1] <= CELL[1] + 1e-4, "{c:?}: {quad:?}");
			}
		}
		assert!(!drawn('\u{2591}') && !drawn('\u{2592}') && !drawn('\u{2593}'), "the shades are the font's");
	}

	// Which quarters each quadrant character fills, read back from its quads.
	// Test ID: dgzff
	#[test]
	fn the_blocks_fill_the_parts_their_names_say() {
		let fills = |c: char, x: f32, y: f32| quads(c, None).iter().any(|q| x >= q.pos[0] && x < q.pos[0] + q.size[0] && y >= q.pos[1] && y < q.pos[1] + q.size[1]);
		let quarters = |c: char| [(2.0, 4.0), (6.0, 4.0), (2.0, 13.0), (6.0, 13.0)].map(|(x, y)| fills(c, x, y));
		let (o, x) = (false, true);
		#[rustfmt::skip]
		let table = [
			('▀', [x, x, o, o]), ('▄', [o, o, x, x]), ('█', [x, x, x, x]), ('▌', [x, o, x, o]), ('▐', [o, x, o, x]),
			('▖', [o, o, x, o]), ('▗', [o, o, o, x]), ('▘', [x, o, o, o]), ('▙', [x, o, x, x]), ('▚', [x, o, o, x]),
			('▛', [x, x, x, o]), ('▜', [x, x, o, x]), ('▝', [o, x, o, o]), ('▞', [o, x, x, o]), ('▟', [o, x, x, x]),
		];
		for (c, want) in table {
			assert_eq!(quarters(c), want, "{c}");
		}
		let heights: Vec<f32> = "▁▂▃▄▅▆▇█".chars().map(|c| quads(c, None)[0].size[1]).collect();
		assert!(heights.windows(2).all(|w| w[0] < w[1]), "{heights:?}");
		let widths: Vec<f32> = "▏▎▍▌▋▊▉█".chars().map(|c| quads(c, None)[0].size[0]).collect();
		assert!(widths.windows(2).all(|w| w[0] < w[1]), "{widths:?}");
		assert_eq!((quads('▔', None)[0].pos[1], quads('▁', None)[0].pos[1] + quads('▁', None)[0].size[1]), (0.0, CELL[1]));
		assert!(quads('▕', None)[0].pos[0] > 6.0);
	}

	// Test ID: dgzfg
	#[test]
	fn a_sliding_region_cuts_a_block_and_drops_a_separator() {
		let cut = quads('█', Some((5.0, 12.0)));
		assert_eq!((cut[0].pos[1], cut[0].size[1]), (5.0, 7.0));
		assert!(quads('█', Some((20.0, 30.0))).is_empty());
		assert!(quads('\u{E0B0}', Some((5.0, 30.0))).is_empty());
		assert_eq!(quads('\u{E0B0}', Some((0.0, 17.0))).len(), 1);
	}
}
