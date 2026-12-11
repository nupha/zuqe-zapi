---
name: zapi-write-extension-module
description: How to write a zapi native extension module (cdylib) - project setup, the proc macros, the module init hook, classes and inheritance, every kind of function, argument validation, errors, binary data, async and thread jobs, threading, and GC tracing. Needs only the zuqe-zapi crate; includes a compilable starter template. Read before creating or modifying a zapi extension.
---

# Writing a zapi extension

A zapi extension is a `cdylib` the JS runtime loads and calls through a
generated C ABI. You write ordinary Rust plus a few proc macros; they
generate the glue, the export list, and the module entry point. You never write
FFI code.

This document is about writing extensions. It explains the framework only as far
as you need it to make correct choices.

## 1. Setup

### Cargo.toml

`crate-type = ["cdylib"]` is not optional: without it the host has nothing to
`dlopen`. The **file name** produced by `[lib] name` is what the host opens, so it
is public API - keep it stable, and mind the platform prefix (`lib` on
Linux/macOS, none on Windows).

`zuqe_zapi` declares the contract it speaks: `ffi::ZQ_ABI_VERSION` (binary
layout) and `ffi::ZQ_API_VERSION` (capability tier), currently 4 and 1. A host
accepts a window of its own; outside it the import is refused with a version
mismatch. Which window, and the exact message, is host policy.

```toml
[package]
name = "zapi_myext"
version = "0.1.0"
edition = "2024"

[lib]
name = "myext"                 # -> myext.dll / libmyext.so / libmyext.dylib
crate-type = ["cdylib"]        # required

[dependencies]
# The version whose ABI/API the host accepts. The macros come from the same
# crate (`zuqe_zapi::macros`, on by default); do not add `zuqe_zapi_macros`
# yourself - `zuqe_zapi` pins the release it pairs with.
zuqe_zapi = "0.6.0"
```

### Layout

```text
myext/
├── Cargo.toml
├── src/
│   ├── lib.rs            # the #[zq_module] entry point + #[zq_function] exports
│   └── ... other files
├── types/
│   └── myext.d.ts        # the TS declaration; named after [lib] name
└── ... other files
```

### The type declaration

`types/myext.d.ts` is a required deliverable and the source of truth for the JS
API. Hand-write it next to the Rust code it describes, so the two version
together. Name it after `[lib] name`: `myext.d.ts`, not `libmyext.d.ts` and not
the crate name.

Declare the module under the name JS imports it by, then declare every export
inside:

```ts
declare module "myext" {
  /** Options bag. `?` means the caller may omit the key. */
  export interface OpenOptions {
    /** Model directory. Required - there is no default. */
    dir: string;
    /** Worker threads. Defaults to one less than the logical CPU count. */
    numThreads?: number;
    /** Backend to use. Defaults to "cpu". */
    provider?: "cpu" | "cuda";
  }

  /** One result row. */
  export interface Hit {
    score: number;
    text: string;
  }

  export class Recognizer {
    private constructor();
    /** Async, because loading a model is slow. */
    static open(options: OpenOptions): Promise<Recognizer>;
    /** Synchronous once open. Throws `TypeError` on a bad argument. */
    recognize(path: string): Hit[];
    /** Releases native resources. Safe to call twice. */
    close(): void;
  }

  /** The linked native library version. */
  export function version(): string;
}
```

What to keep straight:

- **A Promise in the signature means the Rust body returned one.** A method is
  neither "sync" nor "async" - it is whatever the body returns. `open` above wraps
  a `promise_*` call; `recognize` is a plain body.
- **`?` is not "has a default".** It means the caller may omit it. If your Rust
  code rejects `null`, do not write `string | null` here.
- **Mark a throwing constructor `private`.** When `constructor` only throws and
  instances come from a static factory, JS should not be able to call `new`.
- **A union of string literals** documents an enum argument; the Rust side must
  reject anything else with a `RangeError`.
- **Declare only what the module really exposes.** A member listed here that JS
  does not have is a lie nothing will catch.

When you add an export in Rust, add it here in the same change.

### Build and run

```sh
cargo build          # debug while developing; `--release` when you ship
```

