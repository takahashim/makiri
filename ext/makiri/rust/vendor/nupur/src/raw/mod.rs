//! The Ruby C calls that can RAISE - every `longjmp` this extension can start -
//! and each one made under `rb_protect`, so the raise comes back as `Err`.
//!
//! A raise is `longjmp`, which crosses Rust frames without running their
//! destructors, and crossing a frame that has one (or a `catch_unwind`) is
//! undefined behaviour. So no raising call is made anywhere but here, and here
//! every one runs inside [`call`] ([`protect`]): a bare `rb_protect` whose `extern "C"`
//! thunk holds nothing but that one C call and the `Copy` values it reads. The
//! only frame a raise crosses is the thunk's own, which owns nothing. A
//! caller gets a `Result` and owns whatever it likes across the call. The C
//! call is `nupur_sys::raising`'s, which takes the `&Protected` that only
//! `call` lends its closure.
//! `rake dylint`'s `raising_call_outside_protect` refuses a raising C call
//! anywhere else, so a new one is a new wrapper here, with its raise stated.
//!
//! The value-level wrappers are SAFE: they take and return `rb`'s
//! typed values (`RString`, `RArray`, `RHash`, `Value`, ...), slices and the
//! layer's `Encoding`, so a live value of the right kind is the type's
//! promise, not the caller's - under the rule every Ruby extension keeps, that
//! a Ruby value stays on the stack (`rake dylint`'s `ruby_value_on_heap`).
//! One that
//! takes no Ruby value takes `&Ruby`, the proof it runs on a Ruby thread with
//! the GVL (`Ruby` is `!Send`, so a GVL-released body cannot carry one). What
//! a C function would do wrongly with a value's state - a frozen object, a
//! Hash key that runs Ruby, a hidden object - the `nupur_sys` wrapper itself
//! refuses (`Refused`), and its `Error` is made here ([`refusal`]); what is
//! checked here, before the C call, is a bound or a length the C would not
//! check. The wrappers over raw memory -
//! typed data and Ruby's allocator, and a String of unwritten bytes - stay
//! `unsafe`, with their contracts stated.
//!
//! What is here is checked, not kept by hand: which C functions raise is
//! one table in the lints (`nupur_lints`' `NON_RAISING`, every function
//! not in it taken to raise), and `rake dylint` fails on a call of Ruby's C
//! in this module outside [`call`] - a read that raises nothing belongs with
//! the values (`rb::value`, `rb::object` for an object's hidden ivars,
//! `rb::method` for the current frame) - and on a
//! `call` that protects nothing. The protection itself, `$!` and the calls
//! that raise on purpose are [`protect`]'s, the one part held to neither.

#![allow(unsafe_code)]
/* `raw` is the crate's alone (`pub(crate) mod raw`): every item says so
 * itself, and a `pub` that only reads as wider is refused. */
#![deny(unreachable_pub)]
/* Every wrapper's contract is the module's, stated once above. */
#![allow(clippy::missing_safety_doc)]

use core::ffi::{c_int, c_void};

use crate::rb::value::AsSys;
use crate::rb::ReprValue;
use crate::rb::{
    Error, ExceptionClass, Float, Id, Integer, RArray, RClass, RHash, RModule, RString, Range,
    Ruby, Symbol, Value,
};

use crate::encoding::Encoding;

mod protect;
#[cfg(feature = "alloc-inject")]
pub(crate) use protect::set_raise_injector;
use protect::{call, call_allocating, call_allocating_with, call_with, error_of};
pub(crate) use protect::{keeping_errinfo, pending_exit};

/// Whether a text of `len` bytes has a length a `long` holds:
/// `int::capacity` answers the largest `long` for one past it, so a call
/// handed that would read a text cut short.
#[inline]
fn fits_long(len: usize) -> bool {
    usize::try_from(crate::int::capacity(len)).ok() == Some(len)
}

/// `vals` as the C array and `int` count a call takes; `ArgumentError`
/// with `what` for a count an `int` cannot hold. `Value` is
/// `repr(transparent)` over `nupur_sys`'s, itself over `VALUE`, so the
/// slice is that array. The values stay where the caller keeps them - on
/// its stack, for the GC.
#[inline]
fn c_args<'a>(
    vals: &'a [Value],
    what: &'static str,
) -> Result<nupur_sys::c_args::CArgs<'a>, Error> {
    nupur_sys::c_args::CArgs::new(c_sys_values(vals))
        .ok_or_else(|| crate::rb::error::arg_error(what))
}

/// [`c_args`] for a call that takes a `long` length.
#[inline]
fn c_values<'a>(
    vals: &'a [Value],
    what: &'static str,
) -> Result<nupur_sys::c_args::CValues<'a>, Error> {
    nupur_sys::c_args::CValues::new(c_sys_values(vals))
        .ok_or_else(|| crate::rb::error::arg_error(what))
}

/// [`c_values`] for keys and values in pairs: an odd length is refused too.
#[inline]
fn c_pairs<'a>(
    pairs: &'a [Value],
    what: &'static str,
) -> Result<nupur_sys::c_args::CPairs<'a>, Error> {
    nupur_sys::c_args::CPairs::new(c_sys_values(pairs))
        .ok_or_else(|| crate::rb::error::arg_error(what))
}

/// `bytes` as the pointer and `long` length a call takes; `ArgumentError`
/// with `what` for a length a `long` cannot hold.
#[inline]
fn c_text<'a>(bytes: &'a [u8], what: &'static str) -> Result<nupur_sys::c_args::CBytes<'a>, Error> {
    nupur_sys::c_args::CBytes::new(bytes).ok_or_else(|| crate::rb::error::arg_error(what))
}

/// `vals` as a slice of `nupur_sys`'s values, which `Value` is
/// `repr(transparent)` over.
#[inline]
fn c_sys_values(vals: &[Value]) -> &[nupur_sys::value::Value] {
    // SAFETY: the same layout, by `repr(transparent)`; the same length.
    unsafe { core::slice::from_raw_parts(vals.as_ptr().cast(), vals.len()) }
}

/// `vals`, `nupur_sys`'s values, as a slice of `Value`, which is
/// `repr(transparent)` over them.
#[inline]
pub(crate) fn values_of_sys(vals: &[nupur_sys::value::Value]) -> &[Value] {
    // SAFETY: the same layout, by `repr(transparent)`; the same length.
    unsafe { core::slice::from_raw_parts(vals.as_ptr().cast(), vals.len()) }
}

/// `nupur_sys`'s token as `rb::Ruby`, which is `repr(transparent)` over it:
/// the same proof, borrowed for as long.
#[inline(always)]
pub(crate) fn ruby_of_sys(gvl: &nupur_sys::value::Ruby) -> &crate::rb::Ruby {
    // SAFETY: the same zero-sized layout, by `repr(transparent)`.
    unsafe { &*core::ptr::from_ref(gvl).cast::<crate::rb::Ruby>() }
}

/* ---- the rest, by what it wraps ---- */

mod check;
mod data;
mod define;
mod exception;
mod invoke;
mod iterate;
#[cfg(feature = "machine")]
mod machine;
mod object;
mod string;
mod symbol;
mod values;
pub(crate) use check::*;
pub(crate) use data::*;
pub(crate) use define::*;
pub(crate) use exception::*;
pub(crate) use invoke::*;
pub(crate) use iterate::*;
#[cfg(feature = "machine")]
pub(crate) use machine::*;
pub(crate) use object::*;
pub(crate) use string::*;
pub(crate) use symbol::*;
pub(crate) use values::*;
