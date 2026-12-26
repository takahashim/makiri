//! What a C call takes that a bare C type would not hold to its contract,
//! each one argument made only of what the call may be given, so a wrapper
//! that takes one needs no `unsafe` for it.
//!
//! A pointer and a length - values, or bytes - is one whose length its C
//! type holds: the pointer is a slice's, valid for the length, and the
//! length fits the `long` (or the `int`) the call declares. Made of a
//! slice, which the caller keeps for the call - on its stack, where the GC
//! sees the values. With them, a name a definition takes ([`AsciiName`]:
//! ASCII, as the C interns it), and a method's function with its arity
//! ([`MethodFn`]: a trampoline of [`crate::entry`], which alone makes one).

#![allow(unsafe_code)]

use core::ffi::c_int;
use core::marker::PhantomData;

use crate::int::Length;
use crate::value::Value;

/// A slice of values and its length as a C `long`, for a call that takes
/// `(long len, const VALUE *ptr)`.
#[derive(Clone, Copy)]
pub struct CValues<'a> {
    ptr: *const Value,
    len: Length,
    _slice: PhantomData<&'a [Value]>,
}

impl<'a> CValues<'a> {
    /// `vals` as the C array a call takes - `Value` is `repr(transparent)`
    /// over `VALUE` - or `None` for a length a `long` cannot hold.
    #[inline(always)]
    pub fn new(vals: &'a [Value]) -> Option<CValues<'a>> {
        Some(CValues {
            ptr: vals.as_ptr(),
            len: Length::new(vals.len())?,
            _slice: PhantomData,
        })
    }

    #[inline(always)]
    pub(crate) fn len(self) -> Length {
        self.len
    }

    #[inline(always)]
    pub(crate) fn ptr(self) -> *const Value {
        self.ptr
    }
}

/// A slice of keys and values, alternating, and its length as a `long`: an
/// even one, for a call that reads them two at a time
/// (`rb_hash_bulk_insert`'s).
#[derive(Clone, Copy)]
pub struct CPairs<'a>(CValues<'a>);

impl<'a> CPairs<'a> {
    /// `pairs` as the C array the call takes, or `None` for an odd length -
    /// a key without its value - or one a `long` cannot hold.
    #[inline(always)]
    pub fn new(pairs: &'a [Value]) -> Option<CPairs<'a>> {
        if !pairs.len().is_multiple_of(2) {
            return None;
        }
        CValues::new(pairs).map(CPairs)
    }

    /// The keys: every other value, from the first.
    #[inline(always)]
    pub(crate) fn keys(self) -> impl Iterator<Item = Value> {
        // SAFETY: `ptr` is valid for `len` values for `'a` (made of a slice
        // borrowed for `'a`), which `Value` is `repr(transparent)` over.
        let all = unsafe {
            core::slice::from_raw_parts(self.0.ptr(), crate::int::len(self.0.len().get()))
        };
        all.iter().step_by(2).copied()
    }

    #[inline(always)]
    pub(crate) fn len(self) -> Length {
        self.0.len()
    }

    #[inline(always)]
    pub(crate) fn ptr(self) -> *const Value {
        self.0.ptr()
    }
}

/// A slice of values and its length as an `int`, for a call that takes
/// `(int argc, const VALUE *argv)`.
#[derive(Clone, Copy)]
pub struct CArgs<'a> {
    ptr: *const Value,
    len: c_int,
    _slice: PhantomData<&'a [Value]>,
}

