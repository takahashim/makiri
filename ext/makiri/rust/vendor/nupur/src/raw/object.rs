//! What any object is told or asked: its freezing, its hidden instance
//! variables, its being shown again after `rb_obj_hide`, its keeping as a
//! GC root, whether Ractors may share it, and its class's name.

use super::*;

/// `rb_obj_freeze`: raises `NoMemoryError` - freezing moves an object with
/// instance variables to a frozen shape, which may allocate.
pub(crate) fn obj_freeze(v: Value) -> Result<(), Error> {
    let gvl_of = v.as_sys();
    let gvl = gvl_of.ruby();
    let v = v.as_sys();
    call_allocating(gvl, |inside| nupur_sys::raising::rb_obj_freeze(inside, v)).map(|_| ())
}

/// `rb_ivar_set` for a hidden ivar (a name without `@`, so Ruby code cannot
/// see it): raises `NoMemoryError`; a frozen object (an immediate is one)
/// is `FrozenError`, and a value an object Ractors share - a class, a
/// module, one marked shareable - may not keep is `TypeError`
/// (`rb::object::is_shareable` walks a value and marks it first); both
/// refused by the wrapper.
#[inline]
pub(crate) fn ivar_set(obj: Value, id: crate::rb::OwnedId, v: Value) -> Result<(), Error> {
    let gvl_of = obj.as_sys();
    let gvl = gvl_of.ruby();
    let (o, v, id) = (obj.as_sys(), v.as_sys(), id.as_ivar());
    call_allocating(gvl, |inside| {
        nupur_sys::raising::rb_ivar_set(inside, o, id, v)
    })?
    .map(|_| ())
    .map_err(|why| refusal(obj, why))
}

/// `v`, rooted with the GC for the rest of the process
/// (`nupur_sys::rooted::Rooted::register`): raises `NoMemoryError` when the
/// root table cannot grow.
pub(crate) fn register_root<T: crate::rb::global::Shareable>(
    v: T,
) -> Result<nupur_sys::rooted::Rooted<T::Sys>, Error> {
    let gvl_of = v.as_value().as_sys();
    let gvl = gvl_of.ruby();
    let k = v.to_sys();
    call_allocating(gvl, |inside| nupur_sys::rooted::Rooted::register(inside, k))
}

/// Whether `v`, an object not marked shareable, is shareable between
/// Ractors all the same: the walk `rb_ractor_shareable_p` falls back on,
/// which marks it and all it reaches when it is, and runs no Ruby (no
/// `#freeze`; an unfrozen object stops it). Its table is a Hash:
/// `NoMemoryError`.
#[inline]
pub(crate) fn shareable_walk(v: Value) -> Result<bool, Error> {
    let gvl_of = v.as_sys();
    let gvl = gvl_of.ruby();
    let handle = v;
    let v = v.as_sys();
    call_allocating(gvl, |inside| {
        nupur_sys::raising::rb_ractor_shareable_p_continue(inside, v)
    })?
    .map_err(|why| refusal(handle, why))
}

/// `rb_obj_classname`: the name of `v`'s class, handed to `f` as bytes - a
/// copy, cut at `nupur_sys`' `ClassName::MAX` bytes, so `f` may do
/// anything. Raises `NoMemoryError`: an anonymous class's name
/// (`#<Class:0x...>`) is a String made on each call.
pub(crate) fn with_classname<R>(v: Value, f: impl FnOnce(&[u8]) -> R) -> Result<R, Error> {
    let gvl_of = v.as_sys();
    let gvl = gvl_of.ruby();
    let handle = v;
    let v = v.as_sys();
    let name = call_allocating(gvl, |inside| {
        nupur_sys::raising::rb_obj_classname(inside, v)
    })?
    .map_err(|why| refusal(handle, why))?;
    let name = name.as_bytes();
    Ok(f(if name.is_empty() { b"Object" } else { name }))
}
