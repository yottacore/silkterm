// SPDX-License-Identifier: MIT
// Copyright (c) 2026 Bubbles

#![allow(clippy::float_cmp, clippy::cast_possible_truncation, clippy::cast_precision_loss, reason = "slider positions are checked to the bit")]

use super::*;

const DEMO: &str = include_str!("../demo/demo.shcl");

// A desktop that names a font and a size, and a wallpaper to pick colors from.
struct Desk {
	font: Option<&'static str>,
	wallpaper: bool,
}

impl Env for Desk {
	fn rule(&self, name: &str) -> Option<Value> {
		match name {
			"system_font_family" => self.font.map(|f| Value::Text(f.into())),
			"system_font_size" => self.font.map(|_| Value::Float(11.0)),
			"wallpaper_fg" => self.wallpaper.then(|| Value::Text("#eeeeee".into())),
			"wallpaper_cursor" => self.wallpaper.then(|| Value::Text("#ff8800".into())),
			_ => None,
		}
	}
}

const DESK: Desk = Desk { font: Some("Desk Mono"), wallpaper: true };

fn demo() -> Model {
	Model::new(Spec::parse(DEMO).unwrap_or_else(|e| panic!("demo spec: {e:#?}")))
}

fn int(v: i64) -> Value {
	Value::Int(v)
}

fn text(t: &str) -> Value {
	Value::Text(t.into())
}

// Test ID: ddqps
#[test]
#[cfg_attr(miri, ignore = "too slow under Miri")]
fn demo_spec_indents() {
	let m = demo();
	assert_eq!(m.spec.at("strength").indent, Indent::Steps(1), "under Text scrim");
	assert_eq!(m.spec.at("profile").indent, Indent::Steps(1), "under Choose automatically");
	assert_eq!(m.spec.at("scrim").indent, Indent::Steps(0), "a group isn't a parent");
	let profile = m.spec.at("profile");
	let keys: Vec<&str> = profile.options.iter().map(|(k, _)| k.as_str()).collect();
	assert_eq!(keys, ["max_silk", "high", "low", "standard", "remote", CUSTOM]);
	let look = m.spec.tabs.iter().position(|t| t.path == "Look").unwrap_or(99);
	assert_eq!(m.spec.tabs_under(Some(look)).len(), 2, "Text and Colors are under Look");
}

// Test ID: ddqpt
#[test]
fn bad_spec_lists_mistakes() {
	let bad = "tabs: \"A\"\nsettings:\n\tx:\n\t\tlabel: X\n\t\ttab: A\n\t\tcontrol: slider\n\t\tpath: a.x\n\t\tgate: nothing\n\ty:\n\t\tlabel: Y\n\t\ttab: B\n\t\tcontrol: checkbox\n\t\tpath: a.x\n";
	let errs = Spec::parse(bad).err().unwrap_or_default();
	let all = errs.join("\n");
	assert!(all.contains("x: gate nothing"), "{all}");
	assert!(all.contains("x: a slider needs a range"), "{all}");
	assert!(all.contains("y: no tab"), "{all}");
}

// Test ID: dezfh
#[test]
#[cfg_attr(miri, ignore = "too slow under Miri")]
fn presets_from_one_source() {
	let m = demo();
	assert!(matches!(
		m.spec.group("theme").map(|g| &g.presets),
		Some(Presets::Listed(list)) if list.len() == 2
	));
	let at = "\ttheme:\n\t\tchooser: theme\n";
	assert!(DEMO.contains(at));
	let both = DEMO.replace(at, &format!("{at}\t\tfrom_program: true\n"));
	let all = Spec::parse(&both).err().unwrap_or_default().join("\n");
	assert!(all.contains("group theme: presets given, but they're from the program"), "{all}");
}

// One group, whose chooser is pick and whose one member is sw.
const SMALL: &str = "tabs: [\"A\"]
settings:
	pick:
		label: Pick
		tab: A
		control: dropdown
		path: a.pick
		default: one
	sw:
		label: Switch
		tab: A
		control: checkbox
		path: a.sw
		group: g
	n:
		label: N
		tab: A
		control: number
		path: a.n
		range: [0, 10]
groups:
	g:
		chooser: pick
		presets:
			one:
				sw: true
";

fn small_errs(from: &str, to: &str) -> String {
	assert!(SMALL.contains(from), "{from}");
	Spec::parse(&SMALL.replace(from, to)).err().unwrap_or_default().join("\n")
}

// Test ID: df3k1
#[test]
fn chooser_self_loop() {
	assert_eq!(Spec::parse(SMALL).err(), None);
	// reading pick reads sw, its switch, and sw reads pick, its group's chooser
	let all = small_errs("\t\tdefault: one\n", "\t\tdefault: one\n\t\tauto: sw\n\t\trule: pick_rule\n");
	assert!(all.contains("pick: reading it goes round in a loop, pick -> sw -> pick"), "{all}");
}

