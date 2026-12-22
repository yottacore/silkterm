// SPDX-License-Identifier: GPL-2.0-or-later
// Copyright © 2026 Jim Collier [ID: 2უNაɘ«҂թȹɤξπ๙¿ձϖ]

//! Text and cursor colors taken from the wallpaper (`colors.from_wallpaper`).
//!
//! There are 2 halves, worked out separately, since harmony and legibility are
//! separate problems:
//!
//! - Lightness comes from how bright the background gets. A photo's brightness
//!   varies per cell, so white text readable over a dark sky vanishes into a
//!   cloud. The text is placed the contrast floor away from the field's bright end.
//!   Over a field that's dark all over it eases off a little from the theme's own.
//! - Hue comes from the image's dominant hue, rotated to its complement, at low
//!   chroma. The cursor takes a further third of the circle, the way every
//!   built-in theme's cursor sits against its foreground.
//!
//! `summarize` runs on the wallpaper worker, where the prepared pixels are, and
//! reduces an image to a short summary. `derive` is pure and runs wherever the live
//! settings are, so a theme change re-colors the text with no second decode.
//!
//! This can't guarantee the floor. Over the bundled pack of 104 images, one
//! foreground clears a 0.45 gap on all of them at the default 10% visibility, on
//! about two thirds at 35%, and on a fifth at 100%. Past that no color exists,
//! since the field's own bright end is inside the floor of white. The scrim covers
//! the rest.

use crate::config::{self, LUMA, Settings};
use crate::palette::{from_oklab, to_oklab, to_oklab_linear};

// The summary grid. One sample per terminal cell is the right footprint, since
// a glyph covers a cell and that average is what its legibility is decided by.
// Finer sampling chases single bright specks: measured over the bundled pack,
// 300x80 moves the bright-end percentile by at most 0.015 Oklab L against this,
// and a quarter of that grid moves it by 0.13.
const GRID_W: usize = 150;
const GRID_H: usize = 40;

// Where the bright and dark ends are read. They aren't the extremes, since one
// specular highlight would drag the text to white on any image with a sun in it,
// and the scrim covers the last few cells.
const HI_PCT: f32 = 0.95;
const LO_PCT: f32 = 0.05;

// A tint rather than a color. A saturated foreground is tiring to read and makes
// a complement "vibrate" against its ground. Every theme gets the same gentle
// tint, so a monochrome theme's vivid foreground doesn't come back as vivid
// yellow.
const MAX_CHROMA: f32 = 0.06;

// Below this mean chroma an image has no hue worth complementing, and the theme's
// own hue is kept instead. Of the bundled pack, 6 are under it.
const MIN_CHROMA: f32 = 0.02;

// How far round the cursor sits from the text. A third of the circle, which is
// what SilkTerm's and Pastel's cursors already are.
const CURSOR_ROTATE: f32 = 120.0;

// How far the text eases toward the background when the field is close to it all
// over, in Oklab L. Full brightness glares on black. Dark text on paper is hard
// enough to see already, so it gets much less.
const EASE_DARK: f32 = 0.055;
const EASE_LIGHT: f32 = 0.02;

// Light text is never eased below this, about #c0c0c0. The usual terminal gray is dimmer.
const EASED_MIN: f32 = 0.81;

// Where the easing starts and where it's all in. Read at the field's far end, so
// one bright strip is enough to stop it.
const DARK_FIELD: (f32, f32) = (0.36, 0.20);
const LIGHT_FIELD: (f32, f32) = (0.75, 0.90);

// The same for going back to the theme's own hue and chroma. On black there's no
// picture left to harmonize with.
const BLACK_FIELD: (f32, f32) = (0.25, 0.15);

/// How many evenly spaced quantiles of each channel a summary keeps.
pub const SPREAD: usize = 16;

/// The numbers the derivation needs from one image. There are few enough that the
/// live settings can store them and derive again on a theme change without
/// decoding anything.
#[derive(Clone, Copy, PartialEq, Debug)]
pub struct Summary {
	// Per-cell linear luma at the bright and dark ends, alpha premultiplied.
	pub luma_hi: f32,
	pub luma_lo: f32,
	/// And the mean of the same grid. Only the visibility ramp reads it, which
	/// wants how bright the picture is overall rather than where its ends are.
	pub luma_mean: f32,
	/// Each linear channel of the same grid at SPREAD evenly spaced quantiles,
	/// darkest first, taken one channel at a time. The halo match averages over
	/// these, since an average over the picture isn't the picture's average once
	/// the sRGB curve is applied, and both renderers work a channel at a time
	/// (`visibility::halo_match`).
	pub spread: [[f32; 3]; SPREAD],
	/// Mean alpha, so the share of a cell the image doesn't cover can be given
	/// back to the background color. 1.0 for every ordinary photo.
	pub alpha: f32,

	// Chroma-weighted dominant hue, degrees in Oklab's a/b plane, and the mean
	// per-cell chroma behind it.
	pub hue: f32,
	pub chroma: f32,
	/// The visibility this image is drawn at, its own tag folded in already. Baked
	/// in rather than read live because changing the slider reloads the wallpaper
	/// anyway, where changing the theme doesn't.
	pub opacity: f32,
}

