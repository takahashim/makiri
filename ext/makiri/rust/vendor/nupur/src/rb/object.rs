//! What an object is asked or told outside a method call: its hidden
//! instance variables, its hiding from `ObjectSpace`, and its freezing -
//! each a C read or a protected call that runs no Ruby code.

#![allow(unsafe_code)]

use super::error::Error;
use super::value::{AsSys, HiddenName, OwnedId, ReprValue, Value};

/// `rb_attr_get`: a hidden ivar's value, or nil. Runs no Ruby code (an
/// attribute read, not a method call), and raises nothing in any Ractor (a
/// [`HiddenId`](super::value::HiddenId) is a name the Ractor checks do not
/// apply to).
///
/// Ruby keeps objects of its own under names of this kind - a Struct
/// class's `__members__` is an Array with no class (`rb_obj_hide`'s) - and
/// a hidden object handed on crashes whoever reads its class. One is
/// answered as nil, as an ivar never set is.
#[inline]
pub fn ivar_get(obj: Value, id: impl HiddenName) -> Value {
    Value::from_sys(nupur_sys::non_raising::attr_get_hidden(
        obj.as_sys(),
        id.hidden().as_ivar(),
    ))
}

/// Set the hidden ivar `id` (a name without `@`, so Ruby code cannot see it)
/// of `obj` to `v`: `FrozenError` for a frozen object, and `NoMemoryError`.
///
/// An object Ractors share - a class, a module - takes only a value that
/// is shareable already (`TypeError` otherwise): Ruby's own check is on `@`
/// names alone, and the value would reach every Ractor that reads it.
#[inline]
pub fn ivar_set(obj: Value, id: OwnedId, v: impl ReprValue) -> Result<(), Error> {
    let v = v.as_value();
    /* Frozen first, as the C would refuse it: an immediate or a frozen
     * shareable object is a `FrozenError`, whatever `v` is. */
    obj.check_frozen()?;
    if is_shared(obj) && !is_shareable(v)? {
        return Err(not_shareable());
    }
    /* The walk above marked `v` where it is shareable, which is what the
     * wrapper holds a shared `obj` to. */
    crate::raw::ivar_set(obj, id, v)
}

/// Whether every Ractor may reach `obj`: marked shareable, or a class or a
/// module - which Ruby before 4.0 marks only once something asks
/// (`Ractor.shareable?`), though every Ractor shares one from its birth.
#[inline]
fn is_shared(obj: Value) -> bool {
    let obj = obj.as_sys();
    nupur_sys::non_raising::marked_shareable_p(obj)
        || nupur_sys::non_raising::Nsp::new(obj).is_some()
}

/// Whether `v` is shareable between Ractors (`Ractor.shareable?`): marked
/// so, or found so by the walk Ruby falls back on, which marks it. Runs no
/// Ruby (no `#freeze`); `NoMemoryError`.
#[inline]
pub(crate) fn is_shareable(v: Value) -> Result<bool, Error> {
    Ok(nupur_sys::non_raising::marked_shareable_p(v.as_sys()) || crate::raw::shareable_walk(v)?)
}

/// The `TypeError` of a value a shared object may not keep.
pub(crate) fn not_shareable() -> Error {
    super::error::type_error(
        "a shareable object keeps only values already shareable (Ractor.make_shareable)",
    )
}

/// Freeze `v` (`rb_obj_freeze`); a failed allocation of its frozen shape is
/// `Err` (`NoMemoryError`).
pub fn freeze(v: impl ReprValue) -> Result<(), Error> {
    crate::raw::obj_freeze(v.as_value())
}
