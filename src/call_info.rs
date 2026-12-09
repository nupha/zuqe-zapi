// SPDX-License-Identifier: Apache-2.0
// SPDX-FileCopyrightText: Copyright (c) 2026 John Ray <996351336@qq.com>

use std::marker::PhantomData;

use crate::{ZqCtx, ZqError, ZqValue, ffi::ZqCallInfoS};

/// Callback arguments. `this`/`arg` handles are borrowed for the call.
#[derive(Clone, Copy)]
pub struct ZqCallInfo<'cx> {
    pub(crate) raw: *mut ZqCallInfoS,
    _marker: PhantomData<&'cx ()>,
}

impl<'cx> ZqCallInfo<'cx> {
    #[inline(always)]
    pub fn new(raw: *mut ZqCallInfoS) -> Self {
        Self {
            raw,
            _marker: PhantomData,
        }
    }

    #[inline(always)]
    pub fn len(&self) -> usize {
        unsafe { (*self.raw).argc }
    }

    #[inline(always)]
    pub fn is_empty(&self) -> bool {
        self.len() == 0
    }

    /// Registration magic, for dispatching one body to several JS names.
    #[inline(always)]
    pub fn magic(&self) -> i32 {
        unsafe { (*self.raw).magic }
    }

    /// `ZQ_CALL_FLAG_*`
    #[inline(always)]
    pub fn flags(&self) -> i32 {
        unsafe { (*self.raw).flags }
    }

    #[inline(always)]
    pub fn is_constructor(&self) -> bool {
        self.flags() & crate::ffi::ZQ_CALL_FLAG_CONSTRUCTOR != 0
    }

    #[inline(always)]
    pub fn this(&self) -> ZqValue<'cx> {
        unsafe { ZqValue::from((*self.raw).this) }
    }

    pub fn arg(&self, nth: usize) -> ZqValue<'cx> {
        if nth >= self.len() {
            ZqValue::undefined()
        } else {
            ZqValue::from(unsafe { *(*self.raw).argv.add(nth) })
        }
    }

    pub fn arg_f64(&self, ctx: ZqCtx<'cx>, nth: usize) -> Result<f64, ZqError> {
        self.arg(nth).to_f64(ctx)
    }

    pub fn arg_i32(&self, ctx: ZqCtx<'cx>, nth: usize) -> Result<i32, ZqError> {
        self.arg(nth).to_i32(ctx)
    }

    pub fn arg_bool(&self, ctx: ZqCtx<'cx>, nth: usize) -> Result<bool, ZqError> {
        self.arg(nth).to_bool(ctx)
    }

    /// Strict: on `Err` a `TypeError` is left pending (see
    /// [`ZqValue::string_read_utf8`]); use `coerce_string` to convert instead.
    pub fn arg_string(&self, ctx: ZqCtx<'cx>, nth: usize) -> Result<String, ZqError> {
        self.arg(nth).string_read_utf8(ctx)
    }

    /// Restricts the value to `allowed` (`RangeError` otherwise); `arg_name`
    /// names the parameter in the error. An optional parameter needs
    /// `"undefined"` among the allowed values.
    pub fn arg_enum(
        &self,
        ctx: ZqCtx<'cx>,
        nth: usize,
        allowed: &[&str],
        arg_name: &str,
    ) -> Result<String, ZqError> {
        let v = self.arg(nth).string_read_utf8(ctx)?;
        if allowed.contains(&v.as_str()) {
            Ok(v)
        } else {
            Err(ctx.throw_range(&format!(
                "`{arg_name}` must be one of {}; got {v:?}",
                allowed.join("|")
            )))
        }
    }

    pub fn args(&self) -> impl Iterator<Item = ZqValue<'cx>> + '_ {
        (0..self.len()).map(|i| self.arg(i))
    }
}
