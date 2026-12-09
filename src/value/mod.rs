// SPDX-License-Identifier: Apache-2.0
// SPDX-FileCopyrightText: Copyright (c) 2026 John Ray <996351336@qq.com>

mod buf;
mod descriptor;
mod object;

pub use {
    buf::{ZqBufKind, ZqTypedArrayElem},
    descriptor::ZqPropertyDescriptor,
};

use std::marker::PhantomData;

use crate::{
    ZqCtx, ZqError, ZqErrorType,
    ffi::{
        ZQ_CONST_VALUE_SLOT_EXCEPTION, ZQ_CONST_VALUE_SLOT_FALSE, ZQ_CONST_VALUE_SLOT_INFINITY,
        ZQ_CONST_VALUE_SLOT_MINUS_INFINITY, ZQ_CONST_VALUE_SLOT_NAN, ZQ_CONST_VALUE_SLOT_NULL,
        ZQ_CONST_VALUE_SLOT_TRUE, ZQ_CONST_VALUE_SLOT_UNDEFINED, ZQ_CONST_VALUE_SLOT_ZERO,
        ZQ_VALUE_TYPE_BIGINT, ZQ_VALUE_TYPE_BOOL, ZQ_VALUE_TYPE_EXCEPTION, ZQ_VALUE_TYPE_FUNCTION,
        ZQ_VALUE_TYPE_NULL, ZQ_VALUE_TYPE_NUMBER, ZQ_VALUE_TYPE_OBJECT, ZQ_VALUE_TYPE_STRING,
        ZQ_VALUE_TYPE_SYMBOL, ZQ_VALUE_TYPE_UNDEFINED, ZqApi, ZqRawValue,
    },
};

/// A JS value type (`typeof` style). `#[repr(i32)]`, cbindgen translates to C enum.
#[repr(i32)]
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum ZqValueType {
    Undefined = 0,
    Null = 1,
    Bool = 2,
    Number = 3,
    String = 4,
    Symbol = 5,
    Function = 6,
    Object = 7,
    BigInt = 8,
    /// The exception sentinel (`value_exception`); not a normal JS value.
    Exception = 9,
}

impl ZqValueType {
    /// Decodes a `ZQ_VALUE_TYPE_*`; `None` instead of transmuting an
    /// out-of-range `i32` (which would be UB).
    pub fn from_raw(v: i32) -> Option<Self> {
        Some(match v {
            ZQ_VALUE_TYPE_UNDEFINED => Self::Undefined,
            ZQ_VALUE_TYPE_NULL => Self::Null,
            ZQ_VALUE_TYPE_BOOL => Self::Bool,
            ZQ_VALUE_TYPE_NUMBER => Self::Number,
            ZQ_VALUE_TYPE_STRING => Self::String,
            ZQ_VALUE_TYPE_SYMBOL => Self::Symbol,
            ZQ_VALUE_TYPE_FUNCTION => Self::Function,
            ZQ_VALUE_TYPE_OBJECT => Self::Object,
            ZQ_VALUE_TYPE_BIGINT => Self::BigInt,
            ZQ_VALUE_TYPE_EXCEPTION => Self::Exception,
            _ => return None,
        })
    }

    /// `typeof` name. `Null` is `"object"` on purpose: that is `typeof null`.
    pub const fn name(self) -> &'static str {
        match self {
            Self::Undefined => "undefined",
            Self::Null => "object",
            Self::Bool => "boolean",
            Self::Number => "number",
            Self::String => "string",
            Self::Symbol => "symbol",
            Self::Function => "function",
            Self::Object => "object",
            Self::BigInt => "bigint",
            Self::Exception => "exception",
        }
    }
}

#[repr(transparent)]
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct ZqValue<'cx> {
    raw: ZqRawValue,
    _marker: PhantomData<&'cx ()>,
}

impl<'cx> From<ZqRawValue> for ZqValue<'cx> {
    #[inline(always)]
    fn from(raw: ZqRawValue) -> Self {
        debug_assert_ne!(
            raw,
            Self::exception_value(),
            "you forgot to guard Exception value"
        );

        Self {
            raw,
            _marker: PhantomData,
        }
    }
}

impl<'cx> From<ZqValue<'cx>> for ZqRawValue {
    #[inline(always)]
    fn from(value: ZqValue<'cx>) -> Self {
        value.raw
    }
}

