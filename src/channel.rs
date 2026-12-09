// SPDX-License-Identifier: Apache-2.0
// SPDX-FileCopyrightText: Copyright (c) 2025-2026 John Ray <996351336@qq.com>

//! Wake-aware channel senders for the standard zapi async pattern: a JS-side
//! `queue_job` polling job drains the receiver while an OS worker thread
//! produces. Both flavors wake the parked loop on every send and on drop, so
//! the poller settles on `Disconnected` even if a producer forgets to wake.
//!
//! Backed by `std::sync::mpsc` — no extra dependency: [`ZqWakeSender`]
//! (unbounded) and [`ZqWakeSyncSender`] (bounded, for backpressure).

use std::sync::{Arc, mpsc};

use crate::{ZqCtx, ZqRawValue, ctx::ZqWakeHandle};

/// Channel sender that wakes the JS event loop automatically.
///
/// Every successful [`send`](Self::send) wakes the loop that created this
/// sender, and so does dropping it, so a polling job observes the disconnect
/// promptly. [`Clone`] shares the wake capability rather than duplicating it:
/// every clone wakes the same loop, so one clone per producer is correct.
pub struct ZqWakeSender<T> {
    tx: mpsc::Sender<T>,
    /// Shared: the wake capability is cloned, never duplicated. [`ZqWakeHandle`]
    /// itself stays an exclusive token.
    waker: Arc<ZqWakeHandle>,
}

impl<T> Clone for ZqWakeSender<T> {
    /// Hand-written: a derived `Clone` would require `T: Clone`, which this
    /// type explicitly does not need. The assertion at the bottom pins it.
    fn clone(&self) -> Self {
        Self {
            tx: self.tx.clone(),
            waker: Arc::clone(&self.waker),
        }
    }
}

impl<T> std::fmt::Debug for ZqWakeSender<T> {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("ZqWakeSender")
            .field("shares", &Arc::strong_count(&self.waker))
            .finish()
    }
}

impl<T> ZqWakeSender<T> {
    /// Pair an existing sender with a wake token, taking ownership of it.
    /// The returned sender shares that token, so cloning it is cheap. For a
    /// bounded sender use [`ZqWakeSyncSender::new`].
    pub fn new(tx: mpsc::Sender<T>, waker: ZqWakeHandle) -> Self {
        Self {
            tx,
            waker: waker.share(),
        }
    }

    /// Join an existing sharing group: reuse the same `Arc<ZqWakeHandle>` as
    /// other senders for this loop.
    pub fn from_shared(tx: mpsc::Sender<T>, waker: Arc<ZqWakeHandle>) -> Self {
        Self { tx, waker }
    }

    /// The raw sender, for paths that must not wake (e.g. a POSIX signal
    /// handler). A silent send can park the loop forever — wake it explicitly.
    pub fn tx(&self) -> &mpsc::Sender<T> {
        &self.tx
    }

    /// The shared wake handle, for waking without sending (e.g. the consumer
    /// polls state you own).
    pub fn waker(&self) -> &Arc<ZqWakeHandle> {
        &self.waker
    }

    /// Wake the parked loop without sending anything.
    pub fn wake(&self) {
        self.waker.wake();
    }

    /// The channel is unbounded, so this never blocks; it fails only if the
    /// receiver is gone.
    pub fn send(&self, value: T) -> Result<(), mpsc::SendError<T>> {
        let r = self.tx.send(value);
        if r.is_ok() {
            self.waker.wake();
        }
        r
    }
}

impl<T> Drop for ZqWakeSender<T> {
    fn drop(&mut self) {
        // A `Disconnected` is only discovered on the next poll; wake now.
        self.waker.wake();
    }
}

/// Bounded-channel sender that wakes the JS event loop automatically.
///
/// Same wake contract as [`ZqWakeSender`] over a bounded `mpsc::SyncSender`,
/// so a slow consumer applies backpressure instead of growing the queue
/// without limit.
///
/// * [`send`](Self::send) blocks while the channel is full;
/// * [`try_send`](Self::try_send) never blocks — `Full` means "retry later".
///   Prefer it on threads holding a lock the consumer may need.
pub struct ZqWakeSyncSender<T> {
    tx: mpsc::SyncSender<T>,
    /// Shared: the wake capability is cloned, never duplicated. [`ZqWakeHandle`]
    /// itself stays an exclusive token.
    waker: Arc<ZqWakeHandle>,
}

