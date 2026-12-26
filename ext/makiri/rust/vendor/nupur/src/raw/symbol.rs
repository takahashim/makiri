//! Symbols and ids.

use super::*;

/// `rb_intern3` of a UTF-8 name: raises `NoMemoryError` when the symbol table
/// cannot grow (interning valid UTF-8 raises nothing else).
#[inline]
pub(crate) fn intern(ruby: &Ruby, name: &str) -> Result<Id, Error> {
    let gvl = ruby.sys();
    let b = c_text(name.as_bytes(), "a name too long for the C API")?;
    call_allocating(gvl, |inside| {
        nupur_sys::raising::rb_intern3(
            inside,
            b,
            nupur_sys::non_raising::utf8_encoding(inside.ruby()),
        )
    })
    .map(Id::from_raw)
}

/// A NUL-terminated name, interned as UTF-8 by [`intern`]: `ArgumentError`
/// for one that is not UTF-8. Not `rb_intern`, which interns its name as
/// US-ASCII, so a name past ASCII would be one no Ruby source spells.
#[inline]
pub(crate) fn intern_cstr(ruby: &Ruby, name: &core::ffi::CStr) -> Result<Id, Error> {
    let name = name
        .to_str()
        .map_err(|_| crate::rb::error::arg_error("a name that is not UTF-8"))?;
    intern(ruby, name)
}

/// `name` as a `&str`: `ArgumentError` for one that is not UTF-8.
#[inline]
fn utf8_name(name: &core::ffi::CStr) -> Result<&str, Error> {
    name.to_str()
        .map_err(|_| crate::rb::error::arg_error("a name that is not UTF-8"))
}

/// The `ArgumentError` of a name `nupur_sys::kind` refused as an ivar's.
fn bad_name(why: nupur_sys::ivar::BadName) -> Error {
    crate::rb::error::arg_error(match why {
        nupur_sys::ivar::BadName::Public => "a hidden ivar's name does not start with @",
        nupur_sys::ivar::BadName::TooLong => "a hidden ivar's own name is at most 64 bytes",
    })
}

/// A hidden ivar's name (`HiddenIvar::intern`): `ArgumentError` for one
/// that starts with `@` or is not UTF-8, `NoMemoryError` as [`intern`].
#[inline]
pub(crate) fn intern_hidden(
    ruby: &Ruby,
    name: &core::ffi::CStr,
) -> Result<nupur_sys::ivar::HiddenIvar, Error> {
    let name = utf8_name(name)?;
    call_allocating(ruby.sys(), |inside| {
        nupur_sys::ivar::HiddenIvar::intern(inside, name)
    })?
    .map_err(bad_name)
}

/// The extension's own ivar name (`OwnedIvar::intern`): `ArgumentError`
/// for one past 64 bytes or not UTF-8, `NoMemoryError` as [`intern`].
#[inline]
pub(crate) fn intern_owned(
    ruby: &Ruby,
    name: &core::ffi::CStr,
) -> Result<nupur_sys::ivar::OwnedIvar, Error> {
    let name = utf8_name(name)?;
    call_allocating(ruby.sys(), |inside| {
        nupur_sys::ivar::OwnedIvar::intern(inside, name)
    })?
    .map_err(bad_name)
}

/// The Symbol of the UTF-8 `name`: [`intern`] and `rb_id2sym`, which raises
/// `NoMemoryError` when a dynamic Symbol is made.
#[inline]
pub(crate) fn sym(ruby: &Ruby, name: &str) -> Result<Symbol, Error> {
    id_sym(ruby, intern(ruby, name)?)
}

/// `rb_id2sym`: the Symbol of `id`, which raises `NoMemoryError` when a
/// dynamic Symbol is made.
#[inline]
pub(crate) fn id_sym(ruby: &Ruby, id: Id) -> Result<Symbol, Error> {
    let gvl = ruby.sys();
    let id = id.as_raw();
    let v = call_allocating(gvl, |inside| nupur_sys::raising::rb_id2sym(inside, id))?;
    Ok(Symbol::from_proof(v))
}

/// `rb_sym2str`: raises `NoMemoryError` when a static Symbol's name String is
/// made for the first time. Runs no Ruby code.
#[inline]
pub(crate) fn sym2str(sym: Symbol) -> Result<RString, Error> {
    let gvl_of = sym.as_sys();
    let gvl = gvl_of.ruby();
    let sym = sym.proof();
    let s = call_allocating(gvl, |inside| nupur_sys::raising::rb_sym2str(inside, sym))?;
    Ok(RString::from_proof(s))
}
