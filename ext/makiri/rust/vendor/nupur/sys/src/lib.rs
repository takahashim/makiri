//! `nupur_sys`: Ruby's C API as Nupur sees it - the one crate of the layer
//! that depends on rb-sys, so Nupur itself cannot name rb-sys.
//!
//! It holds the protection every C call that can raise runs under
//! ([`protect`]: `rb_protect`, `$!`, a pending non-local exit, and the
//! [`protect::Protected`] token the protected closure is lent), and the
//! mechanism that proves what must not unwind cannot ([`no_unwind`]), whose
//! guard the protect thunk runs under.
//!
//! Ruby's C is reached only through wrappers here, each taking its proof: a
//! raising call the protection's token ([`raising`], [`protect::Protected`]),
//! any other a value or the GVL's token ([`non_raising`], [`value::Value`],
//! [`value::Ruby`]). Of rb-sys itself only a few types and constants Nupur
//! names are re-exported, and no C function and no `VALUE`, so those rules
//! are types rather than lints.
//!
//! What a raising wrapper takes of its caller is in its module
//! ([`raising`]): `total` (the types are all of it), `guarded` (the wrapper
//! checks a value's state itself and answers [`state::Refused`]), `runs_ruby`
//! (the caller's Ruby runs) and `contract` (`unsafe`).
//!
//! The proofs a wrapper takes beside the tokens are types too: the kinds of
//! a value, proved once ([`kind`]); a pointer with its length, a name, a
//! method's function ([`c_args`]); a hidden ivar's name ([`ivar`]); and an
//! integer in C's width, converted in one module ([`int`]).
//!
//! Over the wrappers, what holds an invariant across several calls: where
//! Ruby calls in, and a failure leaves ([`entry`]); a TypedData type's
//! `rb_data_type_t` and GC callbacks ([`data_type`]), and its objects whole
//! ([`typed`]); an object hidden from Ruby and shown once by value
//! ([`hidden::Hidden`]); a String's bytes lent ([`bytes`]), or written
//! before it is shown ([`unfilled`]); a stack of values for a run of calls
//! ([`value_stack`]); and a class kept for the process ([`rooted`]).
//!
//! The crate denies `unsafe_code`, and the files that need it carry an
//! `allow` each, as Nupur does.
#![deny(unsafe_code)]
/* The casts that lose a value, as in Nupur: where the code is built a C
 * `long` is `i64` itself, so these see nothing there; on Windows, whose
 * `long` is 32 bits, clippy sees the real types - CI runs it on that cell
 * too. `int` is the one module that casts. */
#![warn(
    clippy::cast_possible_truncation,
    clippy::cast_possible_wrap,
    clippy::cast_sign_loss,
    clippy::cast_lossless
)]
#![cfg_attr(test, allow(clippy::unwrap_used, clippy::expect_used, clippy::panic))]
/* `i64::from(a_c_long)` is a no-op here and a widening on Windows: the
 * conversions are written for every target, which this lint cannot see. */
#![allow(
    clippy::useless_conversion,
    reason = "C's integer types are aliases whose width is the target's"
)]
/* Built as a dependency under `rake dylint`, the crate sees `dylint_lib` but
 * not the lints, so their `allow`s name lints it does not know. */
#![cfg_attr(dylint_lib = "nupur_lints", allow(unknown_lints))]

/* The types and constants Nupur names, and nothing else of rb-sys's: no C
 * function is re-exported, so Nupur calls Ruby's C only through the
 * wrappers here, each taking its proof (`raising`, `non_raising`, `protect`); and
 * no `VALUE`, so Nupur holds a Ruby value only as a `value::Value` (or a
 * slot's `value::Root`), never as an integer. */
pub use rb_sys::{
    rb_encoding, ruby_coderange_type, ruby_econv_flag_type, ruby_encoding_consts, ruby_value_type,
    size_t, ssize_t, st_retval, RUBY_API_VERSION_MAJOR, RUBY_API_VERSION_MINOR,
};

pub mod bytes;
pub mod c_args;
pub mod data_type;
pub mod entry;
pub mod hidden;
pub mod int;
pub mod ivar;
pub mod kind;
pub mod no_unwind;
pub mod non_raising;
pub mod protect;
pub mod raising;
pub mod rooted;
pub mod state;
pub mod typed;
pub mod unfilled;
pub mod value;
pub mod value_stack;

/* `rake dylint`'s self-test: what the lints must report here. */
#[cfg(nupur_sys_lint_probe)]
mod lint_probe;
