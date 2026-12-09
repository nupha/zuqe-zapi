// SPDX-License-Identifier: Apache-2.0
// SPDX-FileCopyrightText: Copyright (c) 2026 John Ray <996351336@qq.com>

//! Internal types used by `zapi-macros`. Not part of the public API.

use std::{
    ffi::{CStr, c_char, c_void},
    sync::atomic::{AtomicPtr, Ordering},
};

pub use crate::{
    ctx::ZqCtx,
    error::ZqError,
    ffi::{
        ZQ_VERSION_PACKED, ZqApi, ZqCallInfoS, ZqClassDef, ZqFieldDef, ZqFieldValueFn,
        ZqModuleInfo, ZqRawCtx, ZqRawValue,
    },
    value::ZqValue,
};

/// A body-function pointer: returns the result, or the exception sentinel.
pub type ZqCallbackFn = unsafe extern "C" fn(env: ZqRawCtx, cc: *mut ZqCallInfoS) -> ZqRawValue;

/// Payload pointer of a `#[zq_class]` instance, or null.
///
/// # Safety
/// Not validated against a class: the caller must guarantee `val` is an
/// instance of the class the pointer is cast to.
pub unsafe fn get_object_payload_ptr(val: ZqValue<'_>) -> *mut c_void {
    let api = ZqApi::singleton();
    unsafe { (api.get_object_payload)(val.raw()) }
}

/// Detaches the payload (the instance keeps null). The caller owns the pointer
/// and must drop it exactly once; the engine no longer frees or traces it.
///
/// # Safety
/// Same class guarantee as [`get_object_payload_ptr`].
pub unsafe fn take_object_payload_ptr(val: ZqValue<'_>) -> *mut c_void {
    let api = ZqApi::singleton();
    unsafe { (api.take_object_payload)(val.raw()) }
}

/// First-wins: a second, different table means two hosts or a re-registered
/// module (debug-asserted, ignored in release). The generated entry point
/// checks `api_size` before calling this, so a wrong layout never arrives.
pub fn zapi_init(api: *const ZqApi) {
    debug_assert!(!api.is_null(), "zapi_init: null ZqApi table");

    let api_ptr = api as *mut ZqApi;
    match crate::ZAPI_SINGLETON.compare_exchange(
        std::ptr::null_mut(),
        api_ptr,
        Ordering::Release,
        Ordering::Relaxed,
    ) {
        Ok(_) => {}
        Err(existing) => {
            debug_assert_eq!(
                existing, api_ptr,
                "zapi_init called twice with different api pointers"
            );
        }
    }
}

/// Host-owned, leaked NUL-terminated dylib path; atomic because registration and
/// later calls can run on different threads. Each dylib has its own copy.
static MODULE_PATH: AtomicPtr<c_char> = AtomicPtr::new(std::ptr::null_mut());

pub fn path_init(ptr: *const c_char) {
    MODULE_PATH.store(ptr as *mut c_char, Ordering::Release);
}

/// The dylib path the host passed at registration.
pub fn module_path() -> Option<&'static str> {
    let ptr = MODULE_PATH.load(Ordering::Acquire);
    if ptr.is_null() {
        return None;
    }
    unsafe { CStr::from_ptr(ptr) }.to_str().ok()
}

// ── payload borrow guard ────────────────────────────────────────────────────
// Debug-only: turns a GC trace during a `with_payload*` borrow into a loud
// abort instead of aliasing UB / an untraced handle.

#[cfg(debug_assertions)]
thread_local! {
    static BORROWED_PAYLOADS: std::cell::RefCell<Vec<*mut c_void>> = const { std::cell::RefCell::new(Vec::new()) };
}

#[cfg(debug_assertions)]
#[inline]
pub fn borrow_enter(ptr: *mut c_void) {
    debug_assert!(!ptr.is_null(), "borrow_enter: null payload pointer");
    BORROWED_PAYLOADS.with(|t| t.borrow_mut().push(ptr));
}

#[cfg(debug_assertions)]
#[inline]
pub fn borrow_leave(ptr: *mut c_void) {
    BORROWED_PAYLOADS.with(|t| {
        let mut v = t.borrow_mut();
        if let Some(pos) = v.iter().rposition(|&p| p == ptr) {
            v.remove(pos);
        } else {
            debug_assert!(false, "borrow_leave: payload pointer not borrowed");
        }
    });
}

#[cfg(debug_assertions)]
#[inline]
pub fn is_borrowed(ptr: *mut c_void) -> bool {
    if ptr.is_null() {
        return false;
    }
    BORROWED_PAYLOADS.with(|t| t.borrow().contains(&ptr))
}

#[cfg(debug_assertions)]
pub struct BorrowGuard(*mut c_void);

#[cfg(debug_assertions)]
impl BorrowGuard {
    #[inline]
    pub fn new(ptr: *mut c_void) -> Self {
        borrow_enter(ptr);
        Self(ptr)
    }
}

#[cfg(debug_assertions)]
impl Drop for BorrowGuard {
    #[inline]
    fn drop(&mut self) {
        borrow_leave(self.0);
    }
}
