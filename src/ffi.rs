// SPDX-License-Identifier: Apache-2.0
// SPDX-FileCopyrightText: Copyright (c) 2026 John Ray <996351336@qq.com>

use std::ffi::{c_char, c_void};

/// Layout/signature version of the `ZqApi` table and the shared structs.
pub const ZQ_ABI_VERSION: u16 = 4;

/// Oldest ABI this crate still describes. Hosts assert `host_min >= this`; a
/// lower host would claim a layout knowledge it does not have.
pub const ZQ_ABI_MIN: u16 = 4;

/// Capability tier of the `ZqApi` table, independent of layout.
pub const ZQ_API_VERSION: u16 = 1;

/// Oldest API tier this crate still describes (same reasoning as [`ZQ_ABI_MIN`]).
pub const ZQ_API_MIN: u16 = 1;

/// ABI in the high 16 bits, API in the low 16; returned by [`ZQ_MODULE_ABI_SYMBOL`].
pub const ZQ_VERSION_PACKED: u32 = ((ZQ_ABI_VERSION as u32) << 16) | (ZQ_API_VERSION as u32);

// ── module entry symbols ──
//
// `#[zq_module]` exports both; a hand-written extension must export them as
// `#[unsafe(no_mangle)]` items with exactly these names.

/// Entry point: `ZqModuleRegisterFn`.
pub const ZQ_MODULE_REGISTER_SYMBOL: &str = "zq_module_register";

/// ABI marker: `unsafe extern "C" fn() -> u32`, returning [`ZQ_VERSION_PACKED`].
/// The host probes it first, so an incompatible extension is refused before its
/// entry point runs.
pub const ZQ_MODULE_ABI_SYMBOL: &str = "zq_module_abi";

/// ABI version from a packed version word.
pub const fn packed_abi_version(version: u32) -> u16 {
    (version >> 16) as u16
}

/// API version from a packed version word.
pub const fn packed_api_version(version: u32) -> u16 {
    (version & 0xFFFF) as u16
}

// `ZqFieldDef.kind`
pub const ZQ_FIELD_FUNC: u8 = 0;
pub const ZQ_FIELD_GETSET: u8 = 1;
pub const ZQ_FIELD_CLASS: u8 = 2;
pub const ZQ_FIELD_VALUE: u8 = 3;
pub const ZQ_FIELD_STR: u8 = 4;
pub const ZQ_FIELD_INT: u8 = 5;
pub const ZQ_FIELD_FLOAT: u8 = 6;
pub const ZQ_FIELD_BOOL: u8 = 7;
pub const ZQ_FIELD_UNDEFINED: u8 = 8;

// `ZqMemberDef.kind` — a prototype member's payload kind.
pub const ZQ_MEMBER_METHOD: u8 = 0;
pub const ZQ_MEMBER_GETSET: u8 = 1;
pub const ZQ_MEMBER_STR: u8 = 2;
pub const ZQ_MEMBER_INT: u8 = 3;
pub const ZQ_MEMBER_FLOAT: u8 = 4;
pub const ZQ_MEMBER_BOOL: u8 = 5;
pub const ZQ_MEMBER_UNDEFINED: u8 = 6;

impl ZqFieldDef {
    /// A neutral field, used to fill an array before its entries are written.
    pub const EMPTY: Self = Self {
        name: std::ptr::null(),
        kind: ZQ_FIELD_UNDEFINED,
        arity: 0,
        magic: 0,
        prop_flags: 0,
        body: None,
        get: None,
        set: None,
        class_def: std::ptr::null(),
        value_fn: None,
        str_val: std::ptr::null(),
        i64_val: 0,
        f64_val: 0.0,
        u8_val: 0,
    };
}

/// Concatenate two field slices into one fixed-size array.
///
/// `N` must be `declared.len() + extra.len()`; entries keep their order, so
/// `extra` lands after `declared`. The proc macro emits one `ZqFieldDef` array
/// per class and reaches for this when `#[zq_class(prototype_members = ..)]`
/// appends a table. Concatenation is what lets the host check the declared and
/// table names against each other — it refuses the class if any two collide.
pub const fn merge_fields<const N: usize>(
    declared: &[ZqFieldDef],
    extra: &[ZqFieldDef],
) -> [ZqFieldDef; N] {
    let mut out = [ZqFieldDef::EMPTY; N];
    let mut i = 0;
    while i < declared.len() {
        out[i] = declared[i];
        i += 1;
    }
    let mut j = 0;
    while j < extra.len() {
        out[declared.len() + j] = extra[j];
        j += 1;
    }
    out
}

/// One member to install on a class prototype (`#[zq_class(prototype_members = ..)]`).
/// Strings are NUL-terminated and only borrowed for the call: the host interns them.
///
/// Layout changes here affect `ZQ_ABI_VERSION`.
#[repr(C)]
#[derive(Clone, Copy)]
pub struct ZqMemberDef {
    /// Property name, NUL-terminated.
    pub name: *const c_char,
    /// `ZQ_MEMBER_*`
    pub kind: u8,
    /// Function arity (`METHOD`).
    pub arity: u8,
    /// Dispatch value; `ZqCallInfo::magic()` yields it in the body.
    pub magic: i32,
    /// `ZQ_PROP_*`. Defaults to writable + configurable, so a later install of
    /// the same name replaces this one.
    pub flags: u32,
    /// `METHOD`: the body.
    pub body: Option<ZqBodyFn>,
    /// `GETSET`: the getter.
    pub get: Option<ZqBodyFn>,
    /// `GETSET`: the setter.
    pub set: Option<ZqBodyFn>,
    /// `STR`: NUL-terminated value.
    pub str_val: *const c_char,
    /// `INT`
    pub i64_val: i64,
    /// `FLOAT`
    pub f64_val: f64,
    /// `BOOL`
    pub u8_val: u8,
}

// Every pointer points at a literal in the extension's read-only data.
unsafe impl Sync for ZqMemberDef {}

