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
        ZQ_PROMISE_KEEPALIVE_WHILE_OBSERVED, ZQ_SLOT_ABANDONED, ZQ_SLOT_VALUE, ZqApi, ZqRawCtx,
        ZqRawValue, ZqResultSlotS,
    },
};

use super::ZqCtx;

/// Submits a boxed future to the extension's runtime; zapi stays runtime-agnostic.
pub type ZqExecutor = fn(Pin<Box<dyn Future<Output = ()> + Send + 'static>>);

/// Whether a pending Promise keeps the event loop alive while unobserved.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum ZqPromiseKeepAlive {
    Always,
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

/// Per-runtime keying: two runtimes can share a process, and one global slot
/// would silently drop the second registration. The `Mutex` only satisfies
/// `Sync`; access stays on the JS thread.
static DEFAULT_EXECUTORS: OnceLock<Mutex<HashMap<usize, ZqExecutor>>> = OnceLock::new();

fn default_executors() -> &'static Mutex<HashMap<usize, ZqExecutor>> {
    DEFAULT_EXECUTORS.get_or_init(|| Mutex::new(HashMap::new()))
}

impl<'cx> ZqCtx<'cx> {
    /// Registers this extension's async executor, once, at module init. First
    /// call wins: swapping it under in-flight promises would strand them.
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

impl<'cx> ZqCtx<'cx> {
    /// Runs `fut` on `spawn` (or the registered executor) and resolves with
    /// `convert(output)` on the JS thread; `Err` rejects, and `roots` stay
    /// marked until the job ends.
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
        let (promise, slot) = self.promise_with_result_slot(
            keep_alive,
            roots,
            move |cx, r: Result<T, String>| match r {
                Ok(v) => convert(cx, v),
                Err(e) => Err(cx.throw_internal(&e)),
            },
        )?;
        spawn(Box::pin(async move {
            let r = fut.await.map_err(|e| e.to_string());
            let _ = slot.commit(r);
        }));
        Ok(promise)
    }

    /// One-shot slot and the Promise it settles, in one step: the returned slot
    /// commits `T` from any thread, and the engine resolves the Promise by
    /// running `convert` on the JS thread. `Err` from `convert` rejects, and
    /// `roots` stay marked until the job ends.
    ///
    /// Dropping the returned slot without a commit lets the engine see every
    /// producer vanish and reject the Promise instead of parking the loop.
    pub fn promise_with_result_slot<T, C>(
        &self,
        keep_alive: ZqPromiseKeepAlive,
        roots: &[ZqValue<'cx>],
        convert: C,
    ) -> Result<(ZqValue<'cx>, ZqResultSlot<T>), ZqError>
    where
        T: Send + 'static,
        C: for<'a> FnOnce(ZqCtx<'a>, T) -> Result<ZqValue<'a>, ZqError> + 'static,
    {
        let slot = self.new_result_slot::<T>()?;
        let promise = self.promise_from_result_slot(slot.clone(), keep_alive, roots, convert)?;
        Ok((promise, slot))
    }

    /// One-shot slot bound to this event loop; commit it from any thread.
    ///
    /// Prefer [`Self::promise_with_result_slot`] when the slot settles a
    /// Promise; this stays for slots a job drives itself
    /// ([`Self::promise_with_job`]) or an async iterator takes from.
    #[deprecated(
        note = "use ZqCtx::promise_with_result_slot for one-shot Promises; keep slots you drive yourself"
    )]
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

    /// Promise settled by `slot`, which the engine polls; `roots` are JS values
    /// `convert` needs later and are marked until the job ends.
    ///
    /// Prefer [`Self::promise_with_result_slot`], which creates the slot and the
    /// Promise together.
    #[deprecated(
        note = "use ZqCtx::promise_with_result_slot, which creates the slot and the Promise together"
    )]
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
                slot_convert_drop::<C>,
                data.cast::<c_void>(),
                roots.as_ptr().cast::<ZqRawValue>(),
                roots.len(),
            )
        };
        // The engine cloned the slot into its job, so this handle is spent.
        // Dropping it is what lets the engine see the last committer vanish
        // instead of parking forever.
        unsafe { (api.result_slot_drop)(slot.raw) };
        std::mem::forget(slot);
        ZqValue::from_raw_checked(raw)
    }

    /// Promise settled by `poll`, called once per event-loop tick on the JS
    /// thread; `roots` are marked until the job ends.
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
        // `ZqValue` is `repr(transparent)` over `ZqRawValue`, so the slice is
        // handed over as-is.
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

/// One tick's outcome for [`ZqCtx::promise_with_job`].
pub enum ZqJobStep {
    /// Settle the Promise with this handle.
    Resolve(ZqRawValue),
    /// Nothing yet; poll again next tick.
    Pending,
    /// Reject the Promise with this handle.
    Reject(ZqRawValue),
}

impl ZqJobStep {
    #[inline(always)]
    pub fn resolve(v: ZqValue<'_>) -> Self {
        Self::Resolve(v.raw())
    }

    #[inline(always)]
    pub fn reject(v: ZqValue<'_>) -> Self {
        Self::Reject(v.raw())
    }
}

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

/// Outcome of [`ZqResultSlot::try_take`].
pub enum ZqSlotTake<T> {
    Value(T),
    /// Nothing yet, but a producer is still alive.
    Empty,
    /// Every producer is gone without a commit: nothing will arrive.
    Abandoned,
}

/// One-shot, thread-safe result slot. The engine's Promise job owns the consumer
/// side; dropping the last handle without a commit wakes the loop so the job can
/// observe abandonment instead of parking forever.
pub struct ZqResultSlot<T: Send + 'static> {
    raw: *mut ZqResultSlotS,
    _marker: std::marker::PhantomData<T>,
}

impl<T: Send + 'static> Drop for ZqResultSlot<T> {
    fn drop(&mut self) {
        let api = ZqApi::singleton();
        unsafe { (api.result_slot_drop)(self.raw) };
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

unsafe impl<T: Send + 'static> Send for ZqResultSlot<T> {}
unsafe impl<T: Send + 'static> Sync for ZqResultSlot<T> {}

impl<T: Send + 'static> ZqResultSlot<T> {
    /// Commits `value` and wakes the parked loop; `Err(value)` means another
    /// committer won first.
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
            // Slot refused it and did not take ownership, so the box is still ours.
            Err(*unsafe { Box::from_raw(payload) })
        }
    }

    /// Takes a committed value for a consumer that drives the slot itself (e.g.
    /// an async iterator) instead of handing it to a Promise job.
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

unsafe extern "C" fn slot_payload_drop<T: Send + 'static>(p: *mut c_void) {
    if !p.is_null() {
        drop(unsafe { Box::from_raw(p as *mut T) });
    }
}

unsafe extern "C" fn slot_convert_drop<C>(data: *mut c_void)
where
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
            // The engine reads the pending exception: keep convert's, or supply one.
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
