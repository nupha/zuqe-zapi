# Writing Async Code with zapi

This guide covers how to run work off the JS thread, deliver results/data back,
and wake the engine so Promises, jobs, and async iterators actually make
progress.

Real references (read these before inventing a new shape):
- `~/workspace/demo_llm/aike-audio/src/lib.rs` (`on_thread`-style one-shot: result slot + worker thread + `promise_from_result_slot`)
- `~/workspace/demo_llm/aike-audio/src/stream.rs` (file feed -> async iterator, custom queue + `ZqWaker::notify`)
- `~/workspace/demo_llm/aike-audio/src/mic.rs` + `~/workspace/demo_llm/aike-audio/src/device_job.rs` (device messages -> `wake_channel` + `add_job` callback pump)
- `aike-gui/src/session.rs` (`promise_with_job` polling a `ZqResultSlot`)

## Mental model

zapi splits work into two planes:

- **Data/decision plane (your code):** produce Rust data on a worker thread;
  decide readiness on the JS thread (`AsyncIterResult::Value/Done/Wait`,
  `ZqJobStep::Pending/resolve/reject`, `ZqPoll::Again/AgainNoHold/Done`).
- **Wake/activation plane (engine):** the JS event loop parks when idle. It only
  polls again after a wake. Returning `Wait`/`Again` does **not** wake the loop.

Hard rules:
- `ZqCtx`/`ZqValue` are JS-thread-only and not `Send`. Never move them across
  threads and never store `ZqCtx`.
- Move only owned Rust/`Send` data across threads. Convert to JS values on the JS
  thread (`convert` closure / job poll / iterator `next`).
- Every cross-thread "state became ready" transition must wake the loop.
- JS handles used later must be rooted: pass as `roots` to
  `promise_*`/`add_job`, or keep them in GC-traced runtime state/payload.

## Facility selection rules

| You need | Use | Wake/settle behavior | Typical case |
| --- | --- | --- | --- |
| One background computation -> one Promise | `new_result_slot` + worker `commit` + `promise_from_result_slot` | `commit()` wakes; engine settles Promise; last-handle drop without commit wakes and abandons | read/decode file off JS thread (`aike-audio` one-shot) |
| One Rust `Future` -> one Promise | `promise_fut(keep_alive, fut, spawn, roots, convert)` | executor runs future; result is delivered through slot/wake path; `convert` on JS thread | async runtime / network call |
| Poll an external readiness source as a Promise | `promise_with_job(keep_alive, roots, poll)` | engine polls `ZqJobStep`; your producer must wake when it commits to the observed slot/state | GUI/session completion slot (`aike-gui`) |
| Producer thread pushes messages, JS drains callbacks | `wake_channel`/`wake_sync_channel` + `add_job` | sender wakes on `send()` and `Drop`; job drains with `try_recv()` and returns `Again`/`AgainNoHold` | microphone/audio error callback pump (`aike-audio` mic) |
| Producer feeds a custom queue, JS pulls as `for await` | `waker()` + `ZqWaker::notify` + `new_async_iterator` | `notify()` mutates+wakens; iterator returns `Wait` when empty and is polled after wake | file/streaming feed (`aike-audio` `AudioStream`) |
| Custom queue but need raw handle control | `wake_handle().share()` (`Arc<ZqWakeHandle>`) | call `wake()` after mutation; you own queue discipline | specialized multi-producer queue |
| Idle listener should not keep process alive | job returns `ZqPoll::AgainNoHold` | loop can exit when only this job is pending | event subscription |
| In-flight work must keep process alive | `ZqPromiseKeepAlive::Always` / `ZqPoll::Again` | prevents premature exit while work is pending | active request/worker reply |

Quick decision:
- Promise, one value: slot (`commit`) or `promise_fut`.
- Promise, custom poll loop: `promise_with_job`.
- Many values pushed to JS callbacks: `wake_channel` + `add_job`.
- Many values pulled by JS (`AsyncIterable`): custom queue + `ZqWaker` + `new_async_iterator`.
- Never bare `mpsc`/queue without wake.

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

`aike-audio` mic uses this: audio thread produces blocks, a wake-aware channel
carries messages, a `ZqJob` drains and calls JS callbacks on the JS thread.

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

Why this shape (from `aike-audio/src/stream.rs`): the queue owns data; `notify()`
binds mutation and wake so they cannot be split; `Wait` is non-blocking; terminal
transitions (`finish/fail/stop`) also wake; `ZqWaker` drop wakes as a safety net.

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
