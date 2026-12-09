// SPDX-License-Identifier: Apache-2.0
// SPDX-FileCopyrightText: Copyright (c) 2026 John Ray <996351336@qq.com>

use crate::{
    ZqCtx, ZqError,
    class::Class,
    ffi::{ZqApi, ZqPropertyDescriptorS, ZqRawValue},
};

use super::{ZqPropertyDescriptor, ZqValue, ZqValueType};

/// Drops the exception a failed get left pending; a caller that treats the
/// failure as "absent" must clear it, or the host's end-of-tick assertion fires.
fn clear_on_err<T>(cx: ZqCtx<'_>, r: Result<Option<T>, ZqError>) -> Option<T> {
    match r {
        Ok(v) => v,
        Err(_) => {
            let _ = cx.take_exception();
            None
        }
    }
}

impl<'cx> ZqValue<'cx> {
    /// Works for objects, arrays, typed arrays, ...
    pub fn get_property(
        &self,
        ctx: ZqCtx<'cx>,
        key: impl Into<ZqValue<'cx>>,
    ) -> Result<ZqValue<'cx>, ZqError> {
        let api = ZqApi::singleton();
        let key = key.into();
        ZqValue::from_raw_checked(unsafe { (api.get_property)(ctx.raw, self.raw, key.raw()) })
    }

    /// UTF-8 key, interned on the host: no intermediate JS string.
    pub fn get_property_str(&self, ctx: ZqCtx<'cx>, key: &str) -> Result<ZqValue<'cx>, ZqError> {
        let api = ZqApi::singleton();
        ZqValue::from_raw_checked(unsafe {
            (api.get_property_str)(ctx.raw, self.raw, key.as_ptr(), key.len())
        })
    }

    pub fn set_property(
        &self,
        ctx: ZqCtx<'cx>,
        key: impl Into<ZqValue<'cx>>,
        val: impl Into<ZqValue<'cx>>,
    ) -> Result<bool, ZqError> {
        let api = ZqApi::singleton();
        let key = key.into();
        let val = val.into();
        let r = unsafe { (api.set_property)(ctx.raw, self.raw, key.raw(), val.raw()) };
        if r < 0 { Err(ZqError) } else { Ok(r != 0) }
    }

    pub fn set_property_str(
        &self,
        ctx: ZqCtx<'cx>,
        key: &str,
        val: impl Into<ZqValue<'cx>>,
    ) -> Result<bool, ZqError> {
        let api = ZqApi::singleton();
        let val = val.into();
        let r = unsafe {
            (api.set_property_str)(ctx.raw, self.raw, key.as_ptr(), key.len(), val.raw())
        };
        if r < 0 { Err(ZqError) } else { Ok(r != 0) }
    }

    pub fn has_property(
        &self,
        ctx: ZqCtx<'cx>,
        key: impl Into<ZqValue<'cx>>,
    ) -> Result<bool, ZqError> {
        let api = ZqApi::singleton();
        let key = key.into();
        let r = unsafe { (api.has_property)(ctx.raw, self.raw, key.raw()) };
        if r < 0 { Err(ZqError) } else { Ok(r != 0) }
    }

    pub fn has_property_str(&self, ctx: ZqCtx<'cx>, key: &str) -> Result<bool, ZqError> {
        let api = ZqApi::singleton();
        let r = unsafe { (api.has_property_str)(ctx.raw, self.raw, key.as_ptr(), key.len()) };
        if r < 0 { Err(ZqError) } else { Ok(r != 0) }
    }

    /// False when the property is non-configurable.
    pub fn del_property(
        &self,
        ctx: ZqCtx<'cx>,
        key: impl Into<ZqValue<'cx>>,
    ) -> Result<bool, ZqError> {
        let api = ZqApi::singleton();
        let key = key.into();
        let r = unsafe { (api.delete_property)(ctx.raw, self.raw, key.raw()) };
        if r < 0 { Err(ZqError) } else { Ok(r != 0) }
    }

    pub fn del_property_str(&self, ctx: ZqCtx<'cx>, key: &str) -> Result<bool, ZqError> {
        let api = ZqApi::singleton();
        let r = unsafe { (api.delete_property_str)(ctx.raw, self.raw, key.as_ptr(), key.len()) };
        if r < 0 { Err(ZqError) } else { Ok(r != 0) }
    }

    // ── property definition ──

    /// Data property with `ZQ_PROP_*` attributes.
    pub fn define_property(
        &self,
        ctx: ZqCtx<'cx>,
        key: impl Into<ZqValue<'cx>>,
        val: impl Into<ZqValue<'cx>>,
        flags: u32,
    ) -> Result<(), ZqError> {
        let api = ZqApi::singleton();
        let key = key.into();
        let val = val.into();
        let r = unsafe { (api.define_property)(ctx.raw, self.raw, key.raw(), val.raw(), flags) };
        if r < 0 { Err(ZqError) } else { Ok(()) }
    }

    pub fn define_property_str(
        &self,
        ctx: ZqCtx<'cx>,
        key: &str,
        val: impl Into<ZqValue<'cx>>,
        flags: u32,
    ) -> Result<(), ZqError> {
        let api = ZqApi::singleton();
        let val = val.into();
        let r = unsafe {
            (api.define_property_str)(ctx.raw, self.raw, key.as_ptr(), key.len(), val.raw(), flags)
        };
        if r < 0 { Err(ZqError) } else { Ok(()) }
    }

    /// Pass `ZqValue::undefined()` for an absent getter/setter.
    pub fn define_accessor(
        &self,
        ctx: ZqCtx<'cx>,
        key: impl Into<ZqValue<'cx>>,
        get: impl Into<ZqValue<'cx>>,
        set: impl Into<ZqValue<'cx>>,
        flags: u32,
    ) -> Result<(), ZqError> {
        let api = ZqApi::singleton();
        let key = key.into();
        let get = get.into();
        let set = set.into();
        let r = unsafe {
            (api.define_accessor)(ctx.raw, self.raw, key.raw(), get.raw(), set.raw(), flags)
        };
        if r < 0 { Err(ZqError) } else { Ok(()) }
    }

    pub fn define_accessor_str(
        &self,
        ctx: ZqCtx<'cx>,
        key: &str,
        get: impl Into<ZqValue<'cx>>,
        set: impl Into<ZqValue<'cx>>,
        flags: u32,
    ) -> Result<(), ZqError> {
        let api = ZqApi::singleton();
        let get = get.into();
        let set = set.into();
        let r = unsafe {
            (api.define_accessor_str)(
                ctx.raw,
                self.raw,
                key.as_ptr(),
                key.len(),
                get.raw(),
                set.raw(),
                flags,
            )
        };
        if r < 0 { Err(ZqError) } else { Ok(()) }
    }

    // ── type predicates ──

    /// Honours Proxy.
    pub fn is_array(&self, ctx: ZqCtx<'cx>) -> Result<bool, ZqError> {
        let api = ZqApi::singleton();
        let r = unsafe { (api.is_array)(ctx.raw, self.raw) };
        if r < 0 { Err(ZqError) } else { Ok(r != 0) }
    }

    pub fn is_callable(&self) -> bool {
        let api = ZqApi::singleton();
        unsafe { (api.is_callable)(self.raw) != 0 }
    }

    /// Whether `self` has `[[Construct]]`.
    pub fn is_constructor(&self) -> bool {
        let api = ZqApi::singleton();
        unsafe { (api.is_constructor)(self.raw) != 0 }
    }

    /// Honours `Symbol.hasInstance`.
    pub fn is_instance_of(
        &self,
        ctx: ZqCtx<'cx>,
        target: impl Into<ZqValue<'cx>>,
    ) -> Result<bool, ZqError> {
        let api = ZqApi::singleton();
        let target = target.into();
        let r = unsafe { (api.instanceof)(ctx.raw, self.raw, target.raw()) };
        if r < 0 { Err(ZqError) } else { Ok(r != 0) }
    }

    /// Same, against a native class.
    pub fn is_instance_of_class<T>(
        &self,
        ctx: ZqCtx<'cx>,
        class: &Class<'_, T>,
    ) -> Result<bool, ZqError> {
        let api = ZqApi::singleton();
        let r = unsafe { (api.instanceof_class)(ctx.raw, self.raw, class.def()) };
        if r < 0 { Err(ZqError) } else { Ok(r != 0) }
    }

    // ── own property introspection ──

    pub fn own_property_descriptor(
        &self,
        ctx: ZqCtx<'cx>,
        key: impl Into<ZqValue<'cx>>,
    ) -> Result<Option<ZqPropertyDescriptor<'cx>>, ZqError> {
        let api = ZqApi::singleton();
        let key = key.into();
        let mut d = ZqPropertyDescriptorS {
            kind: 0,
            flags: 0,
            value: 0,
            get: 0,
            set: 0,
        };
        let r = unsafe { (api.get_own_property_descriptor)(ctx.raw, self.raw, key.raw(), &mut d) };
        if r < 0 {
            Err(ZqError)
        } else if r == 0 {
            Ok(None)
        } else {
            Ok(Some(ZqPropertyDescriptor::from_raw(&d)))
        }
    }

    pub fn own_property_descriptor_str(
        &self,
        ctx: ZqCtx<'cx>,
        key: &str,
    ) -> Result<Option<ZqPropertyDescriptor<'cx>>, ZqError> {
        let api = ZqApi::singleton();
        let mut d = ZqPropertyDescriptorS {
            kind: 0,
            flags: 0,
            value: 0,
            get: 0,
            set: 0,
        };
        let r = unsafe {
            (api.get_own_property_descriptor_str)(
                ctx.raw,
                self.raw,
                key.as_ptr(),
                key.len(),
                &mut d,
            )
        };
        if r < 0 {
            Err(ZqError)
        } else if r == 0 {
            Ok(None)
        } else {
            Ok(Some(ZqPropertyDescriptor::from_raw(&d)))
        }
    }

    /// Fresh JS Array; `include_symbols` appends symbol keys.
    pub fn own_property_names(
        &self,
        ctx: ZqCtx<'cx>,
        include_symbols: bool,
    ) -> Result<ZqValue<'cx>, ZqError> {
        let api = ZqApi::singleton();
        ZqValue::from_raw_checked(unsafe {
            (api.get_own_property_names)(ctx.raw, self.raw, include_symbols as i32)
        })
    }

    /// `Object.entries`: own enumerable string keys (no symbols), in order.
    /// A throwing getter propagates.
    pub fn own_property_entries(
        &self,
        ctx: ZqCtx<'cx>,
    ) -> Result<Vec<(String, ZqValue<'cx>)>, ZqError> {
        let names = self.own_property_names(ctx, false)?;
        let length = names.length(ctx)?;
        let mut entries = Vec::with_capacity(length);
        for index in 0..length {
            let key = names.get_index(ctx, index as u32)?;
            let text = key.string_read_utf8(ctx)?;
            let value = self.get_property_str(ctx, &text)?;
            entries.push((text, value));
        }
        Ok(entries)
    }

    /// Array-like `length`; -1 from the host becomes `Err`.
    pub fn length(&self, ctx: ZqCtx<'cx>) -> Result<usize, ZqError> {
        let api = ZqApi::singleton();
        let len = unsafe { (api.get_length)(ctx.raw, self.raw) };
        if len < 0 {
            Err(ZqError)
        } else {
            Ok(len as usize)
        }
    }

    /// `val(this, args...)`.
    pub fn call(
        &self,
        ctx: ZqCtx<'cx>,
        this: impl Into<ZqValue<'cx>>,
        args: &[ZqValue<'cx>],
    ) -> Result<ZqValue<'cx>, ZqError> {
        ctx.call_function(*self, this, args)
    }

    pub fn call_constructor(
        &self,
        ctx: ZqCtx<'cx>,
        args: &[ZqValue<'cx>],
    ) -> Result<ZqValue<'cx>, ZqError> {
        ctx.call_constructor(*self, args)
    }

    /// `self[method](...args)` with `self` as `this`.
    pub fn invoke(
        &self,
        ctx: ZqCtx<'cx>,
        method: impl Into<ZqValue<'cx>>,
        args: &[ZqValue],
    ) -> Result<ZqValue<'cx>, ZqError> {
        let api = ZqApi::singleton();
        let method = method.into();
        let mut argv: Vec<ZqRawValue> = args.iter().map(|v| v.raw()).collect();
        ZqValue::from_raw_checked(unsafe {
            (api.invoke)(
                ctx.raw,
                self.raw,
                method.raw(),
                argv.len(),
                argv.as_mut_ptr(),
            )
        })
    }

    pub fn invoke_str(
        &self,
        ctx: ZqCtx<'cx>,
        method: &str,
        args: &[ZqValue],
    ) -> Result<ZqValue<'cx>, ZqError> {
        let api = ZqApi::singleton();
        let mut argv: Vec<ZqRawValue> = args.iter().map(|v| v.raw()).collect();
        ZqValue::from_raw_checked(unsafe {
            (api.invoke_str)(
                ctx.raw,
                self.raw,
                method.as_ptr(),
                method.len(),
                argv.len(),
                argv.as_mut_ptr(),
            )
        })
    }

    /// `self.push(val)`.
    pub fn push(&self, ctx: ZqCtx<'cx>, val: impl Into<ZqValue<'cx>>) -> Result<usize, ZqError> {
        let r = self.invoke_str(ctx, "push", &[val.into()])?;
        r.to_i64(ctx).map(|n| n as usize)
    }

    // ── convenience sugar ──

    pub fn get_index(&self, ctx: ZqCtx<'cx>, idx: u32) -> Result<ZqValue<'cx>, ZqError> {
        self.get_property(ctx, idx)
    }

    pub fn set_index(
        &self,
        ctx: ZqCtx<'cx>,
        idx: u32,
        val: impl Into<ZqValue<'cx>>,
    ) -> Result<bool, ZqError> {
        self.set_property(ctx, idx, val)
    }

    /// `None` when absent or nullish.
    pub fn get_string(
        &self,
        ctx: ZqCtx<'cx>,
        key: impl Into<ZqValue<'cx>>,
    ) -> Result<Option<String>, ZqError> {
        let v = self.get_property(ctx, key)?;
        if v.is_nullish() {
            Ok(None)
        } else {
            v.string_read_utf8(ctx).map(Some)
        }
    }

    pub fn get_string_str(&self, ctx: ZqCtx<'cx>, key: &str) -> Result<Option<String>, ZqError> {
        let v = self.get_property_str(ctx, key)?;
        if v.is_nullish() {
            Ok(None)
        } else {
            v.string_read_utf8(ctx).map(Some)
        }
    }

    pub fn get_f64(
        &self,
        ctx: ZqCtx<'cx>,
        key: impl Into<ZqValue<'cx>>,
    ) -> Result<Option<f64>, ZqError> {
        let v = self.get_property(ctx, key)?;
        if v.is_nullish() {
            Ok(None)
        } else {
            v.to_f64(ctx).map(Some)
        }
    }

    pub fn get_f64_str(&self, ctx: ZqCtx<'cx>, key: &str) -> Result<Option<f64>, ZqError> {
        let v = self.get_property_str(ctx, key)?;
        if v.is_nullish() {
            Ok(None)
        } else {
            v.to_f64(ctx).map(Some)
        }
    }

    pub fn get_bool(
        &self,
        ctx: ZqCtx<'cx>,
        key: impl Into<ZqValue<'cx>>,
    ) -> Result<Option<bool>, ZqError> {
        let v = self.get_property(ctx, key)?;
        if v.is_nullish() {
            Ok(None)
        } else {
            v.to_bool(ctx).map(Some)
        }
    }

    pub fn get_bool_str(&self, ctx: ZqCtx<'cx>, key: &str) -> Result<Option<bool>, ZqError> {
        let v = self.get_property_str(ctx, key)?;
        if v.is_nullish() {
            Ok(None)
        } else {
            v.to_bool(ctx).map(Some)
        }
    }

    /// `None` when absent/nullish; `TypeError` when not an object.
    pub fn get_object(
        &self,
        ctx: ZqCtx<'cx>,
        key: impl Into<ZqValue<'cx>>,
    ) -> Result<Option<ZqValue<'cx>>, ZqError> {
        let v = self.get_property(ctx, key)?;
        if v.is_nullish() {
            Ok(None)
        } else if v.kind() == ZqValueType::Object {
            Ok(Some(v))
        } else {
            Err(ctx.throw_type("property is not an object"))
        }
    }

    pub fn get_object_str(
        &self,
        ctx: ZqCtx<'cx>,
        key: &str,
    ) -> Result<Option<ZqValue<'cx>>, ZqError> {
        let v = self.get_property_str(ctx, key)?;
        if v.is_nullish() {
            Ok(None)
        } else if v.kind() == ZqValueType::Object {
            Ok(Some(v))
        } else {
            Err(ctx.throw_type("property is not an object"))
        }
    }

    /// `None` when absent/nullish; `TypeError` when not an array.
    pub fn get_array(
        &self,
        ctx: ZqCtx<'cx>,
        key: impl Into<ZqValue<'cx>>,
    ) -> Result<Option<ZqValue<'cx>>, ZqError> {
        let v = self.get_property(ctx, key)?;
        if v.is_nullish() {
            Ok(None)
        } else if v.is_array(ctx)? {
            Ok(Some(v))
        } else {
            Err(ctx.throw_type("property is not an array"))
        }
    }

    pub fn get_array_str(
        &self,
        ctx: ZqCtx<'cx>,
        key: &str,
    ) -> Result<Option<ZqValue<'cx>>, ZqError> {
        let v = self.get_property_str(ctx, key)?;
        if v.is_nullish() {
            Ok(None)
        } else if v.is_array(ctx)? {
            Ok(Some(v))
        } else {
            Err(ctx.throw_type("property is not an array"))
        }
    }

    // ── exception-clearing variants for optional properties ──
    //
    // These swallow the failure AND clear its exception, so "absent or
    // unusable" cannot trip the host's pending-exception assertion later.

    pub fn try_get_string(&self, ctx: ZqCtx<'cx>, key: impl Into<ZqValue<'cx>>) -> Option<String> {
        clear_on_err(ctx, self.get_string(ctx, key))
    }

    pub fn try_get_string_str(&self, ctx: ZqCtx<'cx>, key: &str) -> Option<String> {
        clear_on_err(ctx, self.get_string_str(ctx, key))
    }

    pub fn try_get_f64(&self, ctx: ZqCtx<'cx>, key: impl Into<ZqValue<'cx>>) -> Option<f64> {
        clear_on_err(ctx, self.get_f64(ctx, key))
    }

    pub fn try_get_f64_str(&self, ctx: ZqCtx<'cx>, key: &str) -> Option<f64> {
        clear_on_err(ctx, self.get_f64_str(ctx, key))
    }

    pub fn try_get_bool(&self, ctx: ZqCtx<'cx>, key: impl Into<ZqValue<'cx>>) -> Option<bool> {
        clear_on_err(ctx, self.get_bool(ctx, key))
    }

    pub fn try_get_bool_str(&self, ctx: ZqCtx<'cx>, key: &str) -> Option<bool> {
        clear_on_err(ctx, self.get_bool_str(ctx, key))
    }

    pub fn try_get_object(
        &self,
        ctx: ZqCtx<'cx>,
        key: impl Into<ZqValue<'cx>>,
    ) -> Option<ZqValue<'cx>> {
        clear_on_err(ctx, self.get_object(ctx, key))
    }

    pub fn try_get_object_str(&self, ctx: ZqCtx<'cx>, key: &str) -> Option<ZqValue<'cx>> {
        clear_on_err(ctx, self.get_object_str(ctx, key))
    }

    pub fn try_get_array(
        &self,
        ctx: ZqCtx<'cx>,
        key: impl Into<ZqValue<'cx>>,
    ) -> Option<ZqValue<'cx>> {
        clear_on_err(ctx, self.get_array(ctx, key))
    }

    pub fn try_get_array_str(&self, ctx: ZqCtx<'cx>, key: &str) -> Option<ZqValue<'cx>> {
        clear_on_err(ctx, self.get_array_str(ctx, key))
    }

    // ── constrained reads ──

    /// Optional string restricted to `allowed`; an unknown value is a
    /// `RangeError` naming the property, the value and the set.
    pub fn get_enum(
        &self,
        ctx: ZqCtx<'cx>,
        key: &str,
        allowed: &[&str],
    ) -> Result<Option<String>, ZqError> {
        let Some(v) = self.get_string_str(ctx, key)? else {
            return Ok(None);
        };
        if allowed.contains(&v.as_str()) {
            Ok(Some(v))
        } else {
            Err(ctx.throw_range(&format!(
                "`{key}` must be one of {}; got {v:?}",
                allowed.join("|")
            )))
        }
    }

    /// `Some(self)` when it is an object (not a callable).
    pub fn as_object(&self) -> Option<ZqValue<'cx>> {
        if self.kind() == ZqValueType::Object {
            Some(*self)
        } else {
            None
        }
    }

    pub fn as_array(&self, ctx: ZqCtx<'cx>) -> Result<Option<ZqValue<'cx>>, ZqError> {
        if self.is_array(ctx)? {
            Ok(Some(*self))
        } else {
            Ok(None)
        }
    }

    pub fn as_function(&self) -> Option<ZqValue<'cx>> {
        if self.is_callable() {
            Some(*self)
        } else {
            None
        }
    }

    /// Sets `key` and returns `self` for chaining.
    pub fn with(
        &self,
        ctx: ZqCtx<'cx>,
        key: impl Into<ZqValue<'cx>>,
        val: impl Into<ZqValue<'cx>>,
    ) -> Result<&Self, ZqError> {
        self.set_property(ctx, key, val)?;
        Ok(self)
    }

    pub fn array_from_iter<I, T>(ctx: ZqCtx<'cx>, elements: I) -> Result<Self, ZqError>
    where
        I: IntoIterator<Item = T>,
        T: Into<ZqValue<'cx>>,
    {
        let vals: Vec<ZqValue<'cx>> = elements.into_iter().map(Into::into).collect();
        Self::new_array(ctx, &vals)
    }
}