// Test ID: df3k2
#[test]
fn case_only_twins() {
	let all = small_errs("path: a.sw", "path: A.Pick");
	assert!(all.contains("sw: path A.Pick is pick's too"), "{all}");
	let all = small_errs("path: a.sw", "path: Kept.sw");
	assert!(all.contains("sw: kept is where set-aside values go"), "{all}");
	let all = small_errs("\t\tcontrol: number\n", "\t\tcontrol: dropdown\n\t\toptions: [\"low\", \"Low\"]\n\t\tdefault: low\n");
	assert!(all.contains("n: options low and Low differ only in case"), "{all}");
}

// Test ID: df3k3
#[test]
fn non_numeric_range_refused() {
	let all = small_errs("range: [0, 10]", "range: [nan, 10]");
	assert!(all.contains("n: a range end isn't a number"), "{all}");
	let all = small_errs("range: [0, 10]", "range: [0, nan]");
	assert!(all.contains("n: a range end isn't a number"), "{all}");
	let all = small_errs("range: [0, 10]", "range: [0, 10]\n\t\tdetents: [nan, 5]");
	assert!(all.contains("n: detent NaN is out of range"), "{all}");
	let spec = Spec::parse(SMALL).unwrap();
	assert!(spec.valid(spec.at("n"), &Value::Float(f64::NAN)).is_err());
	assert!(spec.valid(spec.at("n"), &Value::Float(5.0)).is_ok());
}

// Test ID: df3k4
#[test]
fn chooser_must_be_choice() {
	let all = small_errs("\t\tdefault: one\n", "\t\tdefault: one\n\t\ttype: text\n");
	assert!(all.contains("group g: chooser pick isn't a choice"), "{all}");
}

// Test ID: ddqpv
#[test]
#[cfg_attr(miri, ignore = "too slow under Miri")]
fn switch_keeps_hand_value() {
	let mut m = demo();
	assert_eq!(m.value("family", &DESK), text("Desk Mono"), "automatic to start");
	m.set("family", &text("Fira Code"), &DESK);
	assert!(!m.value("use_system_family", &DESK).as_bool(), "typing in it turned the switch off");
	assert_eq!(m.value("family", &DESK), text("Fira Code"));
	m.set("use_system_family", &Value::Bool(true), &DESK);
	assert_eq!(m.value("family", &DESK), text("Desk Mono"));
	assert_eq!(m.source("family", &DESK), Source::Automatic { kept: Some(text("Fira Code")) });
	m.set("use_system_family", &Value::Bool(false), &DESK);
	assert_eq!(m.value("family", &DESK), text("Fira Code"), "and back it comes");
}

// Test ID: ddqpw
#[test]
#[cfg_attr(miri, ignore = "too slow under Miri")]
fn switch_off_keeps_shown() {
	let mut m = demo();
	m.set("use_system_family", &Value::Bool(false), &DESK);
	assert_eq!(m.value("family", &DESK), text("Desk Mono"), "nothing on screen moved");
}

// Test ID: ddqpx
#[test]
#[cfg_attr(miri, ignore = "too slow under Miri")]
fn hand_value_when_nothing_to_follow() {
	let mut m = demo();
	m.set("family", &text("Fira Code"), &DESK);
	m.set("use_system_family", &Value::Bool(true), &DESK);
	let bare = Desk { font: None, wallpaper: false };
	assert_eq!(m.value("family", &bare), text("Fira Code"));
}

// Test ID: ddqpy
#[test]
#[cfg_attr(miri, ignore = "too slow under Miri")]
fn member_edit_turns_switch_off() {
	let mut m = demo();
	m.set("last_columns", &int(100), &DESK);
	m.set("last_rows", &int(30), &DESK);
	m.values.own.insert("rows".into(), int(40)); // an old hand value, unused while on
	m.set("columns", &int(110), &DESK);
	assert!(!m.value("remember_size", &DESK).as_bool());
	assert_eq!(m.value("columns", &DESK), int(110));
	assert_eq!(m.value("rows", &DESK), int(30), "rows kept the size it was showing");
}

// Test ID: ddqpz
#[test]
#[cfg_attr(miri, ignore = "too slow under Miri")]
fn edit_under_off_switch() {
	let mut m = demo();
	m.set("idle_release", &Value::Bool(false), &DESK);
	m.set("idle_min", &int(60), &DESK);
	assert!(m.value("idle_release", &DESK).as_bool());
	assert!(m.counts("idle_min", &DESK));
}

// Test ID: ddqq0
#[test]
#[cfg_attr(miri, ignore = "too slow under Miri")]
fn preset_edit_stars_it() {
	let mut m = demo();
	m.set("tested_profile", &text("low"), &DESK);
	m.fill_custom("perf", &DESK);
	let custom_strength = m.values.own.get("strength").cloned();
	assert_eq!(m.shown_choice("profile", &DESK), "Low");
	// Low has the scrim off, so the change turns it on too
	m.set("strength", &int(80), &DESK);
	assert_eq!(m.shown_choice("profile", &DESK), "Low *");
	assert!(m.value("scrim", &DESK).as_bool());
	assert_eq!(m.changed("perf", &DESK), ["scrim", "strength"]);
	assert!(!m.value("choose_auto", &DESK).as_bool(), "the machine no longer picks");
	m.set("tested_profile", &text("max_silk"), &DESK);
	assert_eq!(m.shown_choice("profile", &DESK), "Low *", "and a new test doesn't undo it");
	assert_eq!(m.values.own.get("strength").cloned(), custom_strength, "Custom untouched");
}

