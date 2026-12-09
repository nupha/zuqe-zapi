// SPDX-License-Identifier: Apache-2.0
// SPDX-FileCopyrightText: Copyright (c) 2026 John Ray <996351336@qq.com>

use std::ffi::c_void;

use crate::{
    ZqCtx,
    ffi::{ZqApi, ZqRawCtx, ZqRawValue},
};

impl<'cx> ZqCtx<'cx> {
    /// Runs `job.run` once per tick until [`ZqPoll::Done`]. `Again` parks the
    /// loop until something wakes it (see `wake_channel`/`waker`), so a job
    /// that can never progress must not return it; `AgainNoHold` does not keep
    /// the process alive.
    ///
    /// The host drops the job when it leaves the queue, completed or cancelled.
    /// `roots` are copied in and marked until then; `&[]` when there are none.
    pub fn add_job<T: ZqJob + 'static>(&self, job: T, roots: &[ZqRawValue]) {
        let opaque = Box::into_raw(Box::new(job)).cast::<c_void>();
        unsafe {
            (ZqApi::singleton().add_job)(
                self.raw,
                job_run_trampoline::<T>,
                job_drop_trampoline::<T>,
                opaque,
                roots.as_ptr(),
                roots.len(),
            );
        }
    }
}

/// Return value of a [`ZqCtx::add_job`] job.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum ZqPoll {
    Done,
    /// Stay registered; the loop parks until woken.
    Again,
    /// Like `Again`, but does not keep the process alive.
    AgainNoHold,
}

/// A job submitted via [`ZqCtx::add_job`]. It holds no GC knowledge: the JS
/// values it uses are passed as `roots` when queued.
pub trait ZqJob {
    fn run(&mut self, ctx: ZqCtx<'_>) -> ZqPoll;
}

unsafe extern "C" fn job_run_trampoline<T: ZqJob>(data: *mut c_void, raw_ctx: ZqRawCtx) -> i32 {
    let ctx = ZqCtx::from(raw_ctx);
    let poll = {
        let job = unsafe { &mut *(data as *mut T) };
        job.run(ctx)
    };
    match poll {
        ZqPoll::Done => 0,
        ZqPoll::Again => 1,
        ZqPoll::AgainNoHold => 2,
    }
}

unsafe extern "C" fn job_drop_trampoline<T: ZqJob>(data: *mut c_void) {
    drop(unsafe { Box::from_raw(data as *mut T) });
}
