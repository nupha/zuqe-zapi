// SPDX-License-Identifier: Apache-2.0
// SPDX-FileCopyrightText: Copyright (c) 2026 John Ray <996351336@qq.com>

use std::{
    collections::HashMap,
    ffi::c_void,
    future::Future,
    pin::Pin,
    sync::{Mutex, OnceLock},
};

use crate::{
    ZqError, ZqValue,
    ffi::{
        ZQ_JOB_PENDING, ZQ_JOB_REJECT, ZQ_JOB_RESOLVE, ZQ_PROMISE_KEEPALIVE_ALWAYS,
        ZQ_PROMISE_KEEPALIVE_WHILE_OBSERVED, ZQ_SLOT_ABANDONED, ZQ_SLOT_VALUE, ZqApi,
        ZqPromiseCapabilityS, ZqRawCtx, ZqRawValue, ZqResultSlotS,
    },
};

use super::ZqCtx;

/// Submits a boxed future to the extension's async executor.
///
/// `zuqe-zapi` is deliberately runtime-agnostic, so the *shape* is
/// caller-supplied; [`ZqCtx::set_default_executor`] lets an extension name its
/// executor once (module init) instead of threading it through every call.
pub type ZqExecutor = fn(Pin<Box<dyn Future<Output = ()> + Send + 'static>>);

/// Controls whether a waiting Promise keeps the event loop alive when it is not
/// observed (`await` / `.then()`).
///
/// Mirrors the engine's `PromiseKeepAlive` (single source of truth for the
/// actual semantics lives in the engine; this selects it over the ABI).
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum ZqPromiseKeepAlive {
    /// Keep the event loop alive while waiting, even when not observed.
    Always,
    /// Keep the event loop alive only while observed; allow idle exit when unobserved.
    WhileObserved,
}

impl ZqPromiseKeepAlive {
    #[inline(always)]
    const fn as_raw(self) -> i32 {
        match self {
            Self::Always => ZQ_PROMISE_KEEPALIVE_ALWAYS,
            Self::WhileObserved => ZQ_PROMISE_KEEPALIVE_WHILE_OBSERVED,
        }
    }
}

/// Executors registered by [`set_default_executor`], keyed by [`ZqRuntime::id`].
///
/// Keyed per runtime because two runtimes can share a process (and a thread): a
/// single process-global slot would let the second `set_default_executor` be
/// silently ignored. `Mutex` exists only to satisfy `Sync`; access stays on the
/// JS thread and never actually contends.
static DEFAULT_EXECUTORS: OnceLock<Mutex<HashMap<usize, ZqExecutor>>> = OnceLock::new();

fn default_executors() -> &'static Mutex<HashMap<usize, ZqExecutor>> {
    DEFAULT_EXECUTORS.get_or_init(|| Mutex::new(HashMap::new()))
}

/// Naming: the root says what the caller gets, the suffix says how the work runs.
///
/// | root | JS receives | work is |
/// |---|---|---|
/// | `promise_threaded*` | a Promise | a blocking `FnOnce` on a fresh OS thread |
/// | `promise_fut*` | a Promise | a `Future` driven by an async executor |
/// | `spawn_*` (channel / event jobs) | *nothing* — a native handle | a long-lived job on the event loop |
///
/// The `promise_` prefix is the JS-side contract, so it never mixes into the
/// `spawn_*` family: those return a `ZqWakeSender`, and calling that a promise
/// would be a lie. (`new_async_iterator` is the one exception: it also hands
/// JS a deferred object, but it is an `AsyncIterable` rather than a Promise.)
///
/// Within `promise_fut*`, two optional suffixes in this fixed order:
///
/// | suffix | meaning |
/// |---|---|
/// | `_result` | the work yields `Result<T, E>`; `Err` rejects the Promise |
/// | `_on` | the executor is passed per call instead of taken from [`ZqCtx::set_default_executor`] |
///
/// So `promise_fut_void` is "future, registered executor, resolves to
/// `undefined`" and `promise_fut_result_on` is "future, explicit executor, work
/// may fail". A bare `promise_fut*` always means the registered executor, which
/// keeps the common path shortest.
impl<'cx> ZqCtx<'cx> {
    /// Name this extension's async executor, once, at module init.
    ///
    /// Idempotent by intent but *first call wins*: a second registration is
    /// ignored (reported under `debug_assertions`), because silently swapping
    /// the executor under in-flight promises would strand them.
    ///
    /// The handle is a plain `fn` pointer rather than a closure, since the
    /// executor has no per-call state — an extension that owns a runtime keeps
    /// it in a `static` and submits from there.
    pub fn set_default_executor(&self, executor: ZqExecutor) {
        let key = self.runtime().id();
        let mut map = default_executors()
            .lock()
            .unwrap_or_else(std::sync::PoisonError::into_inner);
        match map.get(&key) {
            None => {
                map.insert(key, executor);
            }
            Some(existing) => debug_assert!(
                std::ptr::eq(*existing as *const (), executor as *const ()),
                "set_default_executor: this runtime already registered a different executor; the first one wins"
            ),
        }
    }

