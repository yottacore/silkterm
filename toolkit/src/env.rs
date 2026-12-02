// SPDX-License-Identifier: MIT
// Copyright (c) 2026 Bubbles

//! Environment variables, where one that's set but empty counts as unset,
//! since an exported but empty HOME isn't a home folder.

use std::ffi::OsString;
use std::path::PathBuf;
use std::str::FromStr;

/// The variable as it is, or None when unset or empty.
#[must_use]
pub fn env_os(name: &str) -> Option<OsString> {
	std::env::var_os(name).filter(|value| !value.is_empty())
}

/// The variable as text, or None when unset, empty, or not UTF-8.
#[must_use]
pub fn env_text(name: &str) -> Option<String> {
	std::env::var(name).ok().filter(|value| !value.is_empty())
}

/// The variable as a path, or None when unset or empty.
#[must_use]
pub fn env_path(name: &str) -> Option<PathBuf> {
	env_os(name).map(PathBuf::from)
}

/// The variable parsed, with the white space around it trimmed. None when it's
/// unset, empty, or doesn't parse, so a typo reads as not set at all.
#[must_use]
pub fn env_parse<T: FromStr>(name: &str) -> Option<T> {
	env_text(name)?.trim().parse().ok()
}
