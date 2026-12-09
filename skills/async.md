# Writing Async Code with zapi

This guide explains how to write asynchronous code with zapi: settle Promises,
poll jobs, drive event-loop progress, and feed async iterators. It covers both
same-JS-thread async flows (Promise settlement, job/microtask-style polling,
state machines) and background/cross-thread work that delivers results or data
back to the JS thread.

## Mental model

zapi async code has two planes:

- **Data/decision plane (your code):** produce or observe Rust data (on the JS
  thread or on a worker thread), then decide readiness on the JS thread
  (`AsyncIterResult::Value/Done/Wait`, `ZqJobStep::Pending/resolve/reject`,
  `ZqPoll::Again/AgainNoHold/Done`).
- **Wake/activation plane (engine):** the JS event loop parks when idle. It only
  polls again after a wake. Returning `Wait`/`Again`/`Pending` does **not** wake
  the loop.

Hard rules:
- `ZqCtx`/`ZqValue` are JS-thread-only and not `Send`. Never move them across
  threads and never store `ZqCtx`.
- Move only owned Rust/`Send` data across threads. Convert Rust data to JS
  values on the JS thread (`convert` closure / job poll / iterator `next`).
- Every "state became ready" transition that may be observed by a parked loop
  must wake the loop (cross-thread producers especially).
- JS handles used later must be rooted: pass as `roots` to
  `promise_*`/`add_job`, or keep them in GC-traced runtime state/payload.

## Facility selection rules

First decide the data shape:

- **One-shot data/signal**: exactly one value, one completion, one error, or one
  "ready" signal (submitted once).
  - **First choice:** result slot (`new_result_slot` + `commit` +
    `promise_from_result_slot` / `promise_with_job`). Simplest path, with
    engine-owned wake/settle behavior.
  - **Not a choice unless necessary:** `wake_channel`/`ZqWaker` feed. Do not use
    them for one-shot data; they add queue/drain/lifecycle complexity that a
    single result slot already solves.
- **Continuous data/feed**: multiple values over time (a stream, chunks, events,
  progress items), often consumed by callbacks or by an async iterator/generator
  (`for await`).
  - **First choice:** `wake_channel + add_job` for callback-push streams, or
    `custom queue + ZqWaker + new_async_iterator` for pull/`for await` feeds.

| You need | Use | Wake/settle behavior | Typical case |
| --- | --- | --- | --- |
| One-shot result/signal -> one Promise | `new_result_slot` + producer `commit` + `promise_from_result_slot` | `commit()` wakes; engine settles Promise; last-handle drop without commit wakes and abandons | one blocking computation, one I/O result, one completion signal |
| One-shot Rust `Future` -> one Promise | `promise_fut(keep_alive, fut, spawn, roots, convert)` | executor runs future; result is delivered through slot/wake path; `convert` on JS thread | one async runtime / network call |
| One-shot Promise driven by polling/state machine | `promise_with_job(keep_alive, roots, poll)` | engine polls `ZqJobStep`; producer must wake when committing observed slot/state | "wait until ready/closed" |
| Continuous/multiple messages -> JS callbacks | `wake_channel`/`wake_sync_channel` + `add_job` | sender wakes on `send()` and `Drop`; job drains with `try_recv()` and returns `Again`/`AgainNoHold` | device/audio/event callback pump |
| Continuous/multiple values -> JS pulls (`for await`) | `waker()` + `ZqWaker::notify` + `new_async_iterator` | `notify()` mutates+wakes; iterator returns `Wait` when empty and is polled after wake | file/stream feed, pull-based async iterator/generator consumer |
| Custom queue but need raw handle control | `wake_handle().share()` (`Arc<ZqWakeHandle>`) | call `wake()` after mutation; you own queue discipline | specialized multi-producer queue |
| Idle listener should not keep process alive | job returns `ZqPoll::AgainNoHold` | loop can exit when only this job is pending | event subscription with no active work |
| In-flight work must keep process alive | `ZqPromiseKeepAlive::Always` / `ZqPoll::Again` | prevents premature exit while work is pending | active request/worker reply |

Quick decision:
- One-shot value/signal (single completion): result slot (`commit`) or `promise_fut`; use `promise_with_job` only when polling is needed.
- Continuous values/messages (stream/feed): `wake_channel + add_job` for callback push, or `ZqWaker + new_async_iterator` for pull/`for await`.
- Do not use channel+waker for one-shot data when a result slot is enough.
- Never use a bare `mpsc`/queue without wake.

