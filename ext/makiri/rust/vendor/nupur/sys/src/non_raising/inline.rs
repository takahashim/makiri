//! The inline reads of rb-sys's stable API: a value's kind and flags, as
//! Ruby's own macros read them. They raise nothing and run no Ruby.

#![allow(unsafe_code)]
#![allow(clippy::missing_safety_doc)]

use super::*;

/// `rb_typeddata_is_kind_of`: is `obj` a TypedData object of `data_type`?
#[inline(always)]
pub fn rb_typeddata_is_kind_of(obj: Value, data_type: &DataType) -> bool {
    // SAFETY: `obj` is live, and `data_type` a type's own table.
    unsafe { rb_sys::rb_typeddata_is_kind_of(obj.as_raw(), data_type.as_ptr()) != 0 }
}

/// `RB_TEST`: Ruby's truthiness.
#[inline(always)]
pub fn rb_test(v: Value) -> bool {
    get_default().rb_test(v.as_raw())
}

/// `RB_SPECIAL_CONST_P`: an immediate.
#[inline(always)]
pub fn special_const_p(v: Value) -> bool {
    get_default().special_const_p(v.as_raw())
}

/// `RB_FIXNUM_P`.
#[inline(always)]
pub fn fixnum_p(v: Value) -> bool {
    get_default().fixnum_p(v.as_raw())
}

/// `RB_OBJ_FROZEN`: an immediate (a Fixnum, a Symbol, `nil`) is always
/// frozen, and only a heap object has a header to read.
#[inline(always)]
pub fn frozen_value_p(v: Value) -> bool {
    // SAFETY: a heap object, as `special_const_p` has just found.
    special_const_p(v) || unsafe { get_default().frozen_p(v.as_raw()) }
}

/// `rb_type`.
#[inline(always)]
pub fn rb_type(v: Value) -> ruby_value_type {
    // SAFETY: a live value, by type.
    unsafe { get_default().rb_type(v.as_raw()) }
}

/// `RB_SYMBOL_P`.
#[inline(always)]
pub fn symbol_p(v: Value) -> bool {
    // SAFETY: a live value, by type.
    unsafe { get_default().symbol_p(v.as_raw()) }
}

/// `RB_INTEGER_TYPE_P`.
#[inline(always)]
pub fn integer_type_p(v: Value) -> bool {
    // SAFETY: a live value, by type.
    unsafe { get_default().integer_type_p(v.as_raw()) }
}

/// `RB_FLOAT_TYPE_P`.
#[inline(always)]
pub fn float_type_p(v: Value) -> bool {
    // SAFETY: a live value, by type.
    unsafe { get_default().float_type_p(v.as_raw()) }
}

/// `RTYPEDDATA_GET_DATA`.
#[inline(always)]
pub(crate) unsafe fn rtypeddata_get_data(v: Value) -> *mut c_void {
    // SAFETY: the caller's: a live TypedData object.
    unsafe { get_default().rtypeddata_get_data(v.as_raw()) }
}

/// Whether `k` is a key Ruby hashes and compares in C: a Symbol, a Fixnum,
/// or a String whose class is String itself. Any other key - a subclass's
/// instance, an object - has its `#hash` and `#eql?` called when it is
/// stored or looked up: the caller's Ruby. Reads the header; runs no Ruby.
///
/// It speaks for the key alone: a Hash that already holds a key of another
/// kind compares a plain key with it by calling `eql?` where their hashes
/// collide (`rb_any_cmp`), and a program may have redefined `eql?` of
/// String or Integer.
#[inline(always)]
pub fn plain_key_p(k: Value) -> bool {
    if symbol_p(k) || fixnum_p(k) {
        return true;
    }
    Str::new(k).is_some() && header_klass_is(k, rb_cString(k.ruby()).as_value())
}