Everything past the build is the **host's** territory - how it locates the
library, what the import specifier looks like, whether the mapping outlives the
call. The ABI guarantees only this: the host `dlopen`s the file, probes the
`zq_module_abi` marker (the packed ABI/API version, so an extension built
against an unsupported ABI is refused before its entry runs), finds
`zq_module_register`, and hands it a `ZqApi` table plus the dylib path.
`#[zq_module]` templates that whole entry point - the marker, ABI handshake,
`ZqModuleInfo` descriptor, `module_path()` - so you write none of it. For the
mechanics, read the macro's generated code. Use the host that ships with your
target engine (the zuqe engine's `zjs` example is one) and follow its docs for
the loading rules.

- **Develop in debug.** A debug host turns a memory bug into an assertion instead
  of silent corruption; ship a release build once it is clean.
- `cargo build` caches. After an edit, rebuild the extension and restart the host
  process - a loaded library is not reloaded.
- `ReferenceError: module '...': zapi ABI/API version N mismatch` at import means
  your `zuqe_zapi` version falls outside the window the host accepts.

## 2. The proc macros

Seven attribute macros and one derive, all re-exported as `zuqe_zapi::macros`
(on by default via the `macros` feature), so they are imported from the same
crate as the runtime types (`ZqCtx`, `ZqValue`, `ZqCallInfo`, `ZqError`, ...).
The module keeps them apart from the runtime names:

```rust
use zuqe_zapi::macros::{zq_class, zq_class_impl};
use zuqe_zapi::{ZqCallInfo, ZqCtx, ZqError, ZqValue};
```

Import them per file rather than once in `lib.rs` - a new module that forgets its
own `use` line will not compile, and that is the intended failure. Import only
what that file uses.

One name to watch: `#[derive(ZqGcTrace)]` is re-exported as
`zuqe_zapi::macros::ZqGcTrace` next to the `ZqGcTrace` _trait_ it implements
(`zuqe_zapi::ZqGcTrace`). They share a name but live in different namespaces, so
both can be in scope at once. Most extensions hand-write
`impl ZqGcTrace for ...` and never use the derive.

| Macro                                                                  | Use for                                                                                                                                                                                                                                        | Shape                                                                                                     |
| ---------------------------------------------------------------------- | ---------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------- | --------------------------------------------------------------------------------------------------------- |
| `#[zq_module(name, version = "1.2.3", exports = [...], finalize = f)]` | one per module                                                                                                                                                                                                                                 | `fn module_init()` or `fn module_init(ctx: &ZqCtx) -> Result<(), ZqError>`                                |
| `#[zq_function(name = "js", magic = N)]`                               | a free function                                                                                                                                                                                                                                | `fn f<'a>(ctx: ZqCtx<'a>, cc: ZqCallInfo<'a>) -> Result<ZqValue<'a>, ZqError>`                            |
| `#[zq_export(name = "js")]`                                            | a value computed at module load                                                                                                                                                                                                                | `fn f<'a>(ctx: ZqCtx<'a>) -> Result<ZqValue<'a>, ZqError>`                                                |
| `#[zq_class(name = "Cls", payload = T, …)]`                            | a JS class; only `name` is required. `payload` omitted = a stateless class (chapter 5.1); optional extras: `payload_no_gc` (chapter 11), `extends` (5.1), `prototype_members` (5.2), `instance_call = path` (5.1, uncommon: callable instances) | on `struct Cls;`                                                                                          |
| `#[zq_class_impl]`                                                     | the class body                                                                                                                                                                                                                                 | on the inherent `impl Cls`; holds `fn constructor`, `#[zq_method]`, `#[zq_static_method]`                 |
| `#[zq_method(name = "...", get, set, magic = N)]`                      | an instance method (on the prototype)                                                                                                                                                                                                          | inside `#[zq_class_impl]`: `fn f<'a>(ctx: ZqCtx<'a>, cc: ZqCallInfo<'a>) -> Result<ZqValue<'a>, ZqError>` |
| `#[zq_static_method(name = "...", get, set, magic = N)]`               | a static method (on the constructor)                                                                                                                                                                                                           | same shape as `#[zq_method]`                                                                              |
| `#[derive(ZqGcTrace)]`                                                 | mark every field of a payload struct                                                                                                                                                                                                           | on `struct Payload` (chapter 11)                                                                          |

Rules:

- A `#[zq_class]` must be paired with a `#[zq_class_impl]` in the same module.
- Method names in Rust are normally `CamelCase` because they _are_ the JS names;
  override with `name = "jsName"`.
- `#[zq_method]` / `#[zq_static_method]` `name` supports three forms:
  - omitted: the Rust method identifier is the JS property name.
  - `name = "jsName"`: a normal string property key.
  - `name = "[Symbol.xxx]"`: a Symbol-keyed property. Use the exact bracket form
    `[Symbol.<name>]` (for example `"[Symbol.asyncIterator]"`,
    `"[Symbol.toStringTag]"`). The symbol name must be identifier-like
    (`[A-Za-z_$][A-Za-z0-9_$]*`). This works for instance and static methods.
- The `#[zq_module]` function is always the init hook, whatever it is called.
- Anything not listed in `exports` does not exist in JS.
- `exports` is normally an inline list; it can also name a `const`/`static`
  `[ZqFieldDef; _]` slice (`exports = MY_EXPORTS`) when the list lives in
  another file or is composed with `#[cfg]` - spell each entry as
  `myfn::item()` / `MyClass::item()` in that form.
- `#[zq_module(finalize = ...)]` runs once per runtime at teardown and must not
  call any JS API.

Naming: the context parameter is `ctx`, the call info is `cc` (`_cc` when
unused). In a `trace` implementation the trace context is `gcx`.

### The smallest module

```rust
use zuqe_zapi::macros::{zq_function, zq_module};
use zuqe_zapi::{ZqCallInfo, ZqCtx, ZqError, ZqValue};

#[zq_function(name = "version")]
fn version<'a>(ctx: ZqCtx<'a>, _cc: ZqCallInfo<'a>) -> Result<ZqValue<'a>, ZqError> {
    ZqValue::new_string(ctx, "1.0.0")
}

#[zq_module(name = "myext", exports = [version])]
fn module_init() {}
```

A complete skeleton - Cargo.toml, `lib.rs`, `myext.d.ts`, and a smoke script - is in
chapter 15; the sections below explain the pieces it uses.

### Module setup goes in the init hook

The `#[zq_module]` entry point, its init hook, `exports`, `finalize`, and
`module_path` are covered in chapter 6. In short: the hook runs once per runtime
before any exported function, and only names in `exports` exist in JS.

### `magic`: one body, several JS names

`magic` stamps an `i32` on the call, read in the body as `cc.magic()`. Stack the
attribute and branch on it.

```rust
// tx.commit(), tx.rollback() and tx.abort() are the same code path.
#[zq_method(name = "commit", magic = 0)]
#[zq_method(name = "rollback", magic = 1)]
#[zq_method(name = "abort", magic = 1)]     // an alias, same body
fn commit_or_rollback<'a>(ctx: ZqCtx<'a>, cc: ZqCallInfo<'a>) -> Result<ZqValue<'a>, ZqError> {
    let kind = if cc.magic() == 0 { JobKind::Commit { .. } } else { JobKind::Rollback };
    // ...
}
```

The same works on a free function; `exports` still lists it once and every
stacked name is published (4.3).

- Names must be unique within one stack; a duplicate is a compile error.
- `magic` defaults to `0`.
- Use it only when the operations are genuinely the same work.

`magic` doubles as an identifier. A native function cannot capture, so when each
registered callback needs its own state, store a small `i32` beside the callback
and recover it with `cc.magic()`; otherwise the function acts on whichever
instance registered last.

## 3. Per-runtime state

**A runtime is one JS engine instance.** One `cdylib` can be loaded into several
runtimes in the same process, and each load is independent. Your `static`s are
shared by all of them, so a plain `static` cannot hold per-runtime data - one
runtime would overwrite another's, and a callback one runtime registered could be
delivered to another.

`ZqRuntimeState<S>` holds **one `S` per runtime** and routes each call to the
right one. You never handle runtime identity yourself.

Use it when a JS value must outlive the call that delivered it and no object
owns it: a runtime-wide log handler, a listener set up before any object exists,
or any callback you keep so a later native event can reach it.

If a class payload can own the value, prefer the payload - it is traced for free
and dies with the object. If the value is only needed within one call, there is
nothing to store.

```rust
use std::collections::HashMap;
use zuqe_zapi::*;

#[derive(Default)]
struct State {
    log_handler: Option<ZqRawValue>,
    listeners: HashMap<String, ZqRawValue>,
}

impl ZqGcTrace for State {
    /// Mark every JS value reachable from here - that is the whole contract.
    fn trace(&self, gcx: &mut ZqGcTraceCtx) {
        if let Some(cb) = self.log_handler {
            let _ = gcx.mark(cb);
        }
        for cb in self.listeners.values() {
            let _ = gcx.mark(*cb);
        }
    }
}

static STATE: ZqRuntimeState<State> = ZqRuntimeState::new();

fn with_state<R>(ctx: ZqCtx, f: impl FnOnce(&mut State) -> R) -> R {
    STATE.with(ctx, f)
}

fn set_log_handler(ctx: ZqCtx, cb: ZqValue) -> Result<(), ZqError> {
    if !cb.is_callable() {
        return Err(ctx.throw_type("`handler` must be a function"));
    }
    let raw = cb.raw();
    with_state(ctx, |st| st.log_handler = Some(raw));
    Ok(())
}

fn emit(ctx: ZqCtx, msg: ZqValue) {
    let cb = with_state(ctx, |st| st.log_handler);
    if let Some(cb) = cb {
        ctx.call_event_handler(ZqValue::from(cb), ZqValue::undefined(), &[msg], "log");
    }
}

/// Runtime teardown. Must not call any JS API.
unsafe extern "C" fn finalize_runtime(rt: *mut ZqRuntime) {
    STATE.finalize(rt);
    // Last runtime out turns off the lights.
    if STATE.is_empty() {
        shutdown_process_wide_thing();
    }
}

#[zq_module(name = "myext", exports = [setLogHandler], finalize = finalize_runtime)]
fn module_init() {}
```

| call                    | does                                                                                                                                       |
| ----------------------- | ------------------------------------------------------------------------------------------------------------------------------------------ |
| `ZqRuntimeState::new()` | declares the slot; `const`, so it works in a `static`                                                                                      |
| `STATE.with(ctx, f)`    | runs `f` against the calling runtime's `S`, creating it on first use; the first use on a thread also installs that runtime's GC trace hook |
| `STATE.finalize(rt)`    | drops that runtime's `S`; call from the module `finalize` hook                                                                             |
| `STATE.is_empty()`      | true once no runtime holds state, i.e. the last one is gone                                                                                |

- `S` must be `Default + ZqGcTrace`. A struct of plain Rust data needs only an
  empty `trace`.
- The closure must not re-enter the same slot or trigger a collection. It panics
  with a name rather than hanging. Touching other slots is fine.
- Validate stored callbacks. A stored non-function fails silently: delivery finds
  it uncallable and drops every event with no diagnostic.

Nothing allocates until the first `with`, so declaring several slots is free.

## 4. Defining a function

A free function is the simplest thing a module exports. Two macros cover the
export itself: `#[zq_function]` for a callable, `#[zq_export]` for a value built
once at module load. Every exported item is listed in
`#[zq_module(exports = ...)]`; a function that is not listed does not exist in JS.

### 4.1 A callable export (`#[zq_function]`)

```rust
use zuqe_zapi::macros::{zq_function, zq_module};
use zuqe_zapi::{ZqCallInfo, ZqCtx, ZqError, ZqValue, ZqValueType};

#[zq_function(name = "add")]
fn add<'a>(ctx: ZqCtx<'a>, cc: ZqCallInfo<'a>) -> Result<ZqValue<'a>, ZqError> {
    let a = cc.arg(0);
    let b = cc.arg(1);
    if a.kind() != ZqValueType::Number || b.kind() != ZqValueType::Number {
        return Err(ctx.throw_type("`a` and `b` must be numbers"));
    }
    Ok(ZqValue::number(a.to_f64(ctx)? + b.to_f64(ctx)?))
}

#[zq_module(name = "myext", exports = [add])]
fn module_init() {}
```

- The signature is fixed:
  `fn f<'a>(ctx: ZqCtx<'a>, cc: ZqCallInfo<'a>) -> Result<ZqValue<'a>, ZqError>`.
- `name` defaults to the Rust function name; `exports` must list the item or its
  `item()` form in a table.
- The body runs on the JS thread. `cc` is the only way to read arguments and
  `this`; validate them (chapter 8).
- The published function has `length` 0 — the macro has no arity attribute. Do
  not rely on `fn.length`; validate what the script passes.
- A panic in the body aborts the process. Return `Err(ctx.throw_*)` (chapter 9).

The macro also generates:

- `add::call(ctx, cc)` — runs this body directly from Rust;
- `add::trampoline()` — the C ABI body, for `ZqValue::new_function` when the
  function must be attached to an object (chapter 7.2);
- `add::item()` / `add::items()` — the `ZqFieldDef`(s) for a table `exports`.

### 4.2 A value export (`#[zq_export]`)

```rust
#[zq_export(name = "VERSION")]
fn version<'a>(ctx: ZqCtx<'a>) -> Result<ZqValue<'a>, ZqError> {
    ZqValue::new_string(ctx, env!("CARGO_PKG_VERSION"))
}
```

`#[zq_export]` exports a value, not a generated function: the body takes only
`ctx`, runs once when the module namespace is created after the init hook, and
every import of the module sees the same value. The body itself is not callable
from JS; the exported binding holds whatever value it returned.

It generates `item()` / `items()` for `exports`; there is no `call` or
`trampoline`, because a value is built once rather than called.

### 4.3 Several JS names for one body (`magic`)

Stack `#[zq_function]` attributes on one Rust function. Each name becomes a
separate export, and `cc.magic()` tells the body which one was called:

```rust
#[zq_function(name = "version", magic = 0)]
#[zq_function(name = "versionAlias", magic = 1)]
fn version<'a>(ctx: ZqCtx<'a>, cc: ZqCallInfo<'a>) -> Result<ZqValue<'a>, ZqError> {
    match cc.magic() {
        0 => version_object(ctx),
        _ => ZqValue::new_string(ctx, "alias"),
    }
}
```

Names in one stack must be unique; a duplicate is a compile error. Use this only
when the names really are the same operation. The same idea works for methods.

### 4.4 Internal Rust helpers

Only names in `exports` exist in JS. A plain Rust helper with no macro is
internal: exported bodies can call it, scripts cannot.

## 5. Defining a class

A class is a pair: `#[zq_class]` declares it on a marker struct, and
`#[zq_class_impl]` holds its constructor and members. This chapter covers the
class itself: payloads, construction, inheritance, callable instances, and
prototype members. Member-level patterns (value returns, accessors, callbacks)
are in chapter 7.

### 5.1 A class with state

The payload struct holds native state. Access it through `with_payload` /
`with_payload_mut`, which take a closure and keep the borrow scoped to that
closure so a foreign `this` becomes a `TypeError` instead of a crash.

```rust
pub(crate) struct DbPayload {
    worker: Worker,
    path: String,
}

// `payload_no_gc` is an optimization, not a default. Add it only when no field
// can hold a JS value; unsure? leave it off (chapter 11).
#[zq_class(name = "Database", payload = DbPayload, payload_no_gc)]
pub struct JsDatabase;

#[zq_class_impl]
impl JsDatabase {
    /// Throw unless construction goes through the factory.
    fn constructor<'a>(ctx: ZqCtx<'a>, _cc: ZqCallInfo<'a>) -> Result<ZqValue<'a>, ZqError> {
        Err(ctx.throw_type("use `await Database.open(path)` instead of `new Database()`"))
    }

    #[zq_static_method(name = "open")]
    fn open<'a>(ctx: ZqCtx<'a>, cc: ZqCallInfo<'a>) -> Result<ZqValue<'a>, ZqError> {
        let path = cc.arg_string(ctx, 0)?;
        JsDatabase::new_instance(ctx, DbPayload { worker: Worker::spawn(), path })
    }

    #[zq_method]
    fn close<'a>(ctx: ZqCtx<'a>, cc: ZqCallInfo<'a>) -> Result<ZqValue<'a>, ZqError> {
        JsDatabase::with_payload(cc.this(), |p| p.worker.shutdown())
            .ok_or_else(|| ctx.throw_type("not a Database"))?;
        Ok(ZqValue::undefined())
    }
}
```

`JsDatabase::with_payload` / `with_payload_mut` return `None` for anything that
is not an instance.

**Inside the closure, touch only the payload's Rust data.** The borrow must not
cross a GC safepoint or re-enter the module:

- no JS or engine call — `call`/`invoke`/`new_*`, property access, `add_job`, and
  `ctx.throw_*` too (building the error object allocates). Anything that takes a
  `ZqCtx` counts, apart from pure accessors such as `module_path()`;
- no `take_payload` — it frees the payload the borrow points at;
- nothing that can run extension code again (a getter, a thenable, a job tick).

At a safepoint the collector traces the payload through a shared reference. With
a live `&mut` that is aliasing UB, and a JS handle moved out of the payload in
between is no longer seen by the trace, so the collector may free it while the
raw handle you kept still points at it. Snapshot what you need, then do
JS-facing work outside:

```rust
// right: copy out inside the closure, then call JS outside
let path = JsDatabase::with_payload(cc.this(), |p| p.path.clone())
    .ok_or_else(|| ctx.throw_type("not a Database"))?;
let v = ctx.call_function(cb, ZqValue::undefined(), &[])?;
JsDatabase::with_payload_mut(cc.this(), |p| {
    p.last_seen = Some(v.raw());      // `last_seen` = whatever your payload has
})
.ok_or_else(|| {
    ctx.throw_type("not a Database");
})?;
```

The borrow guard makes such a violation fail loudly in debug builds (and the
generated trace asserts it never observes a borrowed payload), turning a rare
use-after-free into an immediate abort. Release builds compile the check out;
the rule still holds.

**Borrow checklist** — every `with_payload*` closure must:

- touch only the payload's own Rust data (no `ZqCtx` call, no JS value built);
- never `take_payload` or otherwise detach the payload;
- return owned/copied data, not a reference that outlives the closure;
- not re-enter the module (no callback, getter or job that can run your code).

Any method may return a Promise - a method is not "sync" or "async", it just
returns whatever the body returns (see 7.4).

- **A class can be stateless.** `#[zq_class(name = "Marker")]` with no `payload`
  generates a one-argument `Marker::new_instance(ctx)`; the constructor builds
  one directly. Nothing is traced or freed per instance.
- **To release the payload early, `take_payload`.** On an explicit `close()`,
  `JsDatabase::take_payload(ctx, cc.this())` hands you the boxed `DbPayload` and
  detaches it: the instance keeps no payload afterwards (its finalizer and GC
  trace see null), so dropping the `Box` frees the worker now instead of at GC.
  After a `take_payload`, later methods see `with_payload(...) == None` - an
  "already closed" `TypeError` comes free.

#### Inheritance

`extends = Base` names another `#[zq_class]` as the parent. The host chains both
sides at registration, so a child instance finds every parent member and
`Child.__proto__ === Base`.

```rust
#[zq_class(name = "Transaction", payload = TxPayload, extends = JsDatabase)]
pub struct JsTransaction;
```

```js
const t = await Database.open("db");
t.close(); // inherited from Database
t instanceof Database; // true — instanceof walks the prototype chain
Database.isOpen(t); // inherited static
```

- **Declaration order does not matter.** The child may be declared, exported or
  registered before its parent; the host links them once both are known.
- **`Base` must itself be a `#[zq_class]`** from the same extension. A parent
  from another dylib cannot be named: the child is registered as a class
  **without** a parent, and nothing warns you — no member of the class you meant
  is inherited.
- **A class with no `extends` is an ordinary root class.** Its prototype inherits
  `Object.prototype`, so a `Root` instance still reaches `hasOwnProperty`,
  `toString` and the rest of `Object.prototype`.
- **This is member-lookup inheritance, not `super`.** A `#[zq_method]` body is
  Rust and has no `super` syntax: a child that needs the parent's behaviour
  calls it by name — `JsDatabase::close(ctx, cc)` — rather than `super.close()`.
- **Payloads are independent.** `extends` chains prototypes; it does not make
  the child a valid `Base` for `Base::payload`. Give the child its own payload,
  or a shared one, deliberately.
- The reverse direction needs nothing: `class Derived extends NativeBase` in a
  script already works, because the constructor trampoline derives the instance
  prototype from `new_target.prototype`.

#### Callable instances (`instance_call`) - uncommon

**Uncommon pattern.** JS class instances are not callable by default, and most
APIs are easier to discover, type and debug as normal methods. Reach for
`instance_call` only when the object **is** the operation:

- a prepared-query handle: `const q = new Query(db, "select ..."); q(1, "x")`
- an RPC / FFI stub: `const dev = new Device("usb0"); dev(0x01, buf)`
- a cursor/stream handle that is advanced by calling it

Everything else should be a method: `c.increment(5)`, not `c(5)`.

An instance can be callable: `const h = new Handle(...); h(args)`. Declare the
hook with `instance_call = path`; the host wires it into the instance's `[[Call]]`.
`cc.this()` is the instance, so payload access is the same as in any method.

```rust
use std::cell::Cell;

struct Counter {
    n: Cell<i64>,
}

#[zq_class(name = "Counter", payload = Counter, payload_no_gc, instance_call = counter_call)]
pub struct JsCounter;

#[zq_class_impl]
impl JsCounter {
    fn constructor<'a>(ctx: ZqCtx<'a>, cc: ZqCallInfo<'a>) -> Result<ZqValue<'a>, ZqError> {
        let start = if cc.is_empty() {
            0
        } else {
            cc.arg_i32(ctx, 0)? as i64
        };
        JsCounter::new_instance(
            ctx,
            Counter {
                n: Cell::new(start),
            },
        )
    }
}

fn counter_call<'a>(ctx: ZqCtx<'a>, cc: ZqCallInfo<'a>) -> Result<ZqValue<'a>, ZqError> {
    JsCounter::with_payload(cc.this(), |p| {
        let step = if cc.is_empty() {
            1
        } else {
            cc.arg_i32(ctx, 0)? as i64
        };
        p.n.set(p.n.get() + step);
        Ok(ZqValue::number(p.n.get() as f64))
    })
    .unwrap_or_else(|| Err(ctx.throw_type("not a Counter")))
}
```

```js
const c = new Counter(10);
c(); // 11
c(5); // 16
```

- **`instance_call` does not make the class callable.** `Foo()` still throws (`must be
called with new`); construction is `new Foo(...)` through `call`.
- **Instances are callable, not constructors.** `new handle(...)` is rejected by
  the engine before the hook runs.
- The hook returns whatever the call should produce; it may be a Promise like any
  other method.

### 5.2 Prototype members and internal classes

**Declare members. Installing them at runtime is the fallback, not the way to
write it.** Work down this list and stop at the first that fits:

|     | form                                      | use when                                            |
| --- | ----------------------------------------- | --------------------------------------------------- |
| 1   | `#[zq_method]` / `#[zq_static_method]`    | the name is a literal — always the default          |
| 2   | `#[zq_class(prototype_members = T)]`      | names come from a table you own and it is a `const` |
| 3   | `ctx.class_install_prototype_members(..)` | the names only exist once the host is running       |

Step 3 is a fallback because it is the only one of the three that can be wrong in
ways the compiler cannot see. It is a runtime call, so a name that collides with
something already installed throws _after_ the members before it have landed —
the class ends up half-built. A declared member or a `const` table is installed
while the class is being set up, so a collision refuses the whole class instead
of leaving it patched. A name known at compile time also has exactly one place to
be wrong; a runtime table has the table, the dispatcher, and whatever computed
the magic.

Reach for step 3 only when the names genuinely arrive from the host — a
reflection table over a foreign API, a config file, a plugin manifest. The test
to apply is: _could this table be a `const`?_ If yes, it should be.

**Register the class yourself, exactly once.** `register` / `register_id` always
allocate a **new** class id, so a class is registered once per runtime: either
list it in `exports` (the host registers it before your hook runs) or register it
in `module_init` - never both, and never per call. Exporting it _and_ calling
`register_id` leaves the second prototype unreachable, because `new_instance`
resolves to the first registration. A class whose members are installed at
runtime is therefore normally **internal**: not exported, registered in the hook,
handed to JS through the functions that return its instances.

```rust
#[zq_class(name = "Element")]                  // not in `exports`
pub struct JsElement;

#[zq_module(name = "myext", exports = [new_element])]
fn module_init(ctx: &ZqCtx) -> Result<(), ZqError> {
    let class_id = ctx.register_class(JsElement::class_def())?;   // the `&self` form
    ctx.class_install_prototype_members(class_id, &[
        ZqMember::method("flex", style_op::trampoline(), 0),       // name, body, magic
        ZqMember::const_int("RESERVED", 7),
    ])?;
    Ok(())
}

#[zq_function(name = "newElement")]
fn new_element<'a>(ctx: ZqCtx<'a>, _cc: ZqCallInfo<'a>) -> Result<ZqValue<'a>, ZqError> {
    JsElement::new_instance(ctx)
}
```

`register_id` wants a `ZqCtx` by value, so it belongs in a body; in the hook you
hold `&ZqCtx` and reach for `ctx.register_class(...)` (or `*ctx`).

`ZqCtx::class_prototype` takes the id `register_class` returned:

```rust
let class_id = JsElement::register_id(ctx)?;      // `register` throws the id away
let proto = ctx.class_prototype(class_id)?;
```

The two table forms:

```rust
// a `&'static [ZqMemberDef]` const, spliced in at compile time
#[zq_class(name = "Element", prototype_members = STYLE_MEMBERS)]
pub struct JsElement;

// or installed at runtime, for names only known once the host runs
ctx.class_install_prototype_members(class_id, &[
    ZqMember::method("flex", style_op::trampoline(), 0),
    ZqMember::method("w", style_op::trampoline(), 1),
])?;
```

Whatever the form, `magic` is yours to assign and `cc.magic()` hands it back, so
the dispatcher reads the same order the names came from and there is no second
numbering to keep in step. Keep the names and the dispatch in one table:

```rust
pub const STYLES: &[StyleDef] = &[def(c"flex", Style::Fixed(StyleOp::Flex)), /*…*/];

// one line, magic == index, arity from the variant
pub const STYLE_MEMBERS: [ZqMemberDef; STYLES.len()] =
    to_members(STYLES, style_op::trampoline());
```

`to_members` is your own ten-line `const fn` over that table - it has to know your
`StyleDef`. What zapi does provide is the last step: `member_fields` (in
`zuqe_zapi::member`) turns a `&[ZqMemberDef]` into the `ZqFieldDef` array the macro
splices in, so you never write that conversion by hand:

```rust
use zuqe_zapi::ffi::ZqMemberDef;      // the const form lives in `ffi`

pub const STYLE_MEMBERS: &[ZqMemberDef] = &[
    ZqMemberDef::method(c"flex", style_op::trampoline(), 0, 0),  // name, body, arity, magic
    ZqMemberDef::method(c"w", style_op::trampoline(), 0, 1),
    ZqMemberDef::const_int(c"COUNT", 2),
    ZqMemberDef::const_str(c"TAG", c"element"),
];
```

Note the two arities: `ZqMemberDef::method` (const form) takes an explicit `arity`,
while `ZqMember::method` (runtime form) does not - it is 3 arguments,
`(name, body, magic)`.

Prefer step 1 over step 2 where it fits: a handful of individually written methods
read better as `#[zq_method]` fns, where the compiler checks each signature. Step
2 is for a surface that is _already_ a table — a list of styles, a state enum, a
descriptor list — so that adding an entry is one line in the table you maintain
anyway.

`register_id` exists only because `Cls::register` returns `()`. Prefer
`register` unless you need the id.

**Names must be new.** Both forms refuse a name the class already has, and the
refusal is the point rather than a fallback:

```rust
#[zq_class(name = "Tabled", prototype_members = T)]   // T claims "declared"
struct Tabled;
#[zq_class_impl]
impl Tabled {
    #[zq_method(name = "declared")] fn declared(...) { }   // a TypeError, by name
}
```

```
TypeError: member 'declared' is declared twice on class id 42
```

A name may appear once across everything a class declares:

| collision                                                                                        | refused by                     |
| ------------------------------------------------------------------------------------------------ | ------------------------------ |
| twice in one table                                                                               | the host, at install           |
| a table name vs `#[zq_method]`                                                                   | the host, at class init        |
| a table name vs `#[zq_static_method]`                                                            | the host, at class init        |
| a `#[zq_method]` vs `#[zq_static_method]`                                                        | **the macro, at compile time** |
| a name the prototype already owns                                                                | the host, at install           |
| a reserved name — `constructor` on the prototype, `length`/`name`/`prototype` on the constructor | the host, at class init        |

**Why refuse when the engine could replace.** The engine's ordinary redefine
path (`define_property`, via `check_define_prop_flags`) does replace a
configurable property, and zapi members are installed configurable — so an
overwrite would be _possible_. It is refused on purpose: a name appearing twice
in your own class is almost always a mistake, and silently keeping the last one
hides it.

At the layer underneath it is not even a choice. `define_lazy_property` appends
a slot rather than merging, so a duplicate would leave the shape and the value
table disagreeing on how many slots there are — silent corruption. It now
returns `Err` on an existing name rather than asserting, which is why this
refusal reaches a `TypeError` with the member's name in it instead of a
debug-build abort.

A class registered twice by the same extension gets **two** class ids, and
`new_instance` resolves to the first — so a second `register_id` plus a second
install lands on a different prototype than the first. Install once.

## 6. Defining a module

A module is the unit the host loads. One `#[zq_module]` function marks the entry
point, and `exports` lists everything JS can see.

### 6.1 The entry point

```rust
#[zq_module(
    name = "myext",
    version = "1.2.3",          // optional; defaults to CARGO_PKG_VERSION
    exports = [add, VERSION, Handle],
    finalize = finalize
)]
fn module_init(ctx: &ZqCtx) -> Result<(), ZqError> {
    // ...
    Ok(())
}
```

- `name` is a label; the host decides the import specifier (chapter 14).
- `version` is diagnostic, not a compatibility axis.
- `exports` lists functions, classes, and values. An item not listed does not
  exist in JS.
- The function is always the init hook, whatever it is named.
- `finalize = f` names a teardown hook, normally
  `unsafe extern "C" fn(*mut ZqRuntime)`, called once per runtime.

### 6.2 The init hook

Whatever the module must set up before any exported function runs goes here. Two
signature forms, both always registered:

- `fn module_init()` - a registered no-op; it is still called. Use it when there
  is nothing to set up.
- `fn module_init(ctx: &ZqCtx) -> Result<(), ZqError>` - real init logic. Note
  the **reference**: the generated trampoline passes `&ctx`, not a `ZqCtx`.

**When it runs.** During that module's evaluation, synchronously, on the JS
thread. By then the host has already registered every exported class (a
`#[zq_class]` export is registered in a pre-pass, so it exists before your hook),
and it publishes the remaining exports right after the hook returns. So the hook
runs before any exported function can be called, and before a `#[zq_export]`
value is built - which makes it the place to prepare what those need.

**How many times.** One call per module record:

| situation                                                     | calls                                                                                                                                |
| ------------------------------------------------------------- | ------------------------------------------------------------------------------------------------------------------------------------ |
| one `import`, or many imports of the same file in one runtime | **1** - the cache is keyed by the canonical `file://` URL, so relative, absolute and symlinked spellings collapse to one record      |
| the same file imported by two runtimes in one process         | **1 per runtime** - dlopen happens once, each runtime registers the library independently                                            |
| a host that registers the same file twice by hand             | dlopen still happens once, but a second module record appears and imports resolve to the first - which hook ran becomes host-defined |

"Once" therefore means **once per runtime**, not once per process and not once
per `import` statement.

**What belongs in it.** Anything that needs this runtime, done once, before the
first call:

```rust
#[zq_module(name = "myext", exports = [new_element], finalize = finalize)]
fn module_init(ctx: &ZqCtx) -> Result<(), ZqError> {
    // 1. name the async executor if you use `promise_with_future` (your runtime's spawn)
    ctx.set_default_executor(spawn_on_my_runtime);

    // 2. register internal classes, and install members whose names are data
    let class_id = ctx.register_class(JsElement::class_def())?;
    ctx.class_install_prototype_members(class_id, &[ZqMember::const_int("LIMIT", 7)])?;

    // 3. seed per-runtime state, and remember where the library was loaded from
    let dir = zuqe_zapi::module_path()
        .and_then(|p| std::path::Path::new(p).parent().map(|d| d.to_path_buf()));
    STATE.with(*ctx, |st| st.module_dir = dir); // `ZqCtx` is `Copy`
    Ok(())
}
```

(`STATE` is a `ZqRuntimeState` slot, chapter 3; `JsElement` an internal class,
5.2.)

Do **not** block in it: the hook sits inside module evaluation, so slow init
delays the import. Start a thread, or install a job, and let the exported API
report readiness.

**If it returns `Err`.** The import fails, and the record is marked errored, so
later imports in that runtime rethrow the same failure instead of retrying -
while the classes registered in the pre-pass are already present. The host
reports the failure its own way; anything you threw inside the hook never reaches
JS. A hook that cannot fail needs no recovery story; one that can leaves the
runtime in a state neither side can clean up. Prefer moving fallible work into a
function that runs on first use.

The other common items: `set_default_executor` when you use `promise_with_future` (7.4),
an internal class you need but do not export (`ctx.register_class(...)`), and
initial per-runtime state (chapter 3).

### 6.3 The finalize hook

`finalize = f` registers a hook that runs once per runtime that imported the
module, when that runtime is torn down. The hook is normally
`unsafe extern "C" fn(*mut ZqRuntime)` and receives the runtime's identity
handle; the JS heap is no longer usable, so do not call any JS API.

```rust
unsafe extern "C" fn finalize(rt: *mut ZqRuntime) {
    STATE.finalize(rt);      // drop this runtime's per-runtime state
}
```

Drop native state here. A panic in `finalize` aborts the process, like any other
trampoline (chapter 9).

### 6.4 Module path and bundled resources

`zuqe_zapi::module_path()` returns the path the host resolved for this library
(`None` if it gave none). Its parent directory is where bundled resources live;
resolve against it, never against the current working directory. Call it once in
`module_init` and cache the directory in per-runtime state.

## 7. Code patterns

### 7.1 Returning values

| JS value                | how                                                                            |
| ----------------------- | ------------------------------------------------------------------------------ |
| `undefined`             | `Ok(ZqValue::undefined())`                                                     |
| `null`                  | `ZqValue::null()`                                                              |
| `true` / `false`        | `ZqValue::bool(b)`                                                             |
| number                  | `ZqValue::number(1.5)` or `ZqValue::int32(1)`                                  |
| string                  | `ZqValue::new_string(ctx, "hi")?`                                              |
| object                  | `ZqValue::new_object(ctx)?`                                                    |
| object with a prototype | `ZqValue::new_object_with_proto(ctx, proto)?`                                  |
| array                   | `ZqValue::new_array(ctx, &[a, b])?`                                            |
| bytes                   | `ZqValue::typed_array(ctx, &data)?` (chapter 7.3)                              |
| `Error`                 | `ZqValue::new_error(ctx, ZqErrorType::Type, "msg")?` then `ctx.throw_value(e)` |
| a native function       | `ZqValue::new_function(ctx, item::trampoline(), "name", magic)?`               |

Filling an object:

```rust
let obj = ZqValue::new_object(ctx)?;
obj.set_property_str(ctx, "size", ZqValue::number(meta.len() as f64))?;
obj.set_property_str(ctx, "name", ZqValue::new_string(ctx, &p.path)?)?;
Ok(obj)
```

### 7.2 Properties, accessors, and callbacks

`#[zq_method(get)]` / `#[zq_method(set)]` make a method a property accessor, so it
reads as a field:

```rust
#[zq_method(get, name = "rootNode")]
fn root_node<'a>(ctx: ZqCtx<'a>, cc: ZqCallInfo) -> Result<ZqValue<'a>, ZqError> { /* ... */ }

#[zq_method(set, name = "pageScale")]
fn set_page_scale<'a>(ctx: ZqCtx<'a>, cc: ZqCallInfo) -> Result<ZqValue<'a>, ZqError> {
    let factor = cc.arg_f64(ctx, 0)?;
    // ... apply it ...
    Ok(ZqValue::undefined())      // setters return undefined
}
```

Prefer an accessor over a `getX()` method when the value is a plain attribute:
`tree.rootNode` beats `tree.getRootNode()`.

**Method name forms (`#[zq_method]` / `#[zq_static_method]`).**

```rust
#[zq_method]                                    // JS: obj.doWork()
fn doWork<'a>(...) -> ... { /* ... */ }

#[zq_method(name = "clear")]                    // JS: obj.clear()
fn js_clear<'a>(...) -> ... { /* ... */ }

#[zq_method(name = "[Symbol.asyncIterator]")]  // JS: obj[Symbol.asyncIterator]()
fn async_iter<'a>(...) -> ... { /* ... */ }

#[zq_static_method(name = "[Symbol.toStringTag]", get)] // JS: Cls[Symbol.toStringTag]
fn to_string_tag<'a>(...) -> ... { Ok(ZqValue::new_string(ctx, "MyClass")?) }
```

For Symbol keys, `name` must be exactly `"[Symbol.<name>]"` (brackets included),
for example `"[Symbol.iterator]"` or `"[Symbol.asyncIterator]"`. A normal string
name remains a normal string property.

**A property is one body.** Two methods that publish the same JS name are a
compile error (`publishes the JS name 'tag' twice`), so a getter/setter pair is
one function marked `get, set`; the setter's value arrives as `cc.arg(0)`, and an
empty argument list means the getter ran:

```rust
#[zq_method(name = "lastSeen", get, set)]
fn last_seen<'a>(ctx: ZqCtx<'a>, cc: ZqCallInfo<'a>) -> Result<ZqValue<'a>, ZqError> {
    if !cc.is_empty() {                       // setter
        let v = cc.arg(0).raw();
        JsDatabase::with_payload_mut(cc.this(), |p| {
            p.last_seen = Some(v);
        })
        .ok_or_else(|| ctx.throw_type("not a Database"))?;
        return Ok(ZqValue::undefined());
    }
    let last_seen = JsDatabase::with_payload(cc.this(), |p| p.last_seen)
        .ok_or_else(|| ctx.throw_type("not a Database"))?;
    match last_seen { // getter
        Some(raw) => Ok(ZqValue::from(raw)),
        None => Ok(ZqValue::undefined()),
    }
}
```

Reading fields off an object JS handed you:

| need                | call                                                     |
| ------------------- | -------------------------------------------------------- |
| a string field      | `obj.get_string_str(ctx, "k")? -> Option<String>`        |
| a number field      | `obj.get_f64_str(ctx, "k")? -> Option<f64>`              |
| a bool field        | `obj.get_bool_str(ctx, "k")? -> Option<bool>`            |
| a nested object     | `obj.get_object_str(ctx, "k")? -> Option<ZqValue>`       |
| a nested array      | `obj.get_array_str(ctx, "k")? -> Option<ZqValue>`        |
| required string     | `obj.get_property_str(ctx, "k")?` (throws if absent)     |
| presence            | `obj.has_property_str(ctx, "k")?`                        |
| call a method on it | `obj.invoke_str(ctx, "method", &[a, b])?`                |
| build an array      | `ZqValue::new_array(ctx, &[a, b])?`, or `push` in a loop |

The three typed readers are not symmetric, and the difference bites:
`get_string_str` is a **strict** read (a number in a string field is a
`TypeError`), while `get_f64_str` and `get_bool_str` **coerce** (`"5"` -> `5.0`).
Absent and `nullish` both give `None`.

`new_function` is how you attach a native function as a value on an object you
are building - the only way to put one there:

```rust
let f = ZqValue::new_function(ctx, js_accept::trampoline(), "accept", magic)?;
obj.set_property_str(ctx, "accept", f)?;
```

The result is callable but carries no `prototype` object, so `x instanceof
thatFn` throws (`operand 'prototype' property is not an object`) - expose a real
class when JS has to test membership.

### 7.3 Binary data

For anything crossing as raw bytes - audio, images, blobs, wire protocols. JS
represents these as ArrayBuffer and the typed arrays.

| direction              | call                                                                                                                 |
| ---------------------- | -------------------------------------------------------------------------------------------------------------------- |
| bytes -> JS            | `ZqValue::typed_array(ctx, &data)?` for `&[i8]`, `&[u8]`, `&[i16]`, `&[u16]`, `&[i32]`, `&[u32]`, `&[f32]`, `&[f64]` |
| bytes -> a chosen view | `ZqValue::new_buf(ctx, ZqBufKind::TypedArrayUint8, &bytes)?`, `new_array_buffer(ctx, &bytes)?`                       |
| JS -> bytes            | `val.buf_bytes(ctx)? -> Vec<u8>` (throws when the value is not a buffer)                                             |
| what did JS pass?      | `val.get_buf_type(ctx)? -> Option<ZqBufKind>`                                                                        |

Reading one JS handed you - check the kind first, then read the view's bytes:

```rust
#[zq_function(name = "sumU8")]
fn sum_u8<'a>(ctx: ZqCtx<'a>, cc: ZqCallInfo<'a>) -> Result<ZqValue<'a>, ZqError> {
    let v = cc.arg(0);
    match v.get_buf_type(ctx)? {
        Some(ZqBufKind::TypedArrayUint8) => {
            let bytes = v.buf_bytes(ctx)?;        // the view's bytes, copied out
            Ok(ZqValue::number(bytes.iter().map(|b| *b as f64).sum()))
        }
        Some(other) => Err(ctx.throw_type(&format!("expected a Uint8Array, got {other:?}"))),
        None => Err(ctx.throw_type("expected a Uint8Array")),
    }
}
```

- `get_buf_type` is `None` for anything that is not a buffer at all, and
  `Some(kind)` otherwise - an `ArrayBuffer` is `Some(ZqBufKind::ArrayBuffer)`,
  **not** a typed array, so pin the exact kind you accept.
- `buf_bytes` returns exactly the bytes of the **view**. A `Uint8Array` over the
  first three bytes of a `Float64Array` gives you those three bytes, not the
  backing buffer.
- `ZqBufKind` covers `ArrayBuffer`, `SharedArrayBuffer`, `DataView` and every
  typed array, including `BigInt64`/`BigUint64`/`Float16`.

Building one - the element type picks the JS class, and only eight exist:

```rust
#[zq_function(name = "makeF32")]
fn make_f32<'a>(ctx: ZqCtx<'a>, cc: ZqCallInfo<'a>) -> Result<ZqValue<'a>, ZqError> {
    let arr = cc.arg(0);
    let len = arr.length(ctx)?;
    let mut out: Vec<f32> = Vec::with_capacity(len);
    for i in 0..len {
        out.push(arr.get_index(ctx, i as u32)?.to_f64(ctx)? as f32);
    }
    ZqValue::typed_array(ctx, &out)               // -> Float32Array
}
```

- `typed_array` takes `&[T]` for `T` in `i8 u8 i16 u16 i32 u32 f32 f64`
  (`ZqTypedArrayElem` is sealed: no structs, no `i64`, no `f16`). For a
  `BigInt64Array`, a `Float16Array`, or a `DataView`, pass raw bytes to `new_buf`
  with the `ZqBufKind` you want.
- It **copies**. The JS buffer never aliases your `Vec`: a later mutation on
  either side is invisible to the other, so copy back explicitly when the data is
  meant to be shared.
- Bytes are host-native endianness (little-endian on every mainstream target). A
  wire format with a fixed byte order needs its own conversion, not a cast.

### 7.4 Async code (Promises, jobs, streams)

Async work has two shapes:

- **one-shot**: one value, one error, or one completion signal -> a Promise;
- **continuous**: many values over time -> a callback stream or an async iterator,
  never a Promise.

Pick the primitive by where the result comes from:

| situation                                             | call                                                                                     |
| ----------------------------------------------------- | ---------------------------------------------------------------------------------------- |
| one value / error / completion signal, produced later | `promise_with_result_slot(keep_alive, roots, convert)` -> `(promise, slot)`; commit once |
| the value is already known                            | same, commit before returning                                                             |
| the work is already a Rust `Future`                   | `promise_with_future(keep_alive, fut, spawn, roots, convert)`                                     |
| completion is a polled condition, not a value         | `promise_with_job(keep_alive, roots, poll)` -> `ZqJobStep`                                |
| many values over time                                 | wake channel + `add_job`, or `ZqWaker` + `new_async_iterator`                             |

Rules:

- **For a single signal or value, use the result slot.** Do not use a channel or
  waker to deliver one value.
- **Channel/waker are for continuous data**, or to wake a polled condition where
  no data travels.
- `commit()` wakes the parked loop. Dropping the last uncommitted slot is a
  contract violation, not undefined behavior: debug builds assert, release builds
  reject the Promise. For deliberate cancellation, commit a cancellation value
  and handle it in `convert` instead of relying on drop.
- Need several producers? `slot.clone()` shares the slot; the first commit wins.
- `Pending`, `Wait` and `Again` do not wake the loop; a producer must wake it.
- `convert` runs on the JS thread; pass every JS value it touches in `roots`
  (the `roots` argument is the explicit mark list for deferred work). A missing
  root can be a use-after-free, not a JS exception; root before the first GC
  safepoint.
- Never block the JS thread.

One-shot result:

```rust
let (promise, slot) = ctx.promise_with_result_slot::<Vec<u8>, _>(
    ZqPromiseKeepAlive::Always,
    &[],
    |cx, bytes| ZqValue::typed_array(cx, &bytes),
)?;
std::thread::spawn(move || {
    let _ = slot.commit(read_bytes());
});
Ok(promise)
```

Rust `Future` (name the executor once per runtime):

```rust
ctx.set_default_executor(|fut| { tokio::spawn(fut); }); // in module init
ctx.promise_with_future(
    ZqPromiseKeepAlive::Always,
    async move { fetch(url).await.map_err(|e| e.to_string()) },
    None, // Some(spawn) overrides the default for this call
    &[],
    |cx, body: String| ZqValue::new_string(cx, &body),
)
```

Polled condition (`Pending` does not wake; the waker only wakes, it carries no
data):

```rust
let ready = Arc::new(AtomicBool::new(false));
let waker = cx.waker();
let flag = Arc::clone(&ready);
std::thread::spawn(move || {
    do_work();
    waker.notify(|| flag.store(true, Ordering::Release));
});
ctx.promise_with_job(ZqPromiseKeepAlive::Always, &[], move |_| {
    if ready.load(Ordering::Acquire) {
        ZqJobStep::resolve(ZqValue::undefined())
    } else {
        ZqJobStep::Pending
    }
})
```

Continuous streams never use a Promise — they use a wake channel + `add_job`
for push, or `ZqWaker` + `new_async_iterator` for pull:

```rust
// push to JS callbacks: wake on send/drop, drain try_recv in the job
let (tx, rx) = cx.wake_channel::<Msg>();
cx.add_job(Pump { rx }, &[cb.raw()]);

// pull by JS: wake on every push and terminal transition
let waker = cx.waker();
std::thread::spawn(move || {
    while let Some(item) = produce() {
        waker.notify(|| queue.lock().unwrap().push(item));
    }
    waker.notify(|| *done.lock().unwrap() = true);
});
cx.new_async_iterator(FeedIter { queue })
```

(`read_bytes`, `fetch`, `do_work`, `produce`, `Pump`, `FeedIter` and the queue
stand for your own code; every zapi call shown is real.)

Keep-alive: `ZqPromiseKeepAlive::Always` / `WhileObserved` for Promises;
`ZqPoll::Again` / `AgainNoHold` for jobs. Use `cx.set_poll_hint(ms)` for timed
waits, and re-check the deadline on every poll.

Long-form patterns for these cases are in [async.md](./async.md).

## 8. Arguments

Every parameter needs an explicit, strict check.

1. **Only `undefined` means omitted.** `cc.arg(n)` yields `undefined` past the
   end of the list. `null` is a value: under a strict type it is a `TypeError`,
   never a default.
2. **Type mismatch -> `TypeError`.** Check `kind()` before converting.
3. **Right type, illegal value -> `RangeError`.**
4. **Validate before side effects**, and the whole argument list before
   acquiring anything.
5. **Name the parameter**: `` `timeout` must be a positive integer ``.
6. **No implicit coercion, truncation, or clamping.** Reject `"5"` for a number,
   `1.5` for an integer, `Infinity` for a size.

```rust
// wrong: coerces, defaults, silently truncates
let timeout = cc.arg(0).to_f64(ctx).unwrap_or(30.0) as i32;

// right: `arg_f64` is a ToNumber coercion, so reject a non-number first
let timeout = if cc.arg(0).is_undefined() { 30 } else {
    let v = cc.arg(0);
    if v.kind() != ZqValueType::Number {
        return Err(ctx.throw_type("`timeout` must be a number"));
    }
    let f = v.to_f64(ctx)?;          // may be NaN/Infinity - checked below
    if !f.is_finite() || f.fract() != 0.0 || f <= 0.0 {
        return Err(ctx.throw_range("`timeout` must be a positive integer"));
    }
    f as i32
};
```

Readers: `cc.arg(n)`, `arg_f64`, `arg_i32`, `arg_bool`, `arg_string`,
`arg_enum(ctx, n, &["a", "b"], "mode")`, `cc.is_empty()`, `cc.len()`, `cc.this()`,
`cc.args()`. A missing argument is `undefined` and therefore not a member of
`allowed`: an optional enum parameter needs `"undefined"` in its list. Note what they really are: `arg_f64`/`arg_i32`/`arg_bool` are
coercions (`ToNumber` / `ToInt32` / `ToBoolean`), not type checks; `arg_string`
is a strict read (a non-string leaves a pending `TypeError`, chapter 8's trap
below); `arg_enum` is strict and produces a `RangeError`.

Options objects: reject a non-object with a `TypeError`, then read each key and
treat only `undefined` as absent.

### The `string_read_utf8` trap

`string_read_utf8` is a **strict read**, and on failure it leaves a `TypeError`
pending on the context. Swallow that `Err` and the next native call that returns
`Ok` will trip an assertion - a confusing crash far from the cause.

| you want                          | use                                                  |
| --------------------------------- | ---------------------------------------------------- |
| the value is known to be a string | `string_read_utf8`, propagate with `?`               |
| coerce, like `String(x)`          | `coerce_string`                                      |
| tolerate a non-string             | `try_string_read_utf8` (clears it, returns `Option`) |

## 9. Errors

`ctx.throw_*` raises a typed JS error and returns a marker, so it composes with
`?`:

```rust
let n = value.ok_or_else(|| ctx.throw_range("out of range"))?;
```

| helper                     | JS error         |
| -------------------------- | ---------------- |
| `ctx.throw_type(msg)`      | `TypeError`      |
| `ctx.throw_range(msg)`     | `RangeError`     |
| `ctx.throw_reference(msg)` | `ReferenceError` |
| `ctx.throw_syntax(msg)`    | `SyntaxError`    |
| `ctx.throw_uri(msg)`       | `URIError`       |
| `ctx.throw_eval(msg)`      | `EvalError`      |
| `ctx.throw_internal(msg)`  | `InternalError`  |
| `ctx.throw_aggregate(msg)` | `AggregateError` |
| `ctx.throw(kind, msg)`     | any of the above |

- `Err(ZqError)` from a body means "a JS exception is already pending".
- **Never swallow an error.** Not with `let _ =`, not with `.ok()`, not with
  `.unwrap_or_default()`. Propagate with `?` - in a `promise_*` convert closure
  the pending exception becomes the rejection reason; in an ordinary body it
  propagates.
- The one exception: `let _ = gcx.mark(raw)` inside `trace`, which has no error
  channel and cannot fail.
- The one legitimate place to clear an exception is where you cannot propagate
  it. Use `call_event_handler`, which does it for you.
- To throw a rich error object, build it and raise it:
  `ctx.throw_value(ZqValue::new_error(ctx, ZqErrorType::Type, "msg")?)?`.
- **A panic is not an error - it kills the process.** The generated trampolines
  are `extern "C"`, so an unwind cannot cross them: a `panic!`, `unwrap()`,
  `expect()` or out-of-bounds index inside a body, `finalize` hook or `trace`
  aborts with `panic in a function that cannot unwind` (verified: exit 134, and a
  JS `try { } catch` never sees it). Return `Err(ctx.throw_*)` instead, and only
  `unwrap()` on data no script can influence.
- `throw_*` takes `&str`: build a message with `&e.to_string()` rather than
  passing the error itself.

## 10. Threading

1. **JS values never cross a thread boundary.** Workers move Rust data only;
   convert on the JS thread.
2. **`ZqCtx` is valid for the current tick only.** Never store one - take it as a
   parameter each time.
3. **Everything JS-facing runs on the JS thread**: building values, property
   access, calling functions. A `convert` closure is the designated place.
4. **Wake the loop when a parked consumer has work.** One-shot results wake via
   `commit`; a polling job needs a wake source (`ZqWaker` or a channel send/drop)
   or `set_poll_hint`; `Pending` / `Wait` / `Again` alone never wake.
5. **Keep per-runtime data per-runtime** - use `ZqRuntimeState` (chapter 3), not
   a bare `static` or `thread_local!`.

## 11. GC tracing

The collector sees only the JS heap. A `ZqRawValue` (an integer handle) stored
in your Rust struct is invisible to it, so an unmarked one is unreachable as far
as the collector is concerned and gets freed while you still hold it.

Native code can hold a JS value in three places, and each needs its own answer to
"who marks it?":

| holds JS values in          | marked by                                                |
| --------------------------- | -------------------------------------------------------- |
| a class payload             | the class, automatically - unless you write `payload_no_gc` |
| a pending Promise or job    | you, by listing every handle in the `roots` argument     |
| a `static` / `thread_local` | you, via `ZqRuntimeState` (chapter 3)                    |

### Does this field need a mark?

1. Does it hold a `ZqRawValue` (directly, or inside an `Option`/`Vec`/`Box`)?
   Then it needs a mark. No exceptions.
2. Is that JS value reachable from JS by any other path right now? If not, the
   mark is the _only_ thing keeping it alive - the usual case for a callback
   passed as an argument, since the object literal holding it was temporary.
3. Unsure? It needs a mark.

> A field needs a mark if it stores a `ZqRawValue` **and** nothing else keeps
> that JS value reachable.

`String`, integers, `bool`, `f64`, pointers, `Sender`/`Receiver` and `Arc` never
need one.

### Marking a class payload

```rust
#[zq_class(name = "Database", payload = DbPayload)]   // note: no payload_no_gc
pub struct JsDatabase;

impl ZqGcTrace for DbPayload {
    fn trace(&self, gcx: &mut ZqGcTraceCtx) {
        if let Some(raw) = self.on_change { let _ = gcx.mark(raw); }
    }
}
```

Or `#[derive(ZqGcTrace)]` on the payload, which marks every field and forwards
through `Option`, `Vec` and `Box`. The derive needs **named** fields: a tuple or
newtype payload needs a hand-written `impl ZqGcTrace for ...`.

The trace runs at GC safepoints, through a shared reference to the payload. Keep
`with_payload*` closures free of JS/engine calls so a trace can never observe a
live borrow (§5.1).

**`payload_no_gc` is an optimization, not a default.** A traced payload is always
correct; an untraced one is an assertion you are making. Omitting it costs a
per-instance indirect call per collection, so leave it off unless you have
checked every field - and everything reachable through them - and confirmed none
can hold a JS value.

The two mistakes are not symmetric:

| choice                              | cost when wrong      |
| ----------------------------------- | -------------------- |
| traced payload holding no JS value  | a little time        |
| untraced payload holding a JS value | **the process dies** |

So the attribute is a reviewable claim ("nothing here is a JS value"). Adding a
`ZqRawValue` later without removing it turns the claim into a lie that nothing
will tell you about.

### Passing roots to a promise or job

A closure, a future or a `ZqJob` payload is opaque to the collector. Every JS
handle the deferred code touches must be listed in `roots`:

- `promise_with_result_slot`, `promise_with_future`, `promise_with_job`:
  `roots: &[ZqValue<'cx>]`;
- `add_job`: `roots: &[ZqRawValue]`.

The engine copies the handles and marks them until the job ends (the Promise
settles or is rejected; the job returns `Done` or is dropped). Passing `&[]` is
correct only when the deferred code uses the Rust payload alone and creates every
JS value it needs from scratch.

A missing root can be a use-after-free: once nothing else keeps the value alive,
the collector frees it, and the next call through its handle reads freed memory.
Debug builds assert in the GC; release builds crash or corrupt memory silently.
It is never a JS exception you can catch.

```rust
impl ZqJob for StreamJob {
    fn run(&mut self, _ctx: ZqCtx<'_>) -> ZqPoll { ZqPoll::Again }   // poll here
}

let job = StreamJob { on_partial: Some(cb), on_final: None, on_error: None };
let roots = [cb]; // every ZqRawValue the job may touch
ctx.add_job(job, &roots);
```

Three callbacks means three roots; the one you skip is the one that crashes.
The same rule applies to a `convert` closure: put every JS value it will call or
read in the `roots` argument of the `promise_*` call, and build that list before
the first GC safepoint.

**A `trace` body only marks.** It runs during collection, with the heap in an
unknown state: do not allocate a JS value, call JS, lock anything, or panic -
`mark` the handles and return.

**No write barrier exists in this ABI**, so closing that gap is engine work, not
yours. You owe the collector an accurate `ZqGcTrace`; a correct engine re-scans
live instances to compensate, which costs it time - keep payloads small.

### What a missing mark looks like

Not a JS exception - the process dies: `non-unwinding panic, aborting`, or in a
release build a silent jump through a garbage pointer. Do not go looking in
exception handling and do not try to catch it in JS. Debug builds turn it into a
type assertion, which is what makes it findable.

### Checking a mark actually works

A mark that has never been exercised is indistinguishable from one that does
nothing, and the failure it invites is not catchable in JS. So when you add one,
confirm it does something:

- **The callback must have no reference in JS.** Pass an inline arrow, never a
  bound variable - a variable keeps the callback rooted and the mark untested:
  ```js
  register({ onEvent: () => {} }); // the mark is the only path
  const cb = () => {};
  register({ onEvent: cb }); // JS roots it; nothing is being tested
  ```
- **Force real collections.** That is the host's knob - zapi exposes no GC
  trigger and should not.
- **Check enough collections actually happened**, otherwise nothing was proven.
- Then remove the mark, rebuild, and confirm the callback stops arriving. A check
  that passes both with and without the mark is not checking anything.

## 12. Pitfalls

| pitfall                                                                                                       | consequence                                                                                                                                  | rule                                                                                               |
| ------------------------------------------------------------------------------------------------------------- | -------------------------------------------------------------------------------------------------------------------------------------------- | -------------------------------------------------------------------------------------------------- |
| `payload_no_gc` on a payload holding a JS value                                                               | process dies                                                                                                                                 | unsure? leave it off - chapter 11                                                                  |
| forgetting one `mark` among several                                                                           | crash on that callback only                                                                                                                  | mark every handle                                                                                  |
| `string_read_utf8` error swallowed                                                                            | pending exception trips a later assert                                                                                                       | propagate, or use `coerce_string` / `try_string_read_utf8`                                         |
| `let _ =` on a fallible call                                                                                  | error silently lost                                                                                                                          | propagate with `?`; only `mark` in `trace`                                                         |
| storing a `ZqCtx`                                                                                             | dangling context                                                                                                                             | take it per tick                                                                                   |
| sending a JS value to a worker thread                                                                         | engine data race                                                                                                                             | convert on the JS thread                                                                           |
| a JS value used by `convert` / a poll / a job missing from `roots`                                            | can be a use-after-free: debug GC assert, release crash or corruption; never a JS exception                                                  | list it in `roots` at the call, before the first GC safepoint                                     |
| rooting a handle only after a GC safepoint                                                                    | the value may already be freed; the root is too late                                                                                         | snapshot and root it at the `promise_*`/`add_job` call                                            |
| `AsyncIterResult::Wait` / `ZqPoll::Again` but producer never wakes                                            | iterator/job hangs forever (engine parked)                                                                                                   | wake on every state change: `ZqWaker::notify` / wake channel send+drop                            |
| wake channel used to deliver a single value                                                                   | needless queue and polling code                                                                                                              | use `promise_with_result_slot` and `commit` once                                                   |
| a Promise created per stream item                                                                             | leak, ordering problems, no backpressure                                                                                                     | one callback job or one async iterator for the stream                                              |
| bare `mpsc::Sender` / custom queue without waker                                                              | lost wakeup, loop parks forever                                                                                                              | use `wake_channel`/`wake_sync_channel`, or `cx.waker()` + `notify()`                               |
| finish/fail/stop mutates queue but does not wake                                                              | consumer stuck on last `Wait`/`Again`                                                                                                        | wake on terminal transitions too; `ZqWaker`/wake sender Drop wakes                                 |
| unbounded queue, no backpressure                                                                              | silent memory growth                                                                                                                         | bound it (`wake_sync_channel` / bounded queue) and count drops                                     |
| `null` treated as omitted                                                                                     | wrong contract, silent default                                                                                                               | only `undefined` is omitted                                                                        |
| installing a member at runtime when the name is known at compile time                                         | half-installed class, name in two places, magic in a third                                                                                   | declare it: `#[zq_method]`, else `#[zq_class(prototype_members = ..)]`                             |
| implicit coercion or truncation                                                                               | wrong values, no error                                                                                                                       | strict checks; `TypeError` vs `RangeError`                                                         |
| a keep-alive job for an idle event listener                                                                   | program never exits                                                                                                                          | return `ZqPoll::AgainNoHold` for idle listeners; `Again` only for real pending work                |
| listener registered twice                                                                                     | every event delivered twice                                                                                                                  | replace and abort the old task / drop old sender                                                   |
| callback argument not validated                                                                               | events silently dropped                                                                                                                      | check `is_callable()` at registration                                                              |
| `ZqRuntimeState::with` re-entering the same slot                                                              | panic, by design                                                                                                                             | do not call the same slot inside `f`                                                               |
| finalize hook calling a JS API                                                                                | crash at teardown                                                                                                                            | drop state, do not trace it                                                                        |
| resolving a bundled resource against the cwd                                                                  | works in dev, missing in the install                                                                                                         | resolve against `module_path()`'s directory                                                        |
| stale build after a scripted edit                                                                             | you test the wrong binary                                                                                                                    | rebuild, restart the host process                                                                  |
| `arg_f64` treated as a type check                                                                             | `"5"` silently becomes `5`                                                                                                                   | coercions are not checks - test `kind()` first (chapter 8)                                         |
| release build                                                                                                 | memory bugs become silent corruption                                                                                                         | debug everywhere                                                                                   |
| `panic!` / `unwrap()` / an index in a body, `finalize`, or `trace`                                            | process aborts (`panic in a function that cannot unwind`)                                                                                    | return `Err(ctx.throw_*)`; never unwrap script-controlled data                                     |
| crossing a GC safepoint (any JS/engine call, `ctx.throw_*` included) or `take_payload` inside `with_payload*` | a live borrow is traced (aliasing UB), a moved-out handle goes untraced and can be collected, re-entry can double-borrow or free the payload | snapshot pure Rust data inside the closure; do every JS-facing call outside                        |
| `trace` doing more than marking                                                                               | heap use during collection                                                                                                                   | only `gcx.mark(...)`                                                                               |
| a getter and a setter as two methods                                                                          | compile error: the JS name is published twice                                                                                                | one body with `get, set`, branch on `cc.is_empty()`                                                |
| `instanceof` against a `new_function` value                                                                   | `TypeError: operand 'prototype' property is not an object`                                                                                   | expose a class, not a bare function                                                                |
| optional parameter with `arg_enum`                                                                            | `undefined` rejected as a `RangeError`                                                                                                       | include `"undefined"` in the allowed list                                                          |
| `get_f64_str` / `get_bool_str` on a string field                                                              | silent coercion (`"5"` -> 5.0)                                                                                                               | strict check with `kind()` when it matters                                                         |
| `typed_array` assumed to be zero-copy                                                                         | JS mutations do not reach your `Vec`                                                                                                         | it copies; copy back explicitly                                                                    |
| accepting any buffer in `buf_bytes`                                                                           | a wrong view is reinterpreted silently                                                                                                       | pin the `ZqBufKind` from `get_buf_type`                                                            |
| `i64` / `f16` / a struct in `typed_array`                                                                     | does not compile (`ZqTypedArrayElem` is sealed)                                                                                              | `new_buf` with raw bytes and a `ZqBufKind`                                                         |

## 13. API map

Grouped by the type that owns the method. Every name below is exact - if it is not
in this table, it is not a `pub` method of `zuqe_zapi`.

### 13.1 `ZqCtx` - the context handle

| need                                         | call                                                                     |
| -------------------------------------------- | ------------------------------------------------------------------------ |
| globals                                      | `get_global_str`, `set_global_str`                                       |
| call a function / a constructor              | `call_function`, `call_constructor`                                      |
| call a callback whose throw cannot propagate | `call_event_handler` - returns whether it threw and clears the exception |
| JSON                                         | `json_parse`, `json_stringify`                                           |
| class registration                           | `register_class`, `class_prototype`, `class_install_prototype_members`, `new_instance` |
| a wake handle for another thread             | `wake_handle` -> `ZqWakeHandle`                                          |
| ask the loop to run again after a delay      | `set_poll_hint(ms)`                                                      |
| this runtime's identity                      | `runtime` -> `ZqRuntime::id`                                             |
| trace values held outside the JS heap        | `gc_set_trace_func`                                                      |

### 13.2 `ZqCallInfo` - arguments

| need                                                     | call                                    |
| -------------------------------------------------------- | --------------------------------------- |
| receiver and arity                                       | `this`, `len`, `is_empty`               |
| iterate the arguments                                    | `args`                                  |
| the raw argument (past the end: `undefined`)             | `arg(n)`                                |
| coercions, not type checks                               | `arg_f64`, `arg_i32`, `arg_bool`        |
| a strict read; a non-string leaves a pending `TypeError` | `arg_string`                            |
| a string enum -> `RangeError`                            | `arg_enum(ctx, n, &["a", "b"], "name")` |
| which stacked JS name was called                         | `magic`                                 |
| was this a `new` call (class constructor path)           | `flags`, `is_constructor`               |

### 13.3 `ZqValue` - inspect and convert

| need                                        | call                                                                                                                      |
| ------------------------------------------- | ------------------------------------------------------------------------------------------------------------------------- |
| identity and type                           | `raw`, `kind` -> `ZqValueType`, `strict_eq`                                                                               |
| predicates                                  | `is_undefined`, `is_null`, `is_nullish`, `is_bool`, `is_nan`, `is_exception`, `is_callable`, `is_constructor`, `is_array` |
| `instanceof` a constructor / a native class | `is_instance_of(ctx, target)`, `is_instance_of_class(ctx, class)`                                                         |
| coercions that may throw                    | `to_f64`, `to_i64`, `to_i32`, `to_bool`, `to_jsstring`                                                                    |
| shape checks, no `?`                        | `as_object`, `as_array`, `as_function`                                                                                    |
| array length / append                       | `length`, `push`                                                                                                          |

### 13.4 `ZqValue` - build

| need                          | call                                                                          |
| ----------------------------- | ----------------------------------------------------------------------------- |
| primitives, no context needed | `undefined`, `null`, `bool`, `int32`, `number`, plus `From<i32/u32/f64/bool>` |
| string, symbol                | `new_string`, `new_symbol`                                                    |
| bigint                        | `new_bigint_i64`, `new_bigint_u64`                                            |
| object, array                 | `new_object`, `new_object_with_proto`, `new_array`, `array_from_iter`         |
| error value, native function  | `new_error`, `new_function(ctx, f::trampoline(), "name", magic)`              |
| bytes                         | `typed_array::<T>`, `new_buf`, `new_array_buffer`, `ZqBufKind`                |
| read bytes back / what is it  | `buf_bytes`, `get_buf_type`                                                   |
| JSON (`serde_json_support`)   | `from_json(cx, &v)`, `to_json(cx) -> Option`                                  |

### 13.5 `ZqValue` - strings

| need                                                              | call                   |
| ----------------------------------------------------------------- | ---------------------- |
| strict read; a non-string throws and leaves the exception pending | `string_read_utf8`     |
| strict read, exception cleared                                    | `try_string_read_utf8` |
| `String(x)` semantics                                             | `coerce_string`        |
| a symbol's description                                            | `symbol_description`   |

### 13.6 `ZqValue` - properties

Each access has two forms: a key that is already a `ZqValue`, and a `_str` form
taking a UTF-8 `&str` (no intermediate JS string).

| need                                 | value key                                                                                                                      | UTF-8 key                                       |
| ------------------------------------ | ------------------------------------------------------------------------------------------------------------------------------ | ----------------------------------------------- |
| read                                 | `get_property`                                                                                                                 | `get_property_str`                              |
| write                                | `set_property`                                                                                                                 | `set_property_str`                              |
| exists                               | `has_property`                                                                                                                 | `has_property_str`                              |
| delete                               | `del_property`                                                                                                                 | `del_property_str`                              |
| define a data property (`ZQ_PROP_*`) | `define_property`                                                                                                              | `define_property_str`                           |
| define a getter/setter               | `define_accessor`                                                                                                              | `define_accessor_str`                           |
| read as string / number / bool       | `get_string`, `get_f64`, `get_bool`                                                                                            | `get_string_str`, `get_f64_str`, `get_bool_str` |
| read as object / array               | `get_object`, `get_array`                                                                                                      | `get_object_str`, `get_array_str`               |
| the same, clearing the exception     | `try_get_*`                                                                                                                    | `try_get_*_str`                                 |
| read as an enum (-> `RangeError`)    | -                                                                                                                              | `get_enum`                                      |
| integer index                        | `get_index`, `set_index`                                                                                                       | -                                               |
| set and chain                        | `with`                                                                                                                         | -                                               |
| own descriptor                       | `own_property_descriptor`, `own_property_descriptor_str` -> `Option<ZqPropertyDescriptor>` | -                                               |
| own names / entries                  | `own_property_names(ctx, include_symbols: bool)` -> `ZqValue` (Array); `own_property_entries(ctx)` -> `Vec<(String, ZqValue)>` | - |

### 13.7 Calling out of a value

| need                                | call                       |
| ----------------------------------- | -------------------------- |
| `obj.method(...)` with `this = obj` | `invoke`, `invoke_str`     |
| `fn(...)` / `new Cls(...)`          | `call`, `call_constructor` |

### 13.8 Errors

| need                               | call                                                                                                                               |
| ---------------------------------- | ---------------------------------------------------------------------------------------------------------------------------------- |
| raise, then propagate with `?`     | `ctx.throw_type`, `throw_range`, `throw_reference`, `throw_syntax`, `throw_uri`, `throw_eval`, `throw_internal`, `throw_aggregate` |
| raise any of the above             | `ctx.throw(ZqErrorType, msg)`                                                                                                      |
| raise a value you built            | `ctx.throw_value(val)`                                                                                                             |
| read / clear the pending exception | `ctx.exception`, `ctx.take_exception`                                                                                              |

### 13.9 Async and the event loop

One-shot work becomes a Promise; continuous data becomes a channel-fed job or an
async iterator. For a single value, prefer `promise_with_result_slot`; do not use
a channel or waker to deliver one value.

| need                                  | call                                                                                                                                        |
| ------------------------------------- | ------------------------------------------------------------------------------------------------------------------------------------------- |
| one value / error / completion signal | `promise_with_result_slot(keep_alive, roots, convert)` -> `(promise, slot)`; `slot.commit(v)` once, from any thread                         |
| one value from a Rust `Future`        | `promise_with_future(keep_alive, fut, spawn: Option<ZqExecutor>, roots, convert)`; `spawn=None` uses the default executor                           |
| one polled condition                  | `promise_with_job(keep_alive, roots, poll)` where `poll: FnMut(ZqCtx) -> ZqJobStep`; `ZqJobStep::{Pending, resolve(v), reject(v)}`          |
| name the executor once (per runtime)  | `set_default_executor(\|fut\| { tokio::spawn(fut); })` (`ZqExecutor = fn(Pin<Box<dyn Future<Output=()> + Send>>)`); a non-capturing closure or a fn item; first call wins |
| a timed wait / deadline               | `cx.set_poll_hint(ms)` on each poll of a `promise_with_job`, and re-check the deadline                                                      |
| a persistent polling job              | `add_job(job, roots: &[ZqRawValue])` (`ZqJob::run -> ZqPoll::{Done, Again, AgainNoHold}`); `Again` keeps loop alive, `AgainNoHold` does not |
| continuous push to JS callbacks       | `wake_channel::<T>() -> (ZqWakeSender<T>, Receiver<T>)` (unbounded) / `wake_sync_channel::<T>(bound)` (bounded, backpressure); drain `try_recv` in an `add_job` job |
| continuous pull by JS                 | `waker() -> ZqWaker` (`notify(\|\| mutate)`, `wake()`) + `new_async_iterator(iter)` (`ZqAsyncIterable::{next, on_return}` -> `AsyncIterResult::{Value, Done, Wait}`) |

Key semantics:

- A result slot commits once; `commit` wakes the loop. Need several producers?
  `slot.clone()` shares the slot; the first commit wins. Dropping the last handle
  without a commit is a contract violation, not undefined behavior: debug builds
  assert, release builds reject the Promise. For deliberate cancellation, commit
  a cancellation value and handle it in `convert`.
- `promise_with_job`'s `Pending`, `AsyncIterResult::Wait` and `ZqPoll::Again` do
  not wake; wake on every state change (`ZqWaker::notify`, wake-channel send/drop,
  or `set_poll_hint`).
- `ZqWakeSender` / `ZqWakeSyncSender` wake on successful send and on Drop.
- **Roots are the mark list for deferred work.** Pass every JS value the
  `convert` closure, a poll or a job touches as `roots` to `promise_*` /
  `add_job`, before the first GC safepoint, or keep it in GC-traced state/payload.
  A missing root can be a use-after-free, not a JS exception.
- Never block the JS thread in a body, a poll or `next`.

Full selection guidance and demos: [async.md](./async.md).

### 13.10 Keeping JS values alive

| need                           | call                                              |
| ------------------------------ | ------------------------------------------------- |
| a payload that holds JS values | `impl ZqGcTrace` or `#[derive(ZqGcTrace)]`        |
| mark one handle                | `gcx.mark(raw)` on `ZqGcTraceCtx`                 |
| values the engine cannot see   | `ctx.gc_set_trace_func`                           |
| one `S` per runtime            | `ZqRuntimeState::{new, with, finalize, is_empty}` |
| handle types                   | `ZqRawValue`, `ZqRuntime`                         |

### 13.11 The declared surface

| need                                                                                                                                                                                                                                       | call                                                                                                                                               |
| ------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------ | -------------------------------------------------------------------------------------------------------------------------------------------------- |
| proc macros                                                                                                                                                                                                                                | `#[zq_module]`, `#[zq_function]`, `#[zq_export]`, `#[zq_class]`, `#[zq_class_impl]`, `#[zq_method]`, `#[zq_static_method]`, `#[derive(ZqGcTrace)]` |
| generated per class                                                                                                                                                                                                                        | `Cls::{class_def, register, register_id, new_instance, with_payload, with_payload_mut, take_payload}`, plus `item`, `items`                        |
| generated per `#[zq_function]`                                                                                                                                                                                                             | `f::{trampoline, call, item, items}`                                                                                                               |
| generated per `#[zq_export]`                                                                                                                                                                                                               | `f::{item, items}` (no trampoline/call - a value is built once, not called)                                                                        |
| a prototype whose members come from a table                                                                                                                                                                                                | `#[zq_class(prototype_members = ..)]` (compile time), or `class_install_prototype_members` (runtime)                                               |
| a class value back as a handle                                                                                                                                                                                                             | `Class::from_def` (unsafe)                                                                                                                         |
| the loaded dylib's resolved path (not the name JS imported it by), `None` if the host gave none. Its parent is where to resolve bundled resources. Call once in `module_init` and cache it; copy resources beside the dylib in production. | `module_path`                                                                                                                                      |

## 14. Host contract (outside this crate)

Recorded so an author knows what _not_ to design around, and so nobody mistakes
engine behaviour for an ABI promise. None of it is specified by `zuqe_zapi`.

- **Loading.** Extensions load only if the host compiles the support in and
  installs a loader that recognizes `.so` / `.dylib` / `.dll` and `dlopen`s the
  file. No loader, no import.
- **Naming.** The module's JS identity and the import specifier are host
  decisions. A host may register the library under its canonical `file://` URL, so
  the specifier becomes a path to the file and each exported field a
  module-namespace binding; `#[zq_module(name = ...)]` is a decorative label
  either way.
- **Lifetime.** A host usually caches libraries per process and never unloads
  them, because it stores pointers into the extension's static data. Assume your
  `.so`/`.dylib` lives for the whole process, and that a changed build needs a new
  process rather than a new `import`.
- **Version window.** `ZQ_ABI_VERSION` / `ZQ_API_VERSION` describe what a build
  _is_; the host decides how far back it accepts.
- **Init failure.** If the init hook returns `Err`, the host reports it its own
  way.

One host-provided helper is worth knowing: `module_path()` (6.4).

## 15. Starter template

A crate that already satisfies every rule in this guide: compile it, run the
script below, then rename and extend. It deliberately leaves out `promise_with_future`,
async iterators and the event-stream helpers - each has a chapter above.

```text
myext/
├── Cargo.toml
├── src/
│   └── lib.rs          # module entry, the class, and the exports
└── types/
    └── myext.d.ts      # the JS side of the same API
```

**Cargo.toml**

```toml
[package]
name = "zapi_myext"
version = "0.1.0"
edition = "2024"

[lib]
name = "myext"                 # -> libmyext.dylib / libmyext.so / myext.dll
crate-type = ["cdylib"]

[dependencies]
zuqe_zapi = "0.6.0"
```

**src/lib.rs**

```rust
//! `<name>` — a zapi extension skeleton.
//!
//! Copy this crate, rename `myext`, then keep the shape and fill in the bodies.
//! Conventions it encodes:
//!   * every exported item is listed once, in `#[zq_module(exports = [...])]`;
//!   * native state lives in a class payload (traced) or in a `ZqRuntimeState`
//!     slot — never in a bare `static` / `thread_local!`;
//!   * every body returns `Err(ctx.throw_*)` instead of panicking;
//!   * slow work leaves the JS thread (result slot + worker thread here;
//!     `promise_with_future` for an async runtime, `wake_channel`+`add_job` for a stream);
//!   * `finalize` only drops native state — it never calls a JS API.

use zuqe_zapi::macros::{
    ZqGcTrace, zq_class, zq_class_impl, zq_export, zq_function, zq_method, zq_module,
    zq_static_method,
};
use zuqe_zapi::*;

// ── module-level state (one per runtime, traced, finalized) ───────────────

#[derive(Default)]
struct State {
    /// JS callbacks this runtime registered. A callback passed as an argument
    /// may be unreachable from JS afterwards, so the mark is what keeps it alive.
    on_event: Option<ZqRawValue>,
    /// Where this library was loaded from, captured once in `module_init`.
    module_dir: Option<std::path::PathBuf>,
}

impl ZqGcTrace for State {
    fn trace(&self, gcx: &mut ZqGcTraceCtx) {
        if let Some(cb) = self.on_event {
            let _ = gcx.mark(cb);
        }
    }
}

static STATE: ZqRuntimeState<State> = ZqRuntimeState::new();

// ── a class with native state ────────────────────────────────────────────

/// Per-instance native state. Traced (no `payload_no_gc`): `TAG` holds a JS
/// string, so the collector must be able to find it.
#[derive(ZqGcTrace)]
struct HandlePayload {
    path: String,
    tag: Option<ZqRawValue>,
}

#[zq_class(name = "Handle", payload = HandlePayload)]
struct Handle;

fn with_handle_payload<'a, R>(
    ctx: ZqCtx<'a>,
    this: ZqValue<'a>,
    f: impl for<'x> FnOnce(&'x HandlePayload) -> R,
) -> Result<R, ZqError> {
    Handle::with_payload(this, f).ok_or_else(|| ctx.throw_type("not a Handle"))
}

