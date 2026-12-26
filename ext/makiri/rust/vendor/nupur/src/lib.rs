//! `nupur`: a Ruby binding layer for an extension - values, exceptions,
//! method trampolines, TypedData, the GVL, and every C call that can raise.
//! It reaches Ruby's C only through `nupur_sys` (`sys/`), the one crate that
//! depends on rb-sys, whose wrappers each take a proof - of the protection
//! for a call that can raise, of the GVL for any other.
//!
//! It knows nothing of the extension it serves - a crate of its own, which
//! does not depend on the extension - and what it needs of the extension
//! (the exception a broken invariant raises, the OOM sweep's hooks) is
//! registered at `Init_` ([`rb::error::INTERNAL_ERROR`],
//! `inject::install`). Every `unsafe` the extension needs to talk to
//! Ruby is here or in `nupur_sys`, each with its contract stated. The crate
//! denies `unsafe_code`, and the files that need it carry an `allow` each.
//!
//! # What the layer guarantees
//!
//! - **No raise skips Rust's cleanup.** Every C call that can raise is a
//!   wrapper in `nupur_sys::raising` that takes a `&Protected`. Only
//!   `rb_protect`'s thunk makes one, and lends it to the closure that
//!   `raw::call` runs, so the call runs under `rb_protect` by its type and
//!   its raise comes back as `Err`. Nupur has no other way to call one: it
//!   does not depend on rb-sys, and `nupur_sys` re-exports no C function.
//!   The raises outside it cross frames that own nothing: a trampoline's
//!   and `Init_`'s (`nupur_sys::entry`), after the body has returned, and
//!   the mark callback's `NoMemoryError`, as in any C extension's mark
//!   function.
//! - **No panic reaches C.** A trampoline catches a panic and raises the
//!   internal error in its place; a callback C runs latches one
//!   ([`caught::PanicLatch`]) for its caller to resume. What must not unwind
//!   (an `extern "C"` function, a `Drop` the GC runs) is a [`no_unwind`]
//!   site, which a release build with `--cfg nupur_no_unwind` proves.
//! - **The GVL is a type.** A call of Ruby's C that needs the GVL takes a
//!   proof that it is held: the Ruby value it is about
//!   (`nupur_sys::value::Value`, which an [`rb::Value`] holds), or, where it
//!   has none, the token (`nupur_sys::value::Ruby`, which an [`rb::Ruby`]
//!   holds). Both are `!Send` and `!Sync`, so neither enters a body run with
//!   the GVL released. A value is made only inside `nupur_sys`, from what a
//!   C call returned or Ruby passed in. A token is made only in
//!   `nupur_sys::entry`, at the two entries Ruby calls: a method's
//!   trampoline and the `Init_` body ([`rb::method::run_init`]).
//!
//!   An [`rb::Value`] lends no [`rb::Ruby`], so a function takes `&Ruby`
//!   when it reads something no argument proves - a C global, the running
//!   method's frame, an `Opaque` - even if it holds a value too. The
//!   few calls of Ruby's C that take no proof need no GVL (whether this is a
//!   Ruby thread, an encoding's index) or run in a GC callback, which
//!   `nupur_sys` owns and lends its proof (`Marking`, `Freeing`).
//! - **A call the C would get wrong on a value's state is refused by its
//!   wrapper.** A frozen object, a Hash key whose `#hash` would run the
//!   caller's Ruby, a hidden object: the `nupur_sys` wrapper (`raising`'s
//!   `guarded` and `runs_ruby`) checks it inside the protection and answers
//!   `nupur_sys::state::Refused`, which `raw` makes the `Error` of; no caller,
//!   and no other path to the call, leaves the check out. What `rb_obj_hide`
//!   hides is a `nupur_sys::hidden::Hidden`, shown once by value, with the
//!   class it had.
//! - **No Ruby value is held as an integer.** `nupur_sys` re-exports no
//!   `VALUE`, nor any type whose definition holds one, and keeps the
//!   conversions between a value and its word to itself. So nothing here
//!   holds a Ruby value as a `u64`, which a lint, or a reader, could not tell
//!   from a number.
//! - **A wrapped object's values are its slots** ([`typed`]): each a
//!   `Root` of `nupur_sys`'s own, never handed out, marked by `nupur_sys`'s mark callback and
//!   read back through a handle on the object; a payload holds none. Memory
//!   the object reported to the GC is given back by its free callback. A
//!   wrapped object is made only of a [`rb::DataClass`] (`nupur_sys`'s
//!   `DataCls`), a class defined without an allocator, so Ruby cannot make
//!   one with no payload.
//! - **A String is read by copying** ([`string`]): no slice of one is handed
//!   out. Read as text ([`string::read_utf8`]), it is a copy checked to be
//!   UTF-8 by std's validator over the copy itself ([`utf8_copy`]), never by
//!   the String's cached coderange, which another C extension could leave
//!   wrong.
//! - **A C integer is converted in one place** (`int`, `nupur_sys::int`): a
//!   `long` is 32 bits on Windows, and the conversions are written once over
//!   either width, tested at both and proved at both (`verus/int.rs`);
//!   everything else converts with `From` / `TryFrom` and names no `long`.
//! - **A non-local exit is resumed as it was.** While a `break` or `throw`
//!   a protected call caught is on its way to the trampoline, no protected
//!   call runs C, so the thread's error info Ruby resumes it from is left
//!   alone.
//! - **An object is held while its data is borrowed through a handle.**
//!   A payload is reached only through a [`typed::Typed`]: from
//!   `TypedType::check` for a value Ruby gave, `TypedType::wrap` for an
//!   object just made.
//!   It lends the data and keeps the object where the GC sees it until the
//!   last borrow is over, wherever the object came from. `wrap_hidden` lends
//!   it to its `fill` the same way, and hands the object out only once it is
//!   complete and shown.
//! - **Two Ractors may run the layer at once.** Each runs its methods under
//!   its own GVL, so nothing of the layer's is shared but what any Ractor
//!   may read: a static keeps only a [`rb::Shareable`] value (a class or a
//!   module), a pending exit is the native thread's own, and a wrapped
//!   object never leaves its Ractor - its class, having no allocator,
//!   cannot be copied or moved to another, and its type is not one Ruby may
//!   make shareable - unless the type is declared shareable
//!   ([`typed::TypedType::shareable`]): then its payload is `Sync` by the
//!   constructor's bound, what its slots keep is shareable already, and
//!   the object is frozen and marked shareable as it is made. A hidden
//!   ivar of an object Ractors share - a class, a module - takes only a
//!   shareable value ([`rb::object::ivar_set`]): Ruby checks `@` names
//!   alone. An extension opts in at `Init_`
//!   ([`rb::method::declare_ractor_safe`]).
//!
//! Most of these are types and dependencies. What they cannot state rests on
//! checks of the code: the lints in `lints/nupur_lints` (`rake dylint`),
//! which name only `nupur::` and `nupur_sys::` paths, so an extension runs
//! them over itself, telling them of itself in its `dylint.toml`, and the
//! checks named below:
//!
//! - which C functions can raise, and so which wrapper module each belongs
//!   in: a table held to a survey of Ruby's C API
//!   (`script/check_non_raising.rb`). `raising_call_outside_protect` and
//!   `unraising_call_in_raw` apply it inside `nupur_sys`, the one crate that
//!   can name rb-sys, and to `raw`'s protected calls;
//! - a safe function that calls Ruby's C inside `nupur_sys`, or one of
//!   `nupur_sys`'s `unsafe fn`s here, holds a proof of the GVL -
//!   `ffi_without_gvl_proof`;
//! - every `extern "C"` function and GC-run `Drop` is a [`no_unwind`] site -
//!   `unguarded_no_unwind_site`, and `rake no_unwind`'s proof of each (a
//!   `--cfg nupur_no_unwind` release build of the test extension);
//! - no Ruby error is dropped, nor a `nupur_sys::protect::Caught` -
//!   `discarded_ruby_error`;
//! - no C `long` is cast outside `int` - `c_integer_outside_int`;
//! - each file's count of `unsafe` is pinned - `rake unsafe:boundaries`.
//!
//! `nupur_sys`'s compile-fail doctests show that its tokens and values
//! cannot be made outside it; only nightly's rustdoc checks the error each
//! names (`rake rust:compile_fail`).
//!
//! Its behaviour is checked on its own too: the repository's `test/ext` is an extension
//! of a few methods over the layer alone, and `test/spec` the specs that load
//! it (`rake nupur:spec`) - a panic in a method, below the GVL release and in
//! a Hash walk, a block's exits, a slot under collection and compaction, a
//! checked String read and its `$!`.
//!
//! # What the extension must uphold
//!
//! The types do not carry these; a crate using the layer keeps them, by
//! review or by lints. Each says what checks it; what is not a lint of
//! `nupur_lints` the extension supplies in its own way:
//!
//! - **A Ruby value stays where the GC's stack scan sees it.** A [`rb::Value`]
//!   (and every handle over one, [`typed::Typed`] included) is `!Send`, and
//!   a `Value` is `Copy` (a `Typed`, which holds its object, is not): on the
//!   stack it is kept alive and in place, but in a `Vec`, a `Box`, a
//!   `static`, a thread-local or a payload's field it is not, and is freed
//!   or moved while still held. Keep such values on the stack, in a Ruby
//!   Array, in a wrapped object's slots, or in an [`rb::Opaque`] /
//!   [`rb::RbConst`]. No type can refuse a value in a `Vec`. Checked by
//!   `ruby_value_on_heap`, which reads the types of bindings, parameters,
//!   results, fields, statics and every expression - so a temporary handed
//!   straight to a call (`f(vec![v])`) too - and counts `nupur_sys`'s
//!   `Value` (and, inside it, `Root`) as Ruby values. Beyond it: a value behind
//!   `dyn Trait` once coerced, and a generic body for the type it is called
//!   with.
//! - **A payload's handle is not `mem::forget`ed.** A payload is borrowed
//!   only through a [`typed::Typed`] (`check`, `wrap`), whose drop
//!   is what holds the object past the last borrow; there is no way from a
//!   bare `Value` to a `&T`. Checked by `forgotten_handle`; a type check
//!   that borrows nothing is `TypedType::ensure`.
//! - **A GVL-released body runs no Ruby.** [`gvl::without_gvl`]'s `Send`
//!   bound keeps a token and a value out of it, but not a call of a layer
//!   function that needs neither (making an [`rb::Error`], say) - harmless
//!   today, yet not a guarantee. Checked by `ruby_in_gvl_released_body`.
//! - **Nothing runs the caller's Ruby unasked** - a `to_s`, a block, a
//!   method call - and a definition (`define_class`, `define_method`,
//!   `const_set`, ...), which runs the `inherited`, `method_added` and
//!   `const_added` hooks already defined. Checked by `runs_callers_ruby`, with
//!   each sanctioned call
//!   an `allow` stating why. An extension that asks calls through
//!   [`rb::call`], and holds nothing across the call that the callee could
//!   invalidate: no payload borrow beyond a `Cell`, no `RefCell` guard, no
//!   guard of its own (guards are checked by `guard_across_ruby`; a payload
//!   borrow and a slice are not), no slice of a Ruby collection (that module says why
//!   each).
//! - **Declared Ractor-safe, the extension's own state is too.** What the
//!   layer keeps is safe across Ractors; what the extension keeps - its
//!   statics, whatever its methods take the GVL to serialise (now only one
//!   Ractor's threads) - is its own to show, and a class of its wrapped
//!   objects defines no Marshal hook, through which Ruby would copy one to
//!   another Ractor. Checked by review alone, and by specs that run its
//!   methods in several Ractors at once.
//! - **The GVL's token is made only where Ruby calls in.** That Ruby called
//!   the code in, holding the GVL, is a fact about the caller, which no type
//!   states. A method's trampoline is `nupur_sys::entry`'s own, which no
//!   Rust code can call (the compiler holds that); the `Init_` body,
//!   [`rb::method::run_init`], is called from the extension's `Init_*` that
//!   [`init!`] makes alone, and `nupur_sys::entry::run_init` from it alone.
//!   Checked by `gvl_token_outside_entry`.

