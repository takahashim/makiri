//! The calls with a precondition of state, which no type shows: the object is
//! not frozen, a key is one Ruby hashes in C, an object has a class. Each
//! wrapper checks it itself, inside the protection, and answers
//! [`Refused`](crate::state::Refused) where the C would run the caller's
//! Ruby (a `FrozenError` worded by `inspect`, a key's `#hash`) or crash.

use super::*;

/// `rb_ary_push`, inside the protection: [`Refused::Frozen`], and nothing
/// pushed, for a frozen Array - the C would raise `FrozenError` worded by
/// calling the Array's `inspect`, the caller's Ruby (and a crash for a hidden
/// Array).
#[inline(always)]
pub fn rb_ary_push(_: &Protected, ary: Ary, elem: Value) -> Result<Value, Refused> {
    unfrozen(ary.as_value())?;
    // SAFETY: an Array, unfrozen (above), and a value, by their types; the
    // token is the protection and the GVL.
    Ok(unsafe { Value::from_raw(rb_sys::rb_ary_push(ary.into_c(), elem.into_c())) })
}

/// `rb_ary_cat`, inside the protection: refused for a frozen Array, as
/// [`rb_ary_push`].
#[inline(always)]
pub fn rb_ary_cat(_: &Protected, ary: Ary, vals: CValues<'_>) -> Result<Value, Refused> {
    unfrozen(ary.as_value())?;
    // SAFETY: an Array, unfrozen (above), `vals` valid for its length, by
    // their types; the token is the protection and the GVL.
    Ok(unsafe {
        Value::from_raw(rb_sys::rb_ary_cat(
            ary.into_c(),
            vals.ptr().cast(),
            vals.len().get(),
        ))
    })
}

/// `rb_hash_aset`, inside the protection: refused, and nothing stored, for a
/// frozen Hash (as [`rb_ary_push`]) or a key that is not one Ruby hashes in C
/// ([`crate::non_raising::plain_key_p`]): any other has its `#hash` and
/// `#eql?` called, the caller's Ruby.
#[inline(always)]
pub fn rb_hash_aset(_: &Protected, hash: Hsh, key: Value, val: Value) -> Result<Value, Refused> {
    unfrozen(hash.as_value())?;
    plain_key(key)?;
    // SAFETY: a Hash, unfrozen (above), a key Ruby hashes in C (above), and a
    // value; the token is the protection and the GVL.
    Ok(unsafe {
        Value::from_raw(rb_sys::rb_hash_aset(
            hash.into_c(),
            key.into_c(),
            val.into_c(),
        ))
    })
}

/// `rb_enc_associate`, inside the protection: `s` tagged `enc`; refused for
/// a frozen String (as [`rb_ary_push`]).
#[inline(always)]
pub fn rb_enc_associate(_: &Protected, s: Str, enc: Enc) -> Result<Str, Refused> {
    unfrozen(s.as_value())?;
    // SAFETY: a String, unfrozen (above), and an encoding, by their types;
    // the token is the protection and the GVL.
    Ok(unsafe { FromC::from_c(rb_sys::rb_enc_associate(s.into_c(), enc.into_c())) })
}

/// `rb_enumeratorize_with_size` of `recv.meth` with no arguments and no size
/// function, inside the protection: the Enumerator that calls `meth` on
/// `recv` when it is iterated; [`Refused::NoClass`] for a hidden `recv`.
#[inline(always)]
pub fn rb_enumeratorize_with_size(_: &Protected, recv: Value, meth: Sym) -> Result<Value, Refused> {
    classed(recv)?;
    // SAFETY: a value with a class and a Symbol, by their types; no
    // arguments (a null `argv` of count 0) and no size function; the token
    // is the protection and the GVL.
    Ok(unsafe {
        Value::from_raw(rb_sys::rb_enumeratorize_with_size(
            recv.into_c(),
            meth.into_c(),
            0,
            core::ptr::null(),
            None,
        ))
    })
}

