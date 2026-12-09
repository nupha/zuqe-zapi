// SPDX-License-Identifier: Apache-2.0
// SPDX-FileCopyrightText: Copyright (c) 2026 John Ray <996351336@qq.com>

use std::sync::Arc;

use crate::ffi::ZqWakeHandleS;

/// Wakes the JS event loop from any thread; a no-op when it runs or is gone.
///
/// Low-level escape hatch: `wake_channel` / `waker` make wake-on-mutation
/// impossible to forget. One handle owns one token and is deliberately not
/// `Clone` (a copy free, then wake would use-after-free); use
/// [`share`](Self::share) for several wakers.
#[derive(Debug)]
pub struct ZqWakeHandle {
    raw: *mut ZqWakeHandleS,
    /// Captured on the JS thread: `ZqApi::singleton()` is thread-local, so
    /// `wake()` from a worker must not touch it.
    wake_fn: unsafe extern "C" fn(*mut ZqWakeHandleS),
    free_fn: unsafe extern "C" fn(*mut ZqWakeHandleS),
}

impl Drop for ZqWakeHandle {
    fn drop(&mut self) {
        unsafe { (self.free_fn)(self.raw) };
    }
}

unsafe impl Send for ZqWakeHandle {}
unsafe impl Sync for ZqWakeHandle {}

impl ZqWakeHandle {
    /// Build from raw parts captured on the JS thread.
    pub(super) fn from_raw_parts(
        raw: *mut ZqWakeHandleS,
        wake_fn: unsafe extern "C" fn(*mut ZqWakeHandleS),
        free_fn: unsafe extern "C" fn(*mut ZqWakeHandleS),
    ) -> Self {
        Self {
            raw,
            wake_fn,
            free_fn,
        }
    }

    /// Thread-safe (captured fn pointers, no thread-local access).
    #[inline(always)]
    pub fn wake(&self) {
        unsafe { (self.wake_fn)(self.raw) };
    }

    /// Several producers may wake the loop; one handle never has two owners.
    #[inline(always)]
    pub fn share(self) -> Arc<Self> {
        Arc::new(self)
    }
}

/// Compile-time guard against `ZqWakeHandle: Clone`: a derived `Clone` would
/// make the inference below ambiguous and fail the build on purpose.
const _: fn() = || {
    trait AmbiguousIfImpl<A> {
        fn some_item() {}
    }
    impl<T> AmbiguousIfImpl<()> for T {}
    struct Invalid;
    impl<T: Clone> AmbiguousIfImpl<Invalid> for T {}
    let _ = <ZqWakeHandle as AmbiguousIfImpl<_>>::some_item;
};
