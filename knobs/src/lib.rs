// SPDX-License-Identifier: MIT
// Copyright (c) 2026 Bubbles

//! Settings declared in shcl, and what a change to one does to the others.
//!
//! From top to bottom, there's the spec, which is parsed once from a
//! compiled-in file, then the stored values with the rules for reading and
//! changing them, then the files they're saved to. Nothing here draws
//! anything. The spec format is described in `demo/demo.shcl`.

#![allow(clippy::must_use_candidate)]
#![warn(missing_docs)]

use std::cell::RefCell;
use std::collections::{BTreeMap, HashMap};
use std::fmt::Write as _;
use std::sync::Arc;

/// A setting's value. Colors and choices are text.
#[derive(Clone, Debug, PartialEq)]
pub enum Value {
	/// A checkbox.
	Bool(bool),
	/// A whole number.
	Int(i64),
	/// Any other number.
	Float(f64),
	/// Text, a color as `#rrggbb`, or a choice's key.
	Text(String),
}

impl Value {
	/// True only for `Bool(true)`.
	pub fn as_bool(&self) -> bool {
		matches!(self, Value::Bool(true))
	}
	/// A number as a float, or 0 for anything else.
	pub fn as_f64(&self) -> f64 {
		match self {
			Value::Int(i) => int_f64(*i),
			Value::Float(f) => *f,
			Value::Bool(_) | Value::Text(_) => 0.0,
		}
	}
	/// Text, or "" for anything else.
	pub fn as_text(&self) -> &str {
		match self {
			Value::Text(s) => s,
			Value::Bool(_) | Value::Int(_) | Value::Float(_) => "",
		}
	}
	/// The value as a person would read it in a tip.
	pub fn show(&self) -> String {
		match self {
			Value::Bool(true) => "on".into(),
			Value::Bool(false) => "off".into(),
			Value::Int(i) => i.to_string(),
			Value::Float(f) => {
				let s = format!("{f:.2}");
				s.trim_end_matches('0').trim_end_matches('.').to_string()
			}
			Value::Text(s) if s.is_empty() => "(empty)".into(),
			Value::Text(s) => s.clone(),
		}
	}
}

/// What a setting's row shows.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Control {
	/// A title over the rows below it, with no value of its own.
	Heading,
	/// On or off.
	Checkbox,
	/// A slider with a number box.
	Slider,
	/// A number box.
	Number,
	/// A pick from a list.
	Dropdown,
	/// A line of text.
	Text,
	/// A color button.
	Color,
	/// A file name with a browse button.
	File,
	/// No row, for a value nobody edits by hand.
	None,
}

/// The kind of value a setting has.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Kind {
	/// On or off.
	Bool,
	/// A whole number.
	Int,
	/// Any number.
	Float,
	/// Free text.
	Text,
	/// `#rrggbb`.
	Color,
	/// One of the setting's options, by key.
	Choice,
}

/// How a slider spreads its range.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Scale {
	/// Evenly.
	Linear,
	/// More room for the low end.
	Log,
	/// More room for the high end.
	Exp,
}

/// Which file a setting is saved to.
#[derive(Clone, Copy, Debug, PartialEq, Eq, PartialOrd, Ord)]
pub enum Store {
	/// The person's settings.
	Config,
	/// What the program works out by itself.
	State,
}

/// Where an automatic setting's value comes from while its switch is on.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum Rule {
	/// A stored state value, by setting id.
	State(String),
	/// Looked up by the program at run time, through [`Env`].
	Named(String),
}

/// A value a slider snaps to.
#[derive(Clone, Debug)]
pub struct Detent {
	/// Where it snaps.
	pub value: f64,
	/// Shown under the slider, or "" for none.
	pub label: String,
}

/// One setting, as the spec declares it.
#[derive(Clone, Debug)]
pub struct Setting {
	/// What presets and relations call it.
	pub id: String,
	/// What its row says.
	pub label: String,
	/// Index into [`Spec::tabs`]. Unused for `Control::None`.
	pub tab: usize,
	/// What its row shows.
	pub control: Control,
	/// The kind of value it has.
	pub kind: Kind,
	/// Where it's stored in its file.
	pub path: String,
	/// Which file that is.
	pub store: Store,
	/// The value with nothing stored.
	pub default: Value,
	/// The lowest number it takes.
	pub min: f64,
	/// The highest number it takes.
	pub max: f64,
	/// How a slider spreads `min` to `max`.
	pub scale: Scale,
	/// Values a slider snaps to.
	pub detents: Vec<Detent>,
	/// Key and label. A group's chooser gets its presets here, then Custom.
	pub options: Vec<(String, String)>,
	/// The flyover text.
	pub tip: String,
	/// Steps in from the left.
	pub indent: Indent,
	/// A checkbox this only counts under.
	pub gate: Option<String>,
	/// A checkbox that makes this automatic.
	pub auto: Option<String>,
	/// Where the value comes from while `auto` is on, or always when there is
	/// no `auto`.
	pub rule: Option<Rule>,
	/// The preset group this belongs to.
	pub group: Option<String>,
	/// A text setting that also takes a list in the file, as its items joined by ", ".
	pub list: bool,
}

/// How far a setting steps in from the left.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Indent {
	/// Worked out from the relations, by [`Spec::finish`].
	FromRelations,
	/// This many steps, as the spec gives or as worked out.
	Steps(u8),
}

impl Indent {
	/// The steps, or 0 for one not worked out yet.
	pub fn steps(self) -> u8 {
		match self {
			Indent::Steps(n) => n,
			Indent::FromRelations => 0,
		}
	}
}

/// A tab of the dialog.
#[derive(Clone, Debug)]
pub struct Tab {
	/// "Look/Text" for Text under Look.
	pub path: String,
	/// The last part of `path`.
	pub label: String,
	/// Index of the tab it's nested under.
	pub parent: Option<usize>,
}

/// A named set of values for a group's members.
#[derive(Clone, Debug)]
pub struct Preset {
	/// What the chooser stores.
	pub key: String,
	/// What the chooser shows.
	pub label: String,
	/// Lasts until restart, and takes no changes.
	pub temporary: bool,
	/// A value for every member, by setting id.
	pub values: BTreeMap<String, Value>,
}

/// Settings picked together by one dropdown, such as a theme.
#[derive(Clone, Debug)]
pub struct Group {
	/// What members name in their `group`.
	pub id: String,
	/// The dropdown setting that picks.
	pub chooser: String,
	/// What one preset is called, for tips.
	pub noun: String,
	/// The label for the person's own set, if there is one.
	pub custom: Option<String>,
	/// Its presets.
	pub presets: Presets,
	/// Setting ids, in spec order.
	pub members: Vec<String>,
}

/// Where a group's presets come from.
#[derive(Clone, Debug)]
pub enum Presets {
	/// From the spec, in order.
	Listed(Vec<Preset>),
	/// The program's, asked for through [`Env::preset`].
	FromProgram,
}

impl Presets {
	/// The spec's, or none when they're the program's.
	pub fn listed(&self) -> &[Preset] {
		match self {
			Presets::Listed(list) => list,
			Presets::FromProgram => &[],
		}
	}
}

/// The key a group's own set of values is stored under.
pub const CUSTOM: &str = "custom";

impl Group {
	/// One of the spec's presets, by key.
	pub fn preset(&self, key: &str) -> Option<&Preset> {
		self.presets.listed().iter().find(|p| p.key == key)
	}
}

/// Every tab, setting and group, from a spec file.
#[derive(Clone, Debug, Default)]
pub struct Spec {
	/// In order.
	pub tabs: Vec<Tab>,
	/// In screen order.
	pub settings: Vec<Setting>,
	/// In spec order.
	pub groups: Vec<Group>,
	// Setting ids to their place in `settings`, built by `finish`.
	index: HashMap<String, usize>,
}

// Block names a preset uses for itself, so a setting can't use them as an id.
const PRESET_WORDS: &[&str] = &["label", "temporary"];

