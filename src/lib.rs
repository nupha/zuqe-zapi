// SPDX-License-Identifier: Apache-2.0
// SPDX-FileCopyrightText: Copyright (c) 2026 John Ray <996351336@qq.com>

// The macros expand to `::zuqe_zapi::...` paths, which must also resolve from
// inside this crate itself (doctests included).
extern crate self as zuqe_zapi;

pub mod call_info;
pub mod class;
pub mod ctx;
pub mod error;
pub mod ffi;
pub mod gc;
pub mod iter;
#[cfg(feature = "serde_json_support")]
pub mod json;
pub mod member;
pub mod value;
mod wake_channel;

// Internal module for proc-macro generated code.
#[doc(hidden)]
pub mod __private;

pub use {
    __private::module_path,
    call_info::ZqCallInfo,
    class::Class,
    ctx::{
        ZqCtx, ZqExecutor, ZqJob, ZqJobStep, ZqPoll, ZqPromiseKeepAlive, ZqResultSlot,
        ZqRuntimeState, ZqSlotTake, ZqWakeHandle,
    },
    error::{ZqError, ZqErrorType},
    ffi::{ZqApi, ZqFieldDef, ZqRawCtx, ZqRawValue, ZqRuntime},
    gc::{ZqGcTrace, ZqGcTraceCtx},
    iter::{AsyncIterResult, ZqAsyncIterable},
    member::{ZqMember, ZqMemberValue},
    value::{ZqBufKind, ZqPropertyDescriptor, ZqTypedArrayElem, ZqValue, ZqValueType},
    wake_channel::{ZqWakeSender, ZqWakeSyncSender, ZqWaker},
};

/// Re-exported from the paired `zuqe_zapi_macros` release (disable the
/// `macros` feature to drop the proc-macro dependency).
#[cfg(feature = "macros")]
pub mod macros;

impl ZqRuntime {
    /// Stable identity for keying per-runtime state. Only the handle's address
    /// is used, never the runtime itself.
    #[inline(always)]
    pub fn id(&self) -> usize {
        self as *const _ as usize
    }
}

/// The host table is process-global (pure function pointers and const handles),
/// so an `AtomicPtr` lets any thread read it; first registration wins.
pub(crate) static ZAPI_SINGLETON: std::sync::atomic::AtomicPtr<ZqApi> =
    std::sync::atomic::AtomicPtr::new(std::ptr::null_mut());

impl ZqApi {
    /// Only callable after registration (`zq_module_register` runs it); aborts
    /// otherwise, because a dangling table reference would be UB.
    #[inline]
    pub fn singleton() -> &'static Self {
        use std::sync::atomic::Ordering;
        let api = ZAPI_SINGLETON.load(Ordering::Acquire);
        if api.is_null() {
            // A body ran before registration; a dangling `&ZqApi` would be UB.
            eprintln!("zuqe_zapi: ZqApi::singleton() used before zapi_init");
            std::process::abort();
        }
        // SAFETY: non-null, set once by `zapi_init`, and the host's table lives
        // for the whole process.
        unsafe { &*api }
    }
}
