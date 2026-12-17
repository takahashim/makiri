# Nupur

Nupur is a Ruby binding layer for extensions written in Rust. It gives the
extension a safe API over Ruby's C: Ruby values and their class-checked
handles, exceptions, method trampolines, TypedData, the GVL, and a wrapper
for every C call that can raise. Every `unsafe` that talks to Ruby is in
Nupur or in the crate under it: the extension's `Init_` is made by
`nupur::init!`, so an extension can `forbid(unsafe_code)`.

### The layers, from the top:

```
extension   the extension's own Ruby methods
nupur       the safe API, built on nupur_sys
nupur_sys   (sys/) Ruby's C, each call taking a proof; the one crate on rb-sys
rb-sys      Ruby's C API, as generated bindings
```

Nupur does not depend on the extension and knows nothing of it. What it needs
from the extension (the exception class for a broken internal invariant, the
OOM-injection hooks) the extension registers at `Init_`. The extension
depends on `nupur` alone, never on `nupur_sys` or rb-sys.

## What it guarantees

Most of Nupur's rules are its types and its crates' dependencies, so code
that breaks one does not compile. `src/lib.rs` states each in full.

- **No raise skips Rust's cleanup.** A raise is a `longjmp`, which runs no
  destructor of the Rust frames it crosses. Every C call that can raise is
  a wrapper in `nupur_sys::raising` that takes a `&Protected`. Only
  `rb_protect`'s thunk makes one, and lends it to the closure that
  `raw::call` runs, so the raise comes back as an `Err`. Nupur has no other
  way to call a C function: it does not depend on rb-sys, and `nupur_sys`
  re-exports no C function. A raise leaves Ruby unprotected in two places,
  each over frames that own nothing to release:
  - a method's trampoline raises its `Err` (or resumes a `break` or
    `throw`), and `Init_` raises its `fatal`, once every Rust frame of the
    method has returned;
  - `rb_gc_mark`, in a wrapped object's mark callback
    (`nupur_sys::data_type::Marking::mark`), can raise `NoMemoryError`
    when Ruby's mark stack cannot grow. The callback holds nothing that
    needs cleanup, and every C extension's mark function takes the same
    risk.
- **No panic reaches C.** A trampoline turns a panic into the internal
  error; a callback C calls catches one (`caught::PanicLatch`) for its
  caller to resume. Code that must not unwind is a `no_unwind` site, and a
  release build with `--cfg nupur_no_unwind` proves it cannot
  (`rake no_unwind`).