/// Reduce a prepared wallpaper to a `Summary`. `opacity` is what the image will
/// be drawn at.
pub fn summarize(img: &image::RgbaImage, opacity: f32) -> Summary {
	let (w, h) = (img.width() as usize, img.height() as usize);
	if w == 0 || h == 0 {
		return empty_summary(opacity);
	}
	let mut sum = vec![[0.0f32; 4]; GRID_W * GRID_H];
	let mut count = vec![0u32; GRID_W * GRID_H];
	// One pass, box-averaging into the grid in linear light. An sRGB-space
	// average darkens, the same reason the blur works in linear.
	for (x, y, px) in img.enumerate_pixels() {
		let gx = (x as usize * GRID_W / w).min(GRID_W - 1);
		let gy = (y as usize * GRID_H / h).min(GRID_H - 1);
		let cell = gy * GRID_W + gx;
		let a = f32::from(px[3]) / 255.0;
		let bin = &mut sum[cell];
		for c in 0..3 {
			bin[c] += config::to_linear(px[c]) * a;
		}
		bin[3] += a;
		count[cell] += 1;
	}

	let mut lumas: Vec<f32> = Vec::with_capacity(GRID_W * GRID_H);
	let mut channels: [Vec<f32>; 3] = std::array::from_fn(|_| Vec::with_capacity(GRID_W * GRID_H));
	let (mut a_sum, mut a_n) = (0.0f64, 0u32);
	// Chroma-weighted hue histogram, one bin a degree. A mean color doesn't work,
	// since opposite hues cancel, and 17 of the bundled pack average to a near-gray
	// whose hue is noise.
	let mut hist = [0.0f32; 360];
	let mut chroma_sum = 0.0f64;
	for (bin, &n) in sum.iter().zip(count.iter()) {
		if n == 0 {
			continue;
		}
		let n = n as f32;
		let rgb = [bin[0] / n, bin[1] / n, bin[2] / n];
		// luma rather than Oklab L because it's affine under the alpha composite,
		// which is what lets a percentile taken on the image alone survive being
		// composited over a background color later
		lumas.push(rgb[0] * LUMA[0] + rgb[1] * LUMA[1] + rgb[2] * LUMA[2]);
		for (channel, value) in channels.iter_mut().zip(rgb) {
			channel.push(value);
		}
		a_sum += f64::from(bin[3] / n);
		a_n += 1;
		let (_, a, b) = to_oklab_linear(rgb);
		let chroma = a.hypot(b);
		chroma_sum += f64::from(chroma);
		let hue = b.atan2(a).to_degrees().rem_euclid(360.0);
		hist[hue as usize % 360] += chroma;
	}
	if lumas.is_empty() {
		return empty_summary(opacity);
	}
	lumas.sort_by(f32::total_cmp);
	for channel in &mut channels {
		channel.sort_by(f32::total_cmp);
	}
	let cells = a_n.max(1) as f64;
	let mean = (lumas.iter().map(|&x| f64::from(x)).sum::<f64>() / lumas.len() as f64) as f32;
	Summary {
		luma_hi: pct(&lumas, HI_PCT),
		luma_lo: pct(&lumas, LO_PCT),
		luma_mean: mean,
		spread: std::array::from_fn(|i| {
			let at = (i as f32 + 0.5) / SPREAD as f32;
			[pct(&channels[0], at), pct(&channels[1], at), pct(&channels[2], at)]
		}),
		alpha: (a_sum / cells) as f32,
		hue: dominant_hue(&hist),
		chroma: (chroma_sum / cells) as f32,
		opacity: opacity.clamp(0.0, 1.0),
	}
}

// The summary of an image with no pixels to read.
fn empty_summary(opacity: f32) -> Summary {
	Summary { luma_hi: 0.0, luma_lo: 0.0, luma_mean: 0.0, spread: [[0.0; 3]; SPREAD], alpha: 1.0, hue: 0.0, chroma: 0.0, opacity }
}

fn pct(sorted: &[f32], p: f32) -> f32 {
	let i = ((sorted.len() - 1) as f32 * p).round() as usize;
	sorted[i.min(sorted.len() - 1)]
}

// The hue whose 30-degree neighborhood has the most chroma. The window is
// what stops a gradient from splitting its own weight across a dozen bins.
fn dominant_hue(hist: &[f32; 360]) -> f32 {
	let mut best = (0.0f32, 0usize);
	for centre in 0..360 {
		let mut weight = 0.0;
		for off in -14i32..=15 {
			weight += hist[(centre as i32 + off).rem_euclid(360) as usize];
		}
		if weight > best.0 {
			best = (weight, centre);
		}
	}
	best.1 as f32
}

// A gray's Oklab lightness from its linear luma. The 3 L coefficients sum to
// 1, so for a neutral the whole transform is one cube root.
fn gray_lightness(luma: f32) -> f32 {
	luma.max(0.0).cbrt()
}

// 0 at the first end, 1 at the second, whichever way round they are.
fn ramp((from, to): (f32, f32), x: f32) -> f32 {
	((x - from) / (to - from)).clamp(0.0, 1.0)
}

// Oklab a/b from a hue in degrees and a chroma.
fn ab(hue: f32, chroma: f32) -> (f32, f32) {
	let rad = hue.to_radians();
	(chroma * rad.cos(), chroma * rad.sin())
}

// A color at this lightness and hue, with the chroma pulled in until it fits.
// `from_oklab` clamps channels sRGB can't reach, which quietly costs lightness.
// Here the lightness is the legibility, so chroma gives way instead, the same way
// CSS Color 4 maps into gamut. A gray always fits, so the search always ends.
fn at_lightness(lightness: f32, hue: f32, chroma: f32) -> [u8; 3] {
	// A byte's worth of lightness at the pale end is about this, so asking for
	// more precision than this only chases the quantization.
	const FITS: f32 = 0.006;
	let built = |c: f32| {
		let (a, b) = ab(hue, c);
		let out = from_oklab(lightness, a, b);
		(((to_oklab(out).0 - lightness).abs() <= FITS), out)
	};
	if let (true, out) = built(chroma) {
		return out;
	}
	let (mut lo, mut hi) = (0.0f32, chroma);
	for _ in 0..12 {
		let mid = 0.5 * (lo + hi);
		if built(mid).0 {
			lo = mid;
		} else {
			hi = mid;
		}
	}
	built(lo).1
}