impl<'cx> From<i32> for ZqValue<'cx> {
    #[inline]
    fn from(v: i32) -> Self {
        ZqValue::number(v as f64)
    }
}

impl<'cx> From<u32> for ZqValue<'cx> {
    #[inline]
    fn from(v: u32) -> Self {
        ZqValue::number(v as f64)
    }
}

impl<'cx> From<f64> for ZqValue<'cx> {
    #[inline]
    fn from(v: f64) -> Self {
        ZqValue::number(v)
    }
}

impl<'cx> From<bool> for ZqValue<'cx> {
    #[inline]
    fn from(v: bool) -> Self {
        ZqValue::bool(v)
    }
}

impl<'cx> ZqValue<'cx> {
    /// Create a JS string.
    pub fn new_string(ctx: ZqCtx<'cx>, s: &str) -> Result<Self, ZqError> {
        let api = ZqApi::singleton();
        Self::from_raw_checked(unsafe { (api.new_string)(ctx.raw, s.as_ptr(), s.len()) })
    }

    pub fn new_object(ctx: ZqCtx<'cx>) -> Result<Self, ZqError> {
        let api = ZqApi::singleton();
        Self::from_raw_checked(unsafe { (api.new_object)(ctx.raw) })
    }

    pub fn new_object_with_proto(ctx: ZqCtx<'cx>, proto: ZqValue<'cx>) -> Result<Self, ZqError> {
        let api = ZqApi::singleton();
        Self::from_raw_checked(unsafe { (api.new_object_with_proto)(ctx.raw, proto.raw()) })
    }

    pub fn new_array(ctx: ZqCtx<'cx>, elements: &[ZqValue<'cx>]) -> Result<Self, ZqError> {
        let api = ZqApi::singleton();
        // `ZqValue` is `repr(transparent)` over `ZqRawValue`: no copy.
        Self::from_raw_checked(unsafe {
            (api.new_array)(
                ctx.raw,
                elements.len(),
                elements.as_ptr().cast::<ZqRawValue>(),
            )
        })
    }

    pub fn new_symbol(ctx: ZqCtx<'cx>, desc: &str) -> Result<Self, ZqError> {
        let api = ZqApi::singleton();
        Self::from_raw_checked(unsafe { (api.new_symbol)(ctx.raw, desc.as_ptr(), desc.len()) })
    }

    pub fn new_bigint_i64(ctx: ZqCtx<'cx>, v: i64) -> Result<Self, ZqError> {
        let api = ZqApi::singleton();
        Self::from_raw_checked(unsafe { (api.new_bigint_i64)(ctx.raw, v) })
    }

    pub fn new_bigint_u64(ctx: ZqCtx<'cx>, v: u64) -> Result<Self, ZqError> {
        let api = ZqApi::singleton();
        Self::from_raw_checked(unsafe { (api.new_bigint_u64)(ctx.raw, v) })
    }

    /// Creates the value; it is not thrown.
    pub fn new_error(ctx: ZqCtx<'cx>, err_type: ZqErrorType, msg: &str) -> Result<Self, ZqError> {
        let api = ZqApi::singleton();
        Self::from_raw_checked(unsafe {
            (api.new_error)(ctx.raw, err_type as i32, msg.as_ptr(), msg.len())
        })
    }

    /// Native function value from a macro-generated `trampoline()`. `magic` is
    /// read back via `ZqCallInfo::magic`.
    pub fn new_function(
        ctx: ZqCtx<'cx>,
        body: crate::ffi::ZqBodyFn,
        name: &str,
        magic: i32,
    ) -> Result<Self, ZqError> {
        let api = ZqApi::singleton();
        let name_val = Self::new_string(ctx, name)?;
        Self::from_raw_checked(unsafe {
            (api.new_builtin_function)(ctx.raw, body, name_val.raw(), magic)
        })
    }
}

impl<'cx> ZqValue<'cx> {
    pub fn undefined() -> Self {
        let api = ZqApi::singleton();
        ZqValue::from(api.const_values[ZQ_CONST_VALUE_SLOT_UNDEFINED])
    }

    pub fn null() -> Self {
        let api = ZqApi::singleton();
        ZqValue::from(api.const_values[ZQ_CONST_VALUE_SLOT_NULL])
    }

    pub fn bool(b: bool) -> Self {
        let api = ZqApi::singleton();
        ZqValue::from(if b {
            api.const_values[ZQ_CONST_VALUE_SLOT_TRUE]
        } else {
            api.const_values[ZQ_CONST_VALUE_SLOT_FALSE]
        })
    }

