//! The C calls that can raise, but not under their precondition, which the
//! wrapper's name and contract state: the reason is the precondition's, so a
//! caller that upholds it (its `unsafe` block's SAFETY says how) inherits
//! nothing it has not shown. The `allow` is at the one call of the C
//! function, here. These are the ones no other module is about - a String's
//! lock and its emptying, a hidden ivar, how two classes are related; one
//! about an encoding or a value's read is in `encoding` or `reads`.

#![allow(unsafe_code)]
#![allow(clippy::missing_safety_doc)]

use super::*;

/// A String locked by `rb_str_locktmp` (`raising::rb_str_locktmp` makes it),
/// whose lock is still held. It is not `Copy`, and the one way to release
/// the lock is [`lend`](LockedStr::lend), which takes it: a lock is released
/// once, and only a String that is locked is - on every way out of the loan.
#[must_use = "a dropped LockedStr leaves the String locked for good: `lend` its bytes"]
pub struct LockedStr(pub(crate) Str);

impl LockedStr {
    /// The String it locks.
    #[inline(always)]
    pub fn as_str(&self) -> Str {
        self.0
    }
}

/// `rb_str_unlocktmp` of a String locked with `rb_str_locktmp`: clears the
/// lock flag, and allocates nothing.
#[inline(always)]
#[cfg_attr(
    dylint_lib = "nupur_lints",
    allow(
        raising_call_outside_protect,
        reason = "rb_str_unlocktmp raises only for a String that is not locked; a LockedStr is one"
    )
)]
pub(crate) fn unlock_held(locked: &LockedStr) {
    // SAFETY: the String is locked (`locked` is made only by a successful
    // `rb_str_locktmp`, and its one caller, a `LockedStr`'s guard, runs once
    // and drops it after), so the one raise, for an unlocked String, cannot
    // happen.
    unsafe {
        rb_sys::rb_str_unlocktmp(locked.0.as_value().as_raw());
    }
}

/// `rb_attr_get` of a hidden ivar: one whose name has no `@` (a
/// [`HiddenIvar`](crate::ivar::HiddenIvar)). A hidden object is answered as
/// `nil`, as an ivar never set is: Ruby keeps objects of its own under such
/// names (a Struct class's `__members__`, an Array with no class), and one
/// handed on would crash whoever reads its class.
#[inline(always)]
#[cfg_attr(
    dylint_lib = "nupur_lints",
    allow(
        raising_call_outside_protect,
        reason = "rb_attr_get raises only RactorIsolationError, and only for an @ name (rb_is_instance_id) of a class, a module or a shareable object read from another Ractor; a HiddenIvar is a name without @"
    )
)]
pub fn attr_get_hidden(obj: Value, name: crate::ivar::HiddenIvar) -> Value {
    // SAFETY: a name without `@`, by its kind, so `rb_attr_get` raises
    // nothing; the ivar's value, live while `obj` is, or `nil`.
    let v = unsafe { Value::from_raw(rb_sys::rb_attr_get(obj.as_raw(), name.id().as_raw())) };
    if hidden_p(v) {
        return obj.ruby().qnil();
    }
    v
}

/// `rb_obj_is_kind_of` of a class or module: an instance of `module` or of
/// one deriving from it? Runs no Ruby code. `false` for a hidden object,
/// which has no class for the C to read: its class word is zero. (A `Value`
/// is never `Qundef`, the one special constant `CLASS_OF` has no class for.)
/// Special constants with a class (a Fixnum, `true`) are asked as they are.
#[inline(always)]
#[cfg_attr(
    dylint_lib = "nupur_lints",
    allow(
        raising_call_outside_protect,
        reason = "its one raise, a non-class, is ruled out by the kind `module` carries"
    )
)]
pub fn obj_is_kind_of_module(v: Value, module: Nsp) -> bool {
    if hidden_p(v) {
        return false;
    }
    // SAFETY: `module` is a Class or a Module, by its kind, so the C's one
    // raise (a non-class) cannot happen; and `v` has a class to read.
    unsafe { rb_sys::rb_obj_is_kind_of(v.as_raw(), module.as_value().as_raw()) == QTRUE }
}

/// `rb_class_inherited_p` of two classes or modules: is `sub` `sup` or a
/// descendant of it? Runs no Ruby code.
#[inline(always)]
#[cfg_attr(
    dylint_lib = "nupur_lints",
    allow(
        raising_call_outside_protect,
        reason = "its one raise, a non-class, is ruled out by the kinds `sub` and `sup` carry"
    )
)]
pub fn class_inherited_p_of_modules(sub: Nsp, sup: Nsp) -> bool {
    // SAFETY: both are Classes or Modules, by their kinds, so the C's one
    // raise (a non-class) cannot happen.
    unsafe {
        rb_sys::rb_class_inherited_p(sub.as_value().as_raw(), sup.as_value().as_raw()) == QTRUE
    }
}

/// `rb_str_set_len(str, 0)` of a String just made: empty it.
///
/// # Safety
///
/// `str` is an unfrozen String that nothing else holds - so it is not
/// locked (`rb_str_locktmp`), not a chilled literal (whose first change
/// warns, and a warning can raise), and its buffer is not shared with
/// another String, for which `rb_str_set_len` raises too.
#[inline(always)]
#[cfg_attr(
    dylint_lib = "nupur_lints",
    allow(
        raising_call_outside_protect,
        reason = "rb_str_set_len raises for a frozen, locked or buffer-sharing String or a length past its room; the contract is a String just made, unfrozen, unlocked and unshared, and 0 is within any room"
    )
)]
pub(crate) unsafe fn str_empty_unfrozen(str: Str) {
    // SAFETY: the contract.
    unsafe { rb_sys::rb_str_set_len(str.as_value().as_raw(), 0) }
}