fn hue_chroma(c: [u8; 3]) -> (f32, f32) {
	let (_, a, b) = to_oklab(c);
	(b.atan2(a).to_degrees().rem_euclid(360.0), a.hypot(b))
}

// The background behind a glyph as a linear luma: the wallpaper pass's own blend,
// with the image's luma standing in for its color. Light mode mixes differently
// from dark, so `mix` says which one (visibility.rs). Where the image doesn't
// cover its pixel the background shows through first, so the picture is filled
// with it before the 2 are mixed.
fn field_luma(sum: &Summary, image_luma: f32, bg: [u8; 3], mix: crate::visibility::Mix) -> f32 {
	let bg = config::luma(bg);
	let filled = image_luma + bg * (1.0 - sum.alpha.clamp(0.0, 1.0));
	mix.field(filled, bg)
}

// The cursor whose plate comes out at `plate_target` over a field of
// `behind_luma`.
//
// It's searched rather than solved, since the plate blends in linear light, the
// floor is in Oklab lightness, and a tinted color's luma isn't its lightness.
// Bisection places it inside a byte in 16 rounds, once a picture rather than per
// frame. Where the field is already brighter than the target the search ends at
// black. `alpha` is the plate's, which is stronger over a light theme
// (`pane::cursor_alpha`).
//
// The field is taken as a neutral at its summarized luma, and
// `the_neutral_field_model_stays_inside_a_tolerance` bounds what that costs on a
// strongly tinted picture.
fn cursor_for(plate_target: f32, behind_luma: f32, alpha: f32, hue: f32, chroma: f32) -> [u8; 3] {
	let plate_of = |cursor_l: f32| {
		let c = at_lightness(cursor_l, hue, chroma);
		let mix = |k: usize| config::to_linear(c[k]) * alpha + behind_luma * (1.0 - alpha);
		to_oklab_linear([mix(0), mix(1), mix(2)]).0
	};
	let (mut lo, mut hi) = (0.0f32, 1.0f32);
	for _ in 0..16 {
		let mid = 0.5 * (lo + hi);
		if plate_of(mid) < plate_target {
			lo = mid;
		} else {
			hi = mid;
		}
	}
	at_lightness(0.5 * (lo + hi), hue, chroma)
}

impl Summary {
	/// How bright the picture is, for the visibility ramp: its overall level and
	/// its bright end, which is where glare comes from.
	pub fn picture(&self) -> (f32, f32) {
		(self.luma_mean, self.luma_hi)
	}
}

/// The derived pair. `None` in `Settings::wallpaper_derived` means the theme's
/// own colors stand.
#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub struct Derived {
	pub fg: [u8; 3],
	pub cursor: [u8; 3],
}

/// Text and cursor for this image under these settings. Pure, so the same
/// wallpaper gives the same answer on any box and a test needs no pixels.
pub fn derive(sum: &Summary, settings: &Settings) -> Derived {
	let floor = settings.min_contrast().clamp(0.0, 1.0);
	let bg = settings.bg;
	let (fg, cursor) = (settings.fg, settings.cursor);
	let mix = crate::visibility::wallpaper_mix(settings, sum.opacity, Some(sum.picture()));
	let hi = gray_lightness(field_luma(sum, sum.luma_hi, bg, mix));
	let lo = gray_lightness(field_luma(sum, sum.luma_lo, bg, mix));

	// Which side the text sits on is the theme's, never the image's. A light
	// theme that flipped to light text because a photo was dark would stop being
	// the theme that was chosen.
	let (fg_l, (fg_h, fg_c)) = (to_oklab(fg).0, hue_chroma(fg));
	let light_text = fg_l >= to_oklab(bg).0;

	// The theme's own lightness, eased a little over a field that's dark or light all over, unless the field's near end needs more room than that.
	let eased = if light_text { (fg_l - EASE_DARK * ramp(DARK_FIELD, hi)).max(EASED_MIN.min(fg_l)) } else { fg_l + EASE_LIGHT * ramp(LIGHT_FIELD, lo) };
	let target = if light_text { (hi + floor).max(eased) } else { (lo - floor).min(eased) }.clamp(0.0, 1.0);

	// Hue from the image's complement, chroma held to a tint. An image with no hue in it keeps the theme's, and so does a field that's about black, where the theme has one.
	let hue = if sum.chroma >= MIN_CHROMA { (sum.hue + 180.0).rem_euclid(360.0) } else { fg_h };
	let own = if light_text && fg_c >= MIN_CHROMA { ramp(BLACK_FIELD, hi) } else { 0.0 };
	let chroma = fg_c.min(MAX_CHROMA);
	let (hue, chroma) = if own > 0.0 {
		let (tint, theme) = (ab(hue, chroma), ab(fg_h, fg_c));
		let (a, b) = (tint.0 + (theme.0 - tint.0) * own, tint.1 + (theme.1 - tint.1) * own);
		(b.atan2(a).to_degrees().rem_euclid(360.0), a.hypot(b))
	} else {
		(hue, chroma)
	};
	let out_fg = at_lightness(target, hue, chroma);

	// The cursor is a plate with the glyph's own color on top, so the text has to
	// clear the same floor on it. The plate goes exactly the floor away from the
	// text, the furthest it can sit from the field and still show the glyph, and this
	// finds the cursor that draws it. It's solved against the field's bright end, so
	// a darker cell only widens the gap.
	let plate = if light_text { target - floor } else { target + floor }.clamp(0.0, 1.0);
	let out_cursor = cursor_for(plate, field_luma(sum, sum.luma_hi, bg, mix), if light_text { crate::pane::CURSOR_ALPHA } else { crate::pane::CURSOR_ALPHA_LIGHT }, (hue + CURSOR_ROTATE).rem_euclid(360.0), hue_chroma(cursor).1.min(MAX_CHROMA));

	Derived { fg: out_fg, cursor: out_cursor }
}

