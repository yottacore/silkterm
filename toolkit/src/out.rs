// SPDX-License-Identifier: MIT
// Copyright (c) 2026 Bubbles

//! Output that never panics. The print macros panic when a write fails, such
//! as to a pipe whose reader quit or a full disk, and a release build turns
//! that into an abort. Here a failed stdout write comes back to the caller,
//! who decides what it means, and a failed stderr write is dropped, since
//! there's nowhere left to say so.

use std::io::{self, Write};

/// Writes all of `text` to `to`, then flushes it.
///
/// # Errors
///
/// The write's or the flush's.
pub fn write_text(to: &mut impl Write, text: &str) -> io::Result<()> {
	to.write_all(text.as_bytes())?;
	to.flush()
}

/// Writes `text` to stdout.
///
/// # Errors
///
/// As [`write_text`]. [`is_broken_pipe`] tells a reader that went away from a
/// real failure.
pub fn write_out(text: &str) -> io::Result<()> {
	write_text(&mut io::stdout().lock(), text)
}

/// Writes `text` to stderr in one write, so another thread's line can't end up
/// in the middle of it. A failure is dropped.
pub fn write_err(text: &str) {
	let _ = io::stderr().lock().write_all(text.as_bytes());
}

/// Whether a write failed only because the reader went away, as when output is
/// piped into `head`. Nobody is left to tell, so that's no error worth a
/// message.
#[must_use]
pub fn is_broken_pipe(e: &io::Error) -> bool {
	e.kind() == io::ErrorKind::BrokenPipe
}

/// `print!` that returns the write's `io::Result` instead of panicking.
#[macro_export]
macro_rules! out {
	($($arg:tt)*) => {
		$crate::out::write_out(&::std::format!($($arg)*))
	};
}

/// `println!` that returns the write's `io::Result` instead of panicking.
#[macro_export]
macro_rules! outln {
	() => {
		$crate::out::write_out("\n")
	};
	($($arg:tt)*) => {
		$crate::out::write_out(&::std::format!("{}\n", ::std::format_args!($($arg)*)))
	};
}

/// `eprintln!` that drops a failed write instead of panicking, and sends the
/// line in one write.
#[macro_export]
macro_rules! errln {
	() => {
		$crate::out::write_err("\n")
	};
	($($arg:tt)*) => {
		$crate::out::write_err(&::std::format!("{}\n", ::std::format_args!($($arg)*)))
	};
}
