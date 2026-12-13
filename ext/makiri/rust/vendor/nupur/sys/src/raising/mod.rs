//! The C calls of Ruby's that can RAISE, each a wrapper that takes the proof
//! it runs inside [`crate::protect::call`]'s `rb_protect`: a `&Protected`,
//! which only that call's thunk lends. So a raise from one of them comes back
//! to `call`'s caller as [`crate::protect::Caught`] instead of `longjmp`ing
//! over Rust frames, by the type rather than by a lint.
//!
//! Each is the C function's own signature with the token first. What a call's
//! types cannot show of the C - that the object is not frozen, that a key is
//! one Ruby hashes in C, that an object has a class - is checked here, inside
//! the protection, and answered as [`crate::state::Refused`]: a wrapper that
//! has such a precondition is the one that holds it, so no caller, and no
//! other path to the call (the machine's), can omit it. What makes the answer
//! a value of Nupur's types, and the `Error` of a refusal, is Nupur's
//! (`nupur::raw`). Which functions raise is the lints' table (`nupur_lints`'
//! `NON_RAISING`; every function not in it is taken to raise), and each one
//! Nupur calls is here.
//!
//! # Safety
//!
//! The wrappers made by `raising!` are `unsafe fn`s for what a raw `VALUE`
//! cannot show: each argument is what the C function takes - a live value of
//! the kind it names, a pointer to memory it may read (or write) for the
//! call. Being inside the protection, and so holding the GVL, is the
//! token's.

#![allow(unsafe_code)]
#![allow(clippy::missing_safety_doc)]
use core::ffi::{c_int, c_void};

use crate::c_args::{AsciiName, CArgs, CBytes, CPairs, CText, CValues, MethodFn};
use crate::data_type::DataType;
use crate::ivar::OwnedIvar;
use crate::non_raising::{
    marked_shareable_p, Ary, Big, Cls, Enc, Exc, Flo, Hsh, Int, LockedStr, Mdl, Nsp, Rng, Str, Sym,
};
use crate::protect::Protected;
use crate::size_t;
use crate::state::{classed, plain_key, shared, unfrozen, Refused};
use crate::value::{Id, Value};
use rb_sys::VALUE;
use rb_sys::{rb_data_type_t, rb_enumerator_size_func};

/// What a wrapper's argument is to C: a [`Value`] its `VALUE`, a pointer to
/// values a pointer to `VALUE`s (`Value` is `repr(transparent)`), and
/// anything else itself.
trait IntoC<C> {
    fn into_c(self) -> C;
}

impl<T> IntoC<T> for T {
    #[inline(always)]
    fn into_c(self) -> T {
        self
    }
}

/// A Bignum, which the `big*` calls read unchecked: its `VALUE`.
impl IntoC<VALUE> for Big {
    #[inline(always)]
    fn into_c(self) -> VALUE {
        self.as_value().as_raw()
    }
}

impl IntoC<rb_sys::ID> for Id {
    #[inline(always)]
    fn into_c(self) -> rb_sys::ID {
        self.as_raw()
    }
}

impl FromC<rb_sys::ID> for Id {
    #[inline(always)]
    unsafe fn from_c(c: rb_sys::ID) -> Id {
        Id::from_raw(c)
    }
}

impl IntoC<VALUE> for Str {
    #[inline(always)]
    fn into_c(self) -> VALUE {
        self.as_value().as_raw()
    }
}

impl IntoC<VALUE> for Sym {
    #[inline(always)]
    fn into_c(self) -> VALUE {
        self.as_value().as_raw()
    }
}

impl IntoC<VALUE> for Exc {
    #[inline(always)]
    fn into_c(self) -> VALUE {
        self.as_value().as_raw()
    }
}

impl IntoC<VALUE> for Rng {
    #[inline(always)]
    fn into_c(self) -> VALUE {
        self.as_value().as_raw()
    }
}

impl IntoC<VALUE> for Cls {
    #[inline(always)]
    fn into_c(self) -> VALUE {
        self.as_value().as_raw()
    }
}

impl IntoC<VALUE> for Mdl {
    #[inline(always)]
    fn into_c(self) -> VALUE {
        self.as_value().as_raw()
    }
}

impl IntoC<VALUE> for Nsp {
    #[inline(always)]
    fn into_c(self) -> VALUE {
        self.as_value().as_raw()
    }
}

impl IntoC<*const core::ffi::c_char> for AsciiName<'_> {
    #[inline(always)]
    fn into_c(self) -> *const core::ffi::c_char {
        self.ptr()
    }
}

impl IntoC<*const crate::rb_encoding> for Enc {
    #[inline(always)]
    fn into_c(self) -> *const crate::rb_encoding {
        self.as_ptr()
    }
}