#[cfg(test)]
mod tests {
	use super::*;

	fn plain(rgb: [u8; 3], w: u32, h: u32) -> image::RgbaImage {
		image::RgbaImage::from_pixel(w, h, image::Rgba([rgb[0], rgb[1], rgb[2], 255]))
	}

	fn settings(bg: [u8; 3], fg: [u8; 3], cursor: [u8; 3]) -> Settings {
		Settings {
			bg,
			fg,
			cursor,
			colors_from_wallpaper: true,
			wallpaper_enabled: true,
			// A light background means light mode, which draws the picture at a
			// higher alpha than the slider reads (visibility.rs). Without this the
			// light cases here are placed against a field nobody will ever see.
			theme_mode: if lightness(bg) > 0.5 { crate::theme::Mode::Light } else { crate::theme::Mode::Dark },
			..Settings::default()
		}
	}

	const SILK_BG: [u8; 3] = [0, 0, 0];
	const SILK_FG: [u8; 3] = [0x88, 0xee, 0xcc];
	const SILK_CURSOR: [u8; 3] = [0x8a, 0x3f, 0xa4];

	fn lightness(c: [u8; 3]) -> f32 {
		to_oklab(c).0
	}

	// Test ID: dcwvg
	#[test]
	fn a_flat_gray_reports_its_own_luma_at_both_ends() {
		let sum = summarize(&plain([128, 128, 128], 64, 64), 1.0);
		let want = config::luma([128, 128, 128]);
		assert!((sum.luma_hi - want).abs() < 1e-4, "{sum:?}");
		assert!((sum.luma_lo - want).abs() < 1e-4, "{sum:?}");
		assert!(sum.chroma < 1e-3, "a gray has no chroma: {sum:?}");
		assert_eq!(sum.alpha, 1.0);
	}

	// The bright end is what the text is placed against, and it has to find a
	// bright strip that most of the picture disagrees with, such as a sky over a dark
	// landscape. A middle reading would call this image dark and put the text where
	// the strip swallows it.
	// Test ID: dcwvh
	#[test]
	#[cfg_attr(miri, ignore = "too slow under Miri")]
	fn the_bright_end_finds_a_strip_most_of_the_picture_disagrees_with() {
		// four fifths near-black, one fifth white
		let img = image::RgbaImage::from_fn(300, 80, |x, _| {
			let c: u8 = if x < 240 { 4 } else { 255 };
			image::Rgba([c, c, c, 255])
		});
		let sum = summarize(&img, 1.0);
		assert!(sum.luma_hi > 0.8, "the strip should set the bright end: {sum:?}");
		assert!(sum.luma_lo < 0.01, "and the rest the dark end: {sum:?}");
	}

	// A mean color doesn't work here: red and cyan in equal measure average to
	// gray, and the mean hue is then whichever way the rounding fell.
	// Test ID: dcwvj
	#[test]
	fn the_dominant_hue_survives_a_second_color_that_would_cancel_a_mean() {
		let red: [u8; 3] = [0xd0, 0x30, 0x30];
		let img = image::RgbaImage::from_fn(90, 60, |x, _| {
			// two thirds red, one third its near-opposite
			let c = if x < 60 { red } else { [0x30, 0xc0, 0xd0] };
			image::Rgba([c[0], c[1], c[2], 255])
		});
		let sum = summarize(&img, 1.0);
		let red_hue = hue_chroma(red).0;
		let off = (sum.hue - red_hue).abs().min(360.0 - (sum.hue - red_hue).abs());
		assert!(off < 25.0, "dominant hue {off} off red {red_hue}: {sum:?}");
		assert!(sum.chroma > MIN_CHROMA, "{sum:?}");
	}

	// And the weight is chroma, not a count of cells. A wide near-gray field with
	// the faintest tint covers more of the picture than a vivid patch does, and
	// the vivid patch is what anybody looking at it would call its color.
	// Test ID: dcwvk
	#[test]
	#[cfg_attr(miri, ignore = "too slow under Miri")]
	fn the_hue_weight_is_chroma_rather_than_how_many_cells_have_it() {
		let faint: [u8; 3] = [0x76, 0x78, 0x84]; // barely blue
		let vivid: [u8; 3] = [0xe6, 0x78, 0x14]; // plainly orange
		assert!(hue_chroma(faint).1 * 2.0 < hue_chroma(vivid).1, "the fixture needs the two chromas far apart");
		let img = image::RgbaImage::from_fn(300, 80, |x, _| {
			let c = if x < 210 { faint } else { vivid };
			image::Rgba([c[0], c[1], c[2], 255])
		});
		let sum = summarize(&img, 1.0);
		let near = |want: f32| (sum.hue - want).abs().min(360.0 - (sum.hue - want).abs());
		assert!(near(hue_chroma(vivid).0) < 25.0, "hue {} should be the vivid patch's, not the faint field's {}", sum.hue, hue_chroma(faint).0);
	}