#![deny(unsafe_code)]
/* The casts that lose a value. Where the code is built a C `long` is `i64`
 * itself, so these see nothing there that `c_integer_outside_int` does not;
 * on Windows, whose `long` is 32 bits, clippy sees the real types - CI runs
 * it on that cell too. `int` is the one module that casts. */
#![warn(
    clippy::cast_possible_truncation,
    clippy::cast_possible_wrap,
    clippy::cast_sign_loss,
    clippy::cast_lossless
)]
/* `i64::from(a_c_long)` is a no-op here and a widening on Windows: the
 * conversions are written for every target, which this lint cannot see. */
#![allow(
    clippy::useless_conversion,
    reason = "C's integer types are aliases whose width is the target's"
)]
#![cfg_attr(test, allow(clippy::unwrap_used, clippy::expect_used, clippy::panic))]
/* `rake dylint` sets `dylint_lib` for the whole build, the extension's run
 * compiling this crate as a plain dependency: there the extension's lints,
 * which the `allow`s here name, are unknown. */
#![cfg_attr(dylint_lib = "nupur_lints", allow(unknown_lints))]
/* An `Err` of a Ruby error is never dropped: `Error::rescue` handles the
 * classes it names and hands every exit back. `deny` here, not `forbid` as
 * in the extension: the layer's one drop is `describe::for_message`, a
 * message's lookup, allowed there with its reason. */
