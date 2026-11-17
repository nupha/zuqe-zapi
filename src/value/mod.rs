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
    /// Decode a raw `ZQ_VALUE_TYPE_*` discriminant; `None` for an unknown value.
    ///
    /// The host is contracted to return one of the constants. This replaces a
    /// `transmute`, which would be undefined behaviour on an out-of-range `i32`.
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

    /// The JS `typeof` name ("undefined", "boolean", ... "object").
    ///
    /// `Null` yields `"object"` on purpose: it mirrors `typeof null`, which the
    /// spec and every engine report as `"object"`. This is `typeof` semantics,
    /// not `Type(x)`.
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

// Primitive values convert without a context: only the value is needed.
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
    // ── value constructors (need a context) ──

    /// Create a String value.
    pub fn new_string(ctx: ZqCtx<'cx>, s: &str) -> Result<Self, ZqError> {
        let api = ZqApi::singleton();
        Self::from_raw_checked(unsafe { (api.new_string)(ctx.raw, s.as_ptr(), s.len()) })
    }

    /// Create a plain object with `%Object.prototype%`.
    pub fn new_object(ctx: ZqCtx<'cx>) -> Result<Self, ZqError> {
        let api = ZqApi::singleton();
        Self::from_raw_checked(unsafe { (api.new_object)(ctx.raw) })
    }

    /// Create a plain object with prototype `proto` (null prototype when
    /// `proto` is `null`/`undefined`).
    pub fn new_object_with_proto(ctx: ZqCtx<'cx>, proto: ZqValue<'cx>) -> Result<Self, ZqError> {
        let api = ZqApi::singleton();
        Self::from_raw_checked(unsafe { (api.new_object_with_proto)(ctx.raw, proto.raw()) })
    }

    /// Create an Array from `elements`.
    pub fn new_array(ctx: ZqCtx<'cx>, elements: &[ZqValue<'cx>]) -> Result<Self, ZqError> {
        let api = ZqApi::singleton();
        // `ZqValue` is `repr(transparent)` over `ZqRawValue`, so the slice can
        // be reinterpreted without copying.
        Self::from_raw_checked(unsafe {
            (api.new_array)(
                ctx.raw,
                elements.len(),
                elements.as_ptr().cast::<ZqRawValue>(),
            )
        })
    }

    /// Create a Symbol with description `desc`.
    pub fn new_symbol(ctx: ZqCtx<'cx>, desc: &str) -> Result<Self, ZqError> {
        let api = ZqApi::singleton();
        Self::from_raw_checked(unsafe { (api.new_symbol)(ctx.raw, desc.as_ptr(), desc.len()) })
    }

    /// Create a BigInt from an `i64`.
    pub fn new_bigint_i64(ctx: ZqCtx<'cx>, v: i64) -> Result<Self, ZqError> {
        let api = ZqApi::singleton();
        Self::from_raw_checked(unsafe { (api.new_bigint_i64)(ctx.raw, v) })
    }

    /// Create a BigInt from a `u64`.
    pub fn new_bigint_u64(ctx: ZqCtx<'cx>, v: u64) -> Result<Self, ZqError> {
        let api = ZqApi::singleton();
        Self::from_raw_checked(unsafe { (api.new_bigint_u64)(ctx.raw, v) })
    }

    /// Create (but do not throw) an `Error` value of `err_type`.
    pub fn new_error(ctx: ZqCtx<'cx>, err_type: ZqErrorType, msg: &str) -> Result<Self, ZqError> {
        let api = ZqApi::singleton();
        Self::from_raw_checked(unsafe {
            (api.new_error)(ctx.raw, err_type as i32, msg.as_ptr(), msg.len())
        })
    }

    /// Create a callable backed by a native body function.
    ///
    /// `body` is a raw zapi body (`unsafe extern "C" fn(env, cc) -> raw`); the
    /// `#[zq_function]` / `#[zq_class]` macros expose one via `trampoline()`.
    /// Use this to install a named native function as a property value (e.g. a
    /// method on an event object) — for a module export, list the item in
    /// `#[zq_module(exports = [...])]` instead.
    ///
    /// `magic` is readable in the body via `ZqCallInfo::magic`.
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
            // Integers and non-integers alike go through `new_number`; the
            // engine picks the internal representation. (A separate
            // int-valued branch would have an identical body, hence no split.)
            unsafe { (api.new_number)(n) }
        };

        ZqValue::from(num)
    }

    #[inline(always)]
    pub fn raw(&self) -> ZqRawValue {
        self.raw
    }

    /// The engine's exception sentinel handle (`const_values[SLOT_EXCEPTION]`).
    /// Trampolines return it to signal "this call threw".
    #[inline(always)]
    pub fn exception_value() -> ZqRawValue {
        ZqApi::singleton().const_values[ZQ_CONST_VALUE_SLOT_EXCEPTION]
    }

    /// Wrap a raw engine result, turning the exception sentinel into `Err`.
    ///
    /// The one spelling of the "call an FFI entry, then compare against the
    /// exception sentinel" shape that every value-returning wrapper needs. The
    /// sentinel must never become a `ZqValue` (see the `From<ZqRawValue>`
    /// assertion), so callers go through here rather than `ZqValue::from`.
    #[inline]
    pub(crate) fn from_raw_checked(raw: ZqRawValue) -> Result<Self, ZqError> {
        if raw == ZqApi::singleton().const_values[ZQ_CONST_VALUE_SLOT_EXCEPTION] {
            Err(ZqError)
        } else {
            Ok(Self::from(raw))
        }
    }

    /// The kind of JS value.
    pub fn kind(&self) -> ZqValueType {
        let api = ZqApi::singleton();
        let t = unsafe { (api.get_type_of)(self.raw) };
        ZqValueType::from_raw(t).unwrap_or_else(|| {
            // The host is contracted to return a `ZQ_VALUE_TYPE_*` value. A
            // stray one must not become UB (a `transmute` of an out-of-range
            // `i32` would), so fall back and flag the breach.
            debug_assert!(false, "host returned unknown ZqValueType discriminant {t}");
            ZqValueType::Object
        })
    }

    /// true if the value is JS `undefined`.
    #[inline]
    pub fn is_undefined(&self) -> bool {
        self.raw == ZqApi::singleton().const_values[ZQ_CONST_VALUE_SLOT_UNDEFINED]
    }

    /// true if the value is JS `null`.
    #[inline]
    pub fn is_null(&self) -> bool {
        self.raw == ZqApi::singleton().const_values[ZQ_CONST_VALUE_SLOT_NULL]
    }

    /// true if the value is `undefined` or `null`.
    #[inline]
    pub fn is_nullish(&self) -> bool {
        let api = ZqApi::singleton();
        self.raw == api.const_values[ZQ_CONST_VALUE_SLOT_UNDEFINED]
            || self.raw == api.const_values[ZQ_CONST_VALUE_SLOT_NULL]
    }

    /// true if the value is the boolean `true` or `false`.
    #[inline]
    pub fn is_bool(&self) -> bool {
        let api = ZqApi::singleton();
        self.raw == api.const_values[ZQ_CONST_VALUE_SLOT_TRUE]
            || self.raw == api.const_values[ZQ_CONST_VALUE_SLOT_FALSE]
    }

    /// true if the value is the exception sentinel (`const_values[SLOT_EXCEPTION]`).
    #[inline]
    pub fn is_exception(&self) -> bool {
        self.raw == ZqApi::singleton().const_values[ZQ_CONST_VALUE_SLOT_EXCEPTION]
    }

    /// true if the value is the canonical `NaN`.
    #[inline]
    pub fn is_nan(&self) -> bool {
        self.raw == ZqApi::singleton().const_values[ZQ_CONST_VALUE_SLOT_NAN]
    }

    /// Coerce to number (f64)
    pub fn to_f64(self, ctx: ZqCtx) -> Result<f64, ZqError> {
        let api = ZqApi::singleton();
        let mut ret = 0.0_f64;
        let r = unsafe { (api.to_number)(ctx.raw, self.raw, &mut ret) };
        if r == 0 { Ok(ret) } else { Err(ZqError) }
    }

    /// Coerce to number (i64).
    ///
    /// Numbers saturate. A BigInt is converted exactly; it errors (with a
    /// `RangeError`) when it does not fit in `i64`.
    pub fn to_i64(self, ctx: ZqCtx) -> Result<i64, ZqError> {
        let api = ZqApi::singleton();
        let mut ret = 0_i64;
        let r = unsafe { (api.to_int64)(ctx.raw, self.raw, &mut ret) };
        if r == 0 { Ok(ret) } else { Err(ZqError) }
    }

    /// Coerce to an ECMAScript `ToInt32` (wrapping modulo 2^32).
    ///
    /// For `ToUint32`, use `to_i32(...) as u32`.
    pub fn to_i32(self, ctx: ZqCtx) -> Result<i32, ZqError> {
        let api = ZqApi::singleton();
        let mut ret = 0_i32;
        let r = unsafe { (api.to_int32)(ctx.raw, self.raw, &mut ret) };
        if r == 0 { Ok(ret) } else { Err(ZqError) }
    }

    /// Strict equality (`===`). Never throws.
    pub fn strict_eq(&self, other: &ZqValue<'_>) -> bool {
        let api = ZqApi::singleton();
        unsafe { (api.is_strictly_equal)(self.raw, other.raw) != 0 }
    }

    /// Coerce to bool
    pub fn to_bool(self, ctx: ZqCtx<'cx>) -> Result<bool, ZqError> {
        let api = ZqApi::singleton();
        let r = unsafe { (api.to_boolean)(ctx.raw, self.raw) };
        if r < 0 { Err(ZqError) } else { Ok(r != 0) }
    }

    /// Coerce to a JS string value.
    pub fn to_jsstring(self, ctx: ZqCtx) -> Result<Self, ZqError> {
        let api = ZqApi::singleton();
        Self::from_raw_checked(unsafe { (api.to_string)(ctx.raw, self.raw) })
    }

    /// Get Symbol's description and encode to utf8
    pub fn symbol_description(&self, ctx: ZqCtx) -> Result<String, ZqError> {
        // Symbol.prototype.description getter (ECMA-262 §20.4.3.2).
        self.get_property_str(ctx, "description")?
            .string_read_utf8(ctx)
    }

    /// Strictly read this value's string content as UTF-8 into a Rust `String`.
    ///
    /// **Strict read, not a conversion.** `self` must *already be* a JS string;
    /// every other value (number, boolean, object, `undefined`, ...) is a type
    /// error — see the exception contract below.
    ///
    /// ## Error / side-effect contract (important)
    ///
    /// On `Err`, the host has already **raised a `TypeError` and left it
    /// pending** in this context. This method does *not* clear it. If the caller
    /// swallows the error (e.g. `if let Ok(s) = v.string_read_utf8(cx)` or
    /// `.unwrap_or_default()`), that pending exception stays set, and the next
    /// native call that returns `Ok` will trip the host's
    /// “call returned Ok but left an exception set” assertion.
    ///
    /// So a caller that intentionally tolerates a non-string must either
    /// [`take_exception`](ZqCtx::take_exception) itself, or use
    /// [`try_string_read_utf8`](Self::try_string_read_utf8) (clears it) /
    /// [`coerce_string`](Self::coerce_string) (converts first).
    ///
    /// Use this when the value is *known* to be a string and a mismatch should
    /// surface as a thrown error. To coerce or to probe, prefer the helpers
    /// above.
    ///
    /// Implementation note: uses the engine's measure-then-copy
    /// `read_string_utf8`; no buffer ownership crosses the ABI, so it is safe
    /// regardless of the host's global allocator (e.g. mimalloc in `aike`).
    pub fn string_read_utf8(&self, ctx: ZqCtx<'cx>) -> Result<String, ZqError> {
        let api = ZqApi::singleton();
        // A null buf is measure mode: returns the byte count, or -1 if `self`
        // is not a string (and sets an exception).
        let len = unsafe { (api.read_string_utf8)(ctx.raw, self.raw, std::ptr::null_mut(), 0, 0) };
        if len < 0 {
            return Err(ZqError);
        }
        let len = len as usize;
        // Uninitialised capacity: the engine fills the whole buffer below, so
        // there is no need to zero it first as `vec![0u8; len]` would.
        let mut buf = Vec::<u8>::with_capacity(len);
        let n = if len == 0 {
            0
        } else {
            unsafe { (api.read_string_utf8)(ctx.raw, self.raw, buf.as_mut_ptr(), len, 0) }
        };
        if n < 0 {
            return Err(ZqError);
        }
        // The host contract is `n == len`; clamp anyway so a host breach can
        // never make `set_len` expose uninitialised memory (UB).
        let n = usize::try_from(n).map_or(0, |n| n.min(len));

        // SAFETY: `read_string_utf8` wrote exactly `n` bytes (n <= len), so
        // exposing the first `n` bytes never reads uninitialised memory.
        unsafe { buf.set_len(n) };

        // The engine already replaces invalid sequences with U+FFFD (allow_invalid
        // = false), so `buf` is valid UTF-8; move it into the String (no realloc)
        // and only fall back to a lossy copy in the defensive error case.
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

    /// Coerce `self` value to a Rust `String` using JS `ToString` semantics, then
    /// read it out.
    ///
    /// This is a **conversion**, not a strict read: numbers, booleans, `null`
    /// and objects are stringified the way `String(x)` would
    /// (`42` → `"42"`, `null` → `"null"`, `{a:1}` → `"[object Object]"`). Use it
    /// to parse call arguments, mirroring the engine's `to_string`.
    ///
    /// Contrast with [`string_read_utf8`](Self::string_read_utf8), which is strict
    /// and **leaves a pending `TypeError`** on a non-string. Here the value is
    /// converted to a real string *first*, so on the success path there is never
    /// a pending exception. (`Err` only remains possible when `ToString` itself
    /// throws — e.g. a `Symbol` — and the usual `?` propagation applies.)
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