impl<'a> CArgs<'a> {
    /// `vals` as the C array a call takes, or `None` for a count an `int`
    /// cannot hold.
    #[inline(always)]
    pub fn new(vals: &'a [Value]) -> Option<CArgs<'a>> {
        Some(CArgs {
            ptr: vals.as_ptr(),
            len: crate::int::exact_int(vals.len())?,
            _slice: PhantomData,
        })
    }

    #[inline(always)]
    pub(crate) fn len(self) -> c_int {
        self.len
    }

    #[inline(always)]
    pub(crate) fn ptr(self) -> *const Value {
        self.ptr
    }
}

/// Text and its length as a `long`: the bytes of a `&str`, so UTF-8 by
/// their type, and whether they are all ASCII - what a String made of them
/// is marked ([`rb_utf8_str_new_text`](crate::raising::rb_utf8_str_new_text)).
#[derive(Clone, Copy)]
pub struct CText<'a> {
    bytes: CBytes<'a>,
    ascii: bool,
}

impl<'a> CText<'a> {
    /// `text` as a call takes it, or `None` for a length a `long` cannot
    /// hold.
    #[inline(always)]
    pub fn new(text: &'a str) -> Option<CText<'a>> {
        Some(CText {
            bytes: CBytes::new(text.as_bytes())?,
            ascii: text.is_ascii(),
        })
    }

    #[inline(always)]
    pub(crate) fn bytes(self) -> CBytes<'a> {
        self.bytes
    }

    #[inline(always)]
    pub(crate) fn ascii(self) -> bool {
        self.ascii
    }
}

/// Bytes and their length as a `long`, for a call that takes
/// `(const char *ptr, long len)`.
#[derive(Clone, Copy)]
pub struct CBytes<'a> {
    ptr: *const core::ffi::c_char,
    len: Length,
    _slice: PhantomData<&'a [u8]>,
}

impl<'a> CBytes<'a> {
    /// `bytes` as the pointer and length a call takes, or `None` for a
    /// length a `long` cannot hold.
    #[inline(always)]
    pub fn new(bytes: &'a [u8]) -> Option<CBytes<'a>> {
        Some(CBytes {
            ptr: bytes.as_ptr().cast(),
            len: Length::new(bytes.len())?,
            _slice: PhantomData,
        })
    }

    #[inline(always)]
    pub(crate) fn len(self) -> Length {
        self.len
    }

    #[inline(always)]
    pub(crate) fn ptr(self) -> *const core::ffi::c_char {
        self.ptr
    }
}

/// A name `rb_define_*` takes: those intern it with `rb_intern`, as
/// US-ASCII, so a name past ASCII would define a method or constant no Ruby
/// source can name. Made only of an ASCII C string.
#[derive(Clone, Copy)]
pub struct AsciiName<'a>(&'a core::ffi::CStr);

impl<'a> AsciiName<'a> {
    /// `name`, or `None` for one past ASCII.
    #[inline(always)]
    pub fn new(name: &'a core::ffi::CStr) -> Option<AsciiName<'a>> {
        name.to_bytes().is_ascii().then_some(AsciiName(name))
    }

    #[inline(always)]
    pub(crate) fn ptr(self) -> *const core::ffi::c_char {
        self.0.as_ptr()
    }

    /// The name's bytes, without the NUL.
    #[inline(always)]
    pub(crate) fn bytes(self) -> &'a [u8] {
        self.0.to_bytes()
    }
}

/// A method's function and its arity, as `rb_define_method` takes them: a
/// function Ruby calls with `arity` arguments, in the C signature that
/// arity has (`-1`: `(int argc, VALUE *argv, VALUE self)`).
#[derive(Clone, Copy)]
pub struct MethodFn {
    ptr: unsafe extern "C" fn() -> rb_sys::VALUE,
    arity: c_int,
}

impl MethodFn {
    /// `ptr`, a trampoline of `crate::entry` of this arity.
    #[inline(always)]
    pub(crate) fn of(ptr: unsafe extern "C" fn() -> rb_sys::VALUE, arity: c_int) -> MethodFn {
        MethodFn { ptr, arity }
    }

    #[inline(always)]
    pub(crate) fn ptr(self) -> unsafe extern "C" fn() -> rb_sys::VALUE {
        self.ptr
    }

    #[inline(always)]
    pub(crate) fn arity(self) -> c_int {
        self.arity
    }
}
