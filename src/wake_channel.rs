// SPDX-License-Identifier: Apache-2.0
// SPDX-FileCopyrightText: Copyright (c) 2025-2026 John Ray <996351336@qq.com>

//! Thin wake-aware carriers. Framework owns the wake pit; app owns strategy.
//!
//! Primary path: [`ZqCtx::wake_channel`] / [`ZqCtx::wake_sync_channel`] return a
//! wake-aware sender + a plain `mpsc::Receiver`. The app drains the receiver in its own
//! [`ZqJob`](crate::ZqJob) and decides hold/drain/backpressure/exception policy.
//!
//! - [`ZqWakeSender`] (unbounded): `send` never blocks; for one-shot/low-rate results.
//! - [`ZqWakeSyncSender`] (bounded): `send` blocks when full (backpressure), `try_send`
//!   returns `Full`; for bursty/high-rate streams. Never blocking-`send` while holding a
//!   lock the JS-side consumer may need (deadlock risk) — prefer `try_send`.
//!
//! Custom queue / "wake without a message": use [`ZqCtx::waker`] to get a [`ZqWaker`]
//! and call [`ZqWaker::notify`] around the state mutation so wake cannot be forgotten.

use std::sync::{Arc, mpsc};

use crate::{ZqCtx, ctx::ZqWakeHandle};

/// Cloneable wake capability for custom-queue / no-message cases.
///
/// Prefer [`ZqWakeSender`]/[`ZqWakeSyncSender`] when mpsc fits. When you own the queue,
/// wrap each state mutation with [`notify`](Self::notify) so the wake is tied to the mutation.
/// `Drop` also wakes (covers producer-end/disconnect).
#[derive(Clone, Debug)]
pub struct ZqWaker {
    waker: Arc<ZqWakeHandle>,
}

impl ZqWaker {
    pub(crate) fn new(handle: ZqWakeHandle) -> Self {
        Self {
            waker: handle.share(),
        }
    }

    #[allow(dead_code)]
    pub(crate) fn from_shared(waker: Arc<ZqWakeHandle>) -> Self {
        Self { waker }
    }

    /// Wake the parked JS event loop. Cheap no-op when not parked.
    #[inline(always)]
    pub fn wake(&self) {
        self.waker.wake();
    }

    /// Run a state mutation and then wake. Pairing mutation+wake prevents the "forgot wake" hang.
    #[inline(always)]
    pub fn notify<R>(&self, f: impl FnOnce() -> R) -> R {
        let r = f();
        self.waker.wake();
        r
    }
}

impl Drop for ZqWaker {
    fn drop(&mut self) {
        self.waker.wake();
    }
}

/// Unbounded sender that wakes the JS event loop on every successful send and on drop.
/// Clone is a shared capability (clones tx + bumps one Arc) — no `T: Clone` bound.
pub struct ZqWakeSender<T> {
    tx: mpsc::Sender<T>,
    waker: Arc<ZqWakeHandle>,
}

impl<T> Clone for ZqWakeSender<T> {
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
    /// Pair an existing sender with a real wake token (consumes the exclusive token).
    /// Prefer [`ZqCtx::wake_channel`] unless you must supply your own channel.
    pub fn new(tx: mpsc::Sender<T>, waker: ZqWakeHandle) -> Self {
        Self {
            tx,
            waker: waker.share(),
        }
    }
    /// Join an existing sharing group.
    pub(crate) fn from_shared(tx: mpsc::Sender<T>, waker: Arc<ZqWakeHandle>) -> Self {
        Self { tx, waker }
    }
    /// Raw sender for async-signal-safe/manual-wake paths; a silent send can park the loop.
    pub fn tx(&self) -> &mpsc::Sender<T> {
        &self.tx
    }
    pub fn wake(&self) {
        self.waker.wake();
    }
    /// Send and wake. Never blocks (unbounded); fails only if receiver is gone.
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
        self.waker.wake();
    }
}

/// Bounded sender that wakes the JS event loop on every successful send and on drop.
/// `send` blocks when full (backpressure); `try_send` never blocks. Clone is shared.
pub struct ZqWakeSyncSender<T> {
    tx: mpsc::SyncSender<T>,
    waker: Arc<ZqWakeHandle>,
}

impl<T> Clone for ZqWakeSyncSender<T> {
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
    /// Pair an existing bounded sender with a real wake token.
    /// Prefer [`ZqCtx::wake_sync_channel`] unless you must supply your own channel.
    pub fn new(tx: mpsc::SyncSender<T>, waker: ZqWakeHandle) -> Self {
        Self {
            tx,
            waker: waker.share(),
        }
    }
    pub(crate) fn from_shared(tx: mpsc::SyncSender<T>, waker: Arc<ZqWakeHandle>) -> Self {
        Self { tx, waker }
    }
    /// Raw sender for manual-wake paths; a silent send can park the loop.
    pub fn tx(&self) -> &mpsc::SyncSender<T> {
        &self.tx
    }
    pub fn wake(&self) {
        self.waker.wake();
    }
    /// Blocking send (backpressure). Do NOT call while holding a lock the JS consumer may need.
    pub fn send(&self, value: T) -> Result<(), mpsc::SendError<T>> {
        let r = self.tx.send(value);
        if r.is_ok() {
            self.waker.wake();
        }
        r
    }
    /// Non-blocking send: wakes on success, returns `Full` when consumer is behind.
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
        self.waker.wake();
    }
}

impl<'cx> ZqCtx<'cx> {
    /// Primary path: unbounded wake-aware channel. Sender wakes the loop on send/drop;
    /// drain the receiver in your own `ZqJob` (you own the drain/hold/exception strategy).
    pub fn wake_channel<T: 'static>(&self) -> (ZqWakeSender<T>, mpsc::Receiver<T>) {
        let (tx, rx) = mpsc::channel();
        (ZqWakeSender::new(tx, self.wake_handle()), rx)
    }

    /// Primary path: bounded wake-aware channel (backpressure). `bound` is the mpsc bound.
    /// Use sender.try_send where blocking would deadlock; use send only on a dedicated producer
    /// thread that may wait. Drain the receiver in your own `ZqJob`.
    pub fn wake_sync_channel<T: 'static>(
        &self,
        bound: usize,
    ) -> (ZqWakeSyncSender<T>, mpsc::Receiver<T>) {
        let (tx, rx) = mpsc::sync_channel(bound);
        (ZqWakeSyncSender::new(tx, self.wake_handle()), rx)
    }

    /// Escape hatch for custom queues / "wake without message".
    /// Prefer [`Self::wake_channel`]/[`Self::wake_sync_channel`]. Use [`ZqWaker::notify`] to
    /// tie mutation+wake together so wake cannot be forgotten.
    pub fn waker(&self) -> ZqWaker {
        ZqWaker::new(self.wake_handle())
    }
}

/// Compile-time assertions: Clone/Send hold for any T (wake capability, not payload).
const _: fn() = || {
    struct Plain;
    fn assert_clone<T: Clone>() {}
    fn assert_send<T: Send>() {}
    assert_clone::<ZqWakeSender<Plain>>();
    assert_send::<ZqWakeSender<Plain>>();
    assert_clone::<ZqWakeSyncSender<Plain>>();
    assert_send::<ZqWakeSyncSender<Plain>>();
    assert_clone::<ZqWaker>();
    assert_send::<ZqWaker>();
};
