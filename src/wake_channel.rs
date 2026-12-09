// SPDX-License-Identifier: Apache-2.0
// SPDX-FileCopyrightText: Copyright (c) 2025-2026 John Ray <996351336@qq.com>

//! Wake-aware mpsc carriers: the framework owns the wake, the app owns strategy.
//!
//! [`ZqCtx::wake_channel`] (unbounded, never blocks) and
//! [`ZqCtx::wake_sync_channel`] (bounded, `send` blocks when full) return a
//! sender that wakes on send/drop plus a plain receiver the app drains in its
//! own [`ZqJob`](crate::ZqJob). Prefer `try_send` over a blocking `send` while
//! holding a lock the consumer may need. For a custom queue, [`ZqCtx::waker`]
//! wraps each mutation in [`ZqWaker::notify`].

use std::sync::{Arc, mpsc};

use crate::{ZqCtx, ctx::ZqWakeHandle};

/// Cloneable wake capability for a custom queue that carries no message.
/// Wrap each mutation in [`notify`](Self::notify) so wake cannot be split from
/// it; `Drop` wakes too (producer end).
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

    #[inline(always)]
    pub fn wake(&self) {
        self.waker.wake();
    }

    /// Mutation then wake, in one call: the "forgot wake" hang cannot happen.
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

/// Unbounded sender that wakes on successful send and on drop. Cloning it is
/// a shared capability (no `T: Clone` bound).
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
    /// Adopts `waker`; prefer [`ZqCtx::wake_channel`] unless you own the channel.
    pub fn new(tx: mpsc::Sender<T>, waker: ZqWakeHandle) -> Self {
        Self {
            tx,
            waker: waker.share(),
        }
    }

    /// Manual-wake path: a silent send can park the loop.
    pub fn tx(&self) -> &mpsc::Sender<T> {
        &self.tx
    }

    pub fn wake(&self) {
        self.waker.wake();
    }

    /// Never blocks; fails only when the receiver is gone.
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

/// Bounded sender that wakes on successful send and on drop. `send` blocks when
/// full (backpressure); `try_send` does not.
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
    /// Adopts `waker`; prefer [`ZqCtx::wake_sync_channel`] unless you own the channel.
    pub fn new(tx: mpsc::SyncSender<T>, waker: ZqWakeHandle) -> Self {
        Self {
            tx,
            waker: waker.share(),
        }
    }

    /// Manual-wake path: a silent send can park the loop.
    pub fn tx(&self) -> &mpsc::SyncSender<T> {
        &self.tx
    }

    pub fn wake(&self) {
        self.waker.wake();
    }

    /// Blocks when full. Do not call while holding a lock the JS consumer needs.
    pub fn send(&self, value: T) -> Result<(), mpsc::SendError<T>> {
        let r = self.tx.send(value);
        if r.is_ok() {
            self.waker.wake();
        }
        r
    }

    /// Wakes on success; `Full` when the consumer is behind.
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
    /// Unbounded: the sender wakes on send/drop. Drain `rx` in your own `ZqJob`.
    pub fn wake_channel<T: 'static>(&self) -> (ZqWakeSender<T>, mpsc::Receiver<T>) {
        let (tx, rx) = mpsc::channel();
        (ZqWakeSender::new(tx, self.wake_handle()), rx)
    }

    /// Bounded (backpressure). Use `try_send` unless the producer may block.
    pub fn wake_sync_channel<T: 'static>(
        &self,
        bound: usize,
    ) -> (ZqWakeSyncSender<T>, mpsc::Receiver<T>) {
        let (tx, rx) = mpsc::sync_channel(bound);
        (ZqWakeSyncSender::new(tx, self.wake_handle()), rx)
    }

    /// Escape hatch for custom queues; wrap mutations in [`ZqWaker::notify`].
    pub fn waker(&self) -> ZqWaker {
        ZqWaker::new(self.wake_handle())
    }
}

/// Clone/Send must hold for any T: the waker, not the payload, is the capability.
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