## Pattern 1: one-shot background work (result slot)

This is the full path; keep it inline so wake/settle is visible.

```rust
#[zq_method]
fn readFile<'a>(ctx: ZqCtx<'a>, cc: ZqCallInfo<'a>) -> Result<ZqValue<'a>, ZqError> {
    // JS thread: validate and copy Send data.
    let path = JsDatabase::with_payload(cc.this(), |p| p.path.clone())
        .ok_or_else(|| ctx.throw_type("not a Database"))?;

    // JS thread: slot is bound to this event loop.
    let slot = ctx.new_result_slot::<Result<Vec<u8>, String>>()?;
    let producer = slot.clone();

    // Worker thread: Rust data only.
    std::thread::spawn(move || {
        let r = std::fs::read(&path).map_err(|e| e.to_string());
        let _ = producer.commit(r); // stores result AND wakes parked loop
    });

    // JS thread: engine owns Promise settlement.
    ctx.promise_from_result_slot(
        slot,
        ZqPromiseKeepAlive::Always,
        &[],
        |cx, res| match res {
            Ok(bytes) => ZqValue::typed_array(cx, &bytes),
            Err(e) => Err(cx.throw_internal(&e)),
        },
    )
}
```

Notes:
- `commit()` is thread-safe and wakes the parked loop.
- Dropping the last slot handle without commit wakes the engine so it can observe
  abandonment (no silent hang). Treat abandonment as terminal.
- `convert` runs on JS thread; `Err` rejects (pending JS exception wins).

## Pattern 2: Future executor (`promise_fut`)

Use when you already have a Rust async runtime.

```rust
#[zq_module(name = "myext", exports = [fetch_data])]
fn module_init(ctx: &ZqCtx) -> Result<(), ZqError> {
    ctx.set_default_executor(|fut| { tokio::spawn(fut); }); // fn pointer, no capture
    Ok(())
}

#[zq_function(name = "fetchData")]
fn fetch_data<'a>(ctx: ZqCtx<'a>, cc: ZqCallInfo<'a>) -> Result<ZqValue<'a>, ZqError> {
    let url = cc.arg_string(ctx, 0)?;
    ctx.promise_fut(
        ZqPromiseKeepAlive::Always,
        async move { fetch(url).await.map_err(|e| e.to_string()) }, // Result<T, E: Display>
        None, // Some(executor) overrides default for this call
        &[],
        |cx, body: String| ZqValue::new_string(cx, &body),
    )
}
```

Signature facts: `promise_fut(keep_alive, fut, spawn: Option<ZqExecutor>, roots, convert)`.
Future output is `Result<T, E>` (`E: Display + Send + 'static`); `Err` rejects.
Default executor is per runtime; first `set_default_executor` wins.

## Pattern 3: poll a slot/job (`promise_with_job`)

Use when JS should get a Promise but readiness is observed by polling.

```rust
let slot = ctx.new_result_slot::<Result<(), String>>()?;
let producer = slot.clone();
std::thread::spawn(move || { let _ = producer.commit(Ok(())); });

ctx.promise_with_job(ZqPromiseKeepAlive::Always, &[], move |cx| match slot.try_take() {
    ZqSlotTake::Value(Ok(())) => ZqJobStep::resolve(ZqValue::undefined()),
    ZqSlotTake::Value(Err(msg)) => ZqJobStep::reject(
        ZqValue::new_string(cx, &msg).unwrap_or_else(|_| ZqValue::undefined()),
    ),
    ZqSlotTake::Empty => ZqJobStep::Pending,
    ZqSlotTake::Abandoned => ZqJobStep::reject(
        ZqValue::new_string(cx, "worker abandoned").unwrap_or_else(|_| ZqValue::undefined()),
    ),
})
```

`promise_with_job` owns Promise + polling job. Handle `Abandoned` as terminal.

## Pattern 4: message stream to JS callbacks (`wake_channel` + `add_job`)

Use this when a producer pushes messages and JS should react by callback. A
wake-aware channel carries messages; a `ZqJob` drains and calls JS callbacks on
the JS thread.

