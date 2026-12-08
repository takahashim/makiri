//! What an object is asked or told outside a method call: its hidden
//! instance variables, its hiding from `ObjectSpace`, and whether it is an
//! instance of a class - each a C read or a protected call that runs no Ruby
//! code.

#![allow(unsafe_code)]

use super::error::Error;
use super::value::{AsSys, HiddenId, RClass, RModule, ReprValue, Value};

/// `rb_attr_get`: a hidden ivar's value, or nil. Runs no Ruby code (an
/// attribute read, not a method call), and raises nothing in any Ractor (a
/// [`HiddenId`] is a name the Ractor checks do not apply to).
///
/// Ruby keeps objects of its own under names of this kind - a Struct
/// class's `__members__` is an Array with no class (`rb_obj_hide`'s) - and
/// a hidden object handed on crashes whoever reads its class. One is
/// answered as nil, as an ivar never set is.
#[inline]
pub fn ivar_get(obj: Value, id: HiddenId) -> Value {
    // SAFETY: a live object, and a `HiddenId` is never an `@` name.
    Value::from_sys(unsafe { nupur_sys::non_raising::attr_get_hidden(obj.as_sys(), id.as_raw()) })
}

/// Whether `v` is an immediate (a Fixnum, a Symbol, a flonum, `nil`):
/// a value with no header, which no flag of an object's describes.
#[inline]
pub(crate) fn is_immediate(v: Value) -> bool {
    nupur_sys::non_raising::special_const_p(v.as_sys())
}

/// Set the hidden ivar `id` (a name without `@`, so Ruby code cannot see it)
/// of `obj` to `v`: `FrozenError` for a frozen object, and `NoMemoryError`.
#[inline]
pub fn ivar_set(obj: Value, id: HiddenId, v: impl ReprValue) -> Result<(), Error> {
    crate::raw::ivar_set(obj, id, v.as_value())
}

/// `rb_obj_hide`: take `v`'s class away, so `ObjectSpace` does not list it.
///
/// # Safety
/// `v` is an object no Ruby code holds and none will be handed while it is
/// hidden: a hidden object has no class, and Ruby code given one crashes.
#[inline]
pub(crate) unsafe fn obj_hide(v: Value) {
    // SAFETY: a live object; hiding writes only its class field.
    unsafe { nupur_sys::non_raising::rb_obj_hide(v.as_sys()) };
}

/// Whether `v` is a class or a module - what `rb_obj_is_kind_of` and
/// `rb_class_inherited_p` require, and raise `TypeError` without.
#[inline]
fn is_module(v: Value) -> bool {
    RClass::from_value(v).is_some() || RModule::from_value(v).is_some()
}

/// `rb_obj_is_kind_of`: an instance of `class` or of one deriving from it?
/// `false` when `class` is not a class or module, rather than the
/// `TypeError` the C function raises. Runs no Ruby code.
#[inline]
pub(crate) fn obj_is_kind_of(v: Value, class: Value) -> bool {
    if !is_module(class) {
        return false;
    }
    // SAFETY: both live; `class` is a class or module, checked above.
    unsafe { nupur_sys::non_raising::obj_is_kind_of_module(v.as_sys(), class.as_sys()) }
}

/// `rb_class_inherited_p`: is `sub` `sup` or a descendant of it? `false`
/// when either is not a class or module. Runs no Ruby code.
#[inline]
pub(crate) fn class_inherits(sub: Value, sup: Value) -> bool {
    if !is_module(sub) || !is_module(sup) {
        return false;
    }
    // SAFETY: both live classes or modules, checked above.
    unsafe { nupur_sys::non_raising::class_inherited_p_of_modules(sub.as_sys(), sup.as_sys()) }
}