// ── property flags ──
pub const ZQ_PROP_CONFIGURABLE: u32 = 1;
pub const ZQ_PROP_WRITABLE: u32 = 1 << 1;
pub const ZQ_PROP_ENUMERABLE: u32 = 1 << 2;

pub const ZQ_VALUE_TYPE_UNDEFINED: i32 = 0;
pub const ZQ_VALUE_TYPE_NULL: i32 = 1;
pub const ZQ_VALUE_TYPE_BOOL: i32 = 2;
pub const ZQ_VALUE_TYPE_NUMBER: i32 = 3;
pub const ZQ_VALUE_TYPE_STRING: i32 = 4;
pub const ZQ_VALUE_TYPE_SYMBOL: i32 = 5;
pub const ZQ_VALUE_TYPE_FUNCTION: i32 = 6;
pub const ZQ_VALUE_TYPE_OBJECT: i32 = 7;
pub const ZQ_VALUE_TYPE_BIGINT: i32 = 8;
/// The exception sentinel (`value_exception`); not a normal JS value.
pub const ZQ_VALUE_TYPE_EXCEPTION: i32 = 9;

// ── error kinds (`ZqApi::throw` / `ZqApi::new_error` `err_type`) ──
pub const ZQ_ERR_TYPE_EVAL: i32 = 0;
pub const ZQ_ERR_TYPE_RANGE: i32 = 1;
pub const ZQ_ERR_TYPE_REFERENCE: i32 = 2;
pub const ZQ_ERR_TYPE_SYNTAX: i32 = 3;
pub const ZQ_ERR_TYPE_TYPE: i32 = 4;
pub const ZQ_ERR_TYPE_URI: i32 = 5;
pub const ZQ_ERR_TYPE_INTERNAL: i32 = 6;
pub const ZQ_ERR_TYPE_AGGREGATE: i32 = 7;

// ── binary buffer kinds ──
//
// One flat namespace for every byte container. Values are stable: leave gaps
// rather than renumbering.
/// Not a byte container.
pub const ZQ_BUF_NONE: i32 = 0;
pub const ZQ_BUF_ARRAY_BUFFER: i32 = 1;
pub const ZQ_BUF_SHARED_ARRAY_BUFFER: i32 = 2;
pub const ZQ_BUF_DATAVIEW: i32 = 3;
pub const ZQ_BUF_TYPED_ARRAY_INT8: i32 = 16;
pub const ZQ_BUF_TYPED_ARRAY_UINT8: i32 = 17;
pub const ZQ_BUF_TYPED_ARRAY_UINT8C: i32 = 18;
pub const ZQ_BUF_TYPED_ARRAY_INT16: i32 = 19;
pub const ZQ_BUF_TYPED_ARRAY_UINT16: i32 = 20;
pub const ZQ_BUF_TYPED_ARRAY_INT32: i32 = 21;
pub const ZQ_BUF_TYPED_ARRAY_UINT32: i32 = 22;
pub const ZQ_BUF_TYPED_ARRAY_FLOAT16: i32 = 23;
pub const ZQ_BUF_TYPED_ARRAY_FLOAT32: i32 = 24;
pub const ZQ_BUF_TYPED_ARRAY_FLOAT64: i32 = 25;
pub const ZQ_BUF_TYPED_ARRAY_BIGINT64: i32 = 26;
pub const ZQ_BUF_TYPED_ARRAY_BIGUINT64: i32 = 27;

/// Opaque runtime handle. Identity only: never dereference; key on the pointer
/// via [`ZqRuntime::id`](crate::ZqRuntime::id).
pub struct ZqRuntime([u8; 0]);

pub struct ZqRawCtxS([u8; 0]);

/// Raw handle to an execution context.
pub type ZqRawCtx = *mut ZqRawCtxS;

/// Raw engine value handle (a GC node id), not a newtype.
pub type ZqRawValue = u64;

/// Callback arguments. The result is the body's return value; on error return
/// the exception sentinel and leave the exception pending.
#[repr(C)]
pub struct ZqCallInfoS {
    pub target: ZqRawValue,
    pub this: ZqRawValue,
    pub argc: usize,
    /// Borrowed for the duration of the call only.
    pub argv: *const ZqRawValue,
    /// Registration-time dispatch value (`cc.magic()`).
    pub magic: i32,
    /// `ZQ_CALL_FLAG_*`; older hosts leave it zero.
    pub flags: i32,
}

/// `ZqCallInfoS.flags`: invoked with `new`. Set by the class constructor path;
/// a callable instance never sees it (`new obj(...)` is rejected).
pub const ZQ_CALL_FLAG_CONSTRUCTOR: i32 = 1 << 0;

// `ZqPropertyDescriptorS.kind`
pub const ZQ_PROP_KIND_DATA: i32 = 0;
pub const ZQ_PROP_KIND_ACCESSOR: i32 = 1;

/// Own property descriptor; `flags` always carries the property's real attributes.
///
/// Layout changes here affect `ZQ_ABI_VERSION`.
#[repr(C)]
#[derive(Debug, Clone, Copy)]
pub struct ZqPropertyDescriptorS {
    /// `ZQ_PROP_KIND_*`.
    pub kind: i32,
    /// `ZQ_PROP_*` attributes (configurable/writable/enumerable).
    pub flags: u32,
    /// Data property: the property value.
    pub value: ZqRawValue,
    /// Accessor property: the getter (`undefined` when absent).
    pub get: ZqRawValue,
    /// Accessor property: the setter (`undefined` when absent).
    pub set: ZqRawValue,
}

/// Opaque waker token: one owner, `wake` from any thread, one `drop_waker`.
#[repr(C)]
pub struct ZqWakeHandleS([u8; 0]);

/// Opaque, refcounted one-shot result slot. Created by
/// [`ZqApi::create_promise_with_result_slot`], which returns the producer handle;
/// commits and drops are the `result_slot_*` entries.
#[repr(C)]
pub struct ZqResultSlotS([u8; 0]);

// `create_promise_*` keep-alive policy.
pub const ZQ_PROMISE_KEEPALIVE_ALWAYS: i32 = 0;
pub const ZQ_PROMISE_KEEPALIVE_WHILE_OBSERVED: i32 = 1;