impl Spec {
	/// A setting by id. A spec changed after [`Spec::finish`] should go
	/// through it again, or an id renamed in place isn't found.
	pub fn get(&self, id: &str) -> Option<&Setting> {
		match self.index.get(id) {
			Some(&i) => {
				if let Some(s) = self.settings.get(i).filter(|s| s.id == id) {
					return Some(s);
				}
			}
			None if self.index.len() == self.settings.len() => return None,
			None => {}
		}
		// not finished, or settings moved since
		self.settings.iter().find(|s| s.id == id)
	}
	/// A spec a program builds itself, with nothing worked out yet. Pass it
	/// through [`Spec::finish`] before use, as [`Spec::parse`] does.
	pub fn new(tabs: Vec<Tab>, settings: Vec<Setting>, groups: Vec<Group>) -> Spec {
		Spec { tabs, settings, groups, index: HashMap::new() }
	}
	fn at(&self, id: &str) -> &Setting {
		// ids come from the spec itself, checked at parse time
		self.get(id).unwrap_or_else(|| panic!("no setting {id}"))
	}
	/// A group by id.
	pub fn group(&self, id: &str) -> Option<&Group> {
		self.groups.iter().find(|g| g.id == id)
	}
	/// The group a dropdown picks for, if it is a chooser.
	pub fn chooser_of(&self, id: &str) -> Option<&Group> {
		self.groups.iter().find(|g| g.chooser == id)
	}
	/// The settings a checkbox makes automatic.
	pub fn under_switch(&self, id: &str) -> Vec<&str> {
		self.settings.iter().filter(|s| s.auto.as_deref() == Some(id)).map(|s| s.id.as_str()).collect()
	}
	// A value equal to its default isn't stored, so the setting follows a later
	// change to the default, and the file lists only what was changed. A
	// group's members are stored anyway, since they're Custom's set, and so is
	// its chooser, since the file's colors are read by it. So is a setting whose
	// value always comes from a rule, which can change under it.
	fn stores_nothing(&self, s: &Setting, v: &Value) -> bool {
		*v == s.default && s.group.is_none() && self.chooser_of(&s.id).is_none() && (s.auto.is_some() || s.rule.is_none())
	}
	/// Whether a checkbox makes any setting automatic.
	pub fn is_switch(&self, id: &str) -> bool {
		self.settings.iter().any(|s| s.auto.as_deref() == Some(id))
	}
	/// Tabs directly under `parent`, or the top row for `None`.
	pub fn tabs_under(&self, parent: Option<usize>) -> Vec<usize> {
		(0..self.tabs.len()).filter(|&i| self.tabs[i].parent == parent).collect()
	}

	/// Parse a spec.
	///
	/// # Errors
	///
	/// Every mistake found in it, as a list.
	pub fn parse(text: &str) -> Result<Spec, Vec<String>> {
		Spec::from_doc(&shcl::Document::parse(text))
	}

	/// [`Spec::parse`] on a document already parsed, for a program that reads
	/// keys of its own from the same text.
	///
	/// # Errors
	///
	/// Every mistake found in it, as a list.
	pub fn from_doc(doc: &shcl::Document) -> Result<Spec, Vec<String>> {
		let mut errs: Vec<String> = doc.diagnostics().iter().filter(|d| d.severity == shcl::Severity::Error).map(|d| format!("line {}: {}", d.line, d.message)).collect();
		let mut spec = Spec::default();

		for path in doc.get_string_array("tabs").unwrap_or_default() {
			let (parent, label) = match path.rsplit_once('/') {
				Some((up, label)) => {
					let Some(p) = spec.tabs.iter().position(|t| t.path == up) else {
						errs.push(format!("tab {path}: {up} must come first"));
						continue;
					};
					(Some(p), label.to_string())
				}
				None => (None, path.clone()),
			};
			spec.tabs.push(Tab { path, label, parent });
		}

		for id in doc.children("settings") {
			match read_setting(doc, &id, &spec.tabs) {
				Ok(s) => spec.settings.push(s),
				Err(e) => errs.push(format!("{id}: {e}")),
			}
		}
		for id in doc.children("groups") {
			match read_group(doc, &id, &spec.settings) {
				Ok(g) => spec.groups.push(g),
				Err(e) => errs.extend(e.into_iter().map(|e| format!("group {id}: {e}"))),
			}
		}
		match spec.finish() {
			Ok(spec) if errs.is_empty() => Ok(spec),
			Ok(_) => Err(errs),
			Err(more) => {
				errs.extend(more);
				Err(errs)
			}
		}
	}

	/// The last step of [`Spec::parse`], for a spec a program built itself.
	/// Choosers get their presets as options, the links are checked, and
	/// indents are worked out. A group's `members` are filled here too.
	///
	/// # Errors
	///
	/// Every broken link.
	pub fn finish(mut self) -> Result<Spec, Vec<String>> {
		self.index = HashMap::with_capacity(self.settings.len());
		for (i, s) in self.settings.iter().enumerate() {
			self.index.entry(s.id.clone()).or_insert(i);
		}
		for g in &mut self.groups {
			g.members = self.settings.iter().filter(|s| s.group.as_deref() == Some(g.id.as_str())).map(|s| s.id.clone()).collect();
		}
		// a chooser lists its presets
		for g in &self.groups {
			let mut options: Vec<(String, String)> = g.presets.listed().iter().map(|p| (p.key.clone(), p.label.clone())).collect();
			if let Some(label) = &g.custom {
				options.push((CUSTOM.into(), label.clone()));
			}
			if let Some(c) = self.settings.iter_mut().find(|s| s.id == g.chooser) {
				c.options = options;
			}
		}
		let errs = self.check_links();
		if errs.is_empty() {
			self.set_indents();
			Ok(self)
		} else {
			Err(errs)
		}
	}

