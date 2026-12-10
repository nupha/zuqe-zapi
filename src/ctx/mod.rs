// SPDX-License-Identifier: Apache-2.0
// SPDX-FileCopyrightText: Copyright (c) 2026 John Ray <996351336@qq.com>

mod job;
mod promise;
mod state;
mod wake;

pub use {
    job::{ZqJob, ZqPoll},
    promise::{ZqExecutor, ZqJobStep, ZqPromiseKeepAlive, ZqResultSlot, ZqSlotTake},
    state::ZqRuntimeState,
    wake::ZqWakeHandle,
};

use std::ffi::CString;
use std::marker::PhantomData;

use crate::{
    ZqError, ZqMember, ZqRawCtx, ZqRuntime, ZqValue,
    ffi::{ZqApi, ZqCallInfoS, ZqClassDef, ZqMemberDef, ZqRawValue},
};

#[derive(Debug)]
#[repr(transparent)]
pub struct ZqCtx<'cx> {
    pub(crate) raw: ZqRawCtx,
    _marker: PhantomData<&'cx ()>,
}

impl<'cx> Clone for ZqCtx<'cx> {
    #[inline(always)]
    fn clone(&self) -> Self {
        *self
    }
}
impl<'cx> Copy for ZqCtx<'cx> {}

impl<'cx> From<ZqRawCtx> for ZqCtx<'cx> {
    #[inline(always)]
    fn from(raw: ZqRawCtx) -> Self {
        Self {
            raw,
            _marker: PhantomData,
        }
    }
}

impl<'cx> From<ZqCtx<'cx>> for ZqRawCtx {
    #[inline(always)]
    fn from(ctx: ZqCtx<'cx>) -> Self {
        ctx.raw
    }
}

impl<'cx> ZqCtx<'cx> {
    /// Mints this loop's wake token; call on the JS thread and move it to the
    /// producer. Low-level: prefer `wake_channel`/`waker`.
    pub fn wake_handle(&self) -> ZqWakeHandle {
        let api = ZqApi::singleton();
        ZqWakeHandle::from_raw_parts(
            unsafe { (api.new_waker)(self.raw) },
            api.wake,
            api.drop_waker,
        )
    }

    /// The same identity handle `runtime_finalize` receives; key per-runtime
    /// state on [`ZqRuntime::id`]. Valid only inside a body/init/finalize call.
    pub fn runtime(&self) -> &ZqRuntime {
        let api = ZqApi::singleton();
        unsafe { &*(api.get_runtime)(self.raw) }
    }

