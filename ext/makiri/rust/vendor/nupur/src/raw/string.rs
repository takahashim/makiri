//! Strings and their encodings.

#![forbid(unsafe_code)]

use super::*;

/// `rb_utf8_str_new` of `bytes`: raises `NoMemoryError`. The String is tagged
/// UTF-8 without a check: `bytes` that were not would make a wrong String,
/// never a memory error.
#[inline]
pub(crate) fn utf8_str_new(ruby: &Ruby, bytes: &[u8]) -> Result<RString, Error> {
    let gvl = ruby.sys();
    let b = c_text(bytes, "string too large")?;
    let v = call_allocating(gvl, |inside| nupur_sys::raising::rb_utf8_str_new(inside, b))?;
    Ok(RString::from_proof(v))
}

/// `rb_utf8_str_new` of `text`, marked valid UTF-8 (`7BIT` when all
/// ASCII) as it is made: a `&str` is UTF-8 by its type, so Ruby never scans
/// it. Raises `NoMemoryError`.
#[inline]
pub(crate) fn utf8_text_new(ruby: &Ruby, text: &str) -> Result<RString, Error> {
    let t = nupur_sys::c_args::CText::new(text)
        .ok_or_else(|| crate::rb::error::arg_error("string too large"))?;
    let v = call_allocating(ruby.sys(), |inside| {
        nupur_sys::raising::rb_utf8_str_new_text(inside, t)
    })?;
    Ok(RString::from_proof(v))
}

/// [`utf8_str_new`] of each of `texts` into `out`, in one protected call:
/// the String of `texts[i]` in `out[i]`. Every length is checked before the
/// call, so the call makes Strings and nothing else; a `NoMemoryError`
/// midway leaves the Strings made so far in `out`, for the GC. `out` is
/// the caller's, where the GC sees what it holds (a value on the heap is
/// `ruby_value_on_heap`'s), and as long as `texts`; another length is an
/// internal error.
#[inline]
pub(crate) fn utf8_strs_new(ruby: &Ruby, texts: &[&[u8]], out: &mut [Value]) -> Result<(), Error> {
    let gvl = ruby.sys();
    if texts.len() != out.len() {
        return Err(crate::rb::error::internal_error(
            "as many Strings as texts are made",
        ));
    }
    for t in texts {
        if !fits_long(t.len()) {
            return Err(crate::rb::error::arg_error("string too large"));
        }
    }
    let all = call_allocating_with(gvl, out, |inside, out| {
        for (t, slot) in texts.iter().zip(out.iter_mut()) {
            /* Checked above: each length fits a `long`; if one did not, no
             * String is made for it, and nothing stands in its slot. */
            let Some(b) = nupur_sys::c_args::CBytes::new(t) else {
                return false;
            };
            *slot = Value::from_sys(nupur_sys::raising::rb_utf8_str_new(inside, b).as_value());
        }
        true
    })?;
    if all {
        Ok(())
    } else {
        Err(crate::rb::error::internal_error(
            "a text's length passed the check and then did not fit",
        ))
    }
}

/// `rb_str_new` of `bytes`: an ASCII-8BIT String, which carries any bytes.
/// Raises `NoMemoryError`.
#[inline]
pub(crate) fn binary_str_new(ruby: &Ruby, bytes: &[u8]) -> Result<RString, Error> {
    let gvl = ruby.sys();
    let b = c_text(bytes, "string too large")?;
    let v = call_allocating(gvl, |inside| nupur_sys::raising::rb_str_new(inside, b))?;
    Ok(RString::from_proof(v))
}

/// A hidden UTF-8 String of `len` bytes, none written yet
/// (`nupur_sys::unfilled`): `rb_utf8_str_new(NULL, len)`, which raises
/// `NoMemoryError`. What `string::utf8_str_filled` writes in place.
#[inline]
pub(crate) fn unfilled_str(
    ruby: &Ruby,
    len: usize,
) -> Result<nupur_sys::unfilled::UnfilledStr, Error> {
    call_allocating(ruby.sys(), |inside| {
        nupur_sys::unfilled::UnfilledStr::make(inside, len)
    })?
    .into_option()
    .ok_or_else(|| crate::rb::error::arg_error("string too large"))
}

/// `str` shown as a String, once every byte is written: `Err` with it
/// still hidden when one is not. Showing raises `NoMemoryError`, as
/// [`reveal`] does, which leaves it hidden.
#[inline]
pub(crate) fn finish_unfilled(
    str: nupur_sys::unfilled::UnfilledStr,
    ruby: &Ruby,
) -> Result<Result<RString, Error>, nupur_sys::unfilled::UnfilledStr> {
    str.finish(ruby.sys())
        .map(|shown| shown.map(RString::from_proof).map_err(error_of))
}

/// `rb_enc_interned_str` of `bytes` in `enc`: raises `NoMemoryError`.
#[inline]
pub(crate) fn enc_interned_str(ruby: &Ruby, bytes: &[u8], enc: Encoding) -> Result<RString, Error> {
    let (b, e) = (c_text(bytes, "string too large")?, enc.proof());
    let v = call_allocating(ruby.sys(), |inside| {
        nupur_sys::raising::rb_enc_interned_str(inside, b, e)
    })?;
    Ok(RString::from_proof(v))
}