	#[allow(clippy::too_many_lines, reason = "one short check after another")]
	fn check_links(&self) -> Vec<String> {
		let mut errs = Vec::new();
		// the index keeps the first of an id, so a second would never be read
		for (i, s) in self.settings.iter().enumerate() {
			if self.index.get(&s.id) != Some(&i) {
				errs.push(format!("{}: that id is another setting's too", s.id));
			}
		}
		for (i, g) in self.groups.iter().enumerate() {
			if self.groups.iter().position(|o| o.id == g.id) != Some(i) {
				errs.push(format!("group {}: that id is another group's too", g.id));
			}
		}
		// shcl folds case, so A.b and a.b would be one key in the file
		let mut paths: BTreeMap<(String, Store), &str> = BTreeMap::new();
		for s in &self.settings {
			let id = &s.id;
			if PRESET_WORDS.contains(&id.as_str()) {
				errs.push(format!("{id}: that id is taken by presets"));
			}
			if s.control != Control::Heading {
				let folded = s.path.to_ascii_lowercase();
				if s.path.is_empty() {
					errs.push(format!("{id}: no path"));
				} else if folded == "kept" || folded.starts_with("kept.") {
					errs.push(format!("{id}: kept is where set-aside values go"));
				} else if let Some(other) = paths.insert((folded, s.store), id) {
					errs.push(format!("{id}: path {} is {other}'s too", s.path));
				}
				if let Err(e) = self.valid(s, &s.default) {
					errs.push(format!("{id}: default {e}"));
				}
			}
			let is_bool = |other: &str| self.get(other).is_some_and(|o| o.kind == Kind::Bool);
			if let Some(g) = &s.gate
				&& !is_bool(g)
			{
				errs.push(format!("{id}: gate {g} isn't a checkbox"));
			}
			if let Some(a) = &s.auto {
				if s.rule.is_none() {
					errs.push(format!("{id}: auto with no rule"));
				}
				if !is_bool(a) {
					errs.push(format!("{id}: auto {a} isn't a checkbox"));
				} else if self.at(a).auto.is_some() {
					errs.push(format!("{id}: auto {a} is automatic itself"));
				}
			}
			if let Some(Rule::State(from)) = &s.rule
				&& self.get(from).is_none_or(|f| f.store != Store::State)
			{
				errs.push(format!("{id}: rule names {from}, which isn't a state value"));
			}
			if s.store == Store::State && (s.auto.is_some() || s.group.is_some() || s.gate.is_some()) {
				errs.push(format!("{id}: a state value has no relations"));
			}
			if let Some(g) = &s.group {
				if self.group(g).is_none() {
					errs.push(format!("{id}: no group {g}"));
				}
				if self.chooser_of(id).is_some() {
					errs.push(format!("{id}: a chooser can't be in a group"));
				}
			}
			if s.min.is_nan() || s.max.is_nan() {
				errs.push(format!("{id}: a range end isn't a number"));
			} else if s.control == Control::Slider && !(s.min < s.max && s.min.is_finite() && s.max.is_finite()) {
				errs.push(format!("{id}: a slider needs a range"));
			}
			for d in &s.detents {
				if d.value.is_nan() || d.value < s.min || d.value > s.max {
					errs.push(format!("{id}: detent {} is out of range", d.value));
				}
			}
			// a choice is matched without case, so a twin could never be picked
			for (i, (k, _)) in s.options.iter().enumerate() {
				if let Some((twin, _)) = s.options[..i].iter().find(|(t, _)| t.eq_ignore_ascii_case(k)) {
					errs.push(format!("{id}: options {twin} and {k} differ only in case"));
				}
			}
		}
		errs.extend(self.read_loops());
		// gates can chain, but not in a loop
		for s in &self.settings {
			let mut at = s.gate.as_deref();
			let mut hops = 0;
			while let Some(g) = at {
				hops += 1;
				if g == s.id || hops > self.settings.len() {
					errs.push(format!("{}: its gates go round in a loop", s.id));
					break;
				}
				at = self.get(g).and_then(|o| o.gate.as_deref());
			}
		}
		for g in &self.groups {
			match self.get(&g.chooser) {
				Some(c) if c.control == Control::Dropdown && c.kind != Kind::Choice => {
					errs.push(format!("group {}: chooser {} isn't a choice", g.id, c.id));
				}
				Some(c) if c.control == Control::Dropdown => {
					if matches!(g.presets, Presets::Listed(_)) && g.preset(c.default.as_text()).is_none() && c.default.as_text() != CUSTOM {
						errs.push(format!("group {}: chooser default isn't a preset", g.id));
					}
				}
				_ => errs.push(format!("group {}: chooser {} isn't a dropdown", g.id, g.chooser)),
			}
			if matches!(&g.presets, Presets::Listed(list) if list.is_empty()) {
				errs.push(format!("group {}: no presets", g.id));
			}
		}
		errs
	}

	// What Model::value reads to work out a setting's value: its switch, the
	// state value its rule names, and its group's chooser. A state value is
	// read from its file.
	fn reads<'a>(&'a self, s: &'a Setting) -> impl Iterator<Item = &'a str> {
		let from = match &s.rule {
			Some(Rule::State(from)) => Some(from.as_str()),
			Some(Rule::Named(_)) | None => None,
		};
		let chooser = s.group.as_deref().and_then(|g| self.group(g));
		let reads = match s.store {
			Store::Config => [s.auto.as_deref(), from, chooser.map(|g| g.chooser.as_str())],
			Store::State => [None; 3],
		};
		reads.into_iter().flatten()
	}

	// A loop through those would recurse until the stack runs out.
	fn read_loops(&self) -> Vec<String> {
		#[derive(Clone, Copy, PartialEq)]
		enum Mark {
			New,
			Open,
			Done,
		}
		let reads: Vec<Vec<usize>> = self.settings.iter().map(|s| self.reads(s).filter_map(|id| self.index.get(id).copied()).collect()).collect();
		let mut mark = vec![Mark::New; self.settings.len()];
		let mut errs = Vec::new();
		for start in 0..self.settings.len() {
			if mark[start] != Mark::New {
				continue;
			}
			mark[start] = Mark::Open;
			// each setting on the way down, with the next of its reads to try
			let mut path = vec![(start, 0)];
			while let Some(top) = path.last_mut() {
				let at = top.0;
				let Some(&next) = reads[at].get(top.1) else {
					mark[at] = Mark::Done;
					path.pop();
					continue;
				};
				top.1 += 1;
				match mark[next] {
					Mark::New => {
						mark[next] = Mark::Open;
						path.push((next, 0));
					}
					Mark::Open => {
						// an open one is on the path, so this always finds it
						let from = path.iter().position(|&(i, _)| i == next).unwrap_or(0);
						let mut names: Vec<&str> = path[from..].iter().map(|&(i, _)| self.settings[i].id.as_str()).collect();
						names.push(&self.settings[next].id);
						errs.push(format!("{}: reading it goes round in a loop, {}", self.settings[next].id, names.join(" -> ")));
					}
					Mark::Done => {}
				}
			}
		}
		errs
	}

	// One step in for each relation above a setting, unless it says otherwise.
	fn set_indents(&mut self) {
		let depth: Vec<u8> = (0..self.settings.len())
			.map(|i| {
				let mut n = 0u8;
				let mut at = &self.settings[i];
				while let Some(up) = at.gate.as_deref().or(at.auto.as_deref()) {
					n += 1;
					match self.get(up) {
						Some(next) if n < 8 => at = next,
						_ => break,
					}
				}
				n
			})
			.collect();
		for (s, d) in self.settings.iter_mut().zip(depth) {
			if s.indent == Indent::FromRelations {
				s.indent = Indent::Steps(d);
			}
		}
	}

	/// A value checked against what the setting takes. Ints and floats are
	/// converted to each other, but nothing else is.
	///
	/// # Errors
	///
	/// Why the value doesn't fit.
	pub fn valid(&self, s: &Setting, v: &Value) -> Result<Value, String> {
		let in_range = |x: f64| {
			if x.is_nan() || x < s.min || x > s.max { Err(format!("{} is outside {}..{}", Value::Float(x).show(), s.min, s.max)) } else { Ok(()) }
		};
		match (s.kind, v) {
			(Kind::Bool, Value::Bool(_)) | (Kind::Text, Value::Text(_)) => Ok(v.clone()),
			(Kind::Int, Value::Int(_) | Value::Float(_)) => {
				let x = v.as_f64().round();
				in_range(x)?;
				#[allow(clippy::cast_possible_truncation, reason = "whole, and inside the setting's range")]
				let whole = x as i64;
				Ok(Value::Int(whole))
			}
			(Kind::Float, Value::Int(_) | Value::Float(_)) => {
				in_range(v.as_f64())?;
				Ok(Value::Float(v.as_f64()))
			}
			(Kind::Color, Value::Text(t)) if is_color(t) => Ok(Value::Text(t.to_ascii_lowercase())),
			// a choice is matched without case, and stored as the spec writes it
			(Kind::Choice, Value::Text(t)) => {
				let chooser = self.chooser_of(&s.id);
				let word = t.trim();
				if let Some((k, _)) = s.options.iter().find(|(k, _)| k.eq_ignore_ascii_case(word)) {
					Ok(Value::Text(k.clone()))
				} else if chooser.is_some() && word.eq_ignore_ascii_case(CUSTOM) {
					Ok(Value::Text(CUSTOM.to_string()))
				} else if chooser.is_some_and(|g| matches!(g.presets, Presets::FromProgram) && !word.is_empty()) {
					Ok(Value::Text(word.to_string()))
				} else {
					Err(format!("{t} isn't one of the choices"))
				}
			}
			(Kind::Bool | Kind::Int | Kind::Float | Kind::Text | Kind::Color | Kind::Choice, _) => Err(format!("{} is the wrong type", v.show())),
		}
	}
}

fn is_color(t: &str) -> bool {
	t.len() == 7 && t.starts_with('#') && t[1..].chars().all(|c| c.is_ascii_hexdigit())
}

