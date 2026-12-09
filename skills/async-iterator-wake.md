# Async Iterator / Feed Data: Wake the Engine (Avoid Dead Hangs)

This topic covers a common deadlock in zapi extensions: **a background thread
pushes data into a queue, but the JS-side async iterator / job is never polled
again**. Symptoms: `for await (...)` hangs, a Promise/stream never advances, CPU
is idle, but the data is already ready.

Real references:
- `~/workspace/demo_llm/aike-audio/src/stream.rs` (file-backed `AsyncIterable` + `ZqWaker`)
- `~/workspace/demo_llm/aike-audio/src/mic.rs` + `~/workspace/demo_llm/aike-audio/src/device_job.rs` (`wake_channel` + `add_job` callback pump)
- `aike-gui/src/session.rs` (result-slot / `promise_with_job` settle pattern)

## 1. Why it deadlocks

zapi splits "when can I produce data?" from "when will the engine run me again?":

- **Your code** decides readiness: `ZqAsyncIterable::next()` returns
  `AsyncIterResult::Value | Done | Wait`; `ZqJob::run()` returns
  `ZqPoll::Again | AgainNoHold | Done`.
- **The JS event loop** decides when to poll again. When idle, it may park.
  It only polls again after it is woken.

Therefore:

- `AsyncIterResult::Wait` means "no data now, poll me on a future tick". It does
  **not** schedule that tick.
- `ZqPoll::Again` means "keep this job and poll again on a future tick". It also
  depends on wakeups (`Again` keeps the loop alive; `AgainNoHold` does not).
- If a producer thread enqueues data but never wakes the loop, the loop may stay
  parked and never poll again. That is the dead hang.

This is not a rare race. It is the contract: **after cross-thread state becomes
ready, wake the event loop.**

## 2. Pick the right primitive

| Scenario | Recommended primitive | Why |
| --- | --- | --- |
| One-shot result (background work -> resolve Promise) | `ZqResultSlot` + `promise_from_result_slot` / `promise_with_job` | `commit()` wakes the parked loop; engine owns settle/abandon lifecycle |
| mpsc message stream drained by a JS job | `cx.wake_channel()` / `cx.wake_sync_channel()` + `cx.add_job()` | `ZqWakeSender`/`ZqWakeSyncSender` wake on successful send and on `Drop` |
| Custom queue (VecDeque/ring/shared state), JS pulls via async iterator | `cx.waker()` + `ZqWaker::notify()` | Binds mutation + wake into one operation, preventing forgotten wakes |
| "Wake the loop, no payload" | `ZqWaker::notify(|| { /* mutate state */ })` or `waker.wake()` | `notify` is safer because it keeps mutation and wake together |

Do not use a bare `std::sync::mpsc::Sender` or a custom queue without a waker.
The message may be in memory while the loop is still asleep.

## 3. Correct pattern: async iterator + custom queue + waker

`AudioStream` in `aike-audio/src/stream.rs` is the reference shape. A reader
thread produces blocks; the JS iterator consumes them. When empty, `next()`
returns `Wait`. Every producer-side transition that makes progress visible
(push/finish/fail/stop) wakes the loop.

```rust
use std::{
    collections::VecDeque,
    sync::{Arc, Condvar, Mutex},
    thread,
};
use zuqe_zapi::*;

struct AudioClip { samples: Vec<f32>, sample_rate: i32 }

struct FileQueue {
    inner: Mutex<Inner>,
    space: Condvar, // producer backpressure only; NOT a JS-loop wake
}
struct Inner {
    queue: VecDeque<AudioClip>,
    cap: usize,
    stop: bool,
    done: bool,
    error: Option<String>,
}

impl FileQueue {
    fn push(&self, clip: AudioClip) -> bool {
        let mut q = self.inner.lock().unwrap_or_else(|e| e.into_inner());
        while q.queue.len() >= q.cap && !q.stop {
            q = self.space.wait(q).unwrap_or_else(|e| e.into_inner());
        }
        if q.stop { return false; }
        q.queue.push_back(clip);
        true
    }
    fn finish(&self) { self.inner.lock().unwrap_or_else(|e| e.into_inner()).done = true; }
    fn fail(&self, msg: String) {
        let mut q = self.inner.lock().unwrap_or_else(|e| e.into_inner());
        q.error = Some(msg);
        q.done = true;
    }
    fn stop(&self) {
        let mut q = self.inner.lock().unwrap_or_else(|e| e.into_inner());
        q.stop = true;
        q.queue.clear();
        drop(q);
        self.space.notify_all();
    }
}

fn spawn_reader(
    mut reader: AudioReader,
    queue: Arc<FileQueue>,
    waker: ZqWaker,
    rate: i32,
) {
    let _ = thread::Builder::new().name("audio-read".into()).spawn(move || {
        while !queue.is_stopped() {
            match reader.next_block(4096) {
                Ok(Some(samples)) => {
                    // Critical: mutate state, then wake the JS loop.
                    let keep = waker.notify(|| queue.push(AudioClip { samples, sample_rate: rate }));
                    if !keep { break; }
                }
                Ok(None) => { waker.notify(|| queue.finish()); break; }
                Err(e) => { waker.notify(|| queue.fail(e)); break; }
            }
        }
        // ZqWaker wakes on Drop too, covering stop/exit races.
    });
}

struct StreamIter { queue: Arc<FileQueue> }

impl ZqAsyncIterable for StreamIter {
    fn next<'a>(&mut self, cx: ZqCtx<'a>) -> Result<AsyncIterResult<'a>, ZqError> {
        let mut q = self.queue.inner.lock().unwrap_or_else(|e| e.into_inner());
        if let Some(clip) = q.queue.pop_front() {
            return Ok(AsyncIterResult::Value(clip.to_js(cx)?));
        }
        if let Some(msg) = q.error.as_ref() {
            return Err(cx.throw_internal(msg));
        }
        Ok(if q.done { AsyncIterResult::Done } else { AsyncIterResult::Wait })
    }
}

// JS thread (constructor/method):
let waker = cx.waker(); // capture on JS thread
spawn_reader(reader, Arc::clone(&queue), waker, rate);
cx.new_async_iterator(StreamIter { queue })
```