#[zq_class_impl]
impl Handle {
    /// `new Handle()` is not the way in: construction is fallible, so it goes
    /// through the static factory that returns a Promise.
    fn constructor<'a>(ctx: ZqCtx<'a>, _cc: ZqCallInfo<'a>) -> Result<ZqValue<'a>, ZqError> {
        Err(ctx.throw_type("use `await Handle.open(path)`"))
    }

    /// Async construction: open the resource off the JS thread, settle with an
    /// instance. `convert` runs on the JS thread — build every JS value there.
    #[zq_static_method(name = "open")]
    fn open<'a>(ctx: ZqCtx<'a>, cc: ZqCallInfo<'a>) -> Result<ZqValue<'a>, ZqError> {
        let path = cc.arg_string(ctx, 0)?; // strict: a non-string is a TypeError
        let (promise, slot) =
            ctx.promise_with_result_slot::<Result<String, String>, _>(
                ZqPromiseKeepAlive::Always,
                &[],
                |ctx, res| match res {
                    Ok(path) => Handle::new_instance(ctx, HandlePayload { path, tag: None }),
                    Err(e) => Err(ctx.throw_internal(&e)),
                },
            )?;
        std::thread::spawn(move || {
            let r = std::fs::read(&path).map(|_| path).map_err(|e| e.to_string());
            let _ = slot.commit(r);
        });
        Ok(promise)
    }

