// SPDX-License-Identifier: MIT
// Copyright (c) 2026 Bubbles

//! The home folder and the XDG base folders. Each is None when it can't be
//! told, and what to fall back on then is the program's call. A relative value
//! is taken as given, as every program here always has, though the spec says to
//! ignore one.

use crate::env::{env_path, env_text};
use std::path::PathBuf;

/// `HOME`, else `USERPROFILE`, which is the one Windows sets.
#[must_use]
pub fn home_dir() -> Option<PathBuf> {
	env_path("HOME").or_else(|| env_path("USERPROFILE"))
}

/// `XDG_CONFIG_HOME`, else `~/.config`.
#[must_use]
pub fn xdg_config_home() -> Option<PathBuf> {
	env_path("XDG_CONFIG_HOME").or_else(|| Some(home_dir()?.join(".config")))
}

/// `XDG_DATA_HOME`, else `~/.local/share`.
#[must_use]
pub fn xdg_data_home() -> Option<PathBuf> {
	env_path("XDG_DATA_HOME").or_else(|| Some(home_dir()?.join(".local").join("share")))
}

/// `XDG_STATE_HOME`, else `~/.local/state`.
#[must_use]
pub fn xdg_state_home() -> Option<PathBuf> {
	env_path("XDG_STATE_HOME").or_else(|| Some(home_dir()?.join(".local").join("state")))
}

/// `XDG_CACHE_HOME`, else `~/.cache`.
#[must_use]
pub fn xdg_cache_home() -> Option<PathBuf> {
	env_path("XDG_CACHE_HOME").or_else(|| Some(home_dir()?.join(".cache")))
}

/// `XDG_RUNTIME_DIR`. It has no fallback, since a made-up one wouldn't have
/// the rights the spec promises.
#[must_use]
pub fn xdg_runtime_dir() -> Option<PathBuf> {
	env_path("XDG_RUNTIME_DIR")
}

/// `XDG_CONFIG_DIRS`, else `/etc/xdg`, most important first.
#[must_use]
pub fn xdg_config_dirs() -> Vec<PathBuf> {
	path_list("XDG_CONFIG_DIRS", "/etc/xdg")
}

/// `XDG_DATA_DIRS`, else `/usr/local/share:/usr/share`, most important first.
#[must_use]
pub fn xdg_data_dirs() -> Vec<PathBuf> {
	path_list("XDG_DATA_DIRS", "/usr/local/share:/usr/share")
}

fn path_list(name: &str, fallback: &str) -> Vec<PathBuf> {
	env_text(name).as_deref().unwrap_or(fallback).split(':').filter(|part| !part.is_empty()).map(PathBuf::from).collect()
}