/// `rb_include_module`, inside the protection: refused for a frozen `klass`.
#[inline(always)]
pub fn rb_include_module(_: &Protected, klass: Nsp, module: Mdl) -> Result<(), Refused> {
    unfrozen(klass.as_value())?;
    // SAFETY: a class or module and a module, by their types; the token is
    // the protection and the GVL.
    unsafe { rb_sys::rb_include_module(klass.into_c(), module.into_c()) };
    Ok(())
}

/// `rb_hash_lookup2`, inside the protection: the value `key` has in `hash`,
/// or `None` for no entry. The C's "no value" marker is kept inside. A key
/// that is not one Ruby hashes in C is refused, as [`rb_hash_aset`] refuses it.
#[inline(always)]
pub fn rb_hash_lookup2(_: &Protected, hash: Hsh, key: Value) -> Result<Option<Value>, Refused> {
    plain_key(key)?;
    // SAFETY: a Hash and a key Ruby hashes in C; the token is the protection
    // and the GVL. `Qundef` is the answer for no entry, and is not handed out.
    let v = unsafe { rb_sys::rb_hash_lookup2(hash.into_c(), key.into_c(), crate::value::QUNDEF) };
    Ok((v != crate::value::QUNDEF).then(|| unsafe { Value::from_raw(v) }))
}

/// A new Hash of `pairs` (key, value, key, value), made and filled in one
/// call: `rb_hash_new_capa` and `rb_hash_bulk_insert` with nothing between,
/// so no Ruby code can have the Hash - to freeze it or walk it, which the
/// bulk insert does not check - before it is whole. A key that is not one
/// Ruby hashes in C is refused, and nothing is made visible.
#[inline(always)]
pub fn rb_hash_new_of_pairs(
    inside: &Protected,
    capa: core::ffi::c_long,
    pairs: CPairs<'_>,
) -> Result<Hsh, Refused> {
    let hash = rb_hash_new_capa(inside, capa);
    // SAFETY: the Hash made just now, which nothing else holds, in the same
    // protected call: no Ruby code has run since.
    unsafe { rb_hash_bulk_insert(inside, pairs, hash) }?;
    Ok(hash)
}

/// `rb_ivar_set`, inside the protection: a hidden ivar of `obj` (an
/// [`OwnedIvar`]: no `@`, behind the extension's own prefix) set to `val`.
///
/// A frozen `obj` (the C's `FrozenError`, worded by calling its `inspect`)
/// is [`Refused::Frozen`], and a hidden one (a new ivar's shape is read from
/// its class, which it has none of) [`Refused::NoClass`]. When Ractors share
/// `obj` - a class, a module, an object marked shareable - `val` must be
/// marked shareable, or it is [`Refused::NotShareable`]: Ruby checks `@`
/// names alone, and would hand `val` to every Ractor that reads it.
/// ([`rb_ractor_shareable_p_continue`] walks a value not marked yet, and marks
/// it when it is.)
#[inline(always)]
pub fn rb_ivar_set(
    _: &Protected,
    obj: Value,
    name: OwnedIvar,
    val: Value,
) -> Result<Value, Refused> {
    classed(obj)?;
    unfrozen(obj)?;
    if shared(obj) && !marked_shareable_p(val) {
        return Err(Refused::NotShareable);
    }
    // SAFETY: a value with a class, unfrozen, an owned name (no `@`), and a
    // `val` that is shareable where `obj` is shared (above); the token is the
    // protection and the GVL.
    Ok(unsafe {
        Value::from_raw(rb_sys::rb_ivar_set(
            obj.into_c(),
            name.id().into_c(),
            val.into_c(),
        ))
    })
}