// `create_promise_with_job` poll outcomes.
pub const ZQ_JOB_RESOLVE: i32 = 0;
pub const ZQ_JOB_PENDING: i32 = 1;
pub const ZQ_JOB_REJECT: i32 = 2;

/// Opaque GC trace context. Valid only inside the trace callback that receives
/// it — never store it.
///
/// Layout changes here affect `ZQ_ABI_VERSION`.
#[repr(C)]
pub struct ZqGcTraceCtxS([u8; 0]);

/// Function body. The return value is the JS result; on error return the
/// exception sentinel with the exception pending.
///
/// Signature changes here affect `ZQ_ABI_VERSION`.
pub type ZqBodyFn = unsafe extern "C" fn(env: ZqRawCtx, cc: *mut ZqCallInfoS) -> ZqRawValue;

/// Convert callback of `create_promise_with_result_slot`: claims ownership of the
/// committed `payload` and returns a JS value, or the exception sentinel after
/// throwing.
///
/// Signature changes here affect `ZQ_ABI_VERSION`.
pub type ZqPromiseConvertFn = unsafe extern "C" fn(
    env: ZqRawCtx,
    convert_data: *mut c_void,
    payload: *mut c_void,
) -> ZqRawValue;

/// One tick of `create_promise_with_job`: writes the value into `*out` and
/// returns a `ZQ_JOB_*` code.
///
/// Signature changes here affect `ZQ_ABI_VERSION`.
pub type ZqPromisePollFn =
    unsafe extern "C" fn(env: ZqRawCtx, poll_data: *mut c_void, out: *mut ZqRawValue) -> i32;

/// `ZQ_FIELD_VALUE` builder: writes the handle into `*out`, 0 on success.
///
/// Signature changes here affect `ZQ_ABI_VERSION`.
pub type ZqFieldValueFn = unsafe extern "C" fn(env: ZqRawCtx, out: *mut ZqRawValue) -> i32;

/// GC trace callback for values held outside a traced payload (thread-locals,
/// job payloads): mark them via `ZqGcTraceCtx::mark`.
///
/// Signature changes here affect `ZQ_ABI_VERSION`.
pub type ZqGcTraceFn = unsafe extern "C" fn(gcx: *mut ZqGcTraceCtxS, target: *mut c_void);

// ── job queue ──
/// Job tick on the JS thread. 0 = Done, 1 = Block (keep the loop alive),
/// 2 = Continue (re-queue without keeping the loop alive), <0 = error.
///
/// Signature changes here affect `ZQ_ABI_VERSION`.
pub type ZqJobRunFn = unsafe extern "C" fn(data: *mut c_void, env: ZqRawCtx) -> i32;
/// Frees an extension-owned opaque exactly once. Must not panic across the ABI.
///
/// Signature changes here affect `ZQ_ABI_VERSION`.
pub type ZqDropFn = unsafe extern "C" fn(data: *mut c_void);

/// `new_async_iterator` fetch: 0 = value in `*ret_val`, 1 = done, 2 = wait,
/// -1 = error.
///
/// Signature changes here affect `ZQ_ABI_VERSION`.
pub type ZqAsyncIterFetchFn =
    unsafe extern "C" fn(env: ZqRawCtx, opaque: *mut c_void, ret_val: *mut ZqRawValue) -> i32;

/// `new_async_iterator` custom `return(value)`: 0 = default `{value, done:true}`,
/// 1 = settle with the Promise written to `*ret_promise`, <0 = throw.
///
/// Signature changes here affect `ZQ_ABI_VERSION`.
pub type ZqAsyncIterReturnFn = unsafe extern "C" fn(
    env: ZqRawCtx,
    opaque: *mut c_void,
    value: ZqRawValue,
    ret_promise: *mut ZqRawValue,
) -> i32;

// ── constant value slot indices (`ZqApi::const_values`) ──

pub const ZQ_CONST_VALUE_SLOT_COUNT: usize = 32;

pub const ZQ_CONST_VALUE_SLOT_UNDEFINED: usize = 0;
pub const ZQ_CONST_VALUE_SLOT_NULL: usize = 1;
pub const ZQ_CONST_VALUE_SLOT_TRUE: usize = 2;
pub const ZQ_CONST_VALUE_SLOT_FALSE: usize = 3;
pub const ZQ_CONST_VALUE_SLOT_ZERO: usize = 4;
pub const ZQ_CONST_VALUE_SLOT_NAN: usize = 5;
pub const ZQ_CONST_VALUE_SLOT_INFINITY: usize = 6;
pub const ZQ_CONST_VALUE_SLOT_MINUS_INFINITY: usize = 7;
/// The exception sentinel; never return it as a normal value.
pub const ZQ_CONST_VALUE_SLOT_EXCEPTION: usize = 8;

// ──────────────────────────────────────
// Field definitions (ABI version)
// ──────────────────────────────────────

/// One exported name or class member. `kind` selects the slots that are read;
/// every other slot must stay `None`/null/0 (the const constructors do this).
///
/// Layout changes here affect `ZQ_ABI_VERSION`.
#[repr(C)]
#[derive(Clone, Copy)]
pub struct ZqFieldDef {
    /// NUL-terminated, valid for the process lifetime.
    pub name: *const c_char,
    /// `ZQ_FIELD_*`
    pub kind: u8,
    /// Function arity (FUNC).
    pub arity: u8,
    /// Dispatch value; `0` = host assigns. GETSET shares one for get/set.
    pub magic: i32,
    /// `ZQ_PROP_*`
    pub prop_flags: u32,

    pub body: Option<ZqBodyFn>,
    pub get: Option<ZqBodyFn>,
    pub set: Option<ZqBodyFn>,
    pub class_def: *const ZqClassDef,
    pub value_fn: Option<ZqFieldValueFn>,

    /// NUL-terminated constant string.
    pub str_val: *const c_char,
    pub i64_val: i64,
    pub f64_val: f64,
    pub u8_val: u8,
}

unsafe impl Sync for ZqFieldDef {}