	// Test ID: dcwvm
	#[test]
	#[cfg_attr(miri, ignore = "too slow under Miri")]
	fn a_dark_theme_keeps_light_text_and_a_light_theme_keeps_dark_text() {
		let sum = summarize(&plain([90, 110, 160], 32, 32), 0.35);
		let dark = derive(&sum, &settings(SILK_BG, SILK_FG, SILK_CURSOR));
		assert!(lightness(dark.fg) > 0.5, "{:?}", dark.fg);
		let light = derive(&sum, &settings([0xf6, 0xf5, 0xf0], [0x30, 0x32, 0x38], [0x33, 0x55, 0x99]));
		assert!(lightness(light.fg) < 0.5, "{:?}", light.fg);
	}

	// The lightness half: a brighter picture pushes the text further away, measured against the bright end. The theme here has a mid-gray foreground on purpose. A bundled one is bright to begin with, and the text would stay about there for most of the range being measured.
	// Test ID: dcwvn
	#[test]
	#[cfg_attr(miri, ignore = "too slow under Miri")]
	fn a_brighter_image_pushes_the_text_further_away() {
		let s = settings(SILK_BG, [0x70, 0x70, 0x70], SILK_CURSOR);
		let mut last = 0.0;
		for rgb in [[20u8, 20, 25], [90, 90, 100], [170, 170, 180]] {
			let out = derive(&summarize(&plain(rgb, 32, 32), 0.35), &s);
			let got = lightness(out.fg);
			assert!(got > last + 0.1, "{rgb:?} -> {:?}, L {got} after {last}", out.fg);
			last = got;
		}
	}

	// A dark image eases the text off by EASE_DARK and no more. Without that limit a near-black wallpaper would give mid-gray text and read as the wallpaper spoiling the theme.
	// Test ID: dcwvp
	#[test]
	#[cfg_attr(miri, ignore = "too slow under Miri")]
	fn a_dark_image_dims_the_text_no_further_than_the_easing() {
		let s = settings(SILK_BG, SILK_FG, SILK_CURSOR);
		let out = derive(&summarize(&plain([2, 2, 2], 32, 32), 0.1), &s);
		assert!(lightness(out.fg) >= lightness(SILK_FG) - EASE_DARK - 0.01, "{:?} is too far under {SILK_FG:?}", out.fg);
	}

	// The hue half. A blue picture has to give warm text, whatever the theme's
	// own foreground was.
	// Test ID: dcwvq
	#[test]
	#[cfg_attr(miri, ignore = "too slow under Miri")]
	fn a_blue_image_gives_warm_text_and_a_warm_image_gives_cool_text() {
		let s = settings(SILK_BG, SILK_FG, SILK_CURSOR);
		let blue = derive(&summarize(&plain([40, 70, 180], 32, 32), 0.5), &s).fg;
		let warm = derive(&summarize(&plain([180, 120, 40], 32, 32), 0.5), &s).fg;
		assert!(blue[0] > blue[2], "blue image -> warm text, got {blue:?}");
		assert!(warm[2] > warm[0], "warm image -> cool text, got {warm:?}");
	}

	// Of the bundled pack, 6 have no hue worth complementing. Inventing one from
	// that little chroma would swing the text about between 2 gray images.
	// Test ID: dcwvr
	#[test]
	#[cfg_attr(miri, ignore = "too slow under Miri")]
	fn a_gray_image_keeps_the_themes_own_hue() {
		let s = settings(SILK_BG, SILK_FG, SILK_CURSOR);
		let out = derive(&summarize(&plain([100, 100, 100], 32, 32), 0.3), &s);
		let (want, _) = hue_chroma(SILK_FG);
		let (got, _) = hue_chroma(out.fg);
		let off = (got - want).abs().min(360.0 - (got - want).abs());
		assert!(off < 10.0, "hue {got} should have stayed near {want}");
	}

	// The tint cap. Matrix's foreground is chroma 0.25, and moving that to a
	// complementary hue is what made a green theme give pure yellow.
	// Test ID: dcwvs
	#[test]
	#[cfg_attr(miri, ignore = "too slow under Miri")]
	fn a_vivid_theme_foreground_comes_back_as_a_tint() {
		let s = settings([0x00, 0x08, 0x02], [0x33, 0xff, 0x66], [0x0a, 0x7a, 0x2a]);
		assert!(hue_chroma(s.fg).1 > 0.2, "Matrix's fg is vivid to start with");
		let out = derive(&summarize(&plain([40, 70, 180], 32, 32), 0.35), &s);
		assert!(hue_chroma(out.fg).1 <= MAX_CHROMA + 0.01, "{:?} is chroma {}", out.fg, hue_chroma(out.fg).1);
	}

	// Light mode draws the picture at a higher alpha than the slider reads, so the
	// field the text is placed against is darker than the number alone suggests.
	// Only the mode changes here. The picture is dark and turned well up, because
	// below that the field stays bright enough that the theme's own foreground wins
	// either way.
	// Test ID: dcx40
	#[test]
	#[cfg_attr(miri, ignore = "too slow under Miri")]
	fn light_mode_places_the_text_against_the_alpha_it_will_be_drawn_at() {
		let light_bg = [0xf6u8, 0xf5, 0xf0];
		let dark_text = [0x30u8, 0x32, 0x38];
		let sum = summarize(&plain([10, 10, 12], 32, 32), 0.50);
		let mut s = settings(light_bg, dark_text, SILK_CURSOR);
		assert_eq!(s.theme_mode, crate::theme::Mode::Light);
		let lit = derive(&sum, &s);
		s.theme_mode = crate::theme::Mode::Dark;
		let unlit = derive(&sum, &s);
		assert!(lightness(lit.fg) < lightness(unlit.fg) - 0.01, "light {:?} ({}) should sit below dark {:?} ({})", lit.fg, lightness(lit.fg), unlit.fg, lightness(unlit.fg));
	}