impl<T> Clone for ZqWakeSyncSender<T> {
    /// Hand-written: a derived `Clone` would require `T: Clone`. See
    /// [`ZqWakeSender`].
    fn clone(&self) -> Self {
        Self {
            tx: self.tx.clone(),
            waker: Arc::clone(&self.waker),
        }
    }
}

impl<T> std::fmt::Debug for ZqWakeSyncSender<T> {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("ZqWakeSyncSender")
            .field("shares", &Arc::strong_count(&self.waker))
            .finish()
    }
}

impl<T> ZqWakeSyncSender<T> {
    /// Pair an existing bounded sender with a wake token, taking ownership of
    /// it. The returned sender shares that token, so cloning it is cheap.
    pub fn new(tx: mpsc::SyncSender<T>, waker: ZqWakeHandle) -> Self {
        Self {
            tx,
            waker: waker.share(),
        }
    }

    /// Join an existing sharing group: reuse the same `Arc<ZqWakeHandle>` as
    /// other senders for this loop.
    pub fn from_shared(tx: mpsc::SyncSender<T>, waker: Arc<ZqWakeHandle>) -> Self {
        Self { tx, waker }
    }

    /// The raw sender, for paths that must not wake (e.g. a POSIX signal
    /// handler). A silent send can park the loop forever — wake it explicitly.
    pub fn tx(&self) -> &mpsc::SyncSender<T> {
        &self.tx
    }

    /// The shared wake handle, for waking without sending (e.g. the consumer
    /// polls state you own).
    pub fn waker(&self) -> &Arc<ZqWakeHandle> {
        &self.waker
    }

    /// Wake the parked loop without sending anything.
    pub fn wake(&self) {
        self.waker.wake();
    }

    /// Blocks while the channel is full; never call it while holding a lock
    /// the consumer may need. It fails only if the receiver is gone.
    pub fn send(&self, value: T) -> Result<(), mpsc::SendError<T>> {
        let r = self.tx.send(value);
        if r.is_ok() {
            self.waker.wake();
        }
        r
    }

    /// Non-blocking send that wakes the loop on success. `Full` means the
    /// consumer is behind — retry on the next tick.
    pub fn try_send(&self, value: T) -> Result<(), mpsc::TrySendError<T>> {
        let r = self.tx.try_send(value);
        if r.is_ok() {
            self.waker.wake();
        }
        r
    }
}

impl<T> Drop for ZqWakeSyncSender<T> {
    fn drop(&mut self) {
        // Same disconnect wake as [`ZqWakeSender`].
        self.waker.wake();
    }
}