impl ZqFieldDef {
    pub const fn func(name: *const c_char, body: ZqBodyFn, arity: u8, magic: i32) -> Self {
        Self {
            name,
            kind: ZQ_FIELD_FUNC,
            arity,
            magic,
            prop_flags: ZQ_PROP_WRITABLE | ZQ_PROP_CONFIGURABLE,
            body: Some(body),
            get: None,
            set: None,
            class_def: std::ptr::null(),
            value_fn: None,
            str_val: std::ptr::null(),
            i64_val: 0,
            f64_val: 0.0,
            u8_val: 0,
        }
    }

    /// At least one of `get`/`set` must be `Some`.
    pub const fn getset(
        name: *const c_char,
        get: Option<ZqBodyFn>,
        set: Option<ZqBodyFn>,
        magic: i32,
    ) -> Self {
        Self {
            name,
            kind: ZQ_FIELD_GETSET,
            arity: 0,
            magic,
            prop_flags: ZQ_PROP_CONFIGURABLE,
            body: None,
            get,
            set,
            class_def: std::ptr::null(),
            value_fn: None,
            str_val: std::ptr::null(),
            i64_val: 0,
            f64_val: 0.0,
            u8_val: 0,
        }
    }

    /// `name` is usually `class_def.name`.
    pub const fn class(name: *const c_char, class_def: *const ZqClassDef) -> Self {
        Self {
            name,
            kind: ZQ_FIELD_CLASS,
            arity: 0,
            magic: 0,
            prop_flags: 0,
            body: None,
            get: None,
            set: None,
            class_def,
            value_fn: None,
            str_val: std::ptr::null(),
            i64_val: 0,
            f64_val: 0.0,
            u8_val: 0,
        }
    }

    pub const fn value(name: *const c_char, value_fn: ZqFieldValueFn) -> Self {
        Self {
            name,
            kind: ZQ_FIELD_VALUE,
            arity: 0,
            magic: 0,
            prop_flags: 0,
            body: None,
            get: None,
            set: None,
            class_def: std::ptr::null(),
            value_fn: Some(value_fn),
            str_val: std::ptr::null(),
            i64_val: 0,
            f64_val: 0.0,
            u8_val: 0,
        }
    }

    /// `s` is NUL-terminated.
    pub const fn str(name: *const c_char, s: *const c_char, prop_flags: u32) -> Self {
        Self {
            name,
            kind: ZQ_FIELD_STR,
            arity: 0,
            magic: 0,
            prop_flags,
            body: None,
            get: None,
            set: None,
            class_def: std::ptr::null(),
            value_fn: None,
            str_val: s,
            i64_val: 0,
            f64_val: 0.0,
            u8_val: 0,
        }
    }

    pub const fn int(name: *const c_char, val: i64, prop_flags: u32) -> Self {
        Self {
            name,
            kind: ZQ_FIELD_INT,
            arity: 0,
            magic: 0,
            prop_flags,
            body: None,
            get: None,
            set: None,
            class_def: std::ptr::null(),
            value_fn: None,
            str_val: std::ptr::null(),
            i64_val: val,
            f64_val: 0.0,
            u8_val: 0,
        }
    }

    pub const fn float(name: *const c_char, val: f64, prop_flags: u32) -> Self {
        Self {
            name,
            kind: ZQ_FIELD_FLOAT,
            arity: 0,
            magic: 0,
            prop_flags,
            body: None,
            get: None,
            set: None,
            class_def: std::ptr::null(),
            value_fn: None,
            str_val: std::ptr::null(),
            i64_val: 0,
            f64_val: val,
            u8_val: 0,
        }
    }

    pub const fn bool(name: *const c_char, val: bool, prop_flags: u32) -> Self {
        Self {
            name,
            kind: ZQ_FIELD_BOOL,
            arity: 0,
            magic: 0,
            prop_flags,
            body: None,
            get: None,
            set: None,
            class_def: std::ptr::null(),
            value_fn: None,
            str_val: std::ptr::null(),
            i64_val: 0,
            f64_val: 0.0,
            u8_val: val as u8,
        }
    }

    pub const fn undefined(name: *const c_char, prop_flags: u32) -> Self {
        Self {
            name,
            kind: ZQ_FIELD_UNDEFINED,
            arity: 0,
            magic: 0,
            prop_flags,
            body: None,
            get: None,
            set: None,
            class_def: std::ptr::null(),
            value_fn: None,
            str_val: std::ptr::null(),
            i64_val: 0,
            f64_val: 0.0,
            u8_val: 0,
        }
    }

    pub fn name_str(&self) -> Option<&str> {
        if self.name.is_null() {
            None
        } else {
            unsafe { std::ffi::CStr::from_ptr(self.name) }.to_str().ok()
        }
    }
}

// ──────────────────────────────────────
// Class definitions (ABI version)
// ──────────────────────────────────────

/// Class definition registered via `ZqApi::register_class`.
///
/// Layout changes here affect `ZQ_ABI_VERSION`.
#[repr(C)]
pub struct ZqClassDef {
    pub name: *const c_char,
    pub parent_class: *const ZqClassDef,
    pub finalize: Option<unsafe extern "C" fn(rt: *mut c_void, opaque: *mut c_void)>,
    pub gc_trace: Option<unsafe extern "C" fn(trace_ctx: *mut ZqGcTraceCtxS, opaque: *mut c_void)>,
    pub call: Option<unsafe extern "C" fn(env: ZqRawCtx, info: *mut ZqCallInfoS) -> ZqRawValue>,

    /// Constructor arity.
    pub call_arity: u8,
    /// Prototype members (`proto_entries[..proto_entries_len]`).
    pub proto_entries_len: usize,
    pub proto_entries: *const ZqFieldDef,
    /// Constructor members (`static_entries[..static_entries_len]`).
    pub static_entries_len: usize,
    pub static_entries: *const ZqFieldDef,

    /// Invoked as a function (`obj(...)`). `None` = instances are not callable;
    /// `new obj(...)` is rejected before this hook, use `call` to construct.
    pub instance_call:
        Option<unsafe extern "C" fn(env: ZqRawCtx, info: *mut ZqCallInfoS) -> ZqRawValue>,
}

