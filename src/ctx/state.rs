// SPDX-License-Identifier: Apache-2.0
// SPDX-FileCopyrightText: Copyright (c) 2026 John Ray <996351336@qq.com>

//! Per-runtime state for JS values held outside the GC heap. Keyed by runtime
//! identity (two runtimes can share a thread). [`ZqRuntimeState`] owns the map,
//! the trace hook (installed on first use) and teardown. JS thread only; the
//! `Mutex` exists because a `static` must be `Sync`.

use std::{
    cell::RefCell,
    collections::HashMap,
    sync::{Mutex, OnceLock},
};

use crate::{ZqCtx, ZqGcTrace, ZqGcTraceCtx, ZqRuntime};

type Tracer = Box<dyn Fn(&mut ZqGcTraceCtx)>;

thread_local! {
    /// One entry per live state slot on this thread.
    static TRACERS: RefCell<Vec<Tracer>> = const { RefCell::new(Vec::new()) };
    /// Runtimes whose trace hook is already installed, so `with` stays cheap.
    static TRACED: RefCell<Vec<usize>> = const { RefCell::new(Vec::new()) };
}

/// Per-runtime, traced, finalize-cleaned extension state.
///
/// `S: Default` creates the state on first use; `S: ZqGcTrace` decides what to
/// mark (plain data can leave `trace` empty).
pub struct ZqRuntimeState<S: Default + ZqGcTrace + 'static> {
    /// `None` until the first `with`.
    map: OnceLock<&'static Mutex<HashMap<usize, S>>>,
}

impl<S: Default + ZqGcTrace + 'static> ZqRuntimeState<S> {
    /// Nothing is allocated until the first [`with`](Self::with), so this works
    /// in a `static`.
    pub const fn new() -> Self {
        Self {
            map: OnceLock::new(),
        }
    }

    /// Runs `f` on this runtime's state (creating it on first use) and installs
    /// the trace hook the first time a slot is used on this thread.
    ///
    /// `f` runs under the slot lock: it must not re-enter the same state slot or
    /// trigger a GC. Re-entry panics with a message instead of hanging; other
    /// slots are fine.
    pub fn with<R>(&self, cx: ZqCtx<'_>, f: impl FnOnce(&mut S) -> R) -> R {
        let runtime_id = cx.runtime().id();
        let map = *self.map.get_or_init(|| {
            // Leaked on purpose: the thread-local tracer needs a 'static map,
            // and a module declares only a handful of slots.
            let map: &'static Mutex<HashMap<usize, S>> =
                Box::leak(Box::new(Mutex::new(HashMap::new())));
            let trace_map = map;
            // Registered before any value is stored, so a GC in between cannot
            // miss it.
            TRACERS.with(|t| {
                t.borrow_mut().push(Box::new(move |gcx: &mut ZqGcTraceCtx| {
                    // `f` holds the lock; a GC inside it would deadlock on
                    // `lock`. Skipping is safe — `f` is mid-mutation, so the
                    // value it is about to store is not reachable yet — and the
                    // diagnostic names the cause.
                    match trace_map.try_lock() {
                        Ok(guard) => {
                            for state in guard.values() {
                                state.trace(gcx);
                            }
                        }
                        Err(std::sync::TryLockError::WouldBlock) => eprintln!(
                            "zapi: GC trace skipped a locked ZqRuntimeState slot \
                             (an allocation or GC ran inside ZqRuntimeState::with)"
                        ),
                        Err(std::sync::TryLockError::Poisoned(poisoned)) => {
                            for state in poisoned.into_inner().values() {
                                state.trace(gcx);
                            }
                        }
                    }
                }));
            });
            map
        });

        ensure_traced(cx, runtime_id);
        // Single-threaded: contention can only mean re-entry, so fail with a
        // name instead of hanging.
        let mut guard = map.try_lock().unwrap_or_else(|_| {
            panic!("ZqRuntimeState::with: the same state slot is already borrowed")
        });
        f(guard.entry(runtime_id).or_default())
    }

    /// True once no runtime holds state here — e.g. to detect "the last runtime
    /// is gone" from the finalize hook.
    pub fn is_empty(&self) -> bool {
        self.map.get().is_none_or(|map| {
            map.lock()
                .unwrap_or_else(std::sync::PoisonError::into_inner)
                .is_empty()
        })
    }

    /// Drops this runtime's state; call from `#[zq_module(finalize = ...)]`.
    /// Must not touch any JS API.
    pub fn finalize(&self, rt: *mut ZqRuntime) {
        let key = rt as usize;
        if let Some(map) = self.map.get() {
            map.lock()
                .unwrap_or_else(std::sync::PoisonError::into_inner)
                .remove(&key);
        }
        let _ = TRACED.try_with(|t| t.borrow_mut().retain(|k| *k != key));
    }
}

impl<S: Default + ZqGcTrace + 'static> Default for ZqRuntimeState<S> {
    fn default() -> Self {
        Self::new()
    }
}

impl<S: Default + ZqGcTrace + 'static> std::fmt::Debug for ZqRuntimeState<S> {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.write_str("ZqRuntimeState")
    }
}

/// One hook per runtime serves every slot (it walks `TRACERS`).
fn ensure_traced(cx: ZqCtx<'_>, key: usize) {
    if TRACED.with(|t| t.borrow().contains(&key)) {
        return;
    }
    match cx.gc_set_trace_func(Some(trace_all), std::ptr::null_mut()) {
        Ok(()) => {
            // Mark traced only after the hook is installed: a swallowed failure
            // would leave JS values untraced and never retried.
            TRACED.with(|t| t.borrow_mut().push(key));
        }
        Err(_) => panic!(
            "zapi: gc_set_trace_func failed for runtime {key:#x}; \
             refusing to keep state the GC cannot see"
        ),
    }
}

/// Marks every registered state slot.
unsafe extern "C" fn trace_all(
    gcx: *mut crate::ffi::ZqGcTraceCtxS,
    _opaque: *mut std::ffi::c_void,
) {
    let mut gcx = ZqGcTraceCtx::from(gcx);
    // Never abort the process if a trace somehow fires during TLS teardown.
    let _ = TRACERS.try_with(|t| {
        for trace in t.borrow().iter() {
            trace(&mut gcx);
        }
    });
}