// Test ID: ddqq1
#[test]
#[cfg_attr(miri, ignore = "too slow under Miri")]
fn reset_all_clears_star() {
	let mut m = demo();
	m.set("strength", &int(80), &DESK);
	assert_eq!(m.shown_choice("profile", &DESK), "High *");
	assert!(m.can_reset("strength", &DESK));
	m.reset("strength", &DESK);
	assert_eq!(m.shown_choice("profile", &DESK), "High");
	assert_eq!(m.value("strength", &DESK), int(50));
}

// Test ID: ddqq2
#[test]
#[cfg_attr(miri, ignore = "too slow under Miri")]
fn profile_switch_drops_changes() {
	let mut m = demo();
	m.fill_custom("perf", &DESK);
	m.set("profile", &text(CUSTOM), &DESK);
	m.set("blur", &int(20), &DESK);
	assert_eq!(m.shown_choice("profile", &DESK), "Custom", "Custom never stars");
	m.set("profile", &text("high"), &DESK);
	m.set("strength", &int(90), &DESK);
	m.set("profile", &text("low"), &DESK);
	assert_eq!(m.shown_choice("profile", &DESK), "Low");
	m.set("profile", &text("high"), &DESK);
	assert_eq!(m.value("strength", &DESK), int(50), "the change was dropped");
	m.set("profile", &text(CUSTOM), &DESK);
	assert_eq!(m.value("blur", &DESK), Value::Float(20.0), "Custom kept its own");
}

// Test ID: ddqq3
#[test]
#[cfg_attr(miri, ignore = "too slow under Miri")]
fn choose_auto_switch() {
	let mut m = demo();
	m.set("tested_profile", &text("max_silk"), &DESK);
	assert_eq!(m.chosen("perf", &DESK), "max_silk");
	m.set("profile", &text("low"), &DESK);
	assert!(!m.value("choose_auto", &DESK).as_bool(), "a hand pick turns it off");
	m.set("choose_auto", &Value::Bool(true), &DESK);
	assert_eq!(m.chosen("perf", &DESK), "max_silk");
	m.set("choose_auto", &Value::Bool(false), &DESK);
	assert_eq!(m.chosen("perf", &DESK), "low", "the hand pick comes back");
}

// Test ID: ddqq4
#[test]
#[cfg_attr(miri, ignore = "too slow under Miri")]
fn temporary_preset_lifecycle() {
	let mut m = demo();
	m.set("profile", &text("low"), &DESK);
	m.set("radius", &int(9), &DESK);
	m.set("profile", &text("remote"), &DESK);
	assert_eq!(m.value("radius", &DESK), int(0));
	assert_eq!(m.values.own.get("profile"), Some(&text("low")), "remote is never stored");
	let (config, _) = m.save(&DESK);
	assert!(!config.contains("remote"), "{config}");
	m.set("blur", &int(4), &DESK);
	assert_eq!(m.chosen("perf", &DESK), "low");
	assert_eq!(m.shown_choice("profile", &DESK), "Low *");
}

// Config words never care about case, and a choice is stored the way the
// spec writes it, so a save writes the usual word back.
// Test ID: ddqvp
#[test]
#[cfg_attr(miri, ignore = "too slow under Miri")]
fn choice_case_insensitive() {
	let m = demo();
	let s = m.spec.get("profile").unwrap();
	assert_eq!(m.spec.valid(s, &text("HIGH")), Ok(text("high")));
	assert_eq!(m.spec.valid(s, &text(" Custom ")), Ok(text(CUSTOM)));
	assert!(m.spec.valid(s, &text("bogus")).is_err());
}

// A file that names a temporary preset wasn't written by a save, and loads
// as if it named nothing.
// Test ID: ddqvn
#[test]
#[cfg_attr(miri, ignore = "too slow under Miri")]
fn temporary_preset_in_file() {
	let mut m = demo();
	m.set("profile", &text("remote"), &DESK);
	let (config, state) = m.save(&DESK);
	let path = &m.spec.get("profile").unwrap().path;
	let named = format!("{config}{path}: remote\n");
	let back = Model::load(Arc::clone(&m.spec), &named, &state);
	assert_eq!(back.values.own.get("profile"), None, "{named}");
	assert_eq!(back.chosen("perf", &DESK), demo().chosen("perf", &DESK));
}

// Test ID: ddqq5
#[test]
#[cfg_attr(miri, ignore = "too slow under Miri")]
fn wallpaper_colors_win() {
	let mut m = demo();
	assert_eq!(m.value("fg", &DESK), text("#eeeeee"));
	let plain = Desk { font: None, wallpaper: false };
	assert_eq!(m.value("fg", &plain), text("#d0d0d0"), "no wallpaper, so the theme's");
	m.set("fg", &text("#123456"), &DESK);
	assert!(!m.value("from_wallpaper", &DESK).as_bool());
	assert_eq!(m.value("cursor", &DESK), text("#ff8800"), "cursor kept what it showed");
	assert_eq!(m.shown_choice("theme", &DESK), "Dark *");
	// turning it back on, then off, gives the theme's colors with the changes
	m.set("from_wallpaper", &Value::Bool(true), &DESK);
	m.set("from_wallpaper", &Value::Bool(false), &DESK);
	assert_eq!(m.value("fg", &DESK), text("#123456"));
}