// Immutable after registration: the pointers are never mutated through this type.
unsafe impl Sync for ZqClassDef {}

// ──────────────────────────────────────
// Module registration info
// ──────────────────────────────────────

/// [`ZQ_MODULE_REGISTER_SYMBOL`] entry point. Called only after the ABI probe.
/// `api_size` must be compared with `size_of::<ZqApi>()` before touching `api`;
/// a mismatch (different table layouts) refuses by returning null.
///
/// Signature changes here affect `ZQ_ABI_VERSION`.
pub type ZqModuleRegisterFn = unsafe extern "C" fn(
    api: *mut ZqApi,
    api_size: usize,
    path: *const c_char,
) -> *const ZqModuleInfo;

/// Module descriptor returned by [`ZQ_MODULE_REGISTER_SYMBOL`]. The extension
/// owns it (normally a `static`); the host only reads it and keeps the pointers.
/// It carries no version — [`ZQ_MODULE_ABI_SYMBOL`] is the single declaration.
///
/// Layout changes here affect `ZQ_ABI_VERSION`.
#[repr(C)]
#[derive(Default)]
pub struct ZqModuleInfo {
    /// Decorative; host identity is the dylib URL. NUL-terminated, owned by the
    /// extension for the process lifetime.
    pub name: *const c_char,

    /// Extension's own semantic version; diagnostics only, not a compatibility
    /// axis. NUL-terminated.
    pub module_version: *const c_char,

    pub exports_len: usize,
    /// Valid for the process lifetime.
    pub exports: *const ZqFieldDef,

    /// Evaluation-time init hook; non-0 = failure.
    pub init: Option<unsafe extern "C" fn(env: ZqRawCtx) -> i32>,

    /// Once per importing runtime, at teardown (after the GC heap is gone).
    /// Releases runtime-scoped native state; must not call any JS API.
    pub runtime_finalize: Option<unsafe extern "C" fn(rt: *mut ZqRuntime)>,
}

// SAFETY: written once at registration and never mutated; every pointer refers
// to extension-owned static data or code, valid for the process lifetime.
unsafe impl Send for ZqModuleInfo {}
unsafe impl Sync for ZqModuleInfo {}

impl ZqModuleInfo {
    pub fn exports(&self) -> &[ZqFieldDef] {
        if self.exports.is_null() {
            &[]
        } else {
            unsafe { std::slice::from_raw_parts(self.exports, self.exports_len) }
        }
    }

    pub fn name_str(&self) -> Option<&str> {
        c_str_to_str(self.name)
    }

    pub fn module_version_str(&self) -> Option<&str> {
        c_str_to_str(self.module_version)
    }
}

fn c_str_to_str<'a>(ptr: *const c_char) -> Option<&'a str> {
    if ptr.is_null() {
        None
    } else {
        unsafe { std::ffi::CStr::from_ptr(ptr) }.to_str().ok()
    }
}

// ──────────────────────────────────────
// ZqApi — C ABI function pointer table
// ──────────────────────────────────────

/// C ABI function pointer table. **Field order is the ABI: append only.**
///
/// The host fills it; an extension only reads it. The table carries no version:
/// [`ZQ_MODULE_ABI_SYMBOL`] declares compatibility, and the entry point's
/// `api_size` lets the extension reject a different layout before reading.
///
/// Layout changes here affect `ZQ_ABI_VERSION`.
#[repr(C)]
pub struct ZqApi {
    // ── constant value handles ──
    // Precomputed singletons, indexed by `ZQ_CONST_VALUE_SLOT_*`.
    pub const_values: [ZqRawValue; ZQ_CONST_VALUE_SLOT_COUNT],

    // ── runtime identity ──
    /// Same handle as `ZqModuleInfo::runtime_finalize` receives: a stable key
    /// for per-runtime state. Identity only.
    pub get_runtime: unsafe extern "C" fn(env: ZqRawCtx) -> *mut ZqRuntime,

    // ── value query / conversion ──
    /// `ZQ_VALUE_TYPE_*`; Function is split from Object and the exception
    /// sentinel is exposed.
    pub get_type_of: unsafe extern "C" fn(val: ZqRawValue) -> i32,

    /// `Array.isArray` semantics (honours Proxy); 1/0, -1=error.
    pub is_array: unsafe extern "C" fn(env: ZqRawCtx, val: ZqRawValue) -> i32,

    /// 1=callable, 0=not; never throws.
    pub is_callable: unsafe extern "C" fn(val: ZqRawValue) -> i32,

    /// Whether `val` has `[[Construct]]`; 1/0, never throws.
    pub is_constructor: unsafe extern "C" fn(val: ZqRawValue) -> i32,

    /// `a === b`; 1/0, never throws.
    pub is_strictly_equal: unsafe extern "C" fn(a: ZqRawValue, b: ZqRawValue) -> i32,

    /// `val instanceof target` (honours `Symbol.hasInstance`); 1/0, -1=error.
    pub instanceof: unsafe extern "C" fn(env: ZqRawCtx, val: ZqRawValue, target: ZqRawValue) -> i32,

    /// 1=true, 0=false, -1=error.
    pub to_boolean: unsafe extern "C" fn(env: ZqRawCtx, val: ZqRawValue) -> i32,

    /// Wrapping ToInt32 into `*ret`; 0, or -1 on error.
    pub to_int32: unsafe extern "C" fn(env: ZqRawCtx, val: ZqRawValue, ret: *mut i32) -> i32,

    /// Numbers saturate; BigInts convert exactly or throw `RangeError`.
    /// 0, or -1 on error.
    pub to_int64: unsafe extern "C" fn(env: ZqRawCtx, val: ZqRawValue, ret: *mut i64) -> i32,

    /// Throws for Symbol and BigInt. 0, or -1 on error.
    pub to_number: unsafe extern "C" fn(env: ZqRawCtx, val: ZqRawValue, ret: *mut f64) -> i32,