    /// A declared method. `magic` lets one body answer to several JS names.
    #[zq_method(name = "read", magic = 0)]
    #[zq_method(name = "readText", magic = 1)]
    fn read<'a>(ctx: ZqCtx<'a>, cc: ZqCallInfo<'a>) -> Result<ZqValue<'a>, ZqError> {
        let path = Handle::with_payload(cc.this(), |p| p.path.clone())
            .ok_or_else(|| ctx.throw_type("not a Handle"))?; // own the data: JS values must not cross threads
        let as_text = cc.magic() == 1;
        let (promise, slot) =
            ctx.promise_with_result_slot::<Result<Vec<u8>, String>, _>(
                ZqPromiseKeepAlive::Always,
                &[],
                move |ctx, res| match res {
                    Ok(bytes) if as_text => ZqValue::new_string(ctx, &String::from_utf8_lossy(&bytes)),
                    Ok(bytes) => ZqValue::typed_array(ctx, &bytes),
                    Err(e) => Err(ctx.throw_internal(&e)),
                },
            )?;
        std::thread::spawn(move || {
            let _ = slot.commit(std::fs::read(&path).map_err(|e| e.to_string()));
        });
        Ok(promise)
    }

    /// One property, both halves: `h.tag` and `h.tag = x`. A setter receives the
    /// value as an argument, so the shared body branches on `cc.len()`.
    #[zq_method(name = "tag", get, set)]
    fn tag<'a>(ctx: ZqCtx<'a>, cc: ZqCallInfo<'a>) -> Result<ZqValue<'a>, ZqError> {
        if !cc.is_empty() {
            let value = cc.arg(0).raw();
            Handle::with_payload_mut(cc.this(), |p| {
                p.tag = Some(value);
            })
            .ok_or_else(|| ctx.throw_type("not a Handle"))?;
            return Ok(ZqValue::undefined());
        }
        let tag = Handle::with_payload(cc.this(), |p| p.tag)
            .ok_or_else(|| ctx.throw_type("not a Handle"))?;
        match tag {
            Some(raw) => Ok(ZqValue::from(raw)),
            None => Ok(ZqValue::undefined()),
        }
    }