```rust
enum Msg { Audio(Vec<f32>), Error(String) }

struct Pump { rx: std::sync::mpsc::Receiver<Msg>, on_audio: ZqRawValue }

impl ZqJob for Pump {
    fn run(&mut self, cx: ZqCtx<'_>) -> ZqPoll {
        loop {
            match self.rx.try_recv() {
                Ok(Msg::Audio(samples)) => { /* build JS value, call_event_handler */ let _ = (cx, samples); }
                Ok(Msg::Error(msg)) => { let _ = msg; }
                Err(std::sync::mpsc::TryRecvError::Empty) => return ZqPoll::Again,
                Err(std::sync::mpsc::TryRecvError::Disconnected) => return ZqPoll::Done,
            }
        }
    }
}

let (tx, rx) = cx.wake_channel::<Msg>();
cx.add_job(Pump { rx, on_audio: cb.raw() }, &[cb.raw()]); // roots!
let _ = tx.send(Msg::Audio(block)); // wakes loop
drop(tx); // wakes so job observes Disconnected
```

Rules:
- `send()`/drop wake automatically; do not use bare `mpsc::Sender`.
- Drain fully each tick (`try_recv` loop) because wakes coalesce.
- Use `ZqPoll::AgainNoHold` for idle listeners that must not keep process alive.
- `roots` must include every `ZqRawValue` the job can touch.

## Pattern 5: feed an async iterator (custom queue + waker)

This is the dead-hang hotspot. `AsyncIterResult::Wait` means "poll later"; only a
wake makes "later" happen.

```rust
struct FeedQueue { /* mutexed queue + done/error/stop */ }
struct FeedIter { queue: Arc<FeedQueue> }

impl ZqAsyncIterable for FeedIter {
    fn next<'a>(&mut self, cx: ZqCtx<'a>) -> Result<AsyncIterResult<'a>, ZqError> {
        if let Some(item) = self.queue.pop() { return Ok(AsyncIterResult::Value(item.to_js(cx)?)); }
        if let Some(err) = self.queue.error() { return Err(cx.throw_internal(&err)); }
        Ok(if self.queue.is_done() { AsyncIterResult::Done } else { AsyncIterResult::Wait })
    }
}

// JS thread: capture waker, then feed from producer thread.
let waker = cx.waker();
std::thread::spawn(move || {
    while let Some(item) = produce() {
        let keep = waker.notify(|| queue.push(item)); // mutate + wake
        if !keep { break; }
    }
    waker.notify(|| queue.finish()); // terminal state must also wake
});
cx.new_async_iterator(FeedIter { queue })
```

Why this shape: the queue owns data; `notify()` binds mutation and wake so they
cannot be split; `Wait` is non-blocking; terminal transitions (`finish/fail/stop`)
also wake; `ZqWaker` drop wakes as a safety net.

## Wake/activation checklist

- After `push`/`commit`/state-ready mutation: wake.
- After terminal mutation (`done`, `error`, `stop`, `Disconnected` producer drop): wake.
- Before returning `Wait`/`Pending`/`Again`, make sure some future event will wake.
- `ZqWakeSender`/`ZqWakeSyncSender`: wake on send + drop.
- `ZqWaker::notify`: preferred for custom queues.
- `ZqResultSlot::commit`: wakes; last-handle drop without commit also wakes.
- Never block JS thread inside `next()`/job poll to wait for data.

## Pitfalls (brief)

- **Wait without wake**: producer enqueues data, iterator returned `Wait`, loop is
  parked -> dead hang. Fix: `notify()`/wake channel.
- **Bare mpsc/custom queue**: message exists but no wake. Fix: `wake_channel` or `ZqWaker`.
- **Terminal state not woken**: queue marked done/error, consumer stuck on last `Wait`.
- **Blocking in `next()`/`run()`**: freezes JS thread. Return `Wait`/`Again` instead.
- **JS value crossed threads / `ZqCtx` stored**: UB or wrong context. Move Rust data only.
- **Missing roots**: callback/raw handle captured by job not passed to `add_job` roots
  or not GC-traced -> UAF/crash.
- **Wrong keep-alive mode**: `Again` keeps process alive; idle listener should use
  `AgainNoHold`. Promise wait uses `ZqPromiseKeepAlive`.
- **Forgot abandoned slot**: producer died without commit; handle as terminal error.
- **Re-registering listener stacks handlers**: drop/replace old sender/job so old
  subscription ends (`Disconnected`).