Rules:

- Capture `cx.waker()` on the JS thread, then move it to the producer thread.
- Use `waker.notify(|| { ... mutate queue ... })`. Do not split mutation and wake.
- `Wait` only means "not ready now"; the waker is what makes the next poll happen.
- Wake terminal transitions too (`done`/`error`/`stop`), or the consumer can stay
  parked on its last `Wait` forever.
- `ZqWaker` is cloneable/shared; its `Drop` wakes, which helps exit races.
- Keep `next()` non-blocking. Never wait on a condvar/channel inside `next()`.

## 4. Correct pattern: wake_channel + add_job (message-driven callbacks)

When data is naturally a message stream (audio blocks, events, errors) and JS
needs callbacks/dispatch, use a wake channel. `send()` wakes automatically; `Drop`
also wakes.

```rust
use std::sync::mpsc::TryRecvError;
use zuqe_zapi::*;

enum Msg { Audio(Vec<f32>), Error(String) }

struct Pump {
    rx: std::sync::mpsc::Receiver<Msg>,
    on_audio: ZqRawValue, // JS callback handle
}

impl ZqJob for Pump {
    fn run(&mut self, cx: ZqCtx<'_>) -> ZqPoll {
        loop {
            match self.rx.try_recv() {
                Ok(Msg::Audio(samples)) => {
                    // convert to JS and call cx.call_event_handler(...)
                    let _ = (cx, samples);
                }
                Ok(Msg::Error(msg)) => { let _ = msg; }
                Err(TryRecvError::Empty) => return ZqPoll::Again,      // wait for next wake
                Err(TryRecvError::Disconnected) => return ZqPoll::Done, // producers gone
            }
        }
    }
}

// JS thread:
let (tx, rx) = cx.wake_channel::<Msg>();
let pump = Pump { rx, on_audio: cb.raw() };
cx.add_job(pump, &[cb.raw()]); // roots keep JS callback alive while job exists

// Producer thread:
let _ = tx.send(Msg::Audio(block)); // send wakes
drop(tx); // disconnect wakes so job sees Disconnected -> Done
```

Rules:

- Pass every JS handle the job may touch in `add_job(..., roots)`.
- Use `ZqPoll::Again` for work that should keep the loop alive; use
  `ZqPoll::AgainNoHold` for idle listeners that must not prevent process exit.
- Drain with a `try_recv()` loop; wakes may coalesce.
- Prefer `wake_channel`/`wake_sync_channel` over bare channels.

## 5. One-shot waits: result slot / promise_with_job

Do not build ad-hoc "sleep and poll" loops. Use engine-managed primitives:

```rust
let slot = cx.new_result_slot::<Result<(), String>>()?;
let producer = slot.clone();
std::thread::spawn(move || {
    let _ = producer.commit(Ok(())); // wakes loop
});
let promise = cx.promise_from_result_slot(
    slot,
    ZqPromiseKeepAlive::Always,
    &[],
    |cx, result| match result {
        Ok(()) => Ok(ZqValue::undefined()),
        Err(msg) => Err(cx.throw_internal(&msg)),
    },
)?;
```

For a poller, use `promise_with_job(...)` and return `ZqJobStep::Pending` until
`slot.try_take()` gives `Value` or `Abandoned`. Treat `Abandoned` as terminal
(all producers dropped without commit), not as `Pending`.

## 6. Pitfall checklist

- **`Wait`/`Again` without wake**: iterator/job returns waiting state, producer
  never wakes -> permanent hang.
- **Bare channel / custom queue, no waker**: data is queued but parked loop sleeps.
- **Terminal state not woken**: `finish/fail/stop` mutates state but does not wake;
  consumer is stuck on the last `Wait`.
- **Waker captured on wrong side**: `cx.waker()` must be created on the JS thread
  for that context, then moved to producer.
- **Blocking in `next()`/`run()`**: never block the JS thread; return `Wait`/`Again`.
- **Missing roots/trace**: JS handles held by jobs/state/payload must be rooted or traced.
- **Wrong poll mode**: `Again` keeps process alive; idle listeners should use `AgainNoHold`.
- **Backpressure != wake**: bounded queues/condvars control producer speed; loop wake is separate.
- **Stop/close races**: mark stopped, clear/disconnect, and wake. Drop-wake helps but be explicit.

## 7. Debugging checklist

1. Did `next()`/`run()` return `Wait`/`Again`? Then it is waiting for a wake.
2. Does every state transition that makes progress visible also wake? (push, finish, fail, stop, drop)
3. Is the waker/wake channel from the same runtime/context event loop?
4. Can the consumer observe terminal states? (`Done` / `Disconnected` / error)
5. Are JS callback/raw handles rooted (`add_job` roots / GC trace / runtime state)?