/// `rb_str_dup`: raises `NoMemoryError`.
#[inline]
pub(crate) fn str_dup(s: RString) -> Result<RString, Error> {
    let gvl_of = s.as_sys();
    let gvl = gvl_of.ruby();
    let s = s.proof();
    let d = call_allocating(gvl, |inside| nupur_sys::raising::rb_str_dup(inside, s))?;
    Ok(RString::from_proof(d))
}

/// `rb_enc_str_coderange`: Ruby's scan of `s` for its coderange, cached in
/// the String's flags, so the next read of them answers without a scan.
/// Protected, as the survey finds a path to a raise.
#[inline]
pub(crate) fn enc_str_coderange(s: RString) -> Result<(), Error> {
    let gvl_of = s.as_sys();
    let gvl = gvl_of.ruby();
    let s = s.proof();
    call(gvl, |inside| {
        nupur_sys::raising::rb_enc_str_coderange(inside, s)
    })
    .map(|_| ())
}

/// `rb_str_locktmp`: Ruby refuses every change to `s` until it is
/// unlocked, raising a `RuntimeError` for one already locked.
#[inline]
pub(crate) fn str_locktmp(s: RString) -> Result<nupur_sys::non_raising::LockedStr, Error> {
    let gvl_of = s.as_sys();
    let gvl = gvl_of.ruby();
    let s = s.proof();
    call(gvl, |inside| nupur_sys::raising::rb_str_locktmp(inside, s))
}

/// `rb_enc_associate`: `s` itself, tagged `enc`. A frozen String is
/// [`refused`]'s `FrozenError`; nothing checks that its bytes are valid in
/// `enc` (Ruby's check of that is commented out), so a String may come back
/// broken in it.
#[inline]
pub(crate) fn enc_associate(s: RString, enc: Encoding) -> Result<RString, Error> {
    let gvl_of = s.as_sys();
    let gvl = gvl_of.ruby();
    let (v, e) = (s.proof(), enc.proof());
    let r = call(gvl, |inside| {
        nupur_sys::raising::rb_enc_associate(inside, v, e)
    })?
    .map_err(|why| refusal(s.as_value(), why))?;
    Ok(RString::from_proof(r))
}

/// `rb_str_encode` to `enc` with `flags`: raises `Encoding::ConverterNotFoundError`
/// when Ruby has no converter, and - without replacement flags -
/// `Encoding::InvalidByteSequenceError` / `UndefinedConversionError`; the new
/// String's allocation raises `NoMemoryError`.
#[inline]
pub(crate) fn str_encode(s: RString, enc: Encoding, flags: c_int) -> Result<RString, Error> {
    let gvl_of = s.as_sys();
    let gvl = gvl_of.ruby();
    let (v, e) = (s.proof(), enc.proof());
    let r = call_allocating(gvl, |inside| {
        nupur_sys::raising::rb_str_encode(inside, v, e, flags)
    })?;
    Ok(RString::from_proof(r))
}

/// `rb_to_encoding` of an `Encoding` or a String: raises `ArgumentError` for
/// an unknown name. Any other value is a `TypeError` here, before the call,
/// which would convert it with its `to_str`.
#[cfg_attr(
    dylint_lib = "nupur_lints",
    expect(
        runs_callers_ruby,
        reason = "rb_to_encoding: a name's encoding is required, which loads it; each caller allows it"
    )
)]
#[inline]
pub(crate) fn to_encoding(ruby: &Ruby, v: Value) -> Result<Encoding, Error> {
    let gvl = ruby.sys();
    use crate::rb::ReprValue;
    if !v.is_kind_of(ruby.class_encoding()) && RString::from_value(v).is_none() {
        return Err(crate::rb::error::type_error(
            "an Encoding or a String was expected",
        ));
    }
    let r = v.as_sys();
    let e = call(gvl, |inside| nupur_sys::raising::rb_to_encoding(inside, r))?;
    e.map(Encoding::from_sys)
        .ok_or_else(|| crate::rb::error::internal_error("rb_to_encoding answered no encoding"))
}

/// `rb_enc_find_index` + `rb_enc_from_index`: may autoload the encoding,
/// which can raise (`LoadError`) and is a GC point; `None` for a name Ruby
/// does not know. Not `rb_enc_find`, which answers ASCII-8BIT for one.
#[cfg_attr(
    dylint_lib = "nupur_lints",
    expect(
        runs_callers_ruby,
        reason = "rb_enc_find_index: an encoding not loaded yet is required; each caller allows it"
    )
)]
#[inline]
pub(crate) fn enc_find(ruby: &Ruby, name: &core::ffi::CStr) -> Result<Option<Encoding>, Error> {
    let gvl = ruby.sys();
    let e = call(gvl, |inside| {
        nupur_sys::raising::rb_enc_find_index(inside, name)
    })?;
    Ok(e.map(Encoding::from_sys))
}
