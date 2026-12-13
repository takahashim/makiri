//! The encodings: the indices of the builtin ones, Ruby's UTF-8, and a
//! String's own.

#![allow(unsafe_code)]
#![allow(clippy::missing_safety_doc)]

use super::*;

/// `rb_ascii8bit_encindex`: the index of the binary encoding, a constant.
#[inline(always)]
pub fn rb_ascii8bit_encindex(_: &Ruby) -> c_int {
    // SAFETY: a constant read; the token is the GVL.
    unsafe { rb_sys::rb_ascii8bit_encindex() }
}

/// `rb_usascii_encindex`: the index of US-ASCII, a constant.
#[inline(always)]
pub fn rb_usascii_encindex(_: &Ruby) -> c_int {
    // SAFETY: a constant read; the token is the GVL.
    unsafe { rb_sys::rb_usascii_encindex() }
}

/// `rb_utf8_encindex`: the index of UTF-8, a constant.
#[inline(always)]
pub fn rb_utf8_encindex(_: &Ruby) -> c_int {
    // SAFETY: a constant read; the token is the GVL.
    unsafe { rb_sys::rb_utf8_encindex() }
}

/// `rb_utf8_encoding`: Ruby's UTF-8, an immutable global.
#[inline(always)]
pub fn utf8_encoding(_: &Ruby) -> Enc {
    // SAFETY: an immutable global, answered with the GVL held (`&Ruby`); a
    // pointer to a static, never null.
    unsafe { Enc(core::ptr::NonNull::new_unchecked(rb_sys::rb_utf8_encoding())) }
}

/// `rb_enc_from_index`: the encoding at `idx`, `None` for none.
///
/// # Safety
/// `idx` is an index `rb_enc_find_index` answered (which loads the encoding),
/// or one a String's tag holds: its encoding is loaded.
#[inline(always)]
pub(crate) unsafe fn enc_loaded_at(idx: c_int) -> Option<Enc> {
    // SAFETY: a table read; the contract says what it finds is complete.
    Enc::from_c(unsafe { rb_sys::rb_enc_from_index(idx) })
}

/// `rb_enc_get` of a String: the encoding it is tagged with.
#[inline(always)]
#[cfg_attr(
    dylint_lib = "nupur_lints",
    allow(
        raising_call_outside_protect,
        reason = "rb_enc_get raises for a File (a method call) or a Symbol (a String made); a Str is a String, whose tag it reads"
    )
)]
pub fn string_encoding(s: Str) -> Enc {
    // SAFETY: a String, by its kind; Ruby answers the encoding its tag names,
    // one of its table's, never null.
    unsafe {
        Enc(core::ptr::NonNull::new_unchecked(rb_sys::rb_enc_get(
            s.0.as_raw(),
        )))
    }
}

/// `rb_enc_get_index` of a String: its encoding's index, looked up past the
/// ones its flags hold inline.
#[inline(always)]
#[cfg_attr(
    dylint_lib = "nupur_lints",
    allow(
        raising_call_outside_protect,
        reason = "rb_enc_get_index raises for a File or a Symbol, as rb_enc_get; a Str is a String, whose index is an ivar read when it is not inline"
    )
)]
pub fn string_encoding_index(s: Str) -> c_int {
    // SAFETY: a String, by its kind.
    unsafe { rb_sys::rb_enc_get_index(s.0.as_raw()) }
}
