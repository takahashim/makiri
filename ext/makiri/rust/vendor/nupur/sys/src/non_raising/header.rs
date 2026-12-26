//! A heap object's header: its class word, and the flags a String and a
//! shareable object carry; hiding an object writes its class field.

#![allow(unsafe_code)]
#![allow(clippy::missing_safety_doc)]

use super::*;

/// `rb_obj_hide`: take `obj`'s class away.
///
/// # Safety
///
/// `obj` is an object no Ruby code holds, and none will be handed while it
/// is hidden. An immediate has no header to take the class from: it is left
/// as it is.
#[inline(always)]
pub(crate) unsafe fn rb_obj_hide(obj: Value) {
    if special_const_p(obj) {
        return;
    }
    // SAFETY: a heap object, as checked, and the rest the contract.
    unsafe { rb_sys::rb_obj_hide(obj.as_raw()) };
}

/// The header every heap object starts with (`RBasic`), at the address a
/// non-immediate's word is.
#[inline(always)]
pub(super) fn rbasic(v: Value) -> *mut rb_sys::RBasic {
    v.as_raw() as *mut rb_sys::RBasic
}

/// A heap object's header flags word (`RBasic::flags`), as bits.
///
/// # Safety
///
/// `v` is a heap object (not an immediate), whose header is `RBasic`.
#[inline(always)]
pub(super) unsafe fn rbasic_flags(v: Value) -> usize {
    // SAFETY: the contract.
    crate::int::word(unsafe { (*rbasic(v)).flags })
}

/// A heap object's `RBasic::klass` word, raw: `None` for an immediate,
/// which has no header; 0 for a hidden object, which has no class.
#[inline(always)]
pub(super) fn header_klass_word(v: Value) -> Option<VALUE> {
    // SAFETY: a heap object, as `special_const_p` has just found.
    (!special_const_p(v)).then(|| unsafe { (*rbasic(v)).klass })
}

/// A heap object's class as its header holds it (`RBasic::klass`): no
/// method call, no singleton class made. `None` for an immediate, which
/// has no header, and for a hidden object, which has no class - a zero
/// word is no `Value` of Ruby's (it is `false`).
#[inline(always)]
pub fn header_klass(v: Value) -> Option<Value> {
    // SAFETY: a heap object with a class, which lives as long as its
    // instance.
    header_klass_word(v)
        .filter(|&k| k != 0)
        .map(|k| unsafe { Value::from_raw(k) })
}

/// Whether a heap object's header holds `class` as its class: no method
/// call, no singleton class made. `false` for an immediate, and for a hidden
/// object (a class is never the zero word).
#[inline(always)]
pub fn header_klass_is(v: Value, class: Value) -> bool {
    /* A zero word is a hidden object's, and Ruby's `false`: no class. */
    class.as_raw() != 0 && header_klass_word(v) == Some(class.as_raw())
}

/// Whether `v` is a hidden object: a heap object whose header holds no
/// class (`rb_obj_hide`'s), which Ruby code given would crash on. An
/// immediate is not.
#[inline(always)]
pub fn hidden_p(v: Value) -> bool {
    header_klass_word(v) == Some(0)
}

/// Whether `v` is marked shareable between Ractors: an immediate, or a heap
/// object with `RUBY_FL_SHAREABLE`. A flag read, so `false` is not "not
/// shareable": Ruby marks a frozen object only when it is first asked, and
/// `rb_ractor_shareable_p_continue` (which walks it, allocating) answers
/// one not marked yet.
#[inline(always)]
pub fn marked_shareable_p(v: Value) -> bool {
    const SHAREABLE: usize = rb_sys::ruby_fl_type::RUBY_FL_SHAREABLE as usize;
    // SAFETY: a live value; a non-immediate has a header to read.
    special_const_p(v) || unsafe { rbasic_flags(v) } & SHAREABLE != 0
}

/// Marks a String's bytes known valid in its encoding - all ASCII
/// (`7BIT`) when `ascii`, else `VALID` - so Ruby never scans them for it:
/// `RB_ENC_CODERANGE_SET`, an inline function of Ruby's headers, which
/// replaces the bits under `RUBY_ENC_CODERANGE_MASK` in the header flags.
///
/// # Safety
///
/// `v` is a String that no other thread can see yet, and its bytes are
/// valid in its encoding (and all ASCII when `ascii`, in an
/// ASCII-compatible encoding: bytes below 0x80 in UTF-16 are not `7BIT`).
/// Ruby's string
/// functions take the mark on trust: a wrong one breaks an invariant they
/// rely on.
#[inline]
pub(crate) unsafe fn str_mark_coderange(v: Str, ascii: bool) {
    let v = v.as_value();
    use rb_sys::ruby_coderange_type as cr;
    let mark = if ascii {
        cr::RUBY_ENC_CODERANGE_7BIT
    } else {
        cr::RUBY_ENC_CODERANGE_VALID
    } as VALUE;
    let mask = cr::RUBY_ENC_CODERANGE_MASK as VALUE;
    // SAFETY: the contract: a heap object (a String), seen by this thread
    // alone, whose header is `RBasic`.
    unsafe {
        let basic = rbasic(v);
        (*basic).flags = ((*basic).flags & !mask) | mark;
    }
}
