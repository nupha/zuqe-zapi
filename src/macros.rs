// SPDX-License-Identifier: Apache-2.0
// SPDX-FileCopyrightText: Copyright (c) 2026 John Ray <996351336@qq.com>

//! Procedural macros, re-exported from the paired `zuqe_zapi_macros` release
//! (on by default; `default-features = false` drops the proc-macro dependency).
//!
//! They live in their own module so the `zq_*` names never collide with the
//! runtime types in the crate root: `use zuqe_zapi::macros::{zq_function, zq_module};`.

pub use zuqe_zapi_macros::{
    ZqGcTrace, zq_class, zq_class_impl, zq_export, zq_function, zq_method, zq_module,
    zq_static_method,
};

// Expanding the re-exported macros inside this crate also covers the
// `extern crate self as zuqe_zapi` alias the generated `::zuqe_zapi::...` paths
// rely on (`cargo test` is the only build that exercises it).
#[cfg(test)]
mod tests {
    #![allow(non_camel_case_types)]

    use super::*;
    use crate::{ZqCallInfo, ZqCtx, ZqError, ZqRawValue, ZqValue};

    #[zq_function(name = "add")]
    fn add<'a>(cx: ZqCtx<'a>, cc: ZqCallInfo<'a>) -> Result<ZqValue<'a>, ZqError> {
        let a = cc.arg(0).to_f64(cx)?;
        let b = cc.arg(1).to_f64(cx)?;
        Ok(ZqValue::number(a + b))
    }

    #[derive(ZqGcTrace)]
    struct Payload {
        count: i32,
        label: ZqRawValue,
    }

    #[zq_class(name = "Counter", payload = Payload)]
    struct Counter;

    #[zq_class_impl]
    impl Counter {
        fn constructor<'a>(cx: ZqCtx<'a>, _cc: ZqCallInfo<'a>) -> Result<ZqValue<'a>, ZqError> {
            Counter::new_instance(
                cx,
                Payload {
                    count: 0,
                    label: ZqValue::null().raw(),
                },
            )
        }
    }

    /// Instances of this class are callable: `Callable(...)` reaches the hook.
    #[zq_class(name = "Callable", instance_call = callable_hook)]
    struct Callable;

    #[zq_class_impl]
    impl Callable {}

    fn callable_hook<'a>(_cx: ZqCtx<'a>, _cc: ZqCallInfo<'a>) -> Result<ZqValue<'a>, ZqError> {
        Ok(ZqValue::undefined())
    }

    #[zq_module(
        name = "macros_feature",
        version = "9.9.9",
        exports = [add, Counter, Callable]
    )]
    fn module_init() {}

    /// The body is empty on purpose: compiling this module is the test.
    #[test]
    fn macros_expand() {
        assert!(
            Callable::class_def().instance_call.is_some(),
            "`instance_call = path` must reach the class def"
        );
        assert!(Counter::class_def().instance_call.is_none());
    }

    /// The entry point takes the host table, its size and the path, and returns
    /// the extension's own descriptor, so nothing is host-allocated.
    #[test]
    fn module_entry_point_shape() {
        let _: crate::ffi::ZqModuleRegisterFn = zq_module_register;
    }
}