#![cfg_attr(dylint_lib = "nupur_lints", deny(discarded_ruby_error))]

/* "No panic reaches C" rests on the host's profile, not this crate's: a
 * dependency's `[profile]` is ignored, so `panic = "abort"` in the
 * extension's would leave every trampoline's catch dead and a panic killing
 * the host. Refused here, where the guarantee is made. */
#[cfg(not(panic = "unwind"))]
compile_error!(
    "nupur needs `panic = \"unwind\"`: set it in the extension's [profile.*] - \
     with `abort`, a panic in a method kills the host instead of raising"
);

// The lints' self-test for this crate (`rake dylint`).
#[cfg(nupur_lint_probe)]
mod lint_probe;

// The value and method layer: `Value` and the class-checked handles,
// `Error`, the `method!` / `function!` trampolines, class definitions.
pub mod rb;

// Every Ruby C call that can raise, each under `rb_protect`.
pub(crate) mod raw;

// A short name as a C string on the stack, as Ruby's C API takes one.
pub(crate) mod cname;

// Fixed buffers whose unwritten slots stay uninitialized.
pub(crate) mod slots;

// Every conversion between Rust's integer widths and C's `long` - the
// layer's own: what it hands an extension is in Rust's widths.
pub(crate) use nupur_sys::int;