    /// Release native resources now instead of at GC.
    #[zq_method]
    fn close<'a>(ctx: ZqCtx<'a>, cc: ZqCallInfo<'a>) -> Result<ZqValue<'a>, ZqError> {
        let taken = Handle::take_payload(ctx, cc.this())
            .ok_or_else(|| ctx.throw_type("already closed"))?;
        drop(taken);
        Ok(ZqValue::undefined())
    }
}

// ── free functions, a value export, and a module-level callback ──────────

/// Strict arguments: only `undefined` means omitted, `null` is a value.
#[zq_function(name = "add")]
fn add<'a>(ctx: ZqCtx<'a>, cc: ZqCallInfo<'a>) -> Result<ZqValue<'a>, ZqError> {
    let mut sum = 0.0;
    for nth in 0..2 {
        let v = cc.arg(nth);
        if v.kind() != ZqValueType::Number {
            return Err(ctx.throw_type("`a` and `b` must be numbers"));
        }
        sum += v.to_f64(ctx)?;
    }
    Ok(ZqValue::number(sum))
}

/// A value, built once when the module is evaluated.
#[zq_export(name = "VERSION")]
fn version<'a>(ctx: ZqCtx<'a>) -> Result<ZqValue<'a>, ZqError> {
    ZqValue::new_string(ctx, env!("CARGO_PKG_VERSION"))
}