fn read_setting(doc: &shcl::Document, id: &str, tabs: &[Tab]) -> Result<Setting, String> {
	// A row sets a few of the keys read here, and a lookup of one it doesn't
	// have costs as much as one it does. shcl lists them folded to lower case.
	let keys = doc.children(&format!("settings.{id}"));
	let at = |key: &str| keys.iter().any(|k| k == key).then(|| format!("settings.{id}.{key}"));
	let opt = |key: &str| at(key).and_then(|p| doc.get_string(&p).ok());
	let text = |key: &str| opt(key).unwrap_or_default();
	let control = match text("control").as_str() {
		"heading" => Control::Heading,
		"checkbox" => Control::Checkbox,
		"slider" => Control::Slider,
		"number" => Control::Number,
		"dropdown" => Control::Dropdown,
		"text" => Control::Text,
		"color" => Control::Color,
		"file" => Control::File,
		"none" => Control::None,
		other => return Err(format!("control {other:?} isn't one I know")),
	};
	let whole = at("whole").and_then(|p| doc.get_bool(&p).ok()).unwrap_or(false);
	let kind = match text("type").as_str() {
		"bool" => Kind::Bool,
		"int" => Kind::Int,
		"float" => Kind::Float,
		"text" => Kind::Text,
		"color" => Kind::Color,
		"choice" => Kind::Choice,
		"" => match control {
			Control::Checkbox => Kind::Bool,
			Control::Slider | Control::Number if whole => Kind::Int,
			Control::Slider | Control::Number => Kind::Float,
			Control::Dropdown => Kind::Choice,
			Control::Color => Kind::Color,
			Control::Heading | Control::Text | Control::File => Kind::Text,
			Control::None => return Err("a control of none needs a type".into()),
		},
		other => return Err(format!("type {other:?} isn't one I know")),
	};
	let tab = if matches!(control, Control::None) {
		0
	} else {
		let name = text("tab");
		tabs.iter().position(|t| t.path == name).ok_or_else(|| format!("no tab {name:?}"))?
	};
	let range = at("range").map(|p| numbers(doc, &p)).unwrap_or_default();
	let (min, max) = match range.as_slice() {
		[] => (f64::NEG_INFINITY, f64::INFINITY),
		[lo, hi] => (*lo, *hi),
		_ => return Err("range needs 2 numbers".into()),
	};
	let strings = |key: &str| at(key).and_then(|p| doc.get_string_array(&p).ok()).unwrap_or_default();
	let labels = strings("detent_labels");
	let detents = at("detents").map(|p| numbers(doc, &p)).unwrap_or_default().into_iter().enumerate().map(|(i, value)| Detent { value, label: labels.get(i).cloned().unwrap_or_default() }).collect();
	let picks = strings("options");
	let shown = strings("option_labels");
	let options = picks.iter().enumerate().map(|(i, k)| (k.clone(), shown.get(i).unwrap_or(k).clone())).collect();
	let given = at("default");
	let given = given.as_deref();
	let default = match kind {
		_ if control == Control::Heading => Value::Text(String::new()),
		Kind::Bool => Value::Bool(given.and_then(|p| doc.get_bool(p).ok()).unwrap_or(false)),
		Kind::Int => Value::Int(given.and_then(|p| doc.get_int(p).ok()).unwrap_or(0)),
		Kind::Float => Value::Float(given.and_then(|p| number(doc, p)).unwrap_or(0.0)),
		Kind::Text | Kind::Color | Kind::Choice => Value::Text(text("default")),
	};
	let scale = match text("scale").as_str() {
		"" | "linear" => Scale::Linear,
		"log" => Scale::Log,
		"exp" => Scale::Exp,
		other => return Err(format!("scale {other:?} isn't one I know")),
	};
	let store = match text("store").as_str() {
		"" | "config" => Store::Config,
		"state" => Store::State,
		other => return Err(format!("store {other:?} isn't one I know")),
	};
	let rule = opt("rule").map(|r| match r.strip_prefix("state:") {
		Some(from) => Rule::State(from.to_string()),
		None => Rule::Named(r),
	});
	Ok(Setting {
		id: id.to_string(),
		label: text("label"),
		tab,
		control,
		kind,
		path: text("path"),
		store,
		default,
		min,
		max,
		scale,
		detents,
		options,
		tip: text("tip"),
		indent: at("indent").and_then(|p| doc.get_int(&p).ok()).map_or(Indent::FromRelations, |n| Indent::Steps(u8::try_from(n.clamp(0, 8)).unwrap_or(8))),
		gate: opt("gate"),
		auto: opt("auto"),
		rule,
		group: opt("group"),
		list: kind == Kind::Text && at("list").and_then(|p| doc.get_bool(&p).ok()).unwrap_or(false),
	})
}

// shcl keeps ints and floats apart, but a spec author shouldn't have to.
fn number(doc: &shcl::Document, path: &str) -> Option<f64> {
	doc.get_float(path).ok().or_else(|| doc.get_int(path).ok().map(int_f64))
}

// No setting comes near 2^53, past which a float drops an int's low digits.
#[allow(clippy::cast_precision_loss, reason = "settings are far below 2^53")]
fn int_f64(i: i64) -> f64 {
	i as f64
}

fn numbers(doc: &shcl::Document, path: &str) -> Vec<f64> {
	if let Ok(v) = doc.get_float_array(path) {
		return v;
	}
	if let Ok(v) = doc.get_int_array(path) {
		return v.into_iter().map(int_f64).collect();
	}
	// a mixed list, like 0.8, 2
	doc.get_string_array(path).unwrap_or_default().iter().filter_map(|s| s.trim().parse().ok()).collect()
}

fn read_group(doc: &shcl::Document, id: &str, settings: &[Setting]) -> Result<Group, Vec<String>> {
	let at = |key: &str| format!("groups.{id}.{key}");
	let mut errs = Vec::new();
	let from_program = doc.get_bool(&at("from_program")).unwrap_or(false);
	let members: Vec<String> = settings.iter().filter(|s| s.group.as_deref() == Some(id)).map(|s| s.id.clone()).collect();
	let mut by_id: HashMap<&str, &Setting> = HashMap::with_capacity(settings.len());
	for s in settings {
		by_id.entry(s.id.as_str()).or_insert(s);
	}
	let mut presets = Vec::new();
	for key in doc.children(&at("presets")) {
		let p = |k: &str| format!("groups.{id}.presets.{key}.{k}");
		let mut values = BTreeMap::new();
		for name in doc.children(&at(&format!("presets.{key}"))) {
			if PRESET_WORDS.contains(&name.as_str()) {
				continue;
			}
			let Some(&s) = by_id.get(name.as_str()) else {
				errs.push(format!("preset {key}: no setting {name}"));
				continue;
			};
			if s.group.as_deref() != Some(id) {
				errs.push(format!("preset {key}: {name} isn't in this group"));
				continue;
			}
			let path = p(&name);
			let raw = match s.kind {
				Kind::Bool => doc.get_bool(&path).map(Value::Bool).ok(),
				Kind::Int | Kind::Float => number(doc, &path).map(Value::Float),
				Kind::Text | Kind::Color | Kind::Choice => doc.get_string(&path).map(Value::Text).ok(),
			};
			match raw.map(|v| Spec::default().valid(s, &v)) {
				Some(Ok(v)) => {
					values.insert(name, v);
				}
				Some(Err(e)) => errs.push(format!("preset {key}: {name} {e}")),
				None => errs.push(format!("preset {key}: {name} has no value I can read")),
			}
		}
		for m in &members {
			if !values.contains_key(m) {
				errs.push(format!("preset {key}: no value for {m}"));
			}
		}
		presets.push(Preset {
			label: doc.get_string(&p("label")).unwrap_or_else(|_| key.clone()),
			temporary: doc.get_bool(&p("temporary")).unwrap_or(false),
			key,
			values,
		});
	}
	if from_program && !presets.is_empty() {
		errs.push(format!("group {id}: presets given, but they're from the program"));
	}
	if !errs.is_empty() {
		return Err(errs);
	}
	Ok(Group {
		id: id.to_string(),
		chooser: doc.get_string(&at("chooser")).unwrap_or_default(),
		noun: doc.get_string(&at("noun")).unwrap_or_else(|_| "preset".into()),
		custom: doc.get_string(&at("custom")).ok(),
		presets: if from_program { Presets::FromProgram } else { Presets::Listed(presets) },
		members,
	})
}

