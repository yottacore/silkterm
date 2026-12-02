// SPDX-License-Identifier: MIT
// Copyright (c) 2026 Bubbles

//! The one way a std lock is taken. A lock is poisoned only by a panic while
//! it's held. Every value behind one is written whole, so a poisoned lock is
//! taken as it stands, and one failed test or caught worker panic doesn't fail
//! everything after it.

use std::sync::{Mutex, MutexGuard, PoisonError, RwLock, RwLockReadGuard, RwLockWriteGuard};

/// Takes the mutex, poisoned or not.
pub fn lock<T: ?Sized>(mutex: &Mutex<T>) -> MutexGuard<'_, T> {
	mutex.lock().unwrap_or_else(PoisonError::into_inner)
}

/// Takes the lock to read, poisoned or not.
pub fn read<T: ?Sized>(rw: &RwLock<T>) -> RwLockReadGuard<'_, T> {
	rw.read().unwrap_or_else(PoisonError::into_inner)
}

/// Takes the lock to write, poisoned or not.
pub fn write<T: ?Sized>(rw: &RwLock<T>) -> RwLockWriteGuard<'_, T> {
	rw.write().unwrap_or_else(PoisonError::into_inner)
}
