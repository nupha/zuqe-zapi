# Async code and Promises

zapi async work comes in two shapes:

- **One-shot**: one value, one error, or one completion signal. It becomes a
  Promise.
- **Continuous**: many values over time. It becomes a callback stream or an async
  iterator. It is never a Promise.

Only owned Rust data that is `Send + 'static` may leave the JS thread. `ZqCtx`
and `ZqValue` are JS-thread-only: never store them and never move them to another
thread. Convert Rust data to JS values on the JS thread, in the `convert`
closure or in the job/iterator callback.

The event loop parks when it has nothing to do. Returning `Pending`, `Wait` or
`Again` does **not** wake it. A producer must wake the loop when state becomes
ready.

The demos below use `read_bytes`, `fetch`, `do_work`, `produce`, `Item::to_js`
and the queue/feed structs as stand-ins for your own code; every zapi call they
make is real.

## 1. Choose the right primitive

| situation                                                                 | use                                                    |
| ------------------------------------------------------------------------- | ------------------------------------------------------ |
| one value / error / completion signal, produced later                     | `promise_with_result_slot` — the default one-shot path |
| the value is already known when the call returns                          | `promise_with_result_slot`, commit before returning     |
| the work is already a Rust `Future` on an executor                        | `promise_with_future`                                          |
| completion is a condition you must poll; there is no single value to submit | `promise_with_job`                                     |
| many values over time, pushed to JS callbacks                             | `wake_channel` / `wake_sync_channel` + `add_job`        |
| many values over time, pulled by JS (`for await`)                         | `ZqWaker` + `new_async_iterator`                        |

Rules:

- **For a single signal or a single value, prefer the result slot.** It commits
  once, wakes the loop, and needs no queue or polling loop.
- **Use a channel or waker only when data is continuous** (an async generator, a
  stream, an event feed) — or to wake a polled condition, where the waker carries
  no data.
- **A Promise is one outcome.** Do not create a Promise per stream item; expose a
  callback or an async iterator instead.
- Do not block the JS thread. No `recv()`, `join()`, `block_on()` or sleep in a
  body, a job poll or an iterator's `next`.

## 2. `promise_with_result_slot` — one-shot results

This is the first choice for "one result will arrive later". The call creates the
Promise and the producer handle together:

```rust
let (promise, slot) =
    ctx.promise_with_result_slot::<Result<Vec<u8>, String>, _>(
        ZqPromiseKeepAlive::Always,
        &[], // JS values the convert closure needs later
        |cx, result| match result {
            Ok(bytes) => ZqValue::typed_array(cx, &bytes),
            Err(e) => Err(cx.throw_internal(&e)),
        },
    )?;
```

Keep `promise` for JS, move `slot` to whoever produces the value. A worker thread:

```rust
std::thread::spawn(move || {
    let result = std::fs::read(&path).map_err(|e| e.to_string());
    let _ = slot.commit(result); // stores the value and wakes the loop
});
Ok(promise)
```

Already-known value — commit it before returning:

```rust
let (promise, slot) =
    ctx.promise_with_result_slot::<f64, _>(ZqPromiseKeepAlive::Always, &[], |_cx, n| {
        Ok(ZqValue::number(n))
    })?;
let _ = slot.commit(42.0);
Ok(promise)
```

A completion signal is just another one-shot value; use `()`:

```rust
let (promise, slot) =
    ctx.promise_with_result_slot::<(), _>(ZqPromiseKeepAlive::Always, &[], |_cx, ()| {
        Ok(ZqValue::undefined())
    })?;
// later, once the condition is satisfied:
let _ = slot.commit(());
Ok(promise)
```

Rules:

- **Commit once.** `commit()` is thread-safe and wakes the parked loop. A second
  commit returns `Err(value)` and changes nothing. Need several producers?
  `slot.clone()` shares the slot; the first commit wins, the rest get their value
  back.
- **`convert` runs on the JS thread.** Build every JS value there. `Err` from
  `convert` rejects the Promise; a pending exception becomes the rejection reason.