- **The GVL is a type.** A call of Ruby's C that needs the GVL takes a proof
  that it is held: the Ruby value it is about (`nupur_sys::value::Value`,
  which Nupur's `Value` holds), or, where there is none, the token `Ruby`.
  Neither is `Send`, so neither can enter a body run with the GVL released.
  A value is made only inside `nupur_sys`; a token only by
  `nupur_sys::entry`, at the entries Ruby calls: a method's trampoline,
  which is `nupur_sys`'s own and which no Rust code can call, and `Init_`.
- **A call the C would get wrong on a value's state is refused by its
  wrapper.** A frozen object (whose `FrozenError` the C words with the
  caller's `inspect`), a Hash key whose `#hash` would run the caller's Ruby, a
  hidden object (no class): the `nupur_sys` wrapper checks it itself, inside
  the protection, and answers `Refused`, so neither a caller nor another
  path to the call (the machine's) can leave the check out.
- **An object hidden from Ruby is shown once, as what it was.**
  `nupur_sys::hidden::Hidden` is made by hiding an object nothing else
  holds, keeps the class it took, is not `Copy`, and is consumed by
  `reveal`, which gives that class back; `rb_obj_reveal` is private to
  `nupur_sys`, so nothing else shows an object. A hidden Hash is the one
  `rb_hash_bulk_insert` may fill without checks.
  A String made with its bytes unwritten is a `nupur_sys::unfilled::UnfilledStr`:
  hidden from its making, written front to back by `push`, and shown only
  once every byte is.
- **The GC sees every Ruby value a wrapped object keeps.** The GC cannot
  see into a wrapped object's Rust data, so a value the object keeps alive
  (a node keeps its document, say) must be reported by its mark callback.
  Nupur keeps such values in slots (`nupur_sys`'s `Root`, which it never
  hands out), never in the Rust data, and marks them itself: an extension
  writes no mark function, so it cannot forget one.
- **A wrapped object outlives the borrow of its data.** The data is reached
  only through a `typed::Typed` handle, which keeps the object alive until
  the last borrow ends.
- **A payload is `Send`.** The GVL lets a Ractor's threads in one at a
  time, but each is an OS thread of its own: the payload is read
  (`data`, `with`, `with_mut`, an embedded type's `read`) on whichever
  calls in, and dropped by the GC's free on whichever runs it. `Payload`
  requires `Send`, so a type tied to its thread, such as a `MutexGuard`,
  is refused. The bound costs types that the GVL's turns would make
  harmless: an `Rc`, or a raw pointer, which an extension keeps as an
  address (`usize`) instead. No Ruby value is `Send`, so a payload holds
  none, by its type: the values it keeps are its slots.
- **A String is read by copying.** No slice of one is handed out. Text is a
  copy checked to be UTF-8 by std's validator, never trusted from the
  String's cached coderange.
- **A C integer is converted in one place** (`nupur_sys::int`). A C `long`
  is 32 bits on Windows, so the conversions are written once for either
  width, tested at both and proved at both (`verus/int.rs`).
- **Multiple Ractors can run the layer at the same time** once the extension
  declares itself Ractor-safe (`rb::method::declare_ractor_safe`).
  Nupur only shares data between Ractors that is safe for any Ractor to read.
  By default, a wrapped object stays confined to the Ractor that created it.
  To share it across Ractors, mark its type as shareable (`TypedType::shareable`),
  which requires:
    - A `Sync` payload
    - Already-shareable values in its slots
    - Freezing the object upon creation (handled automatically)

  A hidden ivar of an object every Ractor shares, such as a class, takes only
  a shareable value (`rb::object::ivar_set`).

### What the types do not hold

Some rules cannot be types. The lints in `lints/nupur_lints` hold these,
over the layer (`rake dylint`) and over an extension, which runs them over
itself:

- **That a token is made only where Ruby calls in.** That Ruby called the
  code, holding the GVL, is a fact about the caller, which no type states.
  A method's trampoline is `nupur_sys`'s, private, so only Ruby calls it;
  `gvl_token_outside_entry` keeps `run_init` to the expansion of `init!`,
  the `Init_*` Ruby calls, and `nupur_sys::entry::run_init` to nupur's.
- **That a Ruby value stays where the GC's stack scan sees it.** A value is
  `Copy`, and no type can refuse one in a `Vec` or a `Box`, whose contents
  the scan does not see. `ruby_value_on_heap` reads the types of bindings,
  fields, statics and expressions to find one.
- **That the caller's Ruby runs only where it is asked.** The wrappers that
  run it - a method call, a yield, the hooks a definition runs
  (`inherited`, `method_added`, `const_added`), an encoding loaded by name,
  the interrupts due on the thread - are one module,
  `nupur_sys::raising::runs_ruby`. `runs_callers_ruby` names every call of
  one and of the layer's functions over them; each is an `allow` stating why
  (an extension allows its definitions once: on `init`, or on the module
  of the functions it splits them into).
- **That no guard is held across such a call.** The caller's Ruby may call
  back into the extension and take a borrow or a lock again, which panics
  or deadlocks. `guard_across_ruby` reports a `RefCell` borrow, a `Mutex` or
  `RwLock` guard, or a type the extension names (`guard_types` in
  `dylint.toml`), live at one - or at a release of the GVL
  (`gvl::without_gvl`), which lets the Ractor's other threads call in
  meanwhile.
- **That a raise skips no destructor.** A raise inside a protected call
  `longjmp`s out of its closure, so a value with a destructor made there
  is never dropped: undefined behaviour, not a leak alone. No type can
  refuse one, so `nupur_sys::protect::call` is `unsafe`, and
  `drop_in_protected_call` reports such a value made in a closure the
  layer passes to it or in a function taking its token (`&Protected`), and
  a call passed what it cannot read.
- **That `nupur_sys`'s own code keeps the layer's rules.** It is the one
  crate that can name rb-sys, so inside it the raise, GVL and integer rules
  are lints (`raising_call_outside_protect`, `ffi_without_gvl_proof`,
  `c_integer_outside_int`). Which C functions can raise is a table held to
  a survey of Ruby's C API.

An extension must keep a few rules of its own: a body run with the GVL
released runs no Ruby, nothing runs the caller's Ruby unasked, and a
Ractor-safe extension's own state is safe across Ractors. `src/lib.rs` lists
them and what checks each. Read it before using the layer.

## Writing an extension

A method is a Rust function that takes the GVL's token (`&Ruby`) and returns
its value, or a `Result` of it; the `method!` / `function!` macros wrap it in
a trampoline. `init!` makes `Init_`, which runs two functions: a check of the
running Ruby, whose refusal is a `LoadError`, and the definitions. This is a
trimmed copy of the test extension in the repository's `test/ext/src/lib.rs`:

```rust
use nupur::rb::{prelude::*, Error, ExceptionClass, RbConst, Ruby, Value};
use nupur::function;

static INTERNAL: RbConst<ExceptionClass> = RbConst::new();

fn echo(_: &Ruby, v: Value) -> Value {
    v
}

fn check(ruby: &Ruby) -> Result<(), Error> {
    nupur::abi::check_running_api("nupur_test", "rake nupur:spec")?;
    nupur::abi::check_raise_state(ruby)
}

fn init(ruby: &Ruby) -> Result<(), Error> {
    let m = ruby.define_module("NupurTest")?;
    let internal = m.define_error("InternalError", ruby.exception_exception())?;
    INTERNAL.set(internal)?;
    nupur::rb::error::INTERNAL_ERROR.set(internal)?;
    m.define_module_function("echo", function!(echo, 1))?;
    Ok(())
}

nupur::init!(Init_nupur_test, check, init);
```

The test extension also wraps an object with a slot (`TypedType`, `Birth`),
reads arguments and keywords (`args`), walks a Hash, reads Strings, and runs
a body with the GVL released.

Three things an extension's own build needs to know:

- `rb::Error` is small (48 bytes), so a `Result<_, Error>` needs no
  `large-error-threshold` in the extension's `clippy.toml`. An error with a
  fixed message allocates nothing; a formatted message's bytes are kept on
  Rust's heap, by an allocation that may fail - and then the error is a
  `NoMemoryError` in the other's place, never an abort.
- The profile builds with `panic = "unwind"`, as Nupur's test extension
  does; with `abort`, a panic in a method would kill the host instead of
  reaching Ruby as the internal error. A dependency's profile does not
  apply, so Nupur cannot set it: it refuses to compile without it.
- An `allow` of one of Nupur's lints sits under
  `cfg_attr(dylint_lib = "nupur_lints", ...)`, so register the cfg in the
  extension's `Cargo.toml`, or every such allow warns:
  `[lints.rust] unexpected_cfgs = { level = "warn", check-cfg = ['cfg(dylint_lib, values(any()))'] }`.
  The lints run over the extension from its workspace with
  `cargo dylint --path <nupur>/lints --pattern nupur_lints --no-deps`;
  a `[nupur_lints]` table in the workspace's `dylint.toml` names the
  extension's crate when others are linted too, its Ruby-free crates and
  its own no-unwind guards (`lints/nupur_lints/README.md`).

An extension that calls a method of an object it was handed (a JSON
generator calling `to_json`) does it through `rb::call`, whose module doc
gives the one rule that keeps it safe: hold nothing across the call that
the callee could invalidate.

## Compared with Magnus

Nupur replaced Magnus in Makiri, and keeps many of its names (`Value`,
`RString`, `Error`, `method!`). The comparison is with Magnus 0.8.2, the
version Makiri used until the replacement in October 2026.

Magnus is a general binding that covers most of Ruby's C API; Nupur covers
only the C functions and types its extensions use. Using Magnus means
trusting all of its internals and their `unsafe` for the few dozen things an
extension needs from it. With Nupur, what is trusted is the C functions
Nupur chose and wrote a contract for.

Where the two differ on safety:

| | Magnus | Nupur |
| --- | --- | --- |
| C calls that can raise | Many run under `protect`; which ones can raise is the implementers' judgement, which a user cannot check | Each is a wrapper that takes the protection's token, so it cannot be called outside `rb_protect`; which functions can raise is a table held to a survey of Ruby's C API |
| A panic in a method | Raised as `fatal` (Magnus #118), which cannot be rescued where it happens | Raised as the extension's internal error, an `Exception` that a host can rescue by name |
| Arguments | Converted with `to_str` / `to_int`, Ruby code the caller can redefine | Not converted: a method takes `Value` and checks the type; a method taking `RString` or `i64` does not compile |
| Ruby values in a wrapped object | The user writes the mark function; a value can sit in a `Vec` or a field (`BoxValue` exists for the heap) | Fixed slots, written once and marked by Nupur; a payload holds no Ruby value, and a lint refuses one on the heap |
| Borrowing a wrapped object's data | A borrowed `&T` could outlive its `Value`, which the optimizer had dropped, and point at freed memory (Magnus #131, #101) | Borrowed through a `Typed` handle that keeps the object visible to the GC until the last borrow ends |
| A String's bytes | `RString::as_slice` lends them, to be held while Ruby runs | Copied out, or lent to a closure only while nothing can change them: the closure is `Send` and so runs no Ruby, or the String is frozen or locked for the call; the slice is made in `nupur_sys` alone |
| The GVL | `Ruby::get()`, checked at run time | A Ruby value proves it, or a token where there is none; the token is made only where Ruby calls in, and neither is `Send`, so neither enters a GVL-released body |
| Raw `VALUE`s | Available with its `rb-sys` feature (`AsRawValue`, `FromRawValue`) | Not reachable from Nupur: `nupur_sys` re-exports no `VALUE` |

Magnus is easier to write against: it converts arguments and return values
for you, its handles are `Copy`, it has far more of Ruby's API, and it is a
published crate. Nupur gives these up on purpose: an error-prone way of
writing something is either impossible or the longest way to write it.
Nupur is not published to crates.io. An extension takes a copy of a tagged
release into its own tree and builds it as a path crate.

## Layout

| Nupur | What it holds |
| --- | --- |
| `rb` | `Value` and the class-checked handles, `Error`, the `method!` / `function!` trampolines, class and module definitions; `rb::call`, calling a public method of any object |
| `typed` | TypedData: wrapping a Rust payload as a Ruby object, its slots and GC callbacks, memory reported to the GC |
| `gvl` | Running a body with the GVL released (`without_gvl`), or one that stops when Ruby asks for the thread back (`without_gvl_cancellable`, its body asking a `Cancel`, and run again when the ask delivered nothing) |
| `build` | Building Arrays, Hashes, numbers, Symbols and UTF-8 Strings |
| `machine` | Building many of them in one protected call, from a program of steps (`Machine`, `Program`, `Op`): for a parser of a data format. Unstable, and only with the `machine` feature |
| `string`, `encoding`, `utf8_copy` | Reading Strings by copying, as checked UTF-8 (`read_utf8`) or as bytes (`read_bytes`); making UTF-8 Strings, of text marked valid (`utf8_str`, which takes a `&str`) or of bytes the caller holds to be UTF-8 (`utf8_str_trusting`), and ASCII-8BIT ones (`binary_str`); encodings |
| `args`, `hash` | Reading a method's arguments, and its keywords once it has declared them (`Kwargs::only`, any other refused); walking a Hash |
| `describe`, `msg` | Writing Ruby values into an exception message without a call, in a buffer on the stack |
| `abi` | What the binary assumes of the running Ruby, and the load-time checks of it |
| `caught`, `no_unwind` | Catching a panic at a C boundary; the bodies that must not unwind |
| `stack`, `table`, `inject` | The native-stack check, a private integer-keyed table, the OOM-injection hooks |

`raw` (the protected calls), `int` (`nupur_sys::int`, re-exported) and
`cname` are private to the crate.

| `nupur_sys` | What it holds |
| --- | --- |
| `protect` | `rb_protect`'s thunk, the `Protected` token, `$!`, a pending non-local exit |
| `raising` | The C calls that can raise, each taking `&Protected`, by how a call's precondition is held: `total` (the types are all of it), `guarded` (the wrapper checks a state and answers `Refused`), `runs_ruby` (the caller's Ruby runs) and `contract` (`unsafe`, crate-private: each called by the one type that holds its contract) |
| `non_raising` | The C calls that raise nothing, each taking a value or the token, by what each is about: the token's own calls, a heap object's header, a value's kind (`reads`, `inline`), encodings, the class globals, GC callbacks |
| `kind` | The kinds of a value (`Str`, `Ary`, `Cls`, ...), proved once, and `Id`, `Enc` |
| `state` | `Refused`: why a wrapper did not make its call |
| `hidden` | `Hidden`, an object hidden from Ruby until it is shown once; `Table`, a Hash hidden for good |
| `typed` | TypedData objects whole: the payload's envelope and slots, the GC callbacks, `DataCls`, the one way an object is made (`TypedKind`, `EmbeddedKind`) and the handles its data is read through (`Obj`, `Fresh`, `HiddenObj`) |
| `value` | `Value`, the token `Ruby` (a slot's `Root` is crate-private: a slot is read through `typed::Obj`) |
| `bytes` | A String's bytes lent to a closure while nothing can change them: no Ruby in the closure (`with_bytes`), a frozen String (`with_frozen_bytes`), or a locked one (`LockedStr::lend`); the one place a slice of a String is made |
| `rooted` | Values kept for the rest of the process as GC roots (`Rooted`), of a kind every Ractor may read (`Shareable`: a class or a module) |
| `ivar` | The names of hidden instance variables, checked as they are interned (`HiddenIvar`, `OwnedIvar`) |
| `unfilled` | `UnfilledStr`, a UTF-8 String written front to back while hidden, and shown only once every byte is written |
| `value_stack` | A machine's stack of values (`Stack`, `Frame`): a small buffer on the native stack, then a hidden Array of its own |
| `c_args` | What a C call takes as a pointer and a length: values, bytes, a name, a method's trampoline (`MethodFn`) |
| `data_type` | A TypedData type's `rb_data_type_t`, its flags and callback table, for `typed` |
| `entry` | The entries Ruby calls: a method's trampolines (`Fixed`, `Argv`) and the `Init_` body (`run_init`), the one place the GVL's token is made and a failure raised |
| `int` | The conversions between C's integers and Rust's widths |
| `no_unwind` | The guard of each body that must not unwind (Nupur re-exports it) |

## Features and dependencies

Nupur depends on `nupur_sys` alone, and `nupur_sys` on rb-sys alone. rb-sys
is used without `link-ruby`, since the extension is loaded into a Ruby that
already provides the `rb_*` symbols. Two features, both off unless the
extension asks:

- `alloc-inject` compiles in the OOM-injection hooks; the extension's own
  `alloc-inject` turns it on, and it turns on `nupur_sys`'s.
- `machine` compiles in the `machine` module. It is unstable: one extension
  uses it so far (a JSON parser), which is too few to hold its steps to be
  any parser's, so it may change in any release, patch releases included,
  or be removed. The layer's checks run with it on.

## Tests

```bash
cargo test -p nupur -p nupur_sys --all-features
bundle exec rake nupur:spec
bundle exec rake no_unwind
bundle exec rake unsafe:boundaries
bundle exec rake oom
bundle exec rake miri    # nightly, with the miri component
```

`rake nupur:spec` builds the test extension (the repository's `test/ext`, a few methods over
the layer and nothing else) and runs the specs beside it
(`test/spec`): a panic in a method, below the GVL release and in a Hash
walk; a block's exits; a slot under GC and compaction; checked String reads.
CI runs it on Linux and macOS.

`nupur_sys`'s compile-fail doctests show that its tokens and values cannot
be made outside it. Only nightly's rustdoc checks the error each names, so
`rake rust:compile_fail` runs them there.

`rake no_unwind` builds the test extension in release with
`--cfg nupur_no_unwind` and checks that no `no_unwind` site can unwind, with a
control site that must still show. A site is proved only when the extension
links it, so a dev build first checks that it links every site the layer
declares. `rake unsafe:boundaries` holds each file's count of `unsafe` and its
`#![forbid(unsafe_code)]` to the tables in `script/check_unsafe_boundaries.rb`
(`rake unsafe:fix` rewrites them). CI runs both on Linux.

`rake miri` runs the code with `unsafe` that needs no Ruby under Miri, which
reports undefined behaviour a run on hardware passes over: the checked
UTF-8 copy, and a machine's stack (`nupur_sys::value_stack`), whose tests
put a heap buffer that moves on every growth in place of the Array.

`rake oom` is the layer's OOM sweep. It builds the test extension with
`alloc-inject` in a build directory of its own and fails each allocating C
call and each fallible heap copy of a String in turn, over scenarios that
build values, read and make Strings, wrap objects, walk a Hash, yield, word
an error and call a method (`script/check_oom.rb`). Each failure must come
out as `NoMemoryError` - but an error's wording, which runs on an error path
and must not raise, answers `"error"` instead - every object Ruby can reach
must still work, and the scenario run again must answer as before. The
calls swept are those of a scenario's steady state, after a warm-up run: a
call only a first run makes (an ID interned, a constant looked up) is not
failed. An extension sweeps its own code
with the same hooks (`inject::install`); `test/ext/src/oom.rs` is an
example.