    /// The registered executor, or an internal error when none was registered.
    fn default_executor(&self) -> Result<ZqExecutor, ZqError> {
        default_executors()
            .lock()
            .unwrap_or_else(std::sync::PoisonError::into_inner)
            .get(&self.runtime().id())
            .copied()
            .ok_or_else(|| {
                self.throw_internal(
                    "no default executor: call ctx.set_default_executor() at module init",
                )
            })
    }
}

/// A PromiseCapability Record (ECMA-262 §27.5.1.1): a pending Promise plus its
/// `[[Resolve]]` / `[[Reject]]` functions.
///
/// Crate-internal on purpose. An extension must never create a capability and
/// settle it by hand: every Promise it hands to JS goes through an
/// engine-owned constructor ([`ZqCtx::promise_threaded*`],
/// [`ZqCtx::promise_fut*`], [`ZqCtx::promise_from_result_slot`],
/// [`ZqCtx::promise_with_job`]), so settlement, liveness, and failure handling
/// stay in the framework.
#[deprecated]
#[derive(Debug, Clone, Copy)]
pub(crate) struct ZqPromiseCapability<'cx> {
    /// `[[Promise]]` — the newly created pending Promise.
    pub promise: ZqValue<'cx>,
    /// `[[Resolve]]` — call it to fulfill the promise.
    pub resolve: ZqValue<'cx>,
    /// `[[Reject]]` — call it to reject the promise.
    pub reject: ZqValue<'cx>,
}

