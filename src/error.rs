// SPDX-License-Identifier: Apache-2.0
// SPDX-FileCopyrightText: Copyright (c) 2026 John Ray <996351336@qq.com>

use crate::{ZqCtx, ZqValue, ffi::ZqApi};

#[repr(i32)]
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub enum ZqErrorType {
    Eval = 0,
    Range = 1,
    Reference = 2,
    Syntax = 3,
    Type = 4,
    Uri = 5,
    Internal = 6,
    Aggregate = 7,
}

impl ZqErrorType {
    pub fn from_raw(v: i32) -> Option<Self> {
        match v {
            0 => Some(Self::Eval),
            1 => Some(Self::Range),
            2 => Some(Self::Reference),
            3 => Some(Self::Syntax),
            4 => Some(Self::Type),
            5 => Some(Self::Uri),
            6 => Some(Self::Internal),
            7 => Some(Self::Aggregate),
            _ => None,
        }
    }
}

/// Opaque error marker. The JS error itself lives in the engine's pending
/// exception: read it with [`crate::ZqCtx::take_exception`] / `exception`.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct ZqError;

impl std::fmt::Display for ZqError {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        write!(f, "Error")
    }
}

impl std::error::Error for ZqError {}

impl<'cx> ZqCtx<'cx> {
    /// Creates and raises the error, returning the marker so it can be the
    /// error expression itself (`ok_or_else(|| cx.throw(...))`).
    #[cold]
    #[must_use]
    pub fn throw(&self, err_type: ZqErrorType, err_msg: &str) -> ZqError {
        if let Ok(e) = ZqValue::new_error(*self, err_type, err_msg) {
            let _ = self.throw_value(e);
        }
        ZqError
    }

    /// Raises any value as the pending exception.
    #[cold]
    #[must_use]
    pub fn throw_value(&self, val: ZqValue<'cx>) -> ZqError {
        let api = ZqApi::singleton();
        unsafe { (api.throw)(self.raw, val.raw()) };
        ZqError
    }

    #[cold]
    #[must_use]
    pub fn throw_eval(&self, msg: &str) -> ZqError {
        self.throw(ZqErrorType::Eval, msg)
    }

    #[cold]
    #[must_use]
    pub fn throw_range(&self, msg: &str) -> ZqError {
        self.throw(ZqErrorType::Range, msg)
    }

    #[cold]
    #[must_use]
    pub fn throw_reference(&self, msg: &str) -> ZqError {
        self.throw(ZqErrorType::Reference, msg)
    }

    #[cold]
    #[must_use]
    pub fn throw_syntax(&self, msg: &str) -> ZqError {
        self.throw(ZqErrorType::Syntax, msg)
    }

    #[cold]
    #[must_use]
    pub fn throw_type(&self, msg: &str) -> ZqError {
        self.throw(ZqErrorType::Type, msg)
    }

    #[cold]
    #[must_use]
    pub fn throw_uri(&self, msg: &str) -> ZqError {
        self.throw(ZqErrorType::Uri, msg)
    }

    #[cold]
    #[must_use]
    pub fn throw_internal(&self, msg: &str) -> ZqError {
        self.throw(ZqErrorType::Internal, msg)
    }

    #[cold]
    #[must_use]
    pub fn throw_aggregate(&self, msg: &str) -> ZqError {
        self.throw(ZqErrorType::Aggregate, msg)
    }

    /// Peek the pending exception (`undefined` when none).
    pub fn exception(&self) -> ZqValue<'cx> {
        let api = ZqApi::singleton();
        ZqValue::from(unsafe { (api.exception)(self.raw) })
    }

    /// Take and clear the pending exception (`undefined` when none).
    pub fn take_exception(&self) -> ZqValue<'cx> {
        let api = ZqApi::singleton();
        ZqValue::from(unsafe { (api.take_exception)(self.raw) })
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn error_type_round_trips_every_discriminant() {
        for t in [
            ZqErrorType::Eval,
            ZqErrorType::Range,
            ZqErrorType::Reference,
            ZqErrorType::Syntax,
            ZqErrorType::Type,
            ZqErrorType::Uri,
            ZqErrorType::Internal,
            ZqErrorType::Aggregate,
        ] {
            assert_eq!(ZqErrorType::from_raw(t as i32), Some(t));
        }
        assert_eq!(ZqErrorType::from_raw(-1), None);
        assert_eq!(ZqErrorType::from_raw(8), None);
    }
}