impl<'cx> ZqCtx<'cx> {
    /// Create an unbounded channel whose sender wakes this event loop on every
    /// send and on drop. Pair the receiver with a `queue_job` polling job. The
    /// sender is `Clone` — hand one clone to each producer.
    pub fn make_wake_channel<T: 'static>(&self) -> (ZqWakeSender<T>, mpsc::Receiver<T>) {
        let (tx, rx) = mpsc::channel();
        (ZqWakeSender::new(tx, self.wake_handle()), rx)
    }

    /// [`make_wake_channel`](Self::make_wake_channel) +
    /// [`add_job`](crate::ZqCtx::add_job): install a polling job that drains the
    /// channel into `handler` and return the sender for producers.
    ///
    /// `handler` returns [`ZqChannelPoll::Continue`] to stay registered (it
    /// re-blocks until woken) or [`ZqChannelPoll::Done`] to release the job,
    /// which also ends when the channel disconnects. An exception left by
    /// `handler` is cleared.
    ///
    /// This job holds the event loop while registered (an empty channel reports
    /// "parked"). For a long-lived native event stream use
    /// [`spawn_event_job`](Self::spawn_event_job), which does not.
    pub fn spawn_channel_job<T, H>(&self, label: &'static str, handler: H) -> ZqWakeSender<T>
    where
        T: 'static,
        H: FnMut(ZqCtx<'_>, T) -> ZqChannelPoll + 'static,
    {
        self.spawn_channel_job_inner(label, handler, Hold::Hold)
    }

    /// [`spawn_channel_job`](Self::spawn_channel_job) that keeps JS values alive.
    ///
    /// `roots` are the raw handles the handler invokes on later ticks. Nothing
    /// else references them once the registering call returns, so without this a
    /// collection would free them mid-stream.
    pub fn spawn_channel_job_roots<T, H>(
        &self,
        label: &'static str,
        roots: &[ZqRawValue],
        handler: H,
    ) -> ZqWakeSender<T>
    where
        T: 'static,
        H: FnMut(ZqCtx<'_>, T) -> ZqChannelPoll + 'static,
    {
        self.spawn_channel_job_full(label, roots, handler, Hold::Hold)
    }

    /// [`spawn_channel_job`](Self::spawn_channel_job) for a **long-lived native
    /// event stream** (`onLog`, `onConsole`, request interception, ...), which
    /// differs in two ways:
    ///
    /// * The job does not hold the event loop, so a program whose only pending
    ///   work is a registered listener can terminate instead of parking forever.
    /// * Each tick drains the whole channel. Wakes coalesce on the loop's
    ///   self-pipe, so one wake can stand for many messages; draining one per
    ///   tick would strand the rest until unrelated work fired.
    pub fn spawn_event_job<T, H>(&self, label: &'static str, handler: H) -> ZqWakeSender<T>
    where
        T: 'static,
        H: FnMut(ZqCtx<'_>, T) + 'static,
    {
        self.spawn_event_job_roots(label, &[], handler)
    }

    /// [`spawn_event_job`](Self::spawn_event_job) that keeps JS values alive.
    ///
    /// `roots` are the raw handles the handler will use on later ticks — the
    /// callbacks it invokes, typically. Nothing else references them once the
    /// registering call returns, so without this a collection would free them
    /// mid-stream (the classic "works until GC runs" use-after-free).
    pub fn spawn_event_job_roots<T, H>(
        &self,
        label: &'static str,
        roots: &[ZqRawValue],
        mut handler: H,
    ) -> ZqWakeSender<T>
    where
        T: 'static,
        H: FnMut(ZqCtx<'_>, T) + 'static,
    {
        self.spawn_channel_job_full(
            label,
            roots,
            move |cx, msg| {
                handler(cx, msg);
                ZqChannelPoll::Continue
            },
            Hold::NoHold,
        )
    }

    /// [`spawn_channel_job_roots`](Self::spawn_channel_job_roots) over a
    /// receiver the caller already owns.
    ///
    /// For an extension that made the channel itself because a producer needs
    /// the sender before the stream exists.
    pub fn install_channel_job_roots<T, H>(
        &self,
        label: &'static str,
        rx: mpsc::Receiver<T>,
        roots: &[ZqRawValue],
        handler: H,
    ) where
        T: 'static,
        H: FnMut(ZqCtx<'_>, T) -> ZqChannelPoll + 'static,
    {
        self.install_channel_job(label, rx, roots, handler, Hold::Hold);
    }

    /// [`spawn_event_job_roots`](Self::spawn_event_job_roots) over a receiver
    /// the caller already owns.
    ///
    /// For an extension that made the channel itself because a producer needs
    /// the sender before the stream exists (the audio backend hands it to a
    /// callback at open time). The sender is not returned: the caller kept it.
    pub fn spawn_event_job_on<T, H>(
        &self,
        label: &'static str,
        rx: mpsc::Receiver<T>,
        roots: &[ZqRawValue],
        mut handler: H,
    ) where
        T: 'static,
        H: FnMut(ZqCtx<'_>, T) + 'static,
    {
        self.install_channel_job(
            label,
            rx,
            roots,
            move |cx, msg| {
                handler(cx, msg);
                ZqChannelPoll::Continue
            },
            Hold::NoHold,
        );
    }

    fn spawn_channel_job_inner<T, H>(
        &self,
        label: &'static str,
        handler: H,
        hold: Hold,
    ) -> ZqWakeSender<T>
    where
        T: 'static,
        H: FnMut(ZqCtx<'_>, T) -> ZqChannelPoll + 'static,
    {
        self.spawn_channel_job_full(label, &[], handler, hold)
    }

    fn spawn_channel_job_full<T, H>(
        &self,
        label: &'static str,
        roots: &[ZqRawValue],
        handler: H,
        hold: Hold,
    ) -> ZqWakeSender<T>
    where
        T: 'static,
        H: FnMut(ZqCtx<'_>, T) -> ZqChannelPoll + 'static,
    {
        let (tx, rx) = self.make_wake_channel::<T>();
        self.install_channel_job(label, rx, roots, handler, hold);
        tx
    }

    fn install_channel_job<T, H>(
        &self,
        label: &'static str,
        rx: mpsc::Receiver<T>,
        roots: &[ZqRawValue],
        handler: H,
        hold: Hold,
    ) where
        T: 'static,
        H: FnMut(ZqCtx<'_>, T) -> ZqChannelPoll + 'static,
    {
        struct ChannelJob<T, H> {
            label: &'static str,
            rx: mpsc::Receiver<T>,
            handler: H,
            hold: Hold,
        }

        impl<T, H> crate::ctx::ZqJob for ChannelJob<T, H>
        where
            T: 'static,
            H: FnMut(ZqCtx<'_>, T) -> ZqChannelPoll + 'static,
        {
            fn run(&mut self, cx: ZqCtx<'_>) -> crate::ctx::ZqPoll {
                // A non-holding stream drains everything queued; a holding one
                // keeps one message per tick so the loop stays parked while idle.
                let budget = match self.hold {
                    Hold::Hold => 1,
                    Hold::NoHold => usize::MAX,
                };
                for _ in 0..budget {
                    match self.rx.try_recv() {
                        Ok(msg) => {
                            let cont = (self.handler)(cx, msg) == ZqChannelPoll::Continue;
                            #[cfg(debug_assertions)]
                            if !cx.take_exception().is_undefined() {
                                eprintln!("[channel job:{}] handler left exception", self.label);
                            }
                            if !cont {
                                return crate::ctx::ZqPoll::Done;
                            }
                        }
                        Err(mpsc::TryRecvError::Empty) => break,
                        Err(mpsc::TryRecvError::Disconnected) => return crate::ctx::ZqPoll::Done,
                    }
                }
                match self.hold {
                    Hold::Hold => crate::ctx::ZqPoll::Again,
                    Hold::NoHold => crate::ctx::ZqPoll::AgainNoHold,
                }
            }
        }

        // The engine owns the handles: it copies them into the job, so they
        // stay reachable for as long as the job is queued.
        self.add_job(
            ChannelJob {
                label,
                rx,
                handler,
                hold,
            },
            roots,
        );
    }
}

/// Whether a channel job keeps the event loop alive while registered.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum Hold {
    /// Empty channel reports `Again` ("parked") — the driver waits.
    Hold,
    /// Empty channel reports `AgainNoHold` — the driver may finish.
    NoHold,
}

/// Control returned by a [`ZqCtx::spawn_channel_job`] handler.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum ZqChannelPoll {
    /// Keep the job registered (it re-blocks until woken).
    Continue,
    /// Release the job.
    Done,
}

/// `ZqWakeSender`/`ZqWakeSyncSender` must be `Clone` and `Send` for every `T`,
/// including a payload that is neither. Their hand-written `Clone` impls exist
/// for exactly this.
const _: fn() = || {
    struct Plain;

    fn assert_clone<T: Clone>() {}
    fn assert_send<T: Send>() {}

    assert_clone::<ZqWakeSender<Plain>>();
    assert_send::<ZqWakeSender<Plain>>();
    assert_clone::<ZqWakeSyncSender<Plain>>();
    assert_send::<ZqWakeSyncSender<Plain>>();
};