impl Setting {
	/// Slider position, 0..1, for a value.
	pub fn to_t(&self, v: f64) -> f64 {
		let span = self.max - self.min;
		if span <= 0.0 {
			return 0.0;
		}
		// a box can take more than its slider does, and past the ends the log is NaN
		let v = v.clamp(self.min, self.max);
		let t = match self.scale {
			Scale::Linear => (v - self.min) / span,
			Scale::Log => (1.0 + v - self.min).ln() / (1.0 + span).ln(),
			Scale::Exp => 1.0 - (1.0 + self.max - v).ln() / (1.0 + span).ln(),
		};
		t.clamp(0.0, 1.0)
	}
	/// The value at a slider position, rounded for an int.
	pub fn from_t(&self, t: f64) -> f64 {
		let t = t.clamp(0.0, 1.0);
		let span = self.max - self.min;
		let v = match self.scale {
			Scale::Linear => self.min + t * span,
			Scale::Log => self.min + (1.0 + span).powf(t) - 1.0,
			Scale::Exp => self.max - (1.0 + span).powf(1.0 - t) + 1.0,
		};
		let v = v.clamp(self.min, self.max);
		if self.kind == Kind::Int { v.round() } else { v }
	}
	/// A slider position pulled onto a detent within `near` of it.
	pub fn snap_t(&self, t: f64, near: f64) -> f64 {
		self.detents.iter().map(|d| self.to_t(d.value)).filter(|dt| (dt - t).abs() <= near).min_by(|a, b| (a - t).abs().total_cmp(&(b - t).abs())).unwrap_or(t)
	}
}

/// What the program looks up at run time. That's a named rule, such as the
/// desktop's font or colors picked from the wallpaper, and the presets of a
/// group that has the program's own. Each gives `None` when there's nothing to
/// follow.
pub trait Env {
	/// The value of a named rule.
	fn rule(&self, name: &str) -> Option<Value>;
	/// A preset of a group that has the program's own.
	fn preset(&self, _group: &str, _key: &str) -> Option<Preset> {
		None
	}
	/// [`Env::preset`], shared. Each member's value reads its group's whole
	/// preset, so a refresh that builds one per call costs the square of the
	/// members. [`PresetCache`] builds each once.
	fn preset_shared(&self, group: &str, key: &str) -> Option<Arc<Preset>> {
		self.preset(group, key).map(Arc::new)
	}
}

/// An [`Env`] that builds each of the program's presets once, for a run of
/// calls that read many members, such as a window's refresh. The program's
/// presets can change between runs, so make a new one for each.
pub struct PresetCache<'a> {
	env: &'a dyn Env,
	// few groups and keys, so a list
	built: RefCell<Vec<Built>>,
}

// group, key, and what the program gave for them
type Built = (String, String, Option<Arc<Preset>>);

impl<'a> PresetCache<'a> {
	/// Nothing built yet.
	pub fn new(env: &'a dyn Env) -> PresetCache<'a> {
		PresetCache { env, built: RefCell::new(Vec::new()) }
	}
}

impl Env for PresetCache<'_> {
	fn rule(&self, name: &str) -> Option<Value> {
		self.env.rule(name)
	}
	fn preset(&self, group: &str, key: &str) -> Option<Preset> {
		self.preset_shared(group, key).map(|p| (*p).clone())
	}
	fn preset_shared(&self, group: &str, key: &str) -> Option<Arc<Preset>> {
		let hit = self.built.borrow().iter().find(|(g, k, _)| g == group && k == key).map(|(.., p)| p.clone());
		if let Some(p) = hit {
			return p;
		}
		let p = self.env.preset_shared(group, key);
		self.built.borrow_mut().push((group.to_string(), key.to_string(), p.clone()));
		p
	}
}

/// No values, for code that never uses a named rule.
#[derive(Clone, Copy, Debug, Default)]
pub struct NoEnv;
impl Env for NoEnv {
	fn rule(&self, _: &str) -> Option<Value> {
		None
	}
}

/// Everything stored, by setting id.
#[derive(Clone, Debug, Default, PartialEq)]
pub struct Values {
	/// The person's own values. For a group member it's the Custom set.
	pub own: BTreeMap<String, Value>,
	/// Changes made while a preset is in force, the "*" ones.
	pub changes: BTreeMap<String, Value>,
	/// Group id to the preset its changes were made on.
	pub changed_on: BTreeMap<String, String>,
	/// What the program worked out, for [`Store::State`] settings.
	pub state: BTreeMap<String, Value>,
	/// Group id to a temporary preset. Never saved.
	pub session: BTreeMap<String, String>,
	/// Values for this run only, over everything else, such as one given on a
	/// command line. Never saved.
	pub held: BTreeMap<String, Value>,
}

/// Where a setting's value comes from right now, for its tip.
#[derive(Clone, Debug, PartialEq)]
pub enum Source {
	/// Nothing set.
	Default,
	/// Set by hand.
	Own,
	/// From its rule. The value set by hand, if any, is kept.
	Automatic {
		/// The value set by hand.
		kept: Option<Value>,
	},
	/// From the preset its group is on.
	Preset {
		/// The preset's label.
		preset: String,
		/// What the group calls one.
		noun: String,
	},
	/// Changed on top of the preset its group is on.
	Changed {
		/// The preset's label.
		preset: String,
		/// What the group calls one.
		noun: String,
		/// The preset's own value.
		was: Value,
	},
	/// Worked out by the program.
	State,
	/// Held for this run.
	Held,
}

/// What goes in the files, in spec order. `kept` lines have their full path.
#[derive(Clone, Debug, Default, PartialEq)]
pub struct Lines {
	/// The settings file, by path.
	pub config: Vec<(String, Value)>,
	/// Also the settings file, under `kept`. These are values set aside under
	/// a switch that's on, and changes on a preset.
	pub kept: Vec<(String, Value)>,
	/// The state file, by path.
	pub state: Vec<(String, Value)>,
}

/// A spec and what's stored for it.
#[derive(Clone, Debug)]
pub struct Model {
	/// Shared by every model of one spec.
	pub spec: Arc<Spec>,
	/// What is stored.
	pub values: Values,
}

// models of one spec are the same when they store the same
impl PartialEq for Model {
	fn eq(&self, other: &Self) -> bool {
		self.values == other.values
	}
}

// A preset the spec lists, or one the program built.
enum Found<'a> {
	Listed(&'a Preset),
	Built(Arc<Preset>),
}

impl std::ops::Deref for Found<'_> {
	type Target = Preset;
	fn deref(&self) -> &Preset {
		match self {
			Found::Listed(p) => p,
			Found::Built(p) => p,
		}
	}
}

// A preset by key, from the spec or from the program. Custom gives None.
fn preset_of<'a>(g: &'a Group, key: &str, env: &dyn Env) -> Option<Found<'a>> {
	if key == CUSTOM {
		return None;
	}
	match g.presets {
		Presets::FromProgram => env.preset_shared(&g.id, key).map(Found::Built),
		Presets::Listed(_) => g.preset(key).map(Found::Listed),
	}
}

impl Model {
	/// Nothing stored yet.
	pub fn new(spec: impl Into<Arc<Spec>>) -> Model {
		Model { spec: spec.into(), values: Values::default() }
	}