/// Register an event listener. Keep the callback in GC-traced runtime state.
/// Real event delivery should use `wake_channel + add_job` (return `ZqPoll::AgainNoHold`
/// for idle listeners) so producer threads wake the JS loop.
#[zq_function(name = "onEvent")]
fn on_event<'a>(ctx: ZqCtx<'a>, cc: ZqCallInfo<'a>) -> Result<ZqValue<'a>, ZqError> {
    let cb = cc.arg(0);
    if !cb.is_callable() {
        return Err(ctx.throw_type("`listener` must be a function"));
    }
    STATE.with(ctx, |st| st.on_event = Some(cb.raw()));
    Ok(ZqValue::undefined())
}

// ── module entry: init and teardown ──────────────────────────────────────

/// Runtime teardown. Drop native state; never call a JS API from here.
unsafe extern "C" fn finalize(rt: *mut ZqRuntime) {
    STATE.finalize(rt);
}

#[zq_module(
    name = "myext",
    exports = [Handle, add, version, on_event],
    finalize = finalize
)]
fn module_init(ctx: &ZqCtx) -> Result<(), ZqError> {
    // Runs once per runtime, at module evaluation, before the first exported
    // call. Everything that needs this runtime belongs here, not in a `static`.
    //
    // If you use `promise_with_future`, name the executor here once:
    //     ctx.set_default_executor(|fut| { tokio::spawn(fut); });

    // Resolve bundled resources against the library's own directory, never the
    // current working directory.
    let dir = zuqe_zapi::module_path()
        .and_then(|p| std::path::Path::new(p).parent().map(|d| d.to_path_buf()));
    STATE.with(*ctx, |st| st.module_dir = dir); // `ZqCtx` is `Copy`; the hook holds `&ZqCtx`
    Ok(())
}
```

**types/myext.d.ts**

```ts
declare module "myext" {
  /** Built once, at module evaluation. */
  export const VERSION: string;

  export class Handle {
    private constructor(); // `new Handle()` throws; use `Handle.open()`
    /** Async: opens off the JS thread. Rejects on an IO error. */
    static open(path: string): Promise<Handle>;
    /** The tag set by JS; any value round-trips. */
    tag: unknown;
    read(): Promise<Uint8Array>;
    readText(): Promise<string>;
    /** Releases the native payload now; throws when called twice. */
    close(): void;
  }

  export function add(a: number, b: number): number;
  export function onEvent(listener: () => void): void;
}
```

**Smoke test**

```js
import * as my from "./target/debug/libmyext.dylib";

my.add(1, 2); // 3
await my.add("1", 2); // throws TypeError
const h = await my.Handle.open("Cargo.toml");
await h.read(); // Uint8Array
await h.readText(); // string: the magic=1 alias
h.tag = () => {}; // get/set accessor
my.onEvent(() => {});
h.close(); // releases the payload now
h.close(); // TypeError: already closed
```

What to change first: `[lib] name` and the `#[zq_module]` `name`, then the class
name and payload fields, then the exports list. What to keep: the
`ZqRuntimeState` slot (module-level JS handles), the traced payload, the
throw-don't-panic discipline, and `finalize` doing nothing but dropping state.