// Test ID: ddqq6
#[test]
#[cfg_attr(miri, ignore = "too slow under Miri")]
fn file_round_trip() {
	let mut m = demo();
	m.set("family", &text("Fira Code"), &DESK);
	m.set("use_system_family", &Value::Bool(true), &DESK);
	m.set("strength", &int(80), &DESK);
	m.set("last_columns", &int(120), &DESK);
	let (config, state) = m.save(&DESK);
	assert!(config.contains("set_aside"), "{config}");
	assert!(config.contains("changes"), "{config}");
	assert!(state.contains("120"), "{state}");
	let back = Model::load(m.spec.clone(), &config, &state);
	assert_eq!(back.values, m.values, "{config}\n{state}");
}

// Test ID: ddqq7
#[test]
#[cfg_attr(miri, ignore = "too slow under Miri")]
fn bad_file_value_dropped() {
	let m = demo();
	let config = "text:\n\tscrim:\n\t\tstrength: 400\nfont:\n\tfamily: \"Fira Code\"\ntheme:\n\tname: plaid\n";
	let back = Model::load(m.spec.clone(), config, "");
	assert!(!back.values.own.contains_key("strength"), "out of range");
	assert!(!back.values.own.contains_key("theme"), "not a theme");
	assert_eq!(back.values.own.get("family"), Some(&text("Fira Code")));
}

// Test ID: dfxs1
#[test]
#[cfg_attr(miri, ignore = "too slow under Miri")]
fn list_in_file_dropped() {
	let m = demo();
	let back = Model::load(m.spec.clone(), "font:\n\tfamily: [\"Fira\", \"Code\"]\n", "");
	assert!(!back.values.own.contains_key("family"), "{:?}", back.values.own);
	assert_eq!(back.value("family", &DESK), m.value("family", &DESK));
}

// Test ID: dfxtq
#[test]
fn list_read_when_asked() {
	let spec = |list: &str| Arc::new(Spec::parse(&SMALL.replace("\tn:\n", &format!("\tt:\n\t\tlabel: T\n\t\ttab: A\n\t\tcontrol: text\n\t\tpath: a.t\n{list}\tn:\n"))).unwrap());
	let file = "a:\n\tt: [x, \"y z\"]\n";
	assert_eq!(Model::load(spec("\t\tlist: true\n"), file, "").value("t", &DESK), Value::Text("x, y z".into()));
	assert_eq!(Model::load(spec(""), file, "").value("t", &DESK), Value::Text(String::new()));
}

// Test ID: ddqq8
#[test]
#[cfg_attr(miri, ignore = "too slow under Miri")]
fn slider_scales_and_detents() {
	let m = demo();
	for id in ["ease_in", "ramp_down", "blur", "idle_min", "line_height"] {
		let s = m.spec.at(id);
		if s.kind == Kind::Int {
			// a whole number won't come back to every position, but every value
			// has to come back as itself
			for v in (s.min as i64)..=(s.max as i64).min(2000) {
				let back = s.from_t(s.to_t(v as f64));
				assert_eq!(back, v as f64, "{id} at {v}");
			}
			continue;
		}
		for t in [0.0, 0.1, 0.25, 0.5, 0.9, 1.0] {
			let back = s.to_t(s.from_t(t));
			assert!((back - t).abs() <= 1e-9, "{id} at {t}: {back}");
		}
	}
	let idle = m.spec.at("idle_min");
	assert!(idle.to_t(60.0) > 0.4, "log spreads out the low end");
	let ramp = m.spec.at("ramp_down");
	assert!(ramp.to_t(50.0) < 0.2, "exp spreads out the high end");
	let hour = idle.to_t(60.0);
	assert_eq!(idle.snap_t(hour + 0.01, 0.02), hour);
	assert_eq!(idle.snap_t(hour + 0.1, 0.02), hour + 0.1);
}

// Test ID: dg4hg
#[test]
#[cfg_attr(miri, ignore = "too slow under Miri")]
fn handle_at_the_end_past_its_range() {
	let m = demo();
	for id in ["ease_in", "ramp_down", "blur", "idle_min", "line_height"] {
		let s = m.spec.at(id);
		for (v, want) in [(s.min - 1000.0, 0.0), (s.min - 1.5, 0.0), (s.max + 1.5, 1.0), (s.max + 1000.0, 1.0)] {
			assert_eq!(s.to_t(v), want, "{id} {:?} at {v}", s.scale);
		}
	}
}

// Test ID: ddqq9
#[test]
#[cfg_attr(miri, ignore = "too slow under Miri")]
fn custom_starts_from_preset() {
	let mut m = demo();
	m.fill_custom("theme", &DESK);
	assert_eq!(m.values.own.get("fg"), Some(&text("#d0d0d0")), "Dark's rather than the wallpaper's");
	let (config, _) = m.save(&DESK);
	assert!(!config.contains("set_aside"), "a Custom value isn't set aside:\n{config}");
}