	/// What a setting is right now, from wherever it comes from.
	pub fn value(&self, id: &str, env: &dyn Env) -> Value {
		let s = self.spec.at(id);
		if let Some(v) = self.values.held.get(id) {
			return v.clone();
		}
		if s.store == Store::State {
			return self.values.state.get(id).cloned().unwrap_or_else(|| s.default.clone());
		}
		if let Some(v) = self.automatic(s, env) {
			return v;
		}
		self.base(s, env)
	}

	// The rule's value while the auto checkbox is on and the rule gives one.
	fn automatic(&self, s: &Setting, env: &dyn Env) -> Option<Value> {
		let sw = s.auto.as_deref()?;
		if !self.value(sw, env).as_bool() {
			return None;
		}
		self.rule_answer(s, env)
	}

	fn rule_answer(&self, s: &Setting, env: &dyn Env) -> Option<Value> {
		let v = match s.rule.as_ref()? {
			Rule::State(from) => self.value(from, env),
			Rule::Named(name) => env.rule(name)?,
		};
		self.spec.valid(s, &v).ok()
	}

	/// What a setting has with nothing of its own. That's its rule's value
	/// where it has a rule and no switch, or else its default.
	pub fn default_of(&self, id: &str, env: &dyn Env) -> Value {
		self.fallback(self.spec.at(id), env)
	}

	fn fallback(&self, s: &Setting, env: &dyn Env) -> Value {
		if s.auto.is_none()
			&& let Some(v) = self.rule_answer(s, env)
		{
			return v;
		}
		s.default.clone()
	}

	// Whether it has a value of its own that counts as set. Where the default
	// comes from a rule, any value counts, since the rule's value can change.
	fn has_own(&self, s: &Setting) -> bool {
		match self.values.own.get(&s.id) {
			None => false,
			Some(_) if s.auto.is_none() && s.rule.is_some() => true,
			Some(v) => *v != s.default,
		}
	}

	// The value with no switch in play: a preset's, a change to it, or the own.
	fn base(&self, s: &Setting, env: &dyn Env) -> Value {
		if let Some((key, p)) = self.preset_for(s, env) {
			if !p.temporary
				&& self.values.changed_on.get(s.group.as_deref().unwrap_or("")) == Some(&key)
				&& let Some(v) = self.values.changes.get(&s.id)
			{
				return v.clone();
			}
			return p.values.get(&s.id).cloned().unwrap_or_else(|| self.fallback(s, env));
		}
		self.values.own.get(&s.id).cloned().unwrap_or_else(|| self.fallback(s, env))
	}