    /// Exception sentinel on error.
    pub to_string: unsafe extern "C" fn(env: ZqRawCtx, val: ZqRawValue) -> ZqRawValue,

    // ── value constructors ──
    pub new_number: unsafe extern "C" fn(n: f64) -> ZqRawValue,

    /// String from UTF-8 bytes; exception sentinel on failure.
    pub new_string: unsafe extern "C" fn(env: ZqRawCtx, ptr: *const u8, len: usize) -> ZqRawValue,

    /// Symbol with a UTF-8 description; exception sentinel on failure.
    pub new_symbol: unsafe extern "C" fn(env: ZqRawCtx, ptr: *const u8, len: usize) -> ZqRawValue,

    pub new_bigint_i64: unsafe extern "C" fn(env: ZqRawCtx, v: i64) -> ZqRawValue,

    pub new_bigint_u64: unsafe extern "C" fn(env: ZqRawCtx, v: u64) -> ZqRawValue,

    /// Plain object on `Object.prototype`; exception sentinel on error.
    pub new_object: unsafe extern "C" fn(env: ZqRawCtx) -> ZqRawValue,

    /// Plain object with `proto` (`null`/`undefined` = null prototype).
    pub new_object_with_proto: unsafe extern "C" fn(env: ZqRawCtx, proto: ZqRawValue) -> ZqRawValue,

    /// Array from `elements`; exception sentinel on error.
    pub new_array:
        unsafe extern "C" fn(env: ZqRawCtx, len: usize, elements: *const ZqRawValue) -> ZqRawValue,

    /// Native function bound to `run_fn`, with `name` and dispatch `magic`.
    pub new_builtin_function: unsafe extern "C" fn(
        env: ZqRawCtx,
        run_fn: ZqBodyFn,
        name: ZqRawValue,
        magic: i32,
    ) -> ZqRawValue,

    /// Create (do not throw) a `ZQ_ERR_TYPE_*` error with `message`.
    pub new_error: unsafe extern "C" fn(
        env: ZqRawCtx,
        err_type: i32,
        message: *const u8,
        message_len: usize,
    ) -> ZqRawValue,

    // ── exception ──
    /// Raise any value as the pending exception; the body then returns the
    /// exception sentinel.
    pub throw: unsafe extern "C" fn(env: ZqRawCtx, val: ZqRawValue),

    /// Take and clear the pending exception (`undefined` when none).
    pub take_exception: unsafe extern "C" fn(env: ZqRawCtx) -> ZqRawValue,

    /// Peek at the pending exception (`undefined` when none).
    pub exception: unsafe extern "C" fn(env: ZqRawCtx) -> ZqRawValue,

    // ── global object ──
    /// `globalThis[name]` with a UTF-8 name, interned on the host.
    pub get_global_str:
        unsafe extern "C" fn(env: ZqRawCtx, name: *const u8, name_len: usize) -> ZqRawValue,

    /// `globalThis[name] = val`; 1=set, 0=not set, -1=error.
    pub set_global_str: unsafe extern "C" fn(
        env: ZqRawCtx,
        name: *const u8,
        name_len: usize,
        val: ZqRawValue,
    ) -> i32,

    // ── property access ──
    // The plain forms take a raw PropertyKey (String or Symbol); the `_str`
    // forms take a UTF-8 key the host interns.
    /// `target[key]`; exception sentinel on error.
    pub get_property:
        unsafe extern "C" fn(env: ZqRawCtx, target: ZqRawValue, key: ZqRawValue) -> ZqRawValue,

    /// `get_property` with a UTF-8 key.
    pub get_property_str: unsafe extern "C" fn(
        env: ZqRawCtx,
        target: ZqRawValue,
        key: *const u8,
        key_len: usize,
    ) -> ZqRawValue,

    /// `target[key] = val`; returns 1=set, 0=not set, -1=error.
    pub set_property: unsafe extern "C" fn(
        env: ZqRawCtx,
        target: ZqRawValue,
        key: ZqRawValue,
        val: ZqRawValue,
    ) -> i32,

    /// `set_property` with a UTF-8 key.
    pub set_property_str: unsafe extern "C" fn(
        env: ZqRawCtx,
        target: ZqRawValue,
        key: *const u8,
        key_len: usize,
        val: ZqRawValue,
    ) -> i32,

    /// `key in target`; 1=present, 0=absent, -1=error.
    pub has_property:
        unsafe extern "C" fn(env: ZqRawCtx, target: ZqRawValue, key: ZqRawValue) -> i32,

    /// `has_property` with a UTF-8 key.
    pub has_property_str: unsafe extern "C" fn(
        env: ZqRawCtx,
        target: ZqRawValue,
        key: *const u8,
        key_len: usize,
    ) -> i32,

    /// `delete target[key]`; 1=deleted, 0=not (non-configurable), -1=error.
    pub delete_property:
        unsafe extern "C" fn(env: ZqRawCtx, target: ZqRawValue, key: ZqRawValue) -> i32,

    /// `delete_property` with a UTF-8 key.
    pub delete_property_str: unsafe extern "C" fn(
        env: ZqRawCtx,
        target: ZqRawValue,
        key: *const u8,
        key_len: usize,
    ) -> i32,

    // ── property definition ──
    // Unlike `set_property`, these honour `ZQ_PROP_*` and can create accessors.
    /// Define a data property with `flags`; Returns 1=defined, -1=error.
    pub define_property: unsafe extern "C" fn(
        env: ZqRawCtx,
        target: ZqRawValue,
        key: ZqRawValue,
        val: ZqRawValue,
        flags: u32,
    ) -> i32,

    /// `define_property` with a UTF-8 key.
    pub define_property_str: unsafe extern "C" fn(
        env: ZqRawCtx,
        target: ZqRawValue,
        key: *const u8,
        key_len: usize,
        val: ZqRawValue,
        flags: u32,
    ) -> i32,

    /// Define an accessor property; `get`/`set` are functions or `undefined`.
    /// 1=defined, -1=error.
    pub define_accessor: unsafe extern "C" fn(
        env: ZqRawCtx,
        target: ZqRawValue,
        key: ZqRawValue,
        get: ZqRawValue,
        set: ZqRawValue,
        flags: u32,
    ) -> i32,

