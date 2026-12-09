// SPDX-License-Identifier: Apache-2.0
// SPDX-FileCopyrightText: Copyright (c) 2026 John Ray <996351336@qq.com>

// The macros expand to `::zuqe_zapi::...` paths, which must also resolve from
// inside this crate itself (doctests included).
extern crate self as zuqe_zapi;

pub mod call_info;
pub mod channel;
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

// Internal module for proc-macro generated code.
#[doc(hidden)]
pub mod __private;

pub use {
    __private::module_path,
    call_info::ZqCallInfo,
    channel::{ZqChannelPoll, ZqWakeSender, ZqWakeSyncSender},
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
};

/// Procedural macros, re-exported from the paired `zuqe_zapi_macros` release
/// (on by default; `default-features = false` drops the proc-macro dependency).
#[cfg(feature = "macros")]
pub mod macros;

/// High-level helpers for the opaque runtime identity handle [`ZqRuntime`]
/// (defined in `ffi`; kept out of the FFI layer, which stays pure ABI).
impl ZqRuntime {
    /// Stable identity of the runtime, usable as a key for extension-owned
    /// per-runtime state (e.g. a thread_local map). Read-only: it only exposes
    /// the handle's address, never dereferencing the runtime.
    #[inline(always)]
    pub fn id(&self) -> usize {
        self as *const _ as usize
    }
}

/// Process-wide `ZqApi` singleton pointer, set once by [`__private::zapi_init`].
///
/// The host's function-pointer table is **process-global** — one table serves
/// every runtime that imports the module (its entries are pure function
/// pointers, and `const_values` are compile-time NaN-boxed handles) — so an
/// `AtomicPtr` (not a thread-local) is what lets *any* thread observe the table
/// after the first registration. Registration is first-wins; see `zapi_init`.
pub(crate) static ZAPI_SINGLETON: std::sync::atomic::AtomicPtr<ZqApi> =
    std::sync::atomic::AtomicPtr::new(std::ptr::null_mut());

impl ZqApi {
    /// The process-wide `ZqApi` singleton, established by
    /// [`__private::zapi_init`] (the module entry `zq_module_register` runs it
    /// before any body executes).
    ///
    /// The caller **must** have registered first — only use this inside a body /
    /// module init. Using it beforehand is a programming error and aborts:
    /// handing back a dangling reference would be undefined behaviour.
    #[inline]
    pub fn singleton() -> &'static Self {
        use std::sync::atomic::Ordering;
        let api = ZAPI_SINGLETON.load(Ordering::Acquire);
        if api.is_null() {
            // No host table yet: a body ran before `zq_module_register`. A
            // dangling `&ZqApi` would be UB, so fail loudly instead.
            eprintln!("zuqe_zapi: ZqApi::singleton() used before zapi_init");
            std::process::abort();
        }
        // SAFETY: non-null, set once by `zapi_init`, and the host's table lives
        // for the whole process.
        unsafe { &*api }
    }
}
