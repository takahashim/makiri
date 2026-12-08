//! Symbols and ids.

use super::*;

/// `rb_intern3` of a UTF-8 name: raises `NoMemoryError` when the symbol table
/// cannot grow (interning valid UTF-8 raises nothing else).
#[inline]
pub(crate) fn intern(_: &Ruby, name: &str) -> Result<Id, Error> {
    let (p, n) = (
        name.as_ptr() as *const c_char,
        c_len(name.len(), "a name too long for the C API")?,
    );
    call_allocating(|inside| unsafe {
        nupur_sys::raising::rb_intern3(
            inside,
            p,
            n,
            nupur_sys::non_raising::rb_utf8_encoding(inside.ruby()),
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

/// The Symbol of the UTF-8 `name`: [`intern`] and `rb_id2sym`, which raises
/// `NoMemoryError` when a dynamic Symbol is made.
#[inline]
pub(crate) fn sym(ruby: &Ruby, name: &str) -> Result<Symbol, Error> {
    let id = intern(ruby, name)?.as_raw();
    let v = call_allocating(|inside| unsafe { nupur_sys::raising::rb_id2sym(inside, id) })?;
    typed(v, Symbol::from_value, "a C call made no Symbol")
}