- **Pass roots for later JS values.** Any JS value the `convert` closure will
  touch must be in `roots`; a missing root can be a use-after-free. The roots
  section below explains what to list and why.
- **Never leak the slot.** Dropping the last handle without a commit is a
  contract violation, not undefined behavior: the Promise can never settle, so
  debug builds assert to flag the lost producer and release builds reject it. For
  deliberate cancellation, commit a cancellation value (for example
  `Option::None`) and handle it in `convert`; do not rely on drop. (Rust cannot
  force a handle to be consumed; removing `Drop` would leak the slot and hang the
  Promise instead. If you want the runtime to own completion so there is no slot
  to drop, use `promise_with_future` or `promise_with_job`.)
- **`keep_alive`**: `Always` keeps the loop alive while the Promise is pending;
  `WhileObserved` lets an unobserved Promise stop keeping the process alive.

## 3. `promise_with_future` — one-shot from a Rust `Future`

Use this when the work is already a `Future` (an async HTTP client, a database
driver, a runtime task). Do not re-model it as a slot plus a thread.

```rust
#[zq_module(name = "myext", exports = [fetch_data])]
fn module_init(ctx: &ZqCtx) -> Result<(), ZqError> {
    // Once per runtime. First call wins.
    ctx.set_default_executor(|fut| {
        tokio::spawn(fut);
    });
    Ok(())
}

#[zq_function(name = "fetchData")]
fn fetch_data<'a>(ctx: ZqCtx<'a>, cc: ZqCallInfo<'a>) -> Result<ZqValue<'a>, ZqError> {
    let url = cc.arg_string(ctx, 0)?;
    ctx.promise_with_future(
        ZqPromiseKeepAlive::Always,
        async move { fetch(url).await.map_err(|e| e.to_string()) },
        None, // Some(spawn) overrides the default executor for this call
        &[],
        |cx, body: String| ZqValue::new_string(cx, &body),
    )
}
```

Rules:

- The future's output must be `Result<T, E>` with `E: Display + Send + 'static`.
  `Err` rejects the Promise; confirm the message is useful.
- `spawn: Option<ZqExecutor>` overrides the per-runtime default. The executor is
  `fn(Pin<Box<dyn Future<Output = ()> + Send + 'static>>)`.
- `convert` runs on the JS thread; pass `roots` for every JS value it touches —
  a missing root can be a use-after-free (see the roots section below).
- The future must not touch `ZqCtx` or `ZqValue`. Move owned Rust data in, and
  convert in `convert`.

## 4. `promise_with_job` — one-shot condition you poll

Use this when there is no single value to submit: completion is a condition you
must observe on JS ticks. Examples: "wait until this flag is set", "wait until
the socket is writable", "wait for a window to close".

```rust
use std::sync::{
    Arc,
    atomic::{AtomicBool, Ordering},
};

let ready = Arc::new(AtomicBool::new(false));
let producer_ready = Arc::clone(&ready);
let waker = cx.waker(); // carried to the producer; wakes without carrying data
std::thread::spawn(move || {
    do_work();
    waker.notify(|| producer_ready.store(true, Ordering::Release));
});

ctx.promise_with_job(ZqPromiseKeepAlive::Always, &[], move |_cx| {
    if ready.load(Ordering::Acquire) {
        ZqJobStep::resolve(ZqValue::undefined())
    } else {
        ZqJobStep::Pending
    }
})
```

For a deadline instead of an external event, report the next check time on every
poll and re-check it when polled (wakes can be early or spurious):

```rust
ctx.promise_with_job(ZqPromiseKeepAlive::Always, &[], move |cx| {
    let now = std::time::Instant::now();
    if now >= deadline {
        ZqJobStep::resolve(ZqValue::undefined())
    } else {
        cx.set_poll_hint((deadline - now).as_millis() as u64);
        ZqJobStep::Pending
    }
})
```

Rules:

- Return `ZqJobStep::Pending` while waiting; `resolve(v)` / `reject(v)` settle the
  Promise and end the poll.
- **`Pending` does not wake the loop.** The producer must wake it: `ZqWaker::notify`
  / wake-channel send or drop, or a `set_poll_hint` deadline.
- **Root every JS value a poll touches.** `roots` keeps them alive until the job
  ends; a missing root can be a use-after-free (see the roots section below).
- The waker carries no data here. If you have a value to deliver, use
  `promise_with_result_slot`; do not use a channel to push one value into a
  `promise_with_job` poll.
- Do not spin: a job that can never progress must not return `Pending` without a
  wake source.

## 5. `roots`: keep JS values alive until the job runs

Every `promise_*` call and `add_job` takes a list of JS values that the deferred
code may touch later:

- `promise_with_result_slot` / `promise_with_future` / `promise_with_job`:
  `roots: &[ZqValue<'cx>]`
- `add_job`: `roots: &[ZqRawValue]`

The engine copies those handles and marks them as GC roots until the job ends
(the Promise settles or is rejected; the job returns `Done` or is dropped).

**What roots means.** A `ZqValue` or `ZqRawValue` is only a handle. Holding one
in a Rust variable does not make the JS value reachable: the collector cannot see
into your closure, your `Send` payload, or a local. Without a root, a collection
between the call and the deferred callback can free the value while you still
hold its handle. `roots` is the explicit "these are still in use" list.

**What to pass.** Every JS value the deferred code will read or call:

- `promise_with_result_slot` / `promise_with_future`: every value the `convert` closure
  uses — a callback, `this`, a prototype, an options object;
- `promise_with_job`: every value any poll may use;
- `add_job`: every value the job may use, in raw form.

Values the code creates later (a fresh string, a new object) need no root. The
payload itself needs no root: it is Rust data carried by the slot or job.

The list has the same meaning for all three Promise constructors:
`promise_with_result_slot(..., &[cb], convert)`,
`promise_with_future(..., &[cb], convert)` and
`promise_with_job(..., &[cb], poll)`. `promise_with_future`'s future runs on the
executor, so it cannot capture JS values at all; its roots exist for `convert`.
`promise_with_job`'s poll runs on the JS thread and may use the rooted values on
every tick.

```rust
let cb = cc.arg(0);          // a JS function, reachable only through this call
let raw = cb.raw();
let (promise, slot) = ctx.promise_with_result_slot::<i32, _>(
    ZqPromiseKeepAlive::Always,
    &[cb],                   // root: convert will call it after this call returns
    move |cx, n| {
        let cb = ZqValue::from(raw); // reconstruct the handle in convert
        cb.invoke_str(cx, "notify", &[ZqValue::number(n as f64)])?;
        Ok(ZqValue::undefined())
    },
)?;
```

Without `&[cb]`, a collection before the commit can free the function;
`invoke_str` then reads a freed GC node. That is a use-after-free, not a JS
exception: debug builds assert in the collector, release builds may jump through
a garbage pointer. If some other JS path still holds the callback, it may happen
to stay alive — do not rely on that.

Rules:

- **Root before the first GC safepoint.** Build the list from values you already
  hold on the JS thread. Fetching a handle later and rooting it afterwards is too
  late: the collection may already have run.
- **Root exactly what is used.** Extra roots only keep memory alive until the job
  ends; they do not make anything more correct.
- **`roots` is copied at the call.** The slice may be local; the marked values
  stay alive until the job ends.
- **Never invent a `ZqRawValue`, and never pass a handle from another
  context/runtime.** Root values that came from this call's `ctx`.
- **`&[]` is correct only when the later code uses the Rust payload alone** and
  creates every JS value it needs from scratch.

## 6. Continuous streams — channels, not Promises

A stream delivers many values. Model it as one of:

- **push to JS callbacks**: a wake-aware channel drained by an `add_job` job;
- **pull by JS**: a custom queue plus `ZqWaker`, consumed by an async iterator
  (`for await`).

Never wrap a stream in a Promise — use a callback job or an async iterator.

### 6.1 Push to JS callbacks (`wake_channel` + `add_job`)

```rust
enum Msg {
    Audio(Vec<f32>),
    Error(String),
}

struct Pump {
    rx: std::sync::mpsc::Receiver<Msg>,
    on_audio: ZqRawValue,
}

impl ZqJob for Pump {
    fn run(&mut self, cx: ZqCtx<'_>) -> ZqPoll {
        loop {
            match self.rx.try_recv() {
                Ok(Msg::Audio(samples)) => {
                    let value = match ZqValue::typed_array(cx, &samples) {
                        Ok(v) => v,
                        Err(_) => return ZqPoll::Done,
                    };
                    cx.call_event_handler(
                        ZqValue::from(self.on_audio),
                        ZqValue::undefined(),
                        &[value],
                        "audio",
                    );
                }
                Ok(Msg::Error(msg)) => {
                    let _ = cx.call_event_handler(
                        ZqValue::from(self.on_audio),
                        ZqValue::undefined(),
                        &[ZqValue::new_string(cx, &msg).unwrap_or_else(|_| ZqValue::undefined())],
                        "error",
                    );
                }
                // Drain everything: wakes coalesce.
                Err(std::sync::mpsc::TryRecvError::Empty) => return ZqPoll::Again,
                Err(std::sync::mpsc::TryRecvError::Disconnected) => return ZqPoll::Done,
            }
        }
    }
}

let (tx, rx) = cx.wake_channel::<Msg>();
cx.add_job(
    Pump {
        rx,
        on_audio: cb.raw(),
    },
    &[cb.raw()], // every JS value the job can touch
);
let _ = tx.send(Msg::Audio(block)); // wakes the loop
drop(tx); // wakes again, so the job observes Disconnected
```

Rules:

- `send()` and dropping the sender both wake; a bare `mpsc::Sender` does not.
- Use `wake_sync_channel(bound)` when the producer must block instead of growing
  an unbounded queue.
- Drain with a `try_recv` loop each tick; wakes can be coalesced.
- Return `ZqPoll::Again` while the stream is live; `ZqPoll::Done` on terminal
  state. For an idle listener that must not keep the process alive, use
  `ZqPoll::AgainNoHold`.
- Every JS handle the job uses must be in `roots`; the job payload itself is not
  traced. A missing root can be a use-after-free (see the roots section above).

### 6.2 Pull by JS (`ZqWaker` + `new_async_iterator`)

```rust
use std::sync::{Arc, Mutex};

struct Feed {
    items: Mutex<Vec<Item>>,
    done: Mutex<bool>,
    error: Mutex<Option<String>>,
}

struct FeedIter {
    feed: Arc<Feed>,
}

impl ZqAsyncIterable for FeedIter {
    fn next<'a>(&mut self, cx: ZqCtx<'a>) -> Result<AsyncIterResult<'a>, ZqError> {
        if let Some(item) = self.feed.items.lock().unwrap().pop() {
            return Ok(AsyncIterResult::Value(item.to_js(cx)?));
        }
        if let Some(e) = self.feed.error.lock().unwrap().clone() {
            return Err(cx.throw_internal(&e));
        }
        if *self.feed.done.lock().unwrap() {
            return Ok(AsyncIterResult::Done);
        }
        Ok(AsyncIterResult::Wait)
    }
}

// JS thread: capture the waker, then feed from the producer.
let feed = Arc::new(Feed::new());
let waker = cx.waker();
let producer_feed = Arc::clone(&feed);
std::thread::spawn(move || {
    while let Some(item) = produce() {
        // Mutate and wake in one call; no data travels through the waker.
        waker.notify(|| producer_feed.items.lock().unwrap().push(item));
    }
    // Terminal states wake too.
    waker.notify(|| *producer_feed.done.lock().unwrap() = true);
});
cx.new_async_iterator(FeedIter { feed })
```

Rules:

- `AsyncIterResult::Wait` means "poll me later"; it does not wake the loop.
  `ZqWaker::notify` mutates and wakes in one call, so a push cannot forget the
  wake.
- Wake on terminal transitions too: done, error, stop, or the producer ending.
- `next` must not block. Return `Wait` for "nothing yet".
- The waker is `Send` and may cross threads; `ZqCtx` and `ZqValue` may not.
- Implement `on_return` when `return()` needs cleanup; the iterator is released
  after `return()` or when an in-flight `next` settles.

## 7. Keep-alive: always vs while observed

| primitive                  | value                    | meaning                                                     |
| -------------------------- | ------------------------ | ----------------------------------------------------------- |
| `promise_*`                | `ZqPromiseKeepAlive::Always`        | pending work keeps the process alive              |
| `promise_*`                | `ZqPromiseKeepAlive::WhileObserved` | exit is allowed when nothing observes the Promise |
| `add_job`                  | `ZqPoll::Again`          | pending work keeps the process alive                        |
| `add_job`                  | `ZqPoll::AgainNoHold`    | idle listener does not keep the process alive               |

Use `Always` for real in-flight work and `WhileObserved` for optional results.
Use `Again` while a job is actively waiting; `AgainNoHold` for a subscription
that should not by itself keep the program running.

## 8. Checklist

Before returning a Promise or queueing a job:

- validate arguments and `this` synchronously; create the Promise only after the
  request is accepted;
- move only owned Rust data off the JS thread;
- convert to JS values on the JS thread;
- list every JS value the `convert` / poll / job will touch in `roots`, before
  the first GC safepoint; a missing root can be a use-after-free, not a JS
  exception;
- commit the result slot exactly once, or settle the poll;
- make sure a parked loop will be woken (result commit, waker, channel send/drop,
  or `set_poll_hint`);
- never block the JS thread.

## 9. Pitfalls

| pitfall                                                       | consequence                                            | fix                                                                 |
| ------------------------------------------------------------- | ------------------------------------------------------ | ------------------------------------------------------------------- |
| channel/waker used to deliver one value                       | needless queue and polling code                        | use `promise_with_result_slot` and `commit` once                    |
| a Promise per stream item                                     | leak, ordering problems, no backpressure               | one callback job or one async iterator for the stream               |
| `Pending` / `Wait` / `Again` with no wake source              | the loop parks forever                                 | wake on every state change; `set_poll_hint` for deadlines           |
| bare `mpsc` / custom queue without wake                       | lost wakeup, dead hang                                 | `wake_channel`, or `ZqWaker::notify`                                |
| terminal state changed without waking                         | consumer stuck on the last `Wait`/`Again`              | wake on done / error / stop / producer drop                         |
| dropping an uncommitted result slot                           | debug assert; release rejects the Promise              | commit a value or a cancellation value                              |
| blocking inside a body, poll or `next`                        | freezes the JS thread                                  | return `Pending` / `Wait` / `Again`                                 |
| JS value or `ZqCtx` sent to a worker                          | use-after-free / wrong context                         | move `Send` data only; convert on the JS thread                     |
| JS value used by `convert` / a poll / a job missing from `roots` | can be a use-after-free: debug GC assert, release crash or corruption; never a JS exception | pass every value the deferred code touches in `roots`             |
| fetching a handle after a GC safepoint, then rooting it        | the value may already be freed; the root is too late   | snapshot the handle and pass it at the `promise_*`/`add_job` call  |
| roots taken from another context / invented `ZqRawValue`        | wrong object marked; the real one is freed             | root only handles produced by this call's `ctx`                    |
| `promise_with_future` without an executor                             | the call fails                                         | `set_default_executor` once per runtime, or pass `spawn`            |
| `set_poll_hint` set once and never re-checked                 | late or spurious wake, wrong timeout behavior          | re-check the deadline on every poll and re-arm the hint             |
| producer stops without marking done/error                  | consumer re-polls once, then waits forever           | set the terminal flag in a final `notify` before the producer ends  |