impl<'cx> ZqCtx<'cx> {
    /// `NewPromiseCapability(%Promise%)`: a pending Promise plus its resolving
    /// functions.
    ///
    /// Crate-internal on purpose: handing these out would let an extension
    /// settle a Promise by hand, which is the framework logic this crate keeps
    /// in the engine.
    #[deprecated]
    pub(crate) fn new_promise_capability(&self) -> Result<ZqPromiseCapability<'cx>, ZqError> {
        let api = ZqApi::singleton();
        let mut cap = ZqPromiseCapabilityS {
            promise: 0,
            resolve: 0,
            reject: 0,
        };
        let r = unsafe { (api.new_promise_capability)(self.raw, &mut cap) };
        if r < 0 {
            Err(ZqError)
        } else {
            Ok(ZqPromiseCapability {
                promise: ZqValue::from(cap.promise),
                resolve: ZqValue::from(cap.resolve),
                reject: ZqValue::from(cap.reject),
            })
        }
    }

    /// Run an async [`Future`] and settle the returned Promise with its result.
    ///
    /// One function for every shape; all the knobs are parameters:
    ///
    /// * `keep_alive` — liveness while waiting (see [`ZqPromiseKeepAlive`]).
    /// * `spawn` — where the future runs. Pass an executor (`|fut| runtime.spawn(fut)`),
    ///   or `None` to use the executor registered by
    ///   [`set_default_executor`](Self::set_default_executor).
    /// * `roots` — JS values `convert` uses on a later tick.
    /// * `convert` — runs on the JS thread. `Err` rejects the Promise; if it
    ///   reported a JS exception, that exception is the rejection reason.
    ///
    /// The work may fail: an `Err` from the future rejects with this `Display`
    /// rendering. Use `Output = Result<T, E>` when the work can fail, plain `T`
    /// otherwise (wrap it as `Ok::<T, Infallible>`—`Infallible` implements
    /// `Display`).
    pub fn promise_fut<T, E, F, C>(
        &self,
        keep_alive: ZqPromiseKeepAlive,
        fut: F,
        spawn: Option<ZqExecutor>,
        roots: &[ZqValue<'cx>],
        convert: C,
    ) -> Result<ZqValue<'cx>, ZqError>
    where
        T: Send + 'static,
        E: std::fmt::Display + Send + 'static,
        F: Future<Output = Result<T, E>> + Send + 'static,
        C: for<'a> FnOnce(ZqCtx<'a>, T) -> Result<ZqValue<'a>, ZqError> + 'static,
    {
        let spawn: ZqExecutor = match spawn {
            Some(spawn) => spawn,
            None => self.default_executor()?,
        };
        let slot = self.new_result_slot()?;
        let producer = slot.clone();
        spawn(Box::pin(async move {
            let r = fut.await.map_err(|e| e.to_string());
            let _ = producer.commit_box(r);
        }));
        self.promise_from_result_slot(slot, keep_alive, roots, move |cx, r: Result<T, String>| {
            match r {
                Ok(v) => convert(cx, v),
                Err(e) => Err(cx.throw_internal(&e)),
            }
        })
    }

    /// Create a one-shot result slot bound to this context's event loop.
    ///
    /// This is the low-level building block behind the `promise_*` family. The
    /// engine owns the Promise polling job / liveness / disconnect semantics
    /// (single source of truth) once the slot is passed to
    /// [`promise_from_result_slot`](Self::promise_from_result_slot).
    pub fn new_result_slot<T: Send + 'static>(&self) -> Result<ZqResultSlot<T>, ZqError> {
        let api = ZqApi::singleton();
        let raw = unsafe { (api.result_slot_new)(self.raw) };
        if raw.is_null() {
            Err(ZqError)
        } else {
            Ok(ZqResultSlot {
                raw,
                _marker: std::marker::PhantomData,
            })
        }
    }

    /// Create a pending Promise driven by a result slot (single source of truth).
    ///
    /// Settlement, keep-alive, and "every committer vanished" handling are the
    /// engine's (see `Promise::create_with_result_slot`).
    ///
    /// `roots` are JS values `convert` uses on a later tick — typically raw
    /// handles captured from the call that created the Promise (a callback it
    /// must invoke, say). Nothing else references them once that call returns,
    /// so the engine marks them on every collection until the job ends. Pass
    /// `&[]` when there are none.
    pub fn promise_from_result_slot<T, C>(
        &self,
        slot: ZqResultSlot<T>,
        keep_alive: ZqPromiseKeepAlive,
        roots: &[ZqValue<'cx>],
        convert: C,
    ) -> Result<ZqValue<'cx>, ZqError>
    where
        T: Send + 'static,
        C: for<'a> FnOnce(ZqCtx<'a>, T) -> Result<ZqValue<'a>, ZqError> + 'static,
    {
        let api = ZqApi::singleton();
        let data = Box::into_raw(Box::new(Some(convert)));
        let raw = unsafe {
            (api.create_promise_with_result)(
                self.raw,
                keep_alive.as_raw(),
                slot.raw,
                slot_convert_trampoline::<T, C>,
                slot_convert_drop::<T, C>,
                data.cast::<c_void>(),
                roots.as_ptr().cast::<ZqRawValue>(),
                roots.len(),
            )
        };
        // The engine cloned the slot into its polling job, so this handle is
        // spent either way. Releasing it is what lets the engine see the last
        // committer disappear (`strong_count == 1`) and end a job nobody will
        // ever commit to — leaking it would park the loop forever.
        unsafe { (api.result_slot_drop)(slot.raw) };
        std::mem::forget(slot);
        ZqValue::from_raw_checked(raw)
    }

    /// Create a Promise driven by an **engine-managed** polling job.
    ///
    /// This is the unit an extension should reach for whenever it must settle a
    /// Promise from a callback/poller. `poll` runs on the JS thread once per
    /// event-loop tick and returns [`ZqJobStep`]; the engine owns the Promise,
    /// its resolving functions, the job queue entry, keep-alive, and the "job
    /// vanished" handling. An extension never sees a capability, a resolving
    /// function, or a job handle — so it cannot strand a Promise.
    ///
    /// `roots` are JS values `poll` will use on a later tick (a callback it was
    /// built from, say). Nothing else references them once the creating call
    /// returns, so the engine marks them every GC cycle until the job ends.
    ///
    /// # Example
    ///
    /// ```ignore
    /// let rx = /* Receiver<Result<T, E>> from the worker */;
    /// ctx.promise_with_job(
    ///     ZqPromiseKeepAlive::Always,
    ///     Vec::new(),
    ///     move |cx| match rx.try_recv() {
    ///         Ok(Ok(v)) => ZqJobStep::Resolve(convert(cx, v)?),
    ///         Ok(Err(e)) => ZqJobStep::Reject(ZqValue::new_string(cx, &e.to_string())?),
    ///         Err(TryRecvError::Empty) => ZqJobStep::Pending,
    ///         Err(TryRecvError::Disconnected) => {
    ///             ZqJobStep::Reject(ZqValue::new_string(cx, "worker closed")?)
    ///         }
    ///     },
    /// )
    /// ```
    pub fn promise_with_job<F>(
        &self,
        keep_alive: ZqPromiseKeepAlive,
        roots: &[ZqValue<'cx>],
        poll: F,
    ) -> Result<ZqValue<'cx>, ZqError>
    where
        F: FnMut(ZqCtx<'_>) -> ZqJobStep + 'static,
    {
        let api = ZqApi::singleton();
        let state = Box::into_raw(Box::new(ZapiJobState {
            poll: Box::new(poll),
        }));
        // `ZqValue` is `repr(transparent)` over `ZqRawValue`, so the caller's
        // slice is handed over as-is: no second allocation for the ABI call.
        let raw = unsafe {
            (api.create_promise_with_job)(
                self.raw,
                keep_alive.as_raw(),
                job_poll_trampoline,
                job_poll_drop,
                state.cast::<c_void>(),
                roots.as_ptr().cast::<ZqRawValue>(),
                roots.len(),
            )
        };
        ZqValue::from_raw_checked(raw)
    }
}

/// What a [`ZqCtx::promise_with_job`] poll reports for one tick.
///
/// A step carries a raw handle, not a borrowed `ZqValue`: the poll closure gets
/// a per-tick context whose values cannot outlive that tick, and the engine
/// only reads the handle while it settles. Build a step with
/// [`ZqJobStep::resolve`] / [`ZqJobStep::reject`] instead of naming the variant
/// directly.
pub enum ZqJobStep {
    /// Settle the Promise with this value.
    Resolve(ZqRawValue),
    /// Nothing yet; poll again next tick.
    Pending,
    /// Reject the Promise with this value.
    Reject(ZqRawValue),
}

impl ZqJobStep {
    /// Fulfil the Promise with `v`.
    #[inline(always)]
    pub fn resolve(v: ZqValue<'_>) -> Self {
        Self::Resolve(v.raw())
    }

    /// Reject the Promise with `v`.
    #[inline(always)]
    pub fn reject(v: ZqValue<'_>) -> Self {
        Self::Reject(v.raw())
    }
}

/// Type-erased poll closure held by the engine for the job's lifetime.
struct ZapiJobState {
    poll: Box<dyn FnMut(ZqCtx<'_>) -> ZqJobStep>,
}

unsafe extern "C" fn job_poll_trampoline(
    env: ZqRawCtx,
    poll_data: *mut c_void,
    out: *mut ZqRawValue,
) -> i32 {
    let state = unsafe { &mut *(poll_data as *mut ZapiJobState) };
    let cx = ZqCtx::from(env);
    match (state.poll)(cx) {
        ZqJobStep::Resolve(raw) => {
            unsafe { *out = raw };
            ZQ_JOB_RESOLVE
        }
        ZqJobStep::Pending => ZQ_JOB_PENDING,
        ZqJobStep::Reject(raw) => {
            unsafe { *out = raw };
            ZQ_JOB_REJECT
        }
    }
}

unsafe extern "C" fn job_poll_drop(poll_data: *mut c_void) {
    if !poll_data.is_null() {
        drop(unsafe { Box::from_raw(poll_data as *mut ZapiJobState) });
    }
}
///
/// Commit a value from any thread with [`commit_box`](Self::commit_box) (or
/// `commit`/`try_commit` equivalents). Dropping the last handle without a
/// commit wakes the parked loop so the engine-side Promise job can clean up
/// (debug warning, no hang, no leak) — the engine is the single source of truth.
pub struct ZqResultSlot<T: Send + 'static> {
    raw: *mut ZqResultSlotS,
    _marker: std::marker::PhantomData<T>,
}

unsafe impl<T: Send + 'static> Send for ZqResultSlot<T> {}

impl<T: Send + 'static> ZqResultSlot<T> {
    /// Commit a value into the slot (thread-safe). Wakes the parked loop.
    /// Consumes the handle, whether the commit succeeds or not.
    /// Returns `Err(value)` if the slot was already committed.
    /// Commit a value into the slot (thread-safe). Wakes the parked loop.
    ///
    /// Keeps the handle: use this when the same producer may commit more than
    /// once (only the first commit is taken; later ones return `Err(value)`).
    /// [`commit_box`](Self::commit_box) consumes the handle instead, which is
    /// the right choice for a one-shot producer.
    pub fn commit(&self, value: T) -> Result<(), T> {
        let api = ZqApi::singleton();
        let payload = Box::into_raw(Box::new(value));
        let r = unsafe {
            (api.result_slot_commit)(
                self.raw,
                payload.cast::<c_void>(),
                Some(slot_payload_drop::<T>),
            )
        };
        if r == 0 {
            Ok(())
        } else {
            // The slot refused it (already committed) and did not take
            // ownership, so the box is still ours.
            Err(*unsafe { Box::from_raw(payload) })
        }
    }

    pub fn commit_box(self, value: T) -> Result<(), T> {
        let api = ZqApi::singleton();
        let payload = Box::into_raw(Box::new(value));
        let r = unsafe {
            (api.result_slot_commit)(
                self.raw,
                payload.cast::<c_void>(),
                Some(slot_payload_drop::<T>),
            )
        };
        // One commit per handle: release it either way, so a producer that
        // gives up cannot keep the job alive.
        unsafe { (api.result_slot_drop)(self.raw) };
        std::mem::forget(self);
        if r == 0 {
            Ok(())
        } else {
            // The slot refused it (already committed) and did not take
            // ownership, so the box is still ours.
            Err(*unsafe { Box::from_raw(payload) })
        }
    }
}

