// SPDX-License-Identifier: Apache-2.0
// SPDX-FileCopyrightText: Copyright (c) 2026 John Ray <996351336@qq.com>

use std::ffi::c_void;

use crate::{ZqCtx, ZqError, ZqRawCtx, ZqRawValue, ZqValue, ffi::ZqApi};

/// One poll of an async iterator.
pub enum AsyncIterResult<'a> {
    Value(ZqValue<'a>),
    Done,
    /// Not ready; retry next tick (something must wake the loop).
    Wait,
}

pub trait ZqAsyncIterable {
    fn next<'a>(&mut self, ctx: ZqCtx<'a>) -> Result<AsyncIterResult<'a>, ZqError>;

    /// JS `return(value)`. `None` gives the default `{value, done: true}`;
    /// `Some(promise)` settles `return()` with it (async cancel).
    ///
    /// The iterator is released right after this returns (or once an in-flight
    /// [`next`](Self::next) settles), so async work must not depend on it.
    fn on_return<'a>(
        &mut self,
        _ctx: ZqCtx<'a>,
        _value: ZqValue<'a>,
    ) -> Result<Option<ZqValue<'a>>, ZqError> {
        Ok(None)
    }
}

impl<'cx> ZqCtx<'cx> {
    /// The engine owns the iterator: polls `next`, forwards `return` to
    /// [`ZqAsyncIterable::on_return`], and drops it on `return()` or GC.
    pub fn new_async_iterator<T: ZqAsyncIterable>(&self, iter: T) -> Result<ZqValue<'cx>, ZqError> {
        let api = ZqApi::singleton();
        let boxed = Box::new(iter);
        let opaque = Box::into_raw(boxed) as *mut c_void;

        ZqValue::from_raw_checked(unsafe {
            (api.new_async_iterator)(
                self.raw,
                async_iter_next_trampoline::<T>,
                None,
                drop_boxed::<T>,
                Some(async_iter_return_trampoline::<T>),
                opaque,
            )
        })
    }
}

extern "C" fn async_iter_next_trampoline<T: ZqAsyncIterable>(
    raw_ctx: ZqRawCtx,
    opaque: *mut c_void,
    ret_val: *mut ZqRawValue,
) -> i32 {
    let ctx = ZqCtx::from(raw_ctx);
    let iter = unsafe { &mut *(opaque as *mut T) };

    match iter.next(ctx) {
        Ok(AsyncIterResult::Value(val)) => {
            unsafe { *ret_val = val.raw() };
            0
        }
        Ok(AsyncIterResult::Done) => 1,
        Ok(AsyncIterResult::Wait) => 2,
        Err(_) => -1,
    }
}

extern "C" fn async_iter_return_trampoline<T: ZqAsyncIterable>(
    raw_ctx: ZqRawCtx,
    opaque: *mut c_void,
    value: ZqRawValue,
    ret_promise: *mut ZqRawValue,
) -> i32 {
    let ctx = ZqCtx::from(raw_ctx);
    let iter = unsafe { &mut *(opaque as *mut T) };

    match iter.on_return(ctx, ZqValue::from(value)) {
        Ok(None) => 0,
        Ok(Some(promise)) => {
            unsafe { *ret_promise = promise.raw() };
            1
        }
        Err(_) => -1,
    }
}

extern "C" fn drop_boxed<T>(ptr: *mut c_void) {
    if !ptr.is_null() {
        unsafe { drop(Box::from_raw(ptr as *mut T)) };
    }
}