    /// `globalThis[name]`.
    pub fn get_global_str(&self, name: &str) -> Result<ZqValue<'cx>, ZqError> {
        let api = ZqApi::singleton();
        ZqValue::from_raw_checked(unsafe {
            (api.get_global_str)(self.raw, name.as_ptr(), name.len())
        })
    }

    /// `globalThis[name] = val`; false on a silent no-op.
    pub fn set_global_str(
        &self,
        name: &str,
        val: impl Into<ZqValue<'cx>>,
    ) -> Result<bool, ZqError> {
        let api = ZqApi::singleton();
        let val = val.into();
        let r = unsafe { (api.set_global_str)(self.raw, name.as_ptr(), name.len(), val.raw()) };
        if r < 0 { Err(ZqError) } else { Ok(r != 0) }
    }

    /// Advises the host of the earliest time this context needs to run again.
    /// `ms` is a delay from now in milliseconds; the host parks until that
    /// deadline (or an earlier external wake). Call this when a job returns
    /// [`ZqPoll::Again`] and needs to be polled again after a delay.
    pub fn set_poll_hint(&self, ms: u64) {
        let api = ZqApi::singleton();
        unsafe { (api.set_poll_hint)(self.raw, ms) };
    }

    /// `target.call(this, ...args)`.
    pub fn call_function(
        &self,
        target: impl Into<ZqValue<'cx>>,
        this: impl Into<ZqValue<'cx>>,
        args: &[ZqValue],
    ) -> Result<ZqValue<'cx>, ZqError> {
        let api = ZqApi::singleton();
        let target = target.into();
        let this = this.into();
        let raw_args: Vec<ZqRawValue> = args.iter().map(|v| v.raw()).collect();
        let mut info = ZqCallInfoS {
            target: target.raw(),
            this: this.raw(),
            argv: raw_args.as_ptr(),
            argc: raw_args.len(),
            magic: 0,
            flags: 0,
        };
        ZqValue::from_raw_checked(unsafe { (api.call)(self.raw, &mut info) })
    }

    /// `new target(...args)`.
    pub fn call_constructor(
        &self,
        target: impl Into<ZqValue<'cx>>,
        args: &[ZqValue],
    ) -> Result<ZqValue<'cx>, ZqError> {
        let api = ZqApi::singleton();
        let target = target.into();
        let raw_args: Vec<ZqRawValue> = args.iter().map(|v| v.raw()).collect();
        let mut info = ZqCallInfoS {
            target: target.raw(),
            this: 0,
            argv: raw_args.as_ptr(),
            argc: raw_args.len(),
            magic: 0,
            flags: 0,
        };
        ZqValue::from_raw_checked(unsafe { (api.construct)(self.raw, &mut info) })
    }

    /// Trace hook for JS values outside the GC heap; `cb` marks them every
    /// cycle. Typically registered in the module `init` hook.
    ///
    /// # Safety
    ///
    /// `opaque` must outlive the registration; `cb` must not panic or invalidate
    /// the heap while tracing.
    #[allow(clippy::not_unsafe_ptr_arg_deref)]
    pub fn gc_set_trace_func(
        &self,
        func: Option<crate::ffi::ZqGcTraceFn>,
        opaque: *mut std::ffi::c_void,
    ) -> Result<(), ZqError> {
        let api = ZqApi::singleton();
        let r = unsafe { (api.gc_set_trace_func)(self.raw, func, opaque) };
        if r < 0 { Err(ZqError) } else { Ok(()) }
    }

    // ── class / instance helpers ──

    pub fn register_class(&self, def: &ZqClassDef) -> Result<i32, ZqError> {
        let api = ZqApi::singleton();
        let r = unsafe { (api.register_class)(self.raw, def) };
        if r < 0 { Err(ZqError) } else { Ok(r) }
    }

    /// Prototype of the class `register_class` returned. For runtime-added
    /// members; compile-time names belong in `#[zq_method]`.
    pub fn class_prototype(&self, class_id: i32) -> Result<ZqValue<'cx>, ZqError> {
        let api = ZqApi::singleton();
        ZqValue::from_raw_checked(unsafe { (api.class_prototype)(self.raw, class_id) })
    }

    /// Runtime member install: fallback for names that only exist at runtime.
    /// Names must be new (`TypeError`, never replaced); the install is not
    /// atomic, unlike the declarative forms (see [`crate::ZqMember`]).
    pub fn class_install_prototype_members(
        &self,
        class_id: i32,
        members: &[ZqMember<'_>],
    ) -> Result<(), ZqError> {
        let api = ZqApi::singleton();

        // The host interns names during the call, so these buffers need only
        // outlive it.
        let mut names: Vec<CString> = Vec::with_capacity(members.len());
        let mut values: Vec<CString> = Vec::with_capacity(members.len());
        let mut defs: Vec<ZqMemberDef> = Vec::with_capacity(members.len());
        for member in members {
            let name = CString::new(member.name)
                .map_err(|_| self.throw_type("a member name must not contain NUL"))?;
            let value = match member.value {
                crate::ZqMemberValue::Str(text) => CString::new(text)
                    .map_err(|_| self.throw_type("a member string must not contain NUL"))?,
                _ => CString::default(),
            };
            names.push(name);
            values.push(value);
        }
        for ((member, name), value) in members.iter().zip(&names).zip(&values) {
            defs.push(crate::member::to_def(member, name.as_ptr(), value.as_ptr()));
        }

        let r = unsafe {
            (api.class_install_prototype_members)(self.raw, class_id, defs.as_ptr(), defs.len())
        };
        if r < 0 { Err(ZqError) } else { Ok(()) }
    }

    #[allow(clippy::not_unsafe_ptr_arg_deref)]
    pub fn new_instance(
        &self,
        def: &ZqClassDef,
        payload: *mut std::ffi::c_void,
    ) -> Result<ZqValue<'cx>, ZqError> {
        let api = ZqApi::singleton();
        let r = unsafe { (api.new_instance)(self.raw, def, payload) };
        // Raw 0 means "allocation failed", distinct from the exception sentinel.
        if r == 0 {
            Err(ZqError)
        } else {
            ZqValue::from_raw_checked(r)
        }
    }

    /// `JSON.parse(text)`.
    pub fn json_parse(&self, text: &str) -> Result<ZqValue<'cx>, ZqError> {
        let json = self.get_global_str("JSON")?;
        let arg = ZqValue::new_string(*self, text)?;
        json.invoke_str(*self, "parse", &[arg])
    }

    /// `JSON.stringify(val)`; `None` for values with no JSON form.
    pub fn json_stringify(&self, val: impl Into<ZqValue<'cx>>) -> Result<Option<String>, ZqError> {
        let json = self.get_global_str("JSON")?;
        let r = json.invoke_str(*self, "stringify", &[val.into()])?;
        if r.is_undefined() {
            Ok(None)
        } else {
            r.string_read_utf8(*self).map(Some)
        }
    }

    /// Event-listener variant: a throw cannot propagate, so it is cleared and
    /// reported (debug prints it) and the tick continues. Returns whether the
    /// callback threw; a non-callable `cb` is reported the same way.
    pub fn call_event_handler(
        &self,
        cb: impl Into<ZqValue<'cx>>,
        this: impl Into<ZqValue<'cx>>,
        args: &[ZqValue<'cx>],
        label: &str,
    ) -> bool {
        let cb = cb.into();
        if !cb.is_callable() {
            self.report_cleared_exception(label, "callback is not a function");
            return true;
        }
        match self.call_function(cb, this, args) {
            Ok(_) => false,
            Err(_) => {
                let exc = self.take_exception();
                #[cfg(debug_assertions)]
                self.print_cleared_exception(label, exc);
                #[cfg(not(debug_assertions))]
                let _ = exc;
                true
            }
        }
    }

    #[cfg(debug_assertions)]
    fn print_cleared_exception(&self, label: &str, exc: ZqValue<'_>) {
        if exc.is_undefined() {
            return;
        }
        let msg = exc
            .get_property_str(*self, "message")
            .ok()
            .and_then(|v| v.string_read_utf8(*self).ok())
            .unwrap_or_else(|| "<unprintable exception>".to_string());
        eprintln!("[zapi:{label}] cleared {msg}");
    }

    /// Always visible: a non-callable callback means the extension is wired wrong.
    fn report_cleared_exception(&self, label: &str, msg: &str) {
        eprintln!("[zapi:{label}] {msg}");
    }
}