	// The preset a group member follows, when it isn't Custom.
	fn preset_for<'a>(&'a self, s: &Setting, env: &dyn Env) -> Option<(String, Found<'a>)> {
		let g = self.spec.group(s.group.as_deref()?)?;
		let key = self.chosen(&g.id, env);
		preset_of(g, &key, env).map(|p| (key, p))
	}

	/// The preset key a group is on, or [`CUSTOM`]. A temporary one wins.
	pub fn chosen(&self, group: &str, env: &dyn Env) -> String {
		if let Some(t) = self.values.session.get(group) {
			return t.clone();
		}
		self.stored_choice(group, env)
	}

	/// The group's pick with no temporary preset, the one a restart comes back to.
	pub fn stored_choice(&self, group: &str, env: &dyn Env) -> String {
		let Some(g) = self.spec.group(group) else {
			return String::new();
		};
		match self.value(&g.chooser, env) {
			Value::Text(key) => key,
			Value::Bool(_) | Value::Int(_) | Value::Float(_) => String::new(),
		}
	}

	/// Put a temporary preset in force, or take it away with `None`. Nothing is
	/// stored, and the "*" changes of the pick under it wait until it's gone.
	pub fn temporary(&mut self, group: &str, key: Option<&str>) {
		match key {
			Some(k) => {
				self.values.session.insert(group.to_string(), k.to_string());
			}
			None => {
				self.values.session.remove(group);
			}
		}
	}

	/// Keeps a value for this run, over everything else. Nothing is stored, and a
	/// change on screen takes its place.
	pub fn hold(&mut self, id: &str, v: &Value) {
		if let Some(v) = self.spec.get(id).and_then(|s| self.spec.valid(s, v).ok()) {
			self.values.held.insert(id.to_string(), v);
		}
	}

	/// Stop holding a value, so the stored one counts again.
	pub fn release(&mut self, id: &str) {
		self.values.held.remove(id);
	}

	/// The settings changed on top of the group's preset, in spec order.
	pub fn changed(&self, group: &str, env: &dyn Env) -> Vec<&str> {
		self.changes_on(group, &self.chosen(group, env))
	}

	/// Whether anything is changed on top of the group's preset, without
	/// listing it.
	pub fn has_changes(&self, group: &str, env: &dyn Env) -> bool {
		// most groups have none, so the pick isn't worth working out
		self.values.changed_on.contains_key(group) && self.any_changes_on(group, &self.chosen(group, env))
	}

	// The group's members, if its changes were made on `key`.
	fn kept_on(&self, group: &str, key: &str) -> &[String] {
		if self.values.changed_on.get(group).map(String::as_str) != Some(key) {
			return &[];
		}
		self.spec.group(group).map_or(&[], |g| g.members.as_slice())
	}

	fn changes_on(&self, group: &str, key: &str) -> Vec<&str> {
		self.kept_on(group, key).iter().filter(|m| self.values.changes.contains_key(*m)).map(String::as_str).collect()
	}

	fn any_changes_on(&self, group: &str, key: &str) -> bool {
		self.kept_on(group, key).iter().any(|m| self.values.changes.contains_key(m))
	}

	// A group member changed on top of `key`, its group's pick.
	fn is_changed(&self, s: &Setting, key: &str) -> bool {
		self.values.changes.contains_key(&s.id) && s.group.as_deref().is_some_and(|g| self.values.changed_on.get(g).map(String::as_str) == Some(key))
	}

	/// What a dropdown shows for its current value. A chooser shows its
	/// preset, with " *" when anything was changed on top of it.
	pub fn shown_choice(&self, id: &str, env: &dyn Env) -> String {
		let s = self.spec.at(id);
		let Some(g) = self.spec.chooser_of(id) else {
			let key = self.value(id, env).as_text().to_string();
			return s.options.iter().find(|(k, _)| *k == key).map_or(key, |(_, l)| l.clone());
		};
		let key = self.chosen(&g.id, env);
		let starred = self.any_changes_on(&g.id, &key);
		let label = match preset_of(g, &key, env) {
			Some(p) => p.label.clone(),
			None if key == CUSTOM => g.custom.clone().unwrap_or(key),
			None => key,
		};
		if starred { format!("{label} *") } else { label }
	}

	/// Whether a setting counts, which is only while every gate above it is on.
	pub fn counts(&self, id: &str, env: &dyn Env) -> bool {
		let mut at = self.spec.at(id).gate.as_deref();
		while let Some(g) = at {
			if !self.value(g, env).as_bool() {
				return false;
			}
			at = self.spec.at(g).gate.as_deref();
		}
		true
	}

	/// Where a setting's value comes from, for its tip.
	pub fn source(&self, id: &str, env: &dyn Env) -> Source {
		let s = self.spec.at(id);
		if self.values.held.contains_key(id) {
			return Source::Held;
		}
		if s.store == Store::State {
			return Source::State;
		}
		if self.automatic(s, env).is_some() {
			let kept = self.values.own.get(id).filter(|v| **v != s.default).cloned();
			return Source::Automatic { kept: if s.group.is_some() { None } else { kept } };
		}
		if let Some((key, p)) = self.preset_for(s, env) {
			let group = s.group.as_deref().unwrap_or("");
			let noun = self.spec.group(group).map(|g| g.noun.clone()).unwrap_or_default();
			let was = p.values.get(id).cloned().unwrap_or_else(|| s.default.clone());
			if self.is_changed(s, &key) {
				return Source::Changed { preset: p.label.clone(), noun, was };
			}
			return Source::Preset { preset: p.label.clone(), noun };
		}
		if self.has_own(s) { Source::Own } else { Source::Default }
	}

	/// The tip, which is the description, a blank line, then where the value
	/// comes from.
	pub fn tip(&self, id: &str, env: &dyn Env) -> String {
		let mut out = self.spec.at(id).tip.clone();
		let line = self.state_line(id, env);
		if !line.is_empty() {
			if !out.is_empty() {
				out.push_str("\n\n");
			}
			out.push_str(&line);
		}
		out
	}

	/// One line on where a setting's value comes from. Empty for a default.
	pub fn state_line(&self, id: &str, env: &dyn Env) -> String {
		self.state_line_shown(id, env, &|_, v| v.show())
	}

	/// [`Model::state_line`] with each value written by `show`, for a program
	/// that shows values in other units than the file's.
	pub fn state_line_shown(&self, id: &str, env: &dyn Env, show: &dyn Fn(&Setting, &Value) -> String) -> String {
		let s = self.spec.at(id);
		let mut line = match self.source(id, env) {
			Source::Default | Source::State => String::new(),
			Source::Held => "Set for this run only.".into(),
			Source::Own => format!("Set by hand. Default value: {}.", show(s, &self.fallback(s, env))),
			Source::Automatic { kept: None } => "Automatic.".into(),
			Source::Automatic { kept: Some(v) } => {
				format!("Automatic. Your value of {} is kept for later.", show(s, &v))
			}
			Source::Preset { preset, noun } => format!("From the {preset} {noun}."),
			Source::Changed { preset, noun, was } => {
				format!("Changed. The {preset} {noun}'s value is {}.", show(s, &was))
			}
		};
		if let Some(g) = self.spec.chooser_of(id) {
			let changed: Vec<&str> = self.changed(&g.id, env).iter().map(|c| self.spec.at(c).label.as_str()).collect();
			if !changed.is_empty() {
				line = format!("Changed here: {}. Picking another {} drops these changes.", changed.join(", "), g.noun);
			}
		}
		line
	}

	/// Whether the reset arrow has anything to do.
	pub fn can_reset(&self, id: &str, env: &dyn Env) -> bool {
		let s = self.spec.at(id);
		if self.values.held.contains_key(id) {
			return true;
		}
		// a temporary preset is something the chooser's arrow takes away
		if self.spec.chooser_of(id).is_some_and(|g| self.values.session.contains_key(&g.id)) {
			return true;
		}
		match s.store {
			Store::State => self.values.state.contains_key(id),
			Store::Config => match self.preset_for(s, env) {
				Some((key, p)) if !p.temporary => self.is_changed(s, &key),
				Some(_) => false,
				None => self.has_own(s),
			},
		}
	}

	/// The reset arrow. A change goes back to its preset's value, and anything
	/// else to its default. It's the one way a value set by hand is thrown away.
	pub fn reset(&mut self, id: &str, env: &dyn Env) {
		// a handle of its own, since the calls below take self mutably
		let spec = Arc::clone(&self.spec);
		let s = spec.at(id);
		if self.values.held.remove(id).is_some() {
			return;
		}
		// the chooser's arrow is a pick of the default, so its "*" changes and a
		// temporary preset go too
		if let Some(g) = spec.chooser_of(id) {
			self.temporary(&g.id, None);
			self.drop_changes(&g.id);
		}
		if s.store == Store::State {
			self.values.state.remove(id);
			return;
		}
		if self.preset_for(s, env).is_some() {
			self.values.changes.remove(id);
			if let Some(g) = &s.group {
				self.unmark_if_unchanged(g);
			}
			return;
		}
		self.values.own.remove(id);
		self.picking_again(id, env);
	}

	// Turning on a chooser's auto checkbox is a pick like any other, so the
	// "*" changes go.
	fn picking_again(&mut self, id: &str, env: &dyn Env) {
		// a handle of its own, since drop_changes takes self mutably
		let spec = Arc::clone(&self.spec);
		let group = spec.groups.iter().find(|g| spec.at(&g.chooser).auto.as_deref() == Some(id));
		if let Some(g) = group
			&& self.value(id, env).as_bool()
		{
			self.drop_changes(&g.id);
		}
	}

	/// A change made on screen, with everything it does to the settings around it.
	pub fn set(&mut self, id: &str, v: &Value, env: &dyn Env) {
		// a handle of its own, since the calls below take self mutably
		let spec = Arc::clone(&self.spec);
		let s = spec.at(id);
		let Ok(v) = spec.valid(s, v) else {
			return;
		};
		self.values.held.remove(id);
		if s.store == Store::State {
			self.values.state.insert(s.id.clone(), v);
			return;
		}
		if let Some(gr) = spec.chooser_of(id) {
			// picking drops the "*" changes, and a temporary pick stores nothing
			if preset_of(gr, v.as_text(), env).is_some_and(|p| p.temporary) {
				self.temporary(&gr.id, Some(v.as_text()));
				return;
			}
			self.temporary(&gr.id, None);
			self.drop_changes(&gr.id);
		}
		if let Some(gate) = &s.gate
			&& !self.value(gate, env).as_bool()
		{
			self.set(gate, &Value::Bool(true), env);
		}
		if let Some(sw) = &s.auto
			&& self.value(sw, env).as_bool()
		{
			// the others under the checkbox keep what they show
			let others: Vec<(&str, Value)> = spec.under_switch(sw).into_iter().filter(|m| *m != id).map(|m| (m, self.value(m, env))).collect();
			self.write(sw, Value::Bool(false), env);
			for (m, shown) in others {
				self.write(m, shown, env);
			}
		}
		if spec.is_switch(id) && !v.as_bool() && self.value(id, env).as_bool() {
			// one with nothing of its own to fall back on keeps what it shows
			let keep: Vec<(&str, Value)> = spec.under_switch(id).into_iter().filter(|m| spec.at(m).group.is_none() && !self.values.own.contains_key(*m)).map(|m| (m, self.value(m, env))).collect();
			self.write(id, v, env);
			for (m, shown) in keep {
				self.put_own(spec.at(m), shown);
			}
			return;
		}
		self.write(id, v, env);
		self.picking_again(id, env);
	}

	// Store a value where its setting keeps one right now, as a change while
	// a preset is in force or else as its own.
	fn write(&mut self, id: &str, v: Value, env: &dyn Env) {
		// a handle of its own, since the calls below take self mutably
		let spec = Arc::clone(&self.spec);
		let s = spec.at(id);
		if let Some(g) = &s.group {
			// a change ends a temporary preset, which would hide it
			self.temporary(g, None);
			let found = self.preset_for(s, env).map(|(key, p)| (key, p.values.get(id) == Some(&v)));
			if let Some((key, same)) = found {
				self.pin_chooser(g, env);
				if self.values.changed_on.get(g) != Some(&key) {
					self.drop_changes(g);
					self.values.changed_on.insert(g.clone(), key);
				}
				if same {
					self.values.changes.remove(id);
					self.unmark_if_unchanged(g);
				} else {
					self.values.changes.insert(s.id.clone(), v);
				}
				return;
			}
		}
		self.put_own(s, v);
	}

	fn put_own(&mut self, s: &Setting, v: Value) {
		if self.spec.stores_nothing(s, &v) {
			self.values.own.remove(&s.id);
		} else {
			self.values.own.insert(s.id.clone(), v);
		}
	}

	// A change to a preset's row stops the program choosing, and keeps the
	// preset it had chosen, since a fresh pick would undo the change.
	fn pin_chooser(&mut self, group: &str, env: &dyn Env) {
		// a handle of its own, since put_own takes self mutably
		let spec = Arc::clone(&self.spec);
		let Some(c) = spec.group(group).map(|g| g.chooser.as_str()) else {
			return;
		};
		let Some(sw) = spec.at(c).auto.as_deref() else {
			return;
		};
		if self.value(sw, env).as_bool() {
			let shown = self.value(c, env);
			self.values.own.insert(c.to_string(), shown);
			self.put_own(spec.at(sw), Value::Bool(false));
		}
	}

	fn drop_changes(&mut self, group: &str) {
		for m in self.spec.group(group).map_or(&[][..], |g| g.members.as_slice()) {
			self.values.changes.remove(m);
		}
		self.values.changed_on.remove(group);
	}

	// The mark goes with the group's last change. A save writes no mark without
	// a change, so one kept here would differ from the file, and a merge that
	// compares stores would take the file's copy for no change. Any member
	// counts, since a temporary preset hides changes that are still kept.
	fn unmark_if_unchanged(&mut self, group: &str) {
		let members = self.spec.group(group).map_or(&[][..], |g| g.members.as_slice());
		if !members.iter().any(|m| self.values.changes.contains_key(m)) {
			self.values.changed_on.remove(group);
		}
	}

	/// Fill a group's own set from what's showing, if it has none yet. Run
	/// once on a first launch, so Custom starts as the preset in force.
	pub fn fill_custom(&mut self, group: &str, env: &dyn Env) {
		let Some(members) = self.spec.group(group).map(|g| g.members.as_slice()) else {
			return;
		};
		if members.iter().any(|m| self.values.own.contains_key(m)) {
			return;
		}
		let env = PresetCache::new(env);
		// the preset's own values rather than what a rule shows over them
		for m in members {
			let v = self.base(self.spec.at(m), &env);
			self.values.own.insert(m.clone(), v);
		}
	}

	/// What goes in the files. Own values go at their paths, except one under a
	/// checkbox that's on, which goes under `kept.set_aside`. Changes go under
	/// `kept.changes`, with the preset they were made on, and stay there while a
	/// temporary preset hides them. A group member's own value is its Custom
	/// one, so it always stays put.
	pub fn lines(&self, env: &dyn Env) -> Lines {
		let env = &PresetCache::new(env);
		let mut out = Lines::default();
		for s in &self.spec.settings {
			if s.store == Store::State {
				if let Some(v) = self.values.state.get(&s.id) {
					out.state.push((s.path.clone(), v.clone()));
				}
				continue;
			}
			let Some(v) = self.values.own.get(&s.id) else {
				continue;
			};
			let aside = s.group.is_none() && s.auto.as_deref().is_some_and(|sw| self.value(sw, env).as_bool());
			if aside {
				out.kept.push((format!("kept.set_aside.{}", s.path), v.clone()));
			} else {
				out.config.push((s.path.clone(), v.clone()));
			}
		}
		for g in &self.spec.groups {
			let on = self.stored_choice(&g.id, env);
			let changed = self.changes_on(&g.id, &on);
			if changed.is_empty() {
				continue;
			}
			let base = format!("kept.changes.{}", g.id);
			out.kept.push((format!("{base}.preset"), Value::Text(on.clone())));
			for id in changed {
				let s = self.spec.at(id);
				out.kept.push((
					format!("{base}.values.{}", s.path),
					// changes_on gave only ids that are in changes
					self.values.changes[id].clone(),
				));
			}
		}
		out
	}

	/// The config and state files, from [`Model::lines`], with `kept` last.
	pub fn save(&self, env: &dyn Env) -> (String, String) {
		let lines = self.lines(env);
		let mut config = shcl::Document::new();
		let mut state = shcl::Document::new();
		for (path, v) in lines.config.iter().chain(&lines.kept) {
			put(&mut config, path, v);
		}
		for (path, v) in &lines.state {
			put(&mut state, path, v);
		}
		if config.exists("kept") {
			let _ = config.set_comment("kept", "Saved by the program, so these values can be used again later.");
		}
		(config.to_canonical(), state.to_canonical())
	}

	/// Read the files back. A value that fails its setting's checks is dropped,
	/// as is a change made on a preset that's no longer the one picked, and a
	/// value that's only its default, so the next save leaves it out.
	pub fn load(spec: impl Into<Arc<Spec>>, config: &str, state: &str) -> Model {
		Model::load_docs(spec, &shcl::Document::parse(config), &shcl::Document::parse(state))
	}

	/// [`Model::load`] from documents already parsed.
	pub fn load_docs(spec: impl Into<Arc<Spec>>, config: &shcl::Document, state: &shcl::Document) -> Model {
		let mut m = Model::new(spec);
		let spec = &m.spec;
		for s in &spec.settings {
			if s.control == Control::Heading {
				continue;
			}
			let (doc, paths) = match s.store {
				Store::State => (state, vec![s.path.clone()]),
				Store::Config => (config, vec![s.path.clone(), format!("kept.set_aside.{}", s.path)]),
			};
			let found = paths.iter().find_map(|p| take(doc, p, s).and_then(|v| spec.valid(s, &v).ok()));
			// a temporary pick is never stored, so a file that names one names nothing
			let temporary = |v: &Value| spec.chooser_of(&s.id).and_then(|g| g.preset(v.as_text())).is_some_and(|p| p.temporary);
			if let Some(v) = found {
				if s.store == Store::State {
					m.values.state.insert(s.id.clone(), v);
				} else if !temporary(&v) && !spec.stores_nothing(s, &v) {
					m.values.own.insert(s.id.clone(), v);
				}
			}
		}
		for g in &spec.groups {
			let base = format!("kept.changes.{}", g.id);
			let Ok(on) = config.get_string(&format!("{base}.preset")) else {
				continue;
			};
			// the program's presets can't be asked for yet, so only Custom is ruled out
			let gone = match g.presets {
				Presets::FromProgram => on == CUSTOM,
				Presets::Listed(_) => g.preset(&on).is_none_or(|p| p.temporary),
			};
			if m.stored_choice(&g.id, &NoEnv) != on || gone {
				continue;
			}
			let mut read = false;
			for id in &g.members {
				let s = spec.at(id);
				let p = format!("{base}.values.{}", s.path);
				if let Some(v) = take(config, &p, s).and_then(|v| spec.valid(s, &v).ok()) {
					m.values.changes.insert(id.clone(), v);
					read = true;
				}
			}
			// marked only with a change, as unmark_if_unchanged keeps it
			if read {
				m.values.changed_on.insert(g.id.clone(), on);
			}
		}
		m
	}

	/// A line per setting with its value and where it came from, for logs.
	pub fn dump(&self, env: &dyn Env) -> String {
		let env = &PresetCache::new(env);
		let mut out = String::new();
		for s in &self.spec.settings {
			if s.control == Control::Heading {
				continue;
			}
			let _ = writeln!(out, "{} = {}  {}", s.id, self.value(&s.id, env).show(), self.state_line(&s.id, env));
		}
		out
	}
}

fn put(doc: &mut shcl::Document, path: &str, v: &Value) {
	let set = match v {
		Value::Bool(b) => doc.set_bool(path, *b),
		Value::Int(i) => doc.set_int(path, *i),
		Value::Float(f) => doc.set_float(path, *f),
		Value::Text(t) => doc.set_string(path, t),
	};
	// paths are the spec's and values passed its checks, so a refusal is a bug
	debug_assert_eq!(set, shcl::SetStatus::Ok, "{path}");
}

fn take(doc: &shcl::Document, path: &str, s: &Setting) -> Option<Value> {
	if !doc.exists(path) {
		return None;
	}
	// `get_string` would hand a list back as its text
	if doc.kind(path) == shcl::ValueKind::Array {
		return s.list.then(|| doc.get_string_array(path).ok()).flatten().map(|items| Value::Text(items.join(", ")));
	}
	match s.kind {
		Kind::Bool => doc.get_bool(path).ok().map(Value::Bool),
		Kind::Int | Kind::Float => number(doc, path).map(Value::Float),
		Kind::Text | Kind::Color | Kind::Choice => doc.get_string(path).ok().map(Value::Text),
	}
}

#[cfg(test)]
mod tests;