// Test ID: ddqqa
#[test]
#[cfg_attr(miri, ignore = "too slow under Miri")]
fn kept_block_last() {
	let mut m = demo();
	m.set("family", &text("Fira Code"), &DESK);
	m.set("use_system_family", &Value::Bool(true), &DESK);
	m.set("bg", &text("#000000"), &DESK);
	let (config, _) = m.save(&DESK);
	let kept = config.find("kept:").unwrap_or(0);
	assert!(kept > 0 && config[kept..].lines().skip(1).all(|l| l.is_empty() || l.starts_with('\t')), "{config}");
}

// Test ID: ddqqb
#[test]
#[cfg_attr(miri, ignore = "too slow under Miri")]
fn choose_auto_on_drops_changes() {
	let mut m = demo();
	m.set("strength", &int(80), &DESK);
	assert_eq!(m.shown_choice("profile", &DESK), "High *");
	m.set("choose_auto", &Value::Bool(true), &DESK);
	assert_eq!(m.shown_choice("profile", &DESK), "High");
	m.set("strength", &int(80), &DESK);
	m.reset("choose_auto", &DESK);
	assert_eq!(m.shown_choice("profile", &DESK), "High", "the reset arrow too");
}

// A spec a program builds in code. It has a theme group with presets of its
// own, and an opener whose default is the desktop's.
struct Shop {
	dark: bool,
}

impl Env for Shop {
	fn rule(&self, name: &str) -> Option<Value> {
		(name == "desktop_opener").then(|| text("xdg-open"))
	}
	fn preset(&self, group: &str, key: &str) -> Option<Preset> {
		if group != "theme" || !["silk", "amber"].contains(&key) {
			return None;
		}
		let bg = match (key, self.dark) {
			("silk", true) => "#101014",
			("silk", false) => "#f4f4f0",
			_ => "#201000",
		};
		Some(Preset {
			key: key.into(),
			label: if key == "silk" { "SilkTerm" } else { "Amber" }.into(),
			temporary: false,
			values: [("bg".to_string(), text(bg))].into(),
		})
	}
}

fn plain(id: &str, kind: Kind, path: &str, default: Value) -> Setting {
	Setting {
		id: id.into(),
		label: id.into(),
		tab: 0,
		control: match kind {
			Kind::Bool => Control::Checkbox,
			Kind::Choice => Control::Dropdown,
			Kind::Color => Control::Color,
			Kind::Int | Kind::Float | Kind::Text => Control::Text,
		},
		kind,
		path: path.into(),
		store: Store::Config,
		default,
		min: f64::NEG_INFINITY,
		max: f64::INFINITY,
		scale: Scale::Linear,
		detents: Vec::new(),
		options: Vec::new(),
		tip: String::new(),
		indent: Indent::FromRelations,
		gate: None,
		auto: None,
		rule: None,
		group: None,
		list: false,
	}
}

fn shop() -> Model {
	let mut opener = plain("opener", Kind::Text, "links.opener", text(""));
	opener.rule = Some(Rule::Named("desktop_opener".into()));
	let mut bg = plain("bg", Kind::Color, "colors.bg", text("#000000"));
	bg.group = Some("theme".into());
	let spec = Spec {
		tabs: vec![Tab { path: "Look".into(), label: "Look".into(), parent: None }],
		settings: vec![plain("theme", Kind::Choice, "theme", text("silk")), bg, opener],
		groups: vec![Group {
			id: "theme".into(),
			chooser: "theme".into(),
			noun: "theme".into(),
			custom: Some("Custom".into()),
			presets: Presets::FromProgram,
			members: Vec::new(),
		}],
		..Spec::default()
	};
	Model::new(spec.finish().unwrap_or_else(|e| panic!("{e:#?}")))
}

// Test ID: ddqs9
#[test]
fn code_spec_checked() {
	let m = shop();
	assert_eq!(m.spec.group("theme").map(|g| g.members.clone()), Some(vec!["bg".to_string()]));
	let mut broken = (*m.spec).clone();
	broken.settings[1].gate = Some("nothing".into());
	broken.groups[0].presets = Presets::Listed(Vec::new());
	let errs = broken.finish().err().unwrap_or_default().join("\n");
	assert!(errs.contains("gate nothing"), "{errs}");
	assert!(errs.contains("no presets"), "{errs}");
}

// Test ID: dg4hh
#[test]
fn program_pick_trimmed() {
	let mut m = shop();
	let dark = Shop { dark: true };
	m.set("theme", &text(" amber\t"), &dark);
	assert_eq!(m.value("theme", &dark), text("amber"));
	assert_eq!(m.shown_choice("theme", &dark), "Amber");
	assert_eq!(m.value("bg", &dark), text("#201000"));
	assert!(m.spec.valid(m.spec.at("theme"), &text("  ")).is_err(), "blank isn't a pick");
}

// Test ID: dg4hj
#[test]
fn one_id_twice_refused() {
	let mut twice = (*shop().spec).clone();
	twice.settings.push(plain("opener", Kind::Text, "links.other", text("")));
	twice.groups.push(twice.groups[0].clone());
	let errs = twice.finish().err().unwrap_or_default().join("\n");
	assert!(errs.contains("opener: that id is another setting's too"), "{errs}");
	assert!(errs.contains("group theme: that id is another group's too"), "{errs}");
}