/// `rb_check_typeddata`, inside the protection: the data pointer of `obj`,
/// a TypedData object of `data_type`; a value of another type raises
/// `TypeError`. [`Refused::NoClass`], and nothing read, for a hidden `obj`:
/// the C reads its class to word the `TypeError`.
#[inline(always)]
pub fn rb_check_typeddata(
    _: &Protected,
    obj: Value,
    data_type: &DataType,
) -> Result<*mut c_void, Refused> {
    classed(obj)?;
    // SAFETY: a `Value` is an object (never `Qundef`, which only the C
    // makes) with a class, and a type's own table; the token is the
    // protection and the GVL.
    Ok(unsafe { rb_sys::rb_check_typeddata(obj.into_c(), data_type.into_c()) })
}

unsafe extern "C" {
    /* Ruby's `rb_ractor_shareable_p` is inline in its header, and this, the
     * walk it falls back on, is declared only inside it: rb-sys binds
     * neither. C's `bool` is Rust's. */
    #[link_name = "rb_ractor_shareable_p_continue"]
    fn ractor_shareable_p_continue(obj: VALUE) -> bool;
}

/// `rb_ractor_shareable_p_continue`, inside the protection: the walk of an
/// object not marked shareable, which marks what it finds shareable. It runs
/// no Ruby: an unfrozen object ends it, where `rb_ractor_make_shareable`
/// would call its `#freeze`. [`Refused::NoClass`], and nothing walked, for a
/// hidden `obj`.
///
/// What the walk reaches from a visible object is what `Ractor.shareable?`
/// reaches from it, which Ruby code calls on any object: a hidden object
/// nothing else refers to ([`Hidden`](crate::hidden::Hidden)'s) is not
/// among it.
#[inline(always)]
pub fn rb_ractor_shareable_p_continue(_: &Protected, obj: Value) -> Result<bool, Refused> {
    classed(obj)?;
    // SAFETY: a value with a class (above), walked as `Ractor.shareable?`
    // walks one; the token is the protection and the GVL.
    Ok(unsafe { ractor_shareable_p_continue(obj.into_c()) })
}

/// A class's name as [`rb_obj_classname`] copies it out: at most
/// [`ClassName::MAX`] bytes, a longer one cut at a character boundary.
#[derive(Clone, Copy)]
pub struct ClassName {
    bytes: [u8; ClassName::MAX],
    len: usize,
}

impl ClassName {
    /// The longest name kept: it is written into a message.
    pub const MAX: usize = 128;

    /// The name's bytes; empty when the C made none.
    #[inline]
    pub fn as_bytes(&self) -> &[u8] {
        self.bytes.get(..self.len).unwrap_or_default()
    }
}

/// `rb_obj_classname`, inside the protection: the name of `obj`'s class,
/// copied out before anything else runs - an anonymous class's
/// (`#<Class:0x...>`) is a String made by the call, which nothing refers to
/// once it returns. [`Refused::NoClass`] for a hidden `obj`: the C would
/// read the class it has none of.
#[inline(always)]
pub fn rb_obj_classname(_: &Protected, obj: Value) -> Result<ClassName, Refused> {
    classed(obj)?;
    // SAFETY: a value with a class (above); the token is the protection and
    // the GVL.
    let p = unsafe { rb_sys::rb_obj_classname(obj.into_c()) };
    let mut out = ClassName {
        bytes: [0; ClassName::MAX],
        len: 0,
    };
    if p.is_null() {
        return Ok(out);
    }
    // SAFETY: a NUL-terminated C string, owned by the class or by the String
    // the call made, read and copied here with nothing run between.
    let name = unsafe { core::ffi::CStr::from_ptr(p) }.to_bytes();
    let mut n = name.len().min(ClassName::MAX);
    /* At a character boundary, so a cut name ends in a whole character. */
    while n > 0 && name.get(n).is_some_and(|&b| (b & 0xC0) == 0x80) {
        n -= 1;
    }
    if let (Some(d), Some(s)) = (out.bytes.get_mut(..n), name.get(..n)) {
        d.copy_from_slice(s);
        out.len = n;
    }
    Ok(out)
}
