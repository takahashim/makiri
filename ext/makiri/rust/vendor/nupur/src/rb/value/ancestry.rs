//! Whether a value is an instance of a class, and a class a descendant of
//! another: Ruby's ancestry, read without running Ruby code. Both C
//! functions raise `TypeError` for an argument that is not a class or
//! module, so each is asked only of a value [`Nsp::new`] proved one, and
//! answers `false` instead.

#![forbid(unsafe_code)]

use super::{AsSys, Value};
use nupur_sys::non_raising::Nsp;

/// `rb_obj_is_kind_of`: an instance of `class` or of one deriving from it?
/// `false` when `class` is not a class or module, rather than the
/// `TypeError` the C function raises. Runs no Ruby code.
#[inline]
pub(crate) fn obj_is_kind_of(v: Value, class: Value) -> bool {
    Nsp::new(class.as_sys())
        .is_some_and(|module| nupur_sys::non_raising::obj_is_kind_of_module(v.as_sys(), module))
}

/// `rb_class_inherited_p`: is `sub` `sup` or a descendant of it? `false`
/// when either is not a class or module. Runs no Ruby code.
#[inline]
pub(crate) fn class_inherits(sub: Value, sup: Value) -> bool {
    let (Some(sub), Some(sup)) = (Nsp::new(sub.as_sys()), Nsp::new(sup.as_sys())) else {
        return false;
    };
    nupur_sys::non_raising::class_inherited_p_of_modules(sub, sup)
}