// A program whose presets are counted as they're built.
struct Counted {
	shop: Shop,
	builds: std::cell::Cell<usize>,
}

impl Env for Counted {
	fn rule(&self, name: &str) -> Option<Value> {
		self.shop.rule(name)
	}
	fn preset(&self, group: &str, key: &str) -> Option<Preset> {
		self.builds.set(self.builds.get() + 1);
		self.shop.preset(group, key)
	}
}

// Test ID: dg4hk
#[test]
fn program_preset_built_once() {
	let mut m = shop();
	let bare = Counted { shop: Shop { dark: true }, builds: 0.into() };
	m.set("bg", &text("#123456"), &bare);
	m.fill_custom("theme", &bare);
	bare.builds.set(0);
	let cache = PresetCache::new(&bare);
	for _ in 0..4 {
		for id in ["theme", "bg", "opener"] {
			let _ = (m.value(id, &cache), m.source(id, &cache), m.can_reset(id, &cache), m.shown_choice(id, &cache));
		}
	}
	assert_eq!(bare.builds.get(), 1, "one key asked for");
	assert_eq!(m.value("bg", &cache), m.value("bg", &bare), "the same answer");
	assert_eq!(cache.preset("theme", "silk").map(|p| p.label), Some("SilkTerm".into()));
	bare.builds.set(0);
	let _ = m.dump(&bare);
	assert_eq!(bare.builds.get(), 1, "a dump builds each preset once");
}

// Test ID: dfek0
#[test]
#[cfg_attr(miri, ignore = "too slow under Miri")]
fn key_case_reads_same() {
	let mut shouty = DEMO.to_string();
	for key in ["label", "default", "range", "detents", "gate", "options"] {
		let up = format!("\n\t\t{}:", key.to_ascii_uppercase());
		shouty = shouty.replace(&format!("\n\t\t{key}:"), &up);
		assert!(shouty.contains(&up), "{key}");
	}
	let plain = Spec::parse(DEMO).unwrap();
	let loud = Spec::parse(&shouty).unwrap_or_else(|e| panic!("{e:#?}"));
	assert_eq!(format!("{:?}", loud.settings), format!("{:?}", plain.settings));
}

// Test ID: dfejz
#[test]
#[cfg_attr(miri, ignore = "too slow under Miri")]
fn lookups_after_spec_edits() {
	let spec = demo().spec;
	for s in &spec.settings {
		assert_eq!(spec.get(&s.id).map(|g| &g.path), Some(&s.path));
	}
	assert!(spec.get("no_such_setting").is_none());
	assert!(spec.get("").is_none());

	// changed after finish, and not finished again
	let mut moved = (*spec).clone();
	moved.settings.reverse();
	moved.settings.push(plain("late", Kind::Int, "late", int(1)));
	for s in &spec.settings {
		assert_eq!(moved.get(&s.id).map(|m| &m.path), Some(&s.path));
	}
	assert_eq!(moved.get("late").map(|s| s.path.as_str()), Some("late"));
	assert!(moved.get("no_such_setting").is_none());

	// never finished
	let raw = Spec {
		settings: vec![plain("a", Kind::Int, "a", int(1))],
		..Spec::default()
	};
	assert_eq!(raw.get("a").map(|s| s.id.as_str()), Some("a"));
	assert!(raw.get("b").is_none());
}

// Test ID: ddqsa
#[test]
fn switchless_rule_default() {
	let mut m = shop();
	let env = Shop { dark: true };
	assert_eq!(m.value("opener", &env), text("xdg-open"));
	assert!(!m.can_reset("opener", &env));
	m.set("opener", &text("xdg-open"), &env);
	assert!(m.can_reset("opener", &env), "typed in, so it no longer follows the desktop");
	assert_eq!(m.state_line("opener", &env), "Set by hand. Default value: xdg-open.");
	m.reset("opener", &env);
	assert_eq!(m.value("opener", &env), text("xdg-open"));
	assert!(m.values.own.is_empty());
}

// Test ID: ddqsb
#[test]
fn program_presets() {
	let mut m = shop();
	let dark = Shop { dark: true };
	let light = Shop { dark: false };
	assert_eq!(m.value("bg", &dark), text("#101014"));
	assert_eq!(m.value("bg", &light), text("#f4f4f0"), "the program's value changes");
	m.set("bg", &text("#123456"), &dark);
	assert_eq!(m.shown_choice("theme", &dark), "SilkTerm *");
	assert_eq!(m.value("bg", &light), text("#123456"), "a change stays in both");
	let back = Model::load(Arc::clone(&m.spec), &m.save(&dark).0, "");
	assert_eq!(back.values, m.values);
	m.set("theme", &text("amber"), &dark);
	assert_eq!(m.shown_choice("theme", &dark), "Amber");
	m.set("theme", &text(CUSTOM), &dark);
	assert_eq!(m.shown_choice("theme", &dark), "Custom");
	assert_eq!(m.value("bg", &dark), text("#000000"), "nothing of its own yet");
}