	// What `derive` will place its colors against, so the test models the field the
	// code uses rather than one of its own.
	fn mix(settings: &Settings, sum: &Summary) -> crate::visibility::Mix {
		crate::visibility::wallpaper_mix(settings, sum.opacity, Some(sum.picture()))
	}

	// The plate the block cursor draws, over a field taken as a neutral at
	// `behind` - the same model `cursor_for` searches against.
	fn plate_over(cursor: [u8; 3], behind: f32, alpha: f32) -> f32 {
		let mix = |k: usize| config::to_linear(cursor[k]) * alpha + behind * (1.0 - alpha);
		to_oklab_linear([mix(0), mix(1), mix(2)]).0
	}

	// The cursor rule every built-in theme is already held to: the plate is a
	// second background, so the text on it must clear the floor too.
	// Test ID: dcwvt
	#[test]
	#[cfg_attr(miri, ignore = "too slow under Miri")]
	fn text_on_the_derived_cursor_plate_clears_the_floor() {
		let floor = Settings::default().text_min_contrast;
		for bg in [[0u8, 0, 0], [0x1d, 0x20, 0x28], [0xf6, 0xf5, 0xf0]] {
			let fg = if bg[0] > 0x80 { [0x30, 0x32, 0x38] } else { SILK_FG };
			let s = settings(bg, fg, SILK_CURSOR);
			for rgb in [[10, 10, 12], [90, 110, 160], [230, 220, 180]] {
				for op in [0.1f32, 0.35, 1.0] {
					let sum = summarize(&plain(rgb, 32, 32), op);
					let out = derive(&sum, &s);
					let alpha = if bg[0] > 0x80 { crate::pane::CURSOR_ALPHA_LIGHT } else { crate::pane::CURSOR_ALPHA };
					let plate = plate_over(out.cursor, field_luma(&sum, sum.luma_hi, bg, mix(&s, &sum)), alpha);
					let gap = (lightness(out.fg) - plate).abs();
					// Short only where the field is already past the target and the
					// search bottoms out, which is the case the scrim covers.
					let cornered = out.cursor == [0, 0, 0] || out.cursor == [255, 255, 255];
					assert!(gap >= floor - 0.01 || cornered, "bg {bg:?} image {rgb:?} op {op}: gap {gap} under {floor}");
				}
			}
		}
	}

	// `cursor_for` takes the field behind the plate as a neutral, because the
	// summary is a luma statistic. A strongly tinted field of the same luma has to
	// give nearly the same plate, or the simplification is buying the wrong thing.
	// Test ID: dcwvv
	#[test]
	fn the_neutral_field_model_stays_inside_a_tolerance() {
		let alpha = crate::pane::CURSOR_ALPHA;
		let mut worst = 0.0f32;
		for behind in [0.02f32, 0.1, 0.3, 0.6] {
			// a vivid field at that luma, one hue at a time
			for hue in [20.0f32, 140.0, 260.0] {
				let (a, b) = ab(hue, 0.12);
				let tinted = from_oklab(gray_lightness(behind), a, b);
				let scale = behind / config::luma(tinted).max(1e-6);
				let field: Vec<f32> = (0..3).map(|k| config::to_linear(tinted[k]) * scale).collect();
				let cursor = cursor_for(gray_lightness(behind) + 0.2, behind, alpha, 0.0, 0.04);
				let neutral = plate_over(cursor, behind, alpha);
				let mix = |k: usize| config::to_linear(cursor[k]) * alpha + field[k] * (1.0 - alpha);
				let real = to_oklab_linear([mix(0), mix(1), mix(2)]).0;
				worst = worst.max((neutral - real).abs());
			}
		}
		assert!(worst < 0.04, "the neutral field costs {worst} Oklab L");
	}

	// The default config turns this on, and the wallpaper is on too, so a fresh
	// install re-colors its text without anyone visiting the Themes tab.
	// Test ID: dcx1r
	#[test]
	#[cfg_attr(miri, ignore = "too slow under Miri")]
	fn the_defaults_take_the_text_color_from_the_wallpaper() {
		let mut s = Settings::default();
		assert!(s.colors_from_wallpaper, "shipped off");
		assert!(s.wallpaper_enabled, "no wallpaper to read");
		let plain_fg = s.fg;
		s.wallpaper_summary = Some(summarize(&plain([90, 110, 160], 32, 32), 0.35));
		crate::fields::fill(&mut s, None);
		assert_ne!(s.fg, plain_fg);
		assert!(s.model.values.own.is_empty(), "nothing derived is stored");
	}

	// Test ID: dcwvw
	#[test]
	#[cfg_attr(miri, ignore = "too slow under Miri")]
	fn the_wallpaper_colors_need_the_switch_the_wallpaper_and_a_picture() {
		use crate::ui_spec::Key;
		use knobs::Value;
		let sum = summarize(&plain([90, 110, 160], 32, 32), 0.35);
		let mut s = crate::fields::adopt(settings(SILK_BG, SILK_FG, SILK_CURSOR));
		s.wallpaper_summary = Some(sum);

		let mut off = s.clone();
		crate::fields::store(&mut off, Key::ColFromWallpaper, Value::Bool(false));
		assert_eq!(off.fg, SILK_FG);

		// a profile member, so this is a change on the profile picked
		let mut no_paper = s.clone();
		crate::fields::set(&mut no_paper, Key::BgEnabled, &Value::Bool(false), None);
		assert!(!no_paper.wallpaper_enabled);
		assert_eq!(no_paper.fg, SILK_FG);

		let mut no_image = s.clone();
		no_image.wallpaper_summary = None;
		crate::fields::fill(&mut no_image, None);
		assert_eq!(no_image.fg, SILK_FG);

		crate::fields::fill(&mut s, None);
		assert_ne!(s.fg, SILK_FG, "on, with an image: the text should move");
	}

