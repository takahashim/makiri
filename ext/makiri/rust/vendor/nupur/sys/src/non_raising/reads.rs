//! A value proved to be of a kind, read with no check of its own: a String's
//! flags, length and bytes, an Array's elements, a Float, a Hash's size, a
//! Bignum's sign.

#![allow(unsafe_code)]
#![allow(clippy::missing_safety_doc)]

use super::*;

#[inline(always)]
pub(super) unsafe fn rstring_len(v: Value) -> usize {
    // SAFETY: the caller's: a live String.
    crate::int::len(unsafe { get_default().rstring_len(v.as_raw()) })
}

#[inline(always)]
pub(super) unsafe fn rstring_ptr(v: Value) -> *const core::ffi::c_char {
    // SAFETY: the caller's: a live String.
    unsafe { get_default().rstring_ptr(v.as_raw()) }
}

#[inline(always)]
pub(super) unsafe fn rarray_len(v: Value) -> usize {
    // SAFETY: the caller's: a live Array.
    crate::int::len(unsafe { get_default().rarray_len(v.as_raw()) })
}

/// A String's header flags word, as bits.
#[inline(always)]
pub fn string_flags(s: Str) -> usize {
    // SAFETY: a String is a heap object, whose header is `RBasic`.
    unsafe { rbasic_flags(s.0) }
}

/// `RSTRING_LEN`, as a `usize`.
#[inline(always)]
pub fn string_len(s: Str) -> usize {
    // SAFETY: a String, by its kind.
    unsafe { rstring_len(s.0) }
}

/// A String's buffer and length in bytes (`RSTRING_PTR`, `RSTRING_LEN`).
/// The pointer is good only while nothing can move, grow or free the buffer.
#[inline(always)]
pub(crate) fn string_parts(s: Str) -> (*const core::ffi::c_char, usize) {
    // SAFETY: a String, by its kind.
    unsafe { (rstring_ptr(s.0), rstring_len(s.0)) }
}

/// `RARRAY_LEN`, as a `usize`.
#[inline(always)]
pub fn array_len(a: Ary) -> usize {
    // SAFETY: an Array, by its kind.
    unsafe { rarray_len(a.0) }
}

/// An Array's buffer (`RARRAY_CONST_PTR`): good only while nothing can
/// move it - a change of the Array's length or room, or a GC that moves an
/// Array no stack holds.
#[inline(always)]
pub fn array_ptr(a: Ary) -> *const Value {
    // SAFETY: an Array, by its kind; `Value` is laid out as `VALUE`.
    unsafe { get_default().rarray_const_ptr(a.0.as_raw()).cast() }
}

/// `RARRAY_AREF` after a length check: element `i`, or `None` past the end.
/// Inline, where `rb_ary_entry` would be a call into Ruby for each element;
/// the pointer is read and used at once, with nothing between that could
/// move the elements or change the length.
#[inline(always)]
pub fn array_get(a: Ary, i: usize) -> Option<Value> {
    if i >= array_len(a) {
        return None;
    }
    // SAFETY: `i` is below the length just read, so the element at it is
    // inside the Array's buffer, and live while the Array is.
    Some(unsafe { Value::from_raw(*get_default().rarray_const_ptr(a.0.as_raw()).add(i)) })
}

/// `NUM2DBL` of a Float.
#[inline(always)]
pub fn float_value(f: Flo) -> f64 {
    // SAFETY: a Float (flonum or heap), by its kind.
    unsafe { get_default().num2dbl(f.0.as_raw()) }
}

/// `RHASH_SIZE`, by Ruby's own function (`rb_hash_size_num`) and not
/// rb-sys's inline read, which finds an ST table by an add that an
/// extension built with overflow checks keeps as a panic path - and this
/// is read inside protected calls, which must not unwind.
#[inline(always)]
pub fn hash_len(h: Hsh) -> usize {
    // SAFETY: a Hash, by its kind, under the GVL its proof was made with.
    let n = unsafe { rb_sys::rb_hash_size_num(h.0.as_raw()) };
    /* A `size_t` is as wide as a `usize` wherever Ruby runs: the fallback
     * is unreachable. */
    usize::try_from(n).unwrap_or(usize::MAX)
}

/// `RBIGNUM_NEGATIVE_P`.
#[inline(always)]
pub fn bignum_negative_p(b: Big) -> bool {
    // SAFETY: a Bignum, by its kind.
    unsafe { get_default().bignum_negative_p(b.0.as_raw()) }
}

/// `rb_absint_size` of a Bignum: the bytes its magnitude takes. Reads its
/// digits, converts nothing.
#[inline(always)]
#[cfg_attr(
    dylint_lib = "nupur_lints",
    allow(
        raising_call_outside_protect,
        reason = "its raise is for a non-Integer, converted by `#to_int`; a Big is one"
    )
)]
pub fn bignum_absint_size(b: Big) -> size_t {
    // SAFETY: a Bignum, by its kind.
    unsafe { rb_sys::rb_absint_size(b.0.as_raw(), core::ptr::null_mut()) }
}