// Test ID: ddqsc
#[test]
#[cfg_attr(miri, ignore = "too slow under Miri")]
fn temporary_preset_saves_changes() {
	let mut m = demo();
	m.set("profile", &text("low"), &DESK);
	m.set("radius", &int(9), &DESK);
	m.temporary("perf", Some("remote"));
	assert_eq!(m.shown_choice("profile", &DESK), "Remote (temporary)");
	let (config, _) = m.save(&DESK);
	assert!(config.contains("radius: 9"), "{config}");
	m.temporary("perf", None);
	assert_eq!(m.shown_choice("profile", &DESK), "Low *");
}

// Test ID: ddqsd
#[test]
#[cfg_attr(miri, ignore = "too slow under Miri")]
fn kept_lines() {
	let mut m = demo();
	m.set("family", &text("Fira Code"), &DESK);
	m.set("use_system_family", &Value::Bool(true), &DESK);
	m.set("strength", &int(80), &DESK);
	let lines = m.lines(&DESK);
	let kept: Vec<&str> = lines.kept.iter().map(|(p, _)| p.as_str()).collect();
	assert_eq!(kept, ["kept.set_aside.font.family", "kept.changes.perf.preset", "kept.changes.perf.values.text.scrim.strength"]);
	// the switch is back at its default, so it has no line
	assert!(!lines.config.iter().any(|(p, _)| p == "font.use_system_family"));
	assert!(!lines.config.iter().any(|(p, _)| p == "font.family"));
}

// Test ID: ddqss
#[test]
#[cfg_attr(miri, ignore = "too slow under Miri")]
fn held_value_unsaved() {
	let mut m = demo();
	m.hold("family", &text("Iosevka"));
	assert_eq!(m.value("family", &DESK), text("Iosevka"), "over the desktop's");
	m.hold("blur", &int(3));
	assert_eq!(m.value("blur", &DESK), Value::Float(3.0), "over the profile's");
	assert_eq!(m.shown_choice("profile", &DESK), "High", "and no change to it");
	assert_eq!(m.state_line("blur", &DESK), "Set for this run only.");
	let (config, _) = m.save(&DESK);
	assert!(!config.contains("Iosevka") && !config.contains("blur"), "{config}");
	m.set("family", &text("Fira Code"), &DESK);
	assert!(!m.values.held.contains_key("family"), "a change takes its place");
	assert_eq!(m.value("family", &DESK), text("Fira Code"));
}

// Test ID: ddqtt
#[test]
#[cfg_attr(miri, ignore = "too slow under Miri")]
fn chooser_arrow_ends_temporary() {
	let mut m = demo();
	m.set("profile", &text("low"), &DESK);
	m.set("radius", &int(9), &DESK);
	m.set("profile", &text("remote"), &DESK);
	assert!(m.can_reset("profile", &DESK));
	m.reset("profile", &DESK);
	assert!(m.values.session.is_empty(), "Remote is gone");
	assert!(m.changed("perf", &DESK).is_empty(), "and so are the changes");
	let mut plain = demo();
	plain.set("profile", &text("remote"), &DESK);
	assert!(plain.can_reset("profile", &DESK), "with nothing of its own, Remote is still something to undo");
}

// Test ID: dezbq
#[test]
#[cfg_attr(miri, ignore = "too slow under Miri")]
fn stars_match_change_list() {
	let mut m = demo();
	let agree = |m: &Model| {
		for g in ["perf", "theme"] {
			assert_eq!(m.has_changes(g, &DESK), !m.changed(g, &DESK).is_empty(), "{g}");
		}
		for id in ["strength", "radius", "cursor", "bg"] {
			let group = m.spec.at(id).group.as_deref().unwrap_or("");
			let listed = m.changed(group, &DESK).contains(&id);
			assert_eq!(matches!(m.source(id, &DESK), Source::Changed { .. }), listed, "{id}");
			assert_eq!(m.can_reset(id, &DESK), listed, "{id}");
		}
	};
	m.set("profile", &text("low"), &DESK);
	m.set("theme", &text("dark"), &DESK);
	agree(&m);
	assert!(!m.has_changes("perf", &DESK));
	m.set("strength", &int(80), &DESK);
	m.set("cursor", &text("#123456"), &DESK);
	agree(&m);
	// the cursor ends Automatic, so fg keeps what it showed as a change too
	assert_eq!(m.changed("theme", &DESK), ["fg", "cursor"]);
	assert_eq!(m.changed("perf", &DESK), ["scrim", "strength"]);
	assert_eq!(m.shown_choice("theme", &DESK), "Dark *");
	m.set("profile", &text("remote"), &DESK);
	agree(&m);
	assert!(!m.has_changes("perf", &DESK), "they wait under Remote");
	assert_eq!(m.shown_choice("profile", &DESK), "Remote (temporary)");
	m.temporary("perf", None);
	agree(&m);
	assert!(m.has_changes("perf", &DESK), "and come back after it");
	m.set("theme", &text("light"), &DESK);
	agree(&m);
	assert!(!m.has_changes("theme", &DESK));
	assert!(m.has_changes("perf", &DESK), "another group's pick leaves them");
}