    pub fn int32(i: i32) -> Self {
        let api = ZqApi::singleton();
        Self::from(if i == 0 {
            api.const_values[ZQ_CONST_VALUE_SLOT_ZERO]
        } else {
            unsafe { (api.new_number)(i as f64) }
        })
    }

    pub fn number(n: f64) -> Self {
        let api = ZqApi::singleton();
        let num = if n.is_nan() {
            api.const_values[ZQ_CONST_VALUE_SLOT_NAN]
        } else if n == 0.0 && n.is_sign_positive() {
            api.const_values[ZQ_CONST_VALUE_SLOT_ZERO]
        } else if n.is_infinite() {
            if n.is_sign_positive() {
                api.const_values[ZQ_CONST_VALUE_SLOT_INFINITY]
            } else {
                api.const_values[ZQ_CONST_VALUE_SLOT_MINUS_INFINITY]
            }
        } else {
            unsafe { (api.new_number)(n) }
        };

        ZqValue::from(num)
    }

    #[inline(always)]
    pub fn raw(&self) -> ZqRawValue {
        self.raw
    }

    /// Returned by trampolines to signal "this call threw".
    #[inline(always)]
    pub fn exception_value() -> ZqRawValue {
        ZqApi::singleton().const_values[ZQ_CONST_VALUE_SLOT_EXCEPTION]
    }

    /// Turns the exception sentinel into `Err`; the sentinel must never become
    /// a `ZqValue` (see the `From<ZqRawValue>` assertion).
    #[inline]
    pub(crate) fn from_raw_checked(raw: ZqRawValue) -> Result<Self, ZqError> {
        if raw == ZqApi::singleton().const_values[ZQ_CONST_VALUE_SLOT_EXCEPTION] {
            Err(ZqError)
        } else {
            Ok(Self::from(raw))
        }
    }

    pub fn kind(&self) -> ZqValueType {
        let api = ZqApi::singleton();
        let t = unsafe { (api.get_type_of)(self.raw) };
        ZqValueType::from_raw(t).unwrap_or_else(|| {
            debug_assert!(false, "host returned unknown ZqValueType discriminant {t}");
            ZqValueType::Object
        })
    }

    #[inline]
    pub fn is_undefined(&self) -> bool {
        self.raw == ZqApi::singleton().const_values[ZQ_CONST_VALUE_SLOT_UNDEFINED]
    }

    #[inline]
    pub fn is_null(&self) -> bool {
        self.raw == ZqApi::singleton().const_values[ZQ_CONST_VALUE_SLOT_NULL]
    }

    #[inline]
    pub fn is_nullish(&self) -> bool {
        let api = ZqApi::singleton();
        self.raw == api.const_values[ZQ_CONST_VALUE_SLOT_UNDEFINED]
            || self.raw == api.const_values[ZQ_CONST_VALUE_SLOT_NULL]
    }

    #[inline]
    pub fn is_bool(&self) -> bool {
        let api = ZqApi::singleton();
        self.raw == api.const_values[ZQ_CONST_VALUE_SLOT_TRUE]
            || self.raw == api.const_values[ZQ_CONST_VALUE_SLOT_FALSE]
    }

    #[inline]
    pub fn is_exception(&self) -> bool {
        self.raw == ZqApi::singleton().const_values[ZQ_CONST_VALUE_SLOT_EXCEPTION]
    }

    #[inline]
    pub fn is_nan(&self) -> bool {
        self.raw == ZqApi::singleton().const_values[ZQ_CONST_VALUE_SLOT_NAN]
    }

    pub fn to_f64(self, ctx: ZqCtx) -> Result<f64, ZqError> {
        let api = ZqApi::singleton();
        let mut ret = 0.0_f64;
        let r = unsafe { (api.to_number)(ctx.raw, self.raw, &mut ret) };
        if r == 0 { Ok(ret) } else { Err(ZqError) }
    }

    /// Numbers saturate; a BigInt that does not fit in `i64` is a `RangeError`.
    pub fn to_i64(self, ctx: ZqCtx) -> Result<i64, ZqError> {
        let api = ZqApi::singleton();
        let mut ret = 0_i64;
        let r = unsafe { (api.to_int64)(ctx.raw, self.raw, &mut ret) };
        if r == 0 { Ok(ret) } else { Err(ZqError) }
    }