impl<T: Send + 'static> Clone for ZqResultSlot<T> {
    fn clone(&self) -> Self {
        let api = ZqApi::singleton();
        let raw = unsafe { (api.result_slot_clone)(self.raw) };
        Self {
            raw,
            _marker: std::marker::PhantomData,
        }
    }
}

/// Outcome of [`ZqResultSlot::try_take`].
pub enum ZqSlotTake<T> {
    /// A committed value was taken.
    Value(T),
    /// Nothing yet, but a producer is still alive.
    Empty,
    /// Every producer is gone and nothing was ever committed: no value can
    /// arrive, so a consumer must stop instead of waiting.
    Abandoned,
}

impl<T: Send + 'static> ZqResultSlot<T> {
    /// Take a committed value, for a consumer that drives the slot itself
    /// (e.g. an async iterator) instead of handing it to a Promise job.
    ///
    /// Returns [`ZqSlotTake::Abandoned`] once the last committer handle is
    /// gone without a value — the wait is over and nothing will arrive.
    pub fn try_take(&self) -> ZqSlotTake<T> {
        let api = ZqApi::singleton();
        let mut out: *mut c_void = std::ptr::null_mut();
        match unsafe { (api.result_slot_take)(self.raw, &mut out) } {
            ZQ_SLOT_VALUE => {
                debug_assert!(!out.is_null(), "slot take reported a value with no payload");
                ZqSlotTake::Value(*unsafe { Box::from_raw(out as *mut T) })
            }
            ZQ_SLOT_ABANDONED => ZqSlotTake::Abandoned,
            _ => ZqSlotTake::Empty,
        }
    }
}