    /// `define_accessor` with a UTF-8 key.
    pub define_accessor_str: unsafe extern "C" fn(
        env: ZqRawCtx,
        target: ZqRawValue,
        key: *const u8,
        key_len: usize,
        get: ZqRawValue,
        set: ZqRawValue,
        flags: u32,
    ) -> i32,

    // ── own property introspection ──
    /// Own descriptor into `*out`; 1=present, 0=absent, -1=error.
    pub get_own_property_descriptor: unsafe extern "C" fn(
        env: ZqRawCtx,
        target: ZqRawValue,
        key: ZqRawValue,
        out: *mut ZqPropertyDescriptorS,
    ) -> i32,

    /// `get_own_property_descriptor` with a UTF-8 key.
    pub get_own_property_descriptor_str: unsafe extern "C" fn(
        env: ZqRawCtx,
        target: ZqRawValue,
        key: *const u8,
        key_len: usize,
        out: *mut ZqPropertyDescriptorS,
    ) -> i32,

    /// Own keys as a fresh Array (integer, then string, then symbols when
    /// `include_symbols != 0`); exception sentinel on error.
    pub get_own_property_names:
        unsafe extern "C" fn(env: ZqRawCtx, target: ZqRawValue, include_symbols: i32) -> ZqRawValue,

    /// `ToLength(obj.length)`; -1 on error.
    pub get_length: unsafe extern "C" fn(env: ZqRawCtx, target: ZqRawValue) -> i64,

    // ── function call ──
    /// `target(cc.this, ...cc.argv)`; exception sentinel on error.
    pub call: unsafe extern "C" fn(env: ZqRawCtx, cc: *mut ZqCallInfoS) -> ZqRawValue,

    /// `new info.target(...cc.argv)`; exception sentinel on error.
    pub construct: unsafe extern "C" fn(env: ZqRawCtx, cc: *mut ZqCallInfoS) -> ZqRawValue,

    // ── call conveniences ──
    /// `target[method](...argv)` with `target` as `this`; a missing or
    /// non-callable method is the exception sentinel.
    pub invoke: unsafe extern "C" fn(
        env: ZqRawCtx,
        target: ZqRawValue,
        method: ZqRawValue,
        argc: usize,
        argv: *mut ZqRawValue,
    ) -> ZqRawValue,

    /// `invoke` with a UTF-8 method name, interned on the host.
    pub invoke_str: unsafe extern "C" fn(
        env: ZqRawCtx,
        target: ZqRawValue,
        method: *const u8,
        method_len: usize,
        argc: usize,
        argv: *mut ZqRawValue,
    ) -> ZqRawValue,

    // ── string / binary buffer data ──
    /// UTF-8 bytes of `s` from `offset`: `buf == null` measures (returns the
    /// byte count), otherwise copies `min(buf_len, remaining)` and returns the
    /// count copied; -1 when `s` is not a string.
    pub read_string_utf8: unsafe extern "C" fn(
        env: ZqRawCtx,
        s: ZqRawValue,
        buf: *mut u8,
        buf_len: usize,
        offset: usize,
    ) -> i32,

    // ── binary buffers ──
    /// Copy `len` bytes into a new container of `kind` (`ZQ_BUF_*`). Typed
    /// arrays require `len` to be a multiple of the element size (`RangeError`).
    pub new_buf_from_bytes:
        unsafe extern "C" fn(env: ZqRawCtx, kind: i32, ptr: *const u8, len: usize) -> ZqRawValue,

    /// `ZQ_BUF_*` of `val` (`ZQ_BUF_NONE` for anything else); never throws.
    pub get_buf_type: unsafe extern "C" fn(env: ZqRawCtx, val: ZqRawValue) -> i32,

    /// Host-byte-order bytes of a buffer, measure-then-copy like
    /// `read_string_utf8`; `TypeError`/`-1` for a non-buffer. A detached view
    /// reports length 0; a SharedArrayBuffer read is a snapshot.
    pub read_buf_bytes: unsafe extern "C" fn(
        env: ZqRawCtx,
        val: ZqRawValue,
        dst: *mut u8,
        dst_len: usize,
        offset: usize,
    ) -> i64,

    // ── native class ──
    /// Register a class; returns its id (>= 0) or <0.
    pub register_class: unsafe extern "C" fn(env: ZqRawCtx, class_def: *const ZqClassDef) -> i32,

    /// Prototype of a registered class; exception sentinel when not registered.
    pub class_prototype: unsafe extern "C" fn(env: ZqRawCtx, class_id: i32) -> ZqRawValue,

    /// Install members on a registered class's prototype. Names must be new
    /// (collision is a `TypeError`), and the install is not atomic — prefer the
    /// declarative `#[zq_class(prototype_members = ..)]` when the names are
    /// known at compile time.
    pub class_install_prototype_members: unsafe extern "C" fn(
        env: ZqRawCtx,
        class_id: i32,
        members: *const ZqMemberDef,
        len: usize,
    ) -> i32,

    /// Allocate an instance of `class_def` with `payload` and the class's
    /// prototype. No JS constructor runs. Exception sentinel on error.
    pub new_instance: unsafe extern "C" fn(
        env: ZqRawCtx,
        class_def: *const ZqClassDef,
        payload: *mut c_void,
    ) -> ZqRawValue,

    /// `val instanceof` a registered native class. 1/0, or -1 on error.
    pub instanceof_class:
        unsafe extern "C" fn(env: ZqRawCtx, val: ZqRawValue, class_def: *const ZqClassDef) -> i32,

    /// Payload pointer of a host-class instance, or null.
    pub get_object_payload: unsafe extern "C" fn(obj: ZqRawValue) -> *mut c_void,

    /// Detach the payload pointer (instance keeps null): the caller owns it and
    /// the engine no longer frees or traces it.
    pub take_object_payload: unsafe extern "C" fn(obj: ZqRawValue) -> *mut c_void,