    /// Wrapping `ToInt32`; `to_i32(...) as u32` is `ToUint32`.
    pub fn to_i32(self, ctx: ZqCtx) -> Result<i32, ZqError> {
        let api = ZqApi::singleton();
        let mut ret = 0_i32;
        let r = unsafe { (api.to_int32)(ctx.raw, self.raw, &mut ret) };
        if r == 0 { Ok(ret) } else { Err(ZqError) }
    }

    /// `===`; never throws.
    pub fn strict_eq(&self, other: &ZqValue<'_>) -> bool {
        let api = ZqApi::singleton();
        unsafe { (api.is_strictly_equal)(self.raw, other.raw) != 0 }
    }

    pub fn to_bool(self, ctx: ZqCtx<'cx>) -> Result<bool, ZqError> {
        let api = ZqApi::singleton();
        let r = unsafe { (api.to_boolean)(ctx.raw, self.raw) };
        if r < 0 { Err(ZqError) } else { Ok(r != 0) }
    }

    pub fn to_jsstring(self, ctx: ZqCtx) -> Result<Self, ZqError> {
        let api = ZqApi::singleton();
        Self::from_raw_checked(unsafe { (api.to_string)(ctx.raw, self.raw) })
    }

    pub fn symbol_description(&self, ctx: ZqCtx) -> Result<String, ZqError> {
        self.get_property_str(ctx, "description")?
            .string_read_utf8(ctx)
    }

    /// Strict: `self` must already be a string. On `Err` a `TypeError` is left
    /// pending — swallowing it trips the host's assertion on the next call, so
    /// take the exception or use `try_string_read_utf8`/`coerce_string`.
    pub fn string_read_utf8(&self, ctx: ZqCtx<'cx>) -> Result<String, ZqError> {
        let api = ZqApi::singleton();
        // Null buf: measure only; -1 (with an exception) when not a string.
        let len = unsafe { (api.read_string_utf8)(ctx.raw, self.raw, std::ptr::null_mut(), 0, 0) };
        if len < 0 {
            return Err(ZqError);
        }
        let len = len as usize;
        let mut buf = Vec::<u8>::with_capacity(len);
        let n = if len == 0 {
            0
        } else {
            unsafe { (api.read_string_utf8)(ctx.raw, self.raw, buf.as_mut_ptr(), len, 0) }
        };
        if n < 0 {
            return Err(ZqError);
        }
        // Clamp so a host breach cannot make `set_len` expose uninitialised
        // memory (UB).
        let n = usize::try_from(n).map_or(0, |n| n.min(len));

        // SAFETY: `read_string_utf8` wrote exactly `n` bytes (n <= len), so
        // exposing the first `n` bytes never reads uninitialised memory.
        unsafe { buf.set_len(n) };

        // The engine already replaces invalid sequences with U+FFFD.
        Ok(String::from_utf8(buf)
            .unwrap_or_else(|e| String::from_utf8_lossy(e.as_bytes()).into_owned()))
    }

    /// Non-throwing version of [`string_read_utf8`](Self::string_read_utf8)
    pub fn try_string_read_utf8(&self, ctx: ZqCtx<'cx>) -> Option<String> {
        match self.string_read_utf8(ctx) {
            Ok(s) => Some(s),
            Err(_) => {
                let _ = ctx.take_exception();
                None
            }
        }
    }

    /// `ToString` first, then read: unlike [`string_read_utf8`](Self::string_read_utf8)
    /// the success path never leaves an exception pending. Only `ToString`
    /// itself can fail (e.g. a `Symbol`).
    pub fn coerce_string(&self, ctx: ZqCtx<'cx>) -> Result<String, ZqError> {
        self.to_jsstring(ctx).and_then(|s| s.string_read_utf8(ctx))
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn value_type_decodes_every_discriminant_and_rejects_unknown() {
        for t in [
            ZqValueType::Undefined,
            ZqValueType::Null,
            ZqValueType::Bool,
            ZqValueType::Number,
            ZqValueType::String,
            ZqValueType::Symbol,
            ZqValueType::Function,
            ZqValueType::Object,
            ZqValueType::BigInt,
            ZqValueType::Exception,
        ] {
            assert_eq!(ZqValueType::from_raw(t as i32), Some(t));
        }
        assert_eq!(ZqValueType::from_raw(-1), None);
        assert_eq!(ZqValueType::from_raw(10), None);
    }
}