impl IntoC<*const core::ffi::c_char> for &core::ffi::CStr {
    #[inline(always)]
    fn into_c(self) -> *const core::ffi::c_char {
        self.as_ptr()
    }
}

impl IntoC<VALUE> for Ary {
    #[inline(always)]
    fn into_c(self) -> VALUE {
        self.as_value().as_raw()
    }
}

impl IntoC<VALUE> for Hsh {
    #[inline(always)]
    fn into_c(self) -> VALUE {
        self.as_value().as_raw()
    }
}

impl IntoC<VALUE> for Value {
    #[inline(always)]
    fn into_c(self) -> VALUE {
        self.as_raw()
    }
}

impl IntoC<*const VALUE> for *const Value {
    #[inline(always)]
    fn into_c(self) -> *const VALUE {
        self.cast()
    }
}

impl IntoC<*mut VALUE> for *mut Value {
    #[inline(always)]
    fn into_c(self) -> *mut VALUE {
        self.cast()
    }
}

/// A TypedData type, as the C API takes it: its `rb_data_type_t`.
impl IntoC<*const rb_data_type_t> for &DataType {
    #[inline(always)]
    fn into_c(self) -> *const rb_data_type_t {
        self.as_ptr()
    }
}

/// An enumerator's size function (`rb_enumeratorize_with_size`'s
/// `size_fn`), in values: `Value` is `repr(transparent)`, so it is the
/// function C calls.
pub type EnumeratorSize =
    Option<unsafe extern "C" fn(recv: Value, argv: Value, eobj: Value) -> Value>;

impl IntoC<rb_enumerator_size_func> for EnumeratorSize {
    #[inline(always)]
    fn into_c(self) -> rb_enumerator_size_func {
        // SAFETY: the same function pointer; its arguments and answer are
        // `VALUE`s to C.
        self.map(|f| unsafe {
            core::mem::transmute::<
                unsafe extern "C" fn(Value, Value, Value) -> Value,
                unsafe extern "C" fn(VALUE, VALUE, VALUE) -> VALUE,
            >(f)
        })
    }
}

/// What C's answer is to a wrapper's caller: a `VALUE` a [`Value`], anything
/// else itself.
trait FromC<C> {
    /// # Safety
    ///
    /// `c` is what a C call of Ruby's just returned, on its thread.
    unsafe fn from_c(c: C) -> Self;
}

impl<T> FromC<T> for T {
    #[inline(always)]
    unsafe fn from_c(c: T) -> T {
        c
    }
}

impl FromC<VALUE> for Value {
    #[inline(always)]
    unsafe fn from_c(c: VALUE) -> Value {
        // SAFETY: what a C call of Ruby's returned, under the protection: a
        // live value on this frame, or an immediate. Never `Qundef`: a
        // function that answers it as "no value" (as `rb_hash_lookup2` does)
        // is wrapped by hand, which turns it into `None` before a `Value`
        // is made.
        unsafe { Value::from_raw(c) }
    }
}

/// What a C function that always answers one kind of object - `rb_hash_new`
/// a Hash, `rb_str_dup` a String - hands back, as the kind. The macros'
/// declared return type is the claim, which each function's documentation in
/// Ruby's headers backs; a debug build tests it.
macro_rules! from_c_kind {
    ($($kind:ident),*) => {$(
        impl FromC<VALUE> for $kind {
            #[inline(always)]
            unsafe fn from_c(c: VALUE) -> $kind {
                // SAFETY: the C call answered an object of this kind, which
                // the wrapper's declared return type says, and a type never
                // changes; it is no `Qundef`.
                let kind = unsafe { $kind::new_unchecked(Value::from_raw(c)) };
                debug_assert!($kind::new(kind.as_value()).is_some());
                kind
            }
        }
    )*};
}

from_c_kind!(Str, Ary, Hsh, Flo, Int, Sym, Cls, Mdl);

macro_rules! safe_raising {
    ($(fn $name:ident($($arg:ident: $ty:ty),*) $(-> $ret:ty)?;)*) => {$(
        #[doc = concat!("`", stringify!($name), "`, inside the protection.")]
        #[inline(always)]
        pub fn $name(_: &Protected, $($arg: $ty),*) $(-> $ret)? {
            // SAFETY: every argument is a typed value (a kind, a name, a
            // number) the C function takes as it is, and the token is the
            // protection and the GVL.
            unsafe { FromC::from_c(rb_sys::$name($(IntoC::into_c($arg)),*)) }
        }
    )*};
}

mod contract;
mod guarded;
mod runs_ruby;
mod total;
pub(crate) use contract::*;
pub use guarded::*;
pub use runs_ruby::*;
pub use total::*;