// TypedData: wrapping a Rust value as a Ruby object, and its GC hooks.
pub mod typed;

// Running a body with the GVL released.
pub mod gvl;

// Building Ruby values: Arrays, Hashes, numbers, Symbols, UTF-8 Strings.
pub mod build;

// Building many of them in one protected call, from a program. Unstable.
#[cfg(feature = "machine")]
pub mod machine;

// A Ruby encoding, as Strings are read and converted by it.
pub mod encoding;

// A Ruby String's bytes, read and written by copying.
pub mod string;

// Owned bytes checked to be UTF-8 (`Utf8Copy`), std alone.
pub mod utf8_copy;

// The heap allocations that may fail, which the OOM sweep fails in turn.
pub(crate) mod heap;

// The OOM sweep's hooks, installed together by the extension.
#[cfg(feature = "alloc-inject")]
pub mod inject;

// A private table from small integers to values ([`table::IntTable`]).
pub mod table;

// Reading a method's arguments: a type check each, no conversion; the
// separation of positional arguments and keywords; keywords by name.
pub mod args;

// Walking a Hash's pairs.
pub mod hash;

// Ruby values written into a message without a call.
pub mod describe;

// What the binary assumes of the running Ruby, and the load checks of it.
pub mod abi;

// The native-stack check, for a token.
pub mod stack;

// `Msg`: an exception message written into a fixed buffer on the stack,
// so an error path allocates nothing.
pub mod msg;

// Catching a panic at a C boundary and re-raising it past one.
pub mod caught;

// The layer's bodies that must not unwind, and the build that checks they
// cannot (`rake no_unwind`).
pub mod no_unwind;