// Test ID: df34k
#[test]
#[cfg_attr(miri, ignore = "too slow under Miri")]
fn default_value_not_stored() {
	let mut m = demo();
	let fresh = m.values.clone();
	m.set("idle_min", &int(6), &DESK);
	assert_ne!(m.values, fresh);
	m.set("idle_min", &int(5), &DESK);
	assert_eq!(m.values, fresh, "back at the default is no change");
	let (config, _) = m.save(&DESK);
	assert!(!config.contains("idle_min"), "{config}");
	// a file that names a default, as an older build wrote one, loads as no change
	let back = Model::load(m.spec.clone(), "window:\n\tidle_min: 5\n", "");
	assert_eq!(back.values, fresh);
	// a group member at its default on Custom is still part of Custom's set
	m.set("profile", &text(CUSTOM), &DESK);
	m.set("strength", &int(50), &DESK);
	assert_eq!(m.values.own.get("strength"), Some(&int(50)));
}

// A preset's "*" mark goes with its last change, however the change went, so
// a save and a load give back the same marks.
// Test ID: dg4hm
#[test]
#[cfg_attr(miri, ignore = "too slow under Miri")]
fn star_mark_goes_with_last_change() {
	let mut m = demo();
	m.set("strength", &int(80), &DESK);
	assert_eq!(m.values.changed_on.get("perf").map(String::as_str), Some("high"));
	m.reset("strength", &DESK);
	assert_eq!(m.values.changed_on.get("perf"), None, "the reset arrow");
	m.set("strength", &int(80), &DESK);
	m.set("strength", &int(50), &DESK);
	assert_eq!(m.values.changed_on.get("perf"), None, "set back to High's own value");
	m.set("bg", &text("#101014"), &DESK);
	assert_eq!(m.values.changed_on.get("theme"), None, "set to Dark's own value");
	// a reset under a temporary preset leaves the other changes it hides
	m.set("strength", &int(80), &DESK);
	m.set("radius", &int(9), &DESK);
	m.set("profile", &text("remote"), &DESK);
	m.reset("strength", &DESK);
	m.temporary("perf", None);
	assert_eq!(m.changed("perf", &DESK), ["radius"]);
	// a kept block none of whose values can be read marks nothing
	let back = Model::load(m.spec.clone(), "kept:\n\tchanges:\n\t\tperf:\n\t\t\tpreset: high\n\t\t\tvalues:\n\t\t\t\ttext:\n\t\t\t\t\tscrim:\n\t\t\t\t\t\tstrength: 400\n", "");
	assert_eq!(back.values.changed_on.get("perf"), None, "{:?}", back.values);
}

// Over random edits, a group is marked as changed on a preset only while it
// has a change, and a save reads back with the same changes and marks.
// Test ID: dg4hn
#[test]
#[cfg_attr(miri, ignore = "too slow under Miri")]
#[allow(clippy::cast_sign_loss, clippy::cast_possible_wrap, reason = "a die roll picks a value inside a setting's range")]
fn star_marks_round_trip() {
	let spec = demo().spec;
	let groups: Vec<(String, String, Vec<String>)> = spec.groups.iter().map(|g| (g.id.clone(), g.chooser.clone(), g.members.clone())).collect();
	for seed in 0..256u64 {
		let mut state = seed;
		let mut dice = |n: usize| {
			// splitmix64
			state = state.wrapping_add(0x9e37_79b9_7f4a_7c15);
			let mut z = state;
			z = (z ^ (z >> 30)).wrapping_mul(0xbf58_476d_1ce4_e5b9);
			z = (z ^ (z >> 27)).wrapping_mul(0x94d0_49bb_1331_11eb);
			((z ^ (z >> 31)) % n as u64) as usize
		};
		let mut m = Model::new(Arc::clone(&spec));
		let mut log = Vec::new();
		for _ in 0..24 {
			let (_, chooser, members) = &groups[dice(groups.len())];
			let id = &members[dice(members.len())];
			let s = spec.at(id);
			match dice(5) {
				0 => {
					let options = &spec.at(chooser).options;
					let key = &options[dice(options.len())].0;
					log.push(format!("pick {key}"));
					m.set(chooser, &text(key), &DESK);
				}
				1 => {
					log.push(format!("reset {id}"));
					m.reset(id, &DESK);
				}
				2 => {
					log.push(format!("same {id}"));
					let v = m.value(id, &DESK);
					m.set(id, &v, &DESK);
				}
				_ => {
					let v = match s.kind {
						Kind::Bool => Value::Bool(dice(2) == 0),
						Kind::Int | Kind::Float => int(s.min as i64 + dice((s.max - s.min) as usize + 1) as i64),
						Kind::Color => text(&format!("#{:06x}", dice(0x100_0000))),
						_ => m.value(id, &DESK),
					};
					log.push(format!("set {id} {v:?}"));
					m.set(id, &v, &DESK);
				}
			}
			for (g, _, members) in &groups {
				let marked = m.values.changed_on.contains_key(g);
				let changed = members.iter().any(|x| m.values.changes.contains_key(x));
				assert!(!marked || changed, "seed {seed}: {g} marked with no change, after {log:?}");
			}
		}
		let (config, state) = m.save(&DESK);
		let back = Model::load(Arc::clone(&spec), &config, &state);
		assert_eq!((&back.values.changes, &back.values.changed_on), (&m.values.changes, &m.values.changed_on), "seed {seed}, after {log:?}\n{config}");
	}
}