	// The colors are worked out from the theme's, never from the last answer,
	// so filling again changes nothing and turning the switch off gives the
	// theme's back.
	// Test ID: dcwvx
	#[test]
	#[cfg_attr(miri, ignore = "too slow under Miri")]
	fn the_wallpaper_colors_come_from_the_theme_s_every_time() {
		use crate::ui_spec::Key;
		let mut s = crate::fields::adopt(settings(SILK_BG, SILK_FG, SILK_CURSOR));
		s.wallpaper_summary = Some(summarize(&plain([90, 110, 160], 32, 32), 0.35));
		crate::fields::fill(&mut s, None);
		let once = (s.fg, s.cursor);
		crate::fields::fill(&mut s, None);
		assert_eq!((s.fg, s.cursor), once, "a fill stacked on itself");
		crate::fields::store(&mut s, Key::ColFromWallpaper, knobs::Value::Bool(false));
		assert_eq!((s.fg, s.cursor), (SILK_FG, SILK_CURSOR));
	}

	// A summary is small so that a theme change can re-derive with no
	// decode. That only works if the background is read live.
	// Test ID: dcwvy
	#[test]
	#[cfg_attr(miri, ignore = "too slow under Miri")]
	fn the_same_image_answers_differently_under_a_different_background() {
		let sum = summarize(&plain([120, 120, 130], 32, 32), 0.3);
		let on_black = derive(&sum, &settings(SILK_BG, SILK_FG, SILK_CURSOR));
		let on_gray = derive(&sum, &settings([0x50, 0x50, 0x58], SILK_FG, SILK_CURSOR));
		assert!(lightness(on_gray.fg) > lightness(on_black.fg), "a lighter background leaves the text less room: {:?} vs {:?}", on_gray.fg, on_black.fg);
	}

	// With the floor off there is no gap to work with, so the lightness half has
	// nothing to say and the theme's own brightness stands.
	// Test ID: dcwvz
	#[test]
	#[cfg_attr(miri, ignore = "too slow under Miri")]
	fn a_floor_of_zero_leaves_the_lightness_alone() {
		let mut s = settings(SILK_BG, SILK_FG, SILK_CURSOR);
		s.text_min_contrast = 0.0;
		let out = derive(&summarize(&plain([200, 200, 210], 32, 32), 1.0), &s);
		assert!((lightness(out.fg) - lightness(SILK_FG)).abs() < 0.01, "{:?} vs {SILK_FG:?}", out.fg);
	}

	// An image too bright for any foreground is the case the scrim covers. What
	// must not happen is a panic or a color outside the cube.
	// Test ID: dcww0
	#[test]
	#[cfg_attr(miri, ignore = "too slow under Miri")]
	fn an_image_brighter_than_the_floor_allows_goes_to_the_limit() {
		let s = settings(SILK_BG, SILK_FG, SILK_CURSOR);
		let out = derive(&summarize(&plain([255, 255, 255], 8, 8), 1.0), &s);
		assert!(lightness(out.fg) > 0.95, "{:?}", out.fg);
	}

	// Test ID: dcww1
	#[test]
	#[cfg_attr(miri, ignore = "too slow under Miri")]
	fn an_empty_image_is_answered_rather_than_panicking() {
		let sum = summarize(&image::RgbaImage::new(0, 0), 0.5);
		assert_eq!(sum.alpha, 1.0);
		let out = derive(&sum, &settings(SILK_BG, SILK_FG, SILK_CURSOR));
		assert!(lightness(out.fg) >= lightness(SILK_FG) - EASE_DARK - 0.01);
	}

	// A transparent image lets the background through, so the field is the
	// background and the text should sit where a black one puts it.
	// Test ID: dcww2
	#[test]
	#[cfg_attr(miri, ignore = "too slow under Miri")]
	fn a_fully_transparent_image_leaves_the_field_as_the_background() {
		let clear = image::RgbaImage::from_pixel(32, 32, image::Rgba([255, 255, 255, 0]));
		let sum = summarize(&clear, 1.0);
		assert_eq!(sum.alpha, 0.0);
		assert!(sum.luma_hi < 1e-6, "premultiplied to nothing: {sum:?}");
		let s = settings(SILK_BG, SILK_FG, SILK_CURSOR);
		let out = derive(&sum, &s);
		assert!((lightness(out.fg) - (lightness(SILK_FG) - EASE_DARK)).abs() < 0.02, "{:?}", out.fg);
	}

	// A picture that leaves a field of exactly this gray, with nothing blended in.
	fn field_of(gray: u8) -> Summary {
		let luma = config::to_linear(gray);
		Summary { luma_hi: luma, luma_lo: luma, luma_mean: luma, spread: [[luma; 3]; SPREAD], alpha: 1.0, hue: 250.0, chroma: 0.0, opacity: 1.0 }
	}

	fn silk_light() -> Settings {
		settings([0xf6, 0xf5, 0xf0], [0x08, 0x0d, 0x23], [0x50, 0x75, 0xbc])
	}