    // ── GC ──
    /// Mark `val` as reachable during a trace. 0 on success, <0 on error.
    pub gc_mark: unsafe extern "C" fn(gcx: *mut ZqGcTraceCtxS, val: ZqRawValue) -> i32,

    /// Register a thread-local trace callback. 0 on success, <0 on error.
    pub gc_set_trace_func:
        unsafe extern "C" fn(env: ZqRawCtx, cb: Option<ZqGcTraceFn>, opaque: *mut c_void) -> i32,

    // ── event loop: job queue ──
    /// Queue a job for this context's event loop. The host owns `opaque` and
    /// calls `drop_fn` exactly once when the job leaves the queue, however it
    /// leaves; `run_fn` is never called afterwards.
    ///
    /// `roots` are copied into the job and marked until it ends, so job handles
    /// need no trace of their own. The array is borrowed only for this call.
    /// 0 on success, <0 on error.
    pub add_job: unsafe extern "C" fn(
        env: ZqRawCtx,
        run_fn: ZqJobRunFn,
        drop_fn: ZqDropFn,
        opaque: *mut c_void,
        roots: *const ZqRawValue,
        roots_len: usize,
    ) -> i32,

    /// Advises the host of the earliest time this context needs to run again.
    /// `ms` is a delay from now in milliseconds; the host parks the loop until
    /// that deadline (or an earlier external wake) instead of sleeping forever.
    /// Calling it multiple times in one tick keeps the earliest deadline. A job
    /// that returns `ZqPoll::Again` without any wake source and without a hint
    /// may park indefinitely.
    pub set_poll_hint: unsafe extern "C" fn(env: ZqRawCtx, ms: u64),

    // ── event loop: wake (cross-thread) ──
    //
    // One token per `new_waker`, owned by the caller; `wake` is idempotent and
    // callable from any thread, on a parked, running or gone loop; `drop_waker`
    // exactly once — the token is not refcounted at the ABI level. The safe
    // layer shares it as `Arc<ZqWakeHandle>`, so never hand one pointer to two
    // owners.
    /// Mint a waker bound to this context's loop.
    pub new_waker: unsafe extern "C" fn(env: ZqRawCtx) -> *mut ZqWakeHandleS,

    /// Wake the parked loop; any thread, any number of times.
    pub wake: unsafe extern "C" fn(h: *mut ZqWakeHandleS),

    /// Release a waker: exactly once per `new_waker`.
    pub drop_waker: unsafe extern "C" fn(h: *mut ZqWakeHandleS),

    // ── event loop: result slot ──
    //
    // A slot exists only as the producer half of
    // [`create_promise_with_result_slot`](Self::create_promise_with_result_slot), which
    // creates it, binds it to the loop and returns one handle. The engine's job
    // owns the consumer half; there is no standalone slot constructor.
    /// New producer handle (incremented refcount).
    pub result_slot_clone: unsafe extern "C" fn(slot: *mut ZqResultSlotS) -> *mut ZqResultSlotS,

    /// Commit from any thread and wake the loop. `drop_payload` runs if the
    /// value is never consumed. Ownership transfers only on 0; on -1 the caller
    /// still owns `payload`.
    pub result_slot_commit: unsafe extern "C" fn(
        slot: *mut ZqResultSlotS,
        payload: *mut c_void,
        drop_payload: Option<ZqDropFn>,
    ) -> i32,

    /// Release one handle; the last handle without a commit wakes the loop so
    /// the job observes abandonment.
    pub result_slot_drop: unsafe extern "C" fn(slot: *mut ZqResultSlotS),

    // ── event loop: promises ──
    /// Promise settled by an engine-owned job: `poll` runs on the JS thread
    /// each tick and returns a `ZQ_JOB_*` code (a negative code rejects with the
    /// pending exception). `drop_poll_data` runs once when the job ends.
    /// Exception sentinel on error.
    pub create_promise_with_job: unsafe extern "C" fn(
        env: ZqRawCtx,
        keep_alive: i32,
        poll: ZqPromisePollFn,
        drop_poll_data: ZqDropFn,
        poll_data: *mut c_void,
        roots: *const ZqRawValue,
        roots_len: usize,
    ) -> ZqRawValue,

    /// Promise settled once by a value committed to the result slot this call
    /// creates. `convert` turns the payload into a JS value on the JS thread;
    /// `drop_convert_data` runs once when the job ends.
    ///
    /// The host binds a fresh slot to this context's loop and returns its
    /// producer handle in `*out_slot`; the engine's job holds the consumer
    /// half. The caller owns that one handle: clone it for more producers,
    /// commit once, and drop every handle. Dropping the last handle without a
    /// commit lets the job observe abandonment and reject instead of parking
    /// the loop.
    ///
    /// `out_slot` must be non-null. The host sets `*out_slot = null` on entry
    /// and leaves it null on failure (exception sentinel), having released
    /// everything, including `convert_data`.
    ///
    /// `roots` are borrowed for this call only: the host copies them and marks
    /// them for the life of the job. Exception sentinel on error.
    pub create_promise_with_result_slot: unsafe extern "C" fn(
        env: ZqRawCtx,
        keep_alive: i32,
        convert: ZqPromiseConvertFn,
        drop_convert_data: ZqDropFn,
        convert_data: *mut c_void,
        roots: *const ZqRawValue,
        roots_len: usize,
        out_slot: *mut *mut ZqResultSlotS,
    ) -> ZqRawValue,

    // ── event loop: async iterator ──
    /// Async iterator over `opaque`. `return_fn` optionally settles `return()`
    /// (see [`ZqAsyncIterReturnFn`]).
    ///
    /// The host calls `drop_fn` exactly once, possibly during GC, after the last
    /// fetch settles: release native resources only, never call back into JS.
    pub new_async_iterator: unsafe extern "C" fn(
        env: ZqRawCtx,
        fetch_fn: ZqAsyncIterFetchFn,
        trace_fn: Option<ZqGcTraceFn>,
        drop_fn: ZqDropFn,
        return_fn: Option<ZqAsyncIterReturnFn>,
        opaque: *mut c_void,
    ) -> ZqRawValue,
}
