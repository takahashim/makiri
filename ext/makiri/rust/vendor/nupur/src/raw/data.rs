//! Typed data: the protected steps of `nupur_sys::typed`'s objects.

#![forbid(unsafe_code)]

use super::*;
use nupur_sys::data_type::DataType;
use nupur_sys::typed::{DataCls, EmbeddedKind, Fresh, HiddenObj, Obj, Payload, TypedKind, Unmade};

/// `rb_check_typeddata`: raises `TypeError` for a value that is not of `ty`.
#[inline]
pub(crate) fn check_typeddata(
    v: nupur_sys::value::Value,
    ty: &DataType,
) -> Result<*mut c_void, Error> {
    call(v.ruby(), |inside| {
        nupur_sys::raising::rb_check_typeddata(inside, v, ty)
    })?
    .map_err(|why| refusal(crate::rb::Value::from_sys(v), why))
}

/// The `Err` an [`Unmade`] stands for.
fn unmade(why: Unmade) -> Error {
    match why {
        Unmade::Caught(caught) => error_of(caught),
        Unmade::NotShareable => crate::rb::object::not_shareable(),
        Unmade::NoData => {
            crate::rb::error::internal_error("a TypedData object was made without its data")
        }
    }
}

/// `TypedKind::make`: raises `NoMemoryError`, the payload dropped.
#[inline]
pub(crate) fn typed_make<T: Payload, const N: usize, const M: usize>(
    kind: &'static TypedKind<T, N, M>,
    gvl: &nupur_sys::value::Ruby,
    klass: DataCls,
    data: T,
    roots: [nupur_sys::value::Value; N],
    tables: [nupur_sys::hidden::Table; M],
) -> Result<Fresh<T, N, M>, Error> {
    kind.make(gvl, klass, data, roots, tables).map_err(unmade)
}

/// `EmbeddedKind::make`: raises `NoMemoryError`.
#[inline]
pub(crate) fn embedded_make<T: Payload + Copy, const N: usize>(
    kind: &'static EmbeddedKind<T, N>,
    gvl: &nupur_sys::value::Ruby,
    klass: DataCls,
    data: T,
    roots: [nupur_sys::value::Value; N],
) -> Result<nupur_sys::value::Value, Error> {
    kind.make(gvl, klass, data, roots).map_err(unmade)
}

/// `Fresh::publish`: a shareable type's object frozen and marked; raises
/// `NoMemoryError`.
#[inline]
pub(crate) fn publish<T: Payload, const N: usize, const M: usize>(
    fresh: Fresh<T, N, M>,
    gvl: &nupur_sys::value::Ruby,
) -> Result<Obj<T, N, M>, Error> {
    fresh.publish(gvl).map_err(error_of)
}

/// `rb_ivar_set` of a hidden ivar on an object just made: raises
/// `NoMemoryError`; a value a shareable type's object may not keep is
/// `TypeError`.
#[inline]
pub(crate) fn fresh_ivar_set<T: Payload, const N: usize, const M: usize>(
    fresh: &Fresh<T, N, M>,
    gvl: &nupur_sys::value::Ruby,
    id: crate::rb::OwnedId,
    v: crate::rb::Value,
) -> Result<(), Error> {
    let (id, sv) = (id.as_ivar(), v.as_sys());
    call_allocating(gvl, move |inside| fresh.set_ivar(inside, id, sv))?
        .map_err(|why| refusal(v, why))
}

/// `HiddenObj::reveal`: raises `NoMemoryError`, the object left hidden.
#[inline]
pub(crate) fn reveal_obj<T: Payload, const N: usize, const M: usize>(
    hidden: HiddenObj<T, N, M>,
    gvl: &nupur_sys::value::Ruby,
) -> Result<Obj<T, N, M>, Error> {
    hidden.reveal(gvl).map_err(error_of)
}