impl<T: Send + 'static> Drop for ZqResultSlot<T> {
    fn drop(&mut self) {
        let api = ZqApi::singleton();
        unsafe { (api.result_slot_drop)(self.raw) };
    }
}

unsafe extern "C" fn slot_payload_drop<T: Send + 'static>(p: *mut c_void) {
    if !p.is_null() {
        drop(unsafe { Box::from_raw(p as *mut T) });
    }
}

unsafe extern "C" fn slot_convert_drop<T, C>(data: *mut c_void)
where
    T: 'static,
    C: 'static,
{
    if !data.is_null() {
        drop(unsafe { Box::from_raw(data as *mut Option<C>) });
    }
}

unsafe extern "C" fn slot_convert_trampoline<T, C>(
    env: ZqRawCtx,
    convert_data: *mut c_void,
    payload: *mut c_void,
) -> ZqRawValue
where
    T: Send + 'static,
    C: for<'a> FnOnce(ZqCtx<'a>, T) -> Result<ZqValue<'a>, ZqError> + 'static,
{
    let cx = ZqCtx::from(env);
    let convert = unsafe { &mut *(convert_data as *mut Option<C>) }
        .take()
        .expect("promise slot convert consumed twice");
    let value = *unsafe { Box::from_raw(payload as *mut T) };
    match convert(cx, value) {
        Ok(v) => v.raw(),
        Err(_) => {
            // Ensure a pending exception exists for the engine to observe.
            // If convert already threw, keep it. Otherwise throw a generic one.
            let api = ZqApi::singleton();
            let exc = cx.take_exception();
            if exc.is_undefined() {
                let _ = cx.throw_internal("async work failed");
            } else {
                // rethrow original
                unsafe { (api.throw)(env, exc.raw()) };
            }
            ZqValue::exception_value()
        }
    }
}
