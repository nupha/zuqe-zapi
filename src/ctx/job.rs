// SPDX-License-Identifier: Apache-2.0
// SPDX-FileCopyrightText: Copyright (c) 2026 John Ray <996351336@qq.com>

use std::ffi::c_void;

use crate::{
    ZqCtx,
    ffi::{ZqApi, ZqRawCtx, ZqRawValue},
};

impl<'cx> ZqCtx<'cx> {
    /// Register a job on the event loop: `job.run` runs once per event-loop
    /// tick until it returns [`ZqPoll::Done`]. Return [`ZqPoll::Again`] to
    /// stay registered (the loop parks until woken — pair with
    /// `make_wake_channel` / `promise_fut*` so the wake actually arrives).
    /// Return [`ZqPoll::AgainNoHold`] for fire-and-forget jobs that must not
    /// keep the process alive.
    ///
    /// The payload is dropped once the job leaves the
    /// queue — after [`ZqPoll::Done`], or when the runtime cancels it (queue
    /// torn down at teardown / interrupt) without a normal completion. The
    /// queue owns the payload in both cases, so the host always frees it.
    ///
    /// `roots` are the JS values the job keeps alive. The engine copies them
    /// into the job and marks them on every collection until the job leaves the
    /// queue, so the extension neither writes a GC trace nor keeps them
    /// reachable on its own. Pass `&[]` when the job holds none.
    pub fn add_job<T: ZqJob + 'static>(&self, job: T, roots: &[ZqRawValue]) {
        let opaque = Box::into_raw(Box::new(job)).cast::<c_void>();
        unsafe {
            (ZqApi::singleton().add_job)(
                self.raw,
                traced_job_run::<T>,
                traced_job_drop::<T>,
                opaque,
                roots.as_ptr(),
                roots.len(),
            );
        }
    }

    /// Shortcut for [`ZqCtx::add_job`] over a plain polling closure.
    pub fn add_job_no_gc<F>(&self, job: F)
    where
        F: FnMut(ZqCtx<'_>) -> ZqPoll + 'static,
    {
        /// Adapter turning a polling closure into a [`ZqJob`].
        struct ClosureJob<F>(F);

        impl<F> ZqJob for ClosureJob<F>
        where
            F: FnMut(ZqCtx<'_>) -> ZqPoll + 'static,
        {
            #[inline(always)]
            fn run(&mut self, ctx: ZqCtx<'_>) -> ZqPoll {
                (self.0)(ctx)
            }
        }

        self.add_job(ClosureJob(job), &[]);
    }
}

/// Return value of a [`ZqCtx::add_job`] job.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum ZqPoll {
    /// Job finished — the job is released.
    Done,
    /// Stay registered; run again on the next tick (the loop parks until
    /// a wake arrives).
    Again,
    /// Like `Again`, but does not keep the process alive.
    AgainNoHold,
}

/// An event-loop job payload, submitted via [`ZqCtx::add_job`].
///
/// `run` polls once per event-loop tick until it returns [`ZqPoll::Done`].
///
/// A job holds no GC knowledge: the JS values it uses are declared as `roots`
/// when it is queued (see [`ZqCtx::add_job`]), and the engine keeps them alive
/// for the job's whole lifetime.
pub trait ZqJob {
    /// Poll once per event-loop tick.
    ///
    /// Returning [`ZqPoll::Done`] (or panicking) removes the job from the queue.
    /// A Promise the job drove is settled by the engine machinery that owns it,
    /// not by this trait.
    fn run(&mut self, ctx: ZqCtx<'_>) -> ZqPoll;
}

/// Trampoline: host calls this per tick with the boxed job.
unsafe extern "C" fn traced_job_run<T: ZqJob>(data: *mut c_void, raw_ctx: ZqRawCtx) -> i32 {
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

/// Trampoline: host calls this to release the boxed job when it leaves the
/// queue, whether it ran to completion or was cancelled by runtime teardown.
unsafe extern "C" fn traced_job_drop<T: ZqJob>(data: *mut c_void) {
    drop(unsafe { Box::from_raw(data as *mut T) });
}