	// The picture's hue is orange here, so green text can only be the theme's.
	// Test ID: dgytq
	#[test]
	fn on_black_the_text_is_the_themes_color_a_little_dimmer() {
		let sum = Summary { hue: 60.0, chroma: 0.05, ..field_of(0) };
		let out = derive(&sum, &settings(SILK_BG, SILK_FG, SILK_CURSOR)).fg;
		let l = lightness(out);
		assert!(l < lightness(SILK_FG) - 0.04, "{out:?} should be dimmer than {SILK_FG:?}");
		assert!(l > lightness([0xc0; 3]), "{out:?} should be brighter than a plain light gray");
		let ((hue, chroma), (want_hue, want_chroma)) = (hue_chroma(out), hue_chroma(SILK_FG));
		assert!((hue - want_hue).abs() < 5.0 && (chroma - want_chroma).abs() < 0.02, "{out:?} isn't the theme's green");
		// a gray theme has no hue to go back to, so its cursor stays with the picture's
		let gray = settings(SILK_BG, [0xe0; 3], SILK_CURSOR);
		let near = hue_chroma(derive(&sum, &gray).cursor).0;
		assert!(near.min(360.0 - near) < 10.0, "the cursor's hue is {near}");
	}

	// Test ID: dgytr
	#[test]
	fn a_bright_patch_in_a_dark_picture_stops_the_easing() {
		let s = settings(SILK_BG, SILK_FG, SILK_CURSOR);
		let patchy = Summary { luma_hi: config::to_linear(0x48), ..field_of(0) };
		assert!((lightness(derive(&patchy, &s).fg) - lightness(SILK_FG)).abs() < 0.01);
		// and a theme that's dim to begin with isn't taken lower
		let dim = settings(SILK_BG, [0xaa; 3], SILK_CURSOR);
		assert!((lightness(derive(&field_of(0), &dim).fg) - lightness([0xaa; 3])).abs() < 0.01);
	}

	// Test ID: dgyts
	#[test]
	fn dark_text_on_paper_eases_much_less_than_light_text_on_black() {
		let (dark, light) = (settings(SILK_BG, SILK_FG, SILK_CURSOR), silk_light());
		let dimmed = lightness(SILK_FG) - lightness(derive(&field_of(0), &dark).fg);
		let lifted = lightness(derive(&field_of(0xf5), &light).fg) - lightness(light.fg);
		assert!(lifted > 0.01, "{lifted}");
		assert!(lifted < dimmed * 0.5, "light eased {lifted}, dark {dimmed}");
	}

	// Test ID: dgytt
	#[test]
	#[cfg_attr(miri, ignore = "too slow under Miri")]
	fn the_easing_never_costs_the_floor_or_jumps() {
		for s in [settings(SILK_BG, SILK_FG, SILK_CURSOR), settings([0x1d, 0x20, 0x28], [0xec, 0xdf, 0xc4], [0x55, 0x66, 0xa8]), silk_light()] {
			let mut last: Option<f32> = None;
			for gray in 0..=255u8 {
				let sum = field_of(gray);
				let l = lightness(derive(&sum, &s).fg);
				let gap = (l - gray_lightness(field_luma(&sum, sum.luma_hi, s.bg, mix(&s, &sum)))).abs();
				assert!(gap >= s.min_contrast() - 0.01 || !(0.1..=0.99).contains(&l), "bg {:?} field {gray}: gap {gap}", s.bg);
				// about black, a single byte is a big step in lightness
				if let Some(was) = last.filter(|was| was.min(l) > 0.1) {
					assert!((l - was).abs() < 0.03, "bg {:?} field {gray}: {was} to {l}", s.bg);
				}
				last = Some(l);
			}
		}
	}

	// Test ID: dgyv6
	#[test]
	#[cfg_attr(miri, ignore = "too slow under Miri")]
	fn no_theme_eases_past_its_limit_or_loses_its_cursor_text() {
		for (name, theme) in crate::theme::THEMES {
			for palette in [&theme.dark, &theme.light] {
				let mut s = settings(palette.bg, palette.fg, palette.cursor);
				let (own, light_text) = (lightness(s.fg), lightness(s.fg) >= lightness(s.bg));
				for floor in [0.0, 0.3, 0.45] {
					s.text_min_contrast = floor;
					for gray in 0..=255u8 {
						let sum = Summary { hue: 60.0, chroma: 0.05, ..field_of(gray) };
						let out = derive(&sum, &s);
						let l = lightness(out.fg);
						if light_text {
							assert!(l >= (own - EASE_DARK).max(EASED_MIN.min(own)) - 0.01, "{name} field {gray}: {l} from {own}");
						} else {
							assert!(l <= own + EASE_LIGHT + 0.01, "{name} field {gray}: {l} from {own}");
						}
						let alpha = if light_text { crate::pane::CURSOR_ALPHA } else { crate::pane::CURSOR_ALPHA_LIGHT };
						let gap = (l - plate_over(out.cursor, field_luma(&sum, sum.luma_hi, s.bg, mix(&s, &sum)), alpha)).abs();
						let cornered = out.cursor == [0; 3] || out.cursor == [255; 3];
						assert!(gap >= s.min_contrast() - 0.015 || cornered, "{name} field {gray} floor {floor}: the cursor's text is {gap} off it");
					}
				}
			}
		}
	}

	// The other easing tests hand over a summary. This one goes through the pixels.
	// Test ID: dgyv7
	#[test]
	#[cfg_attr(miri, ignore = "too slow under Miri")]
	fn a_speck_of_light_leaves_the_easing_on_and_a_patch_ends_it() {
		let s = settings(SILK_BG, SILK_FG, SILK_CURSOR);
		let lit_rows = |rows: u32| {
			let mut img = plain([4, 4, 6], 300, 200);
			for (_, y, px) in img.enumerate_pixels_mut() {
				if y < rows {
					*px = image::Rgba([200, 200, 200, 255]);
				}
			}
			lightness(derive(&summarize(&img, 1.0), &s).fg)
		};
		let own = lightness(SILK_FG);
		assert!(lit_rows(0) < own - 0.04 && lit_rows(5) < own - 0.04);
		assert!(lit_rows(20) > own - 0.01);
	}
}
