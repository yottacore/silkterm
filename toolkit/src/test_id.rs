// SPDX-License-Identifier: MIT
// Copyright (c) 2026 Bubbles

//! One status line per test, with the test's ID, for the pipeline's console.

use std::io::Write as _;

/// Held for the length of a test. Its line goes out when it drops, as a failure
/// when that is by a panic.
#[derive(Debug)]
pub struct TestId(&'static str);

/// Every test that prints a status line calls this first, as
/// `let _id = test_id("ddx08");`. A new ID comes from the project's test ID
/// tool, and never changes after.
#[must_use = "bind it to a name such as _id, or the line goes out before the test runs"]
pub fn test_id(id: &'static str) -> TestId {
	TestId(id)
}

impl TestId {
	/// The ID it was made with.
	#[must_use]
	pub fn id(&self) -> &'static str {
		self.0
	}

	/// The line it prints: `PASS ddx08 module::test_name`, with the test's name
	/// taken from its thread, which libtest names after the test.
	#[must_use]
	pub fn line(&self, failed: bool) -> String {
		let status = if failed { "FAIL" } else { "PASS" };
		let thread = std::thread::current();
		format!("{status} {} {}\n", self.0, thread.name().unwrap_or("?"))
	}
}

impl Drop for TestId {
	fn drop(&mut self) {
		// libtest captures only the print macros, so a write to stderr gets
		// through. One write, so another test's line can't end up inside it.
		let _ = std::io::stderr().write_all(self.line(std::thread::panicking()).as_bytes());
	}
}
