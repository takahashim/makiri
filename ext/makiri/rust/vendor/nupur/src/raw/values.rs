//! Arrays, Hashes, Ranges and numbers (`build` spells some of these for a caller).

use super::*;

/* ---- Arrays ---- */

/// `rb_ary_new_capa`: raises `NoMemoryError`.
#[inline]
pub(crate) fn ary_new_capa(ruby: &Ruby, capa: usize) -> Result<RArray, Error> {
    let gvl = ruby.sys();
    let n = crate::int::capacity(capa);
    let v = call_allocating(gvl, |inside| nupur_sys::raising::rb_ary_new_capa(inside, n))?;
    Ok(RArray::from_proof(v))
}

/// `rb_ary_new_from_values`: a new Array of `vals`, in one call. Raises
/// `NoMemoryError`.
#[inline]
pub(crate) fn ary_from_values(ruby: &Ruby, vals: &[Value]) -> Result<RArray, Error> {
    let gvl = ruby.sys();
    let vals = c_values(vals, "too many values for one Array")?;
    let v = call_allocating(gvl, |inside| {
        nupur_sys::raising::rb_ary_new_from_values(inside, vals)
    })?;
    Ok(RArray::from_proof(v))
}

/// `rb_ary_push`: raises `NoMemoryError`; a frozen Array is `FrozenError`
/// ([`refusal`]), which the wrapper refuses.
#[inline]
pub(crate) fn ary_push(a: RArray, v: Value) -> Result<(), Error> {
    let gvl_of = a.as_sys();
    let gvl = gvl_of.ruby();
    let (ap, v) = (a.proof(), v.as_sys());
    call_allocating(gvl, |inside| nupur_sys::raising::rb_ary_push(inside, ap, v))?
        .map(|_| ())
        .map_err(|why| refusal(a.as_value(), why))
}

/// `rb_ary_cat`: append `vals` to `a`, in one call. Raises `NoMemoryError`;
/// a frozen Array is refused as [`ary_push`] refuses it.
#[inline]
pub(crate) fn ary_cat(a: RArray, vals: &[Value]) -> Result<(), Error> {
    let gvl_of = a.as_sys();
    let gvl = gvl_of.ruby();
    let vals = c_values(vals, "too many values for one Array")?;
    let ap = a.proof();
    call_allocating(gvl, |inside| {
        nupur_sys::raising::rb_ary_cat(inside, ap, vals)
    })?
    .map(|_| ())
    .map_err(|why| refusal(a.as_value(), why))
}

/* ---- Hashes ---- */

/// `rb_hash_new`: raises `NoMemoryError`.
#[inline]
pub(crate) fn hash_new(ruby: &Ruby) -> Result<RHash, Error> {
    let gvl = ruby.sys();
    let v = call_allocating(gvl, nupur_sys::raising::rb_hash_new)?;
    Ok(RHash::from_proof(v))
}

/// `rb_hash_aset` for a Symbol or String key, whose hash Ruby computes
/// itself (`nupur_sys::non_raising::plain_key_p`): any other key - an
/// instance of a String subclass included - would have its `#hash` and
/// `#eql?` called, so the wrapper refuses it, and it is a `TypeError` here.
/// Raises `NoMemoryError`; a frozen Hash is refused as [`ary_push`] refuses a
/// frozen Array.
#[inline]
pub(crate) fn hash_aset(h: RHash, k: Value, v: Value) -> Result<(), Error> {
    let gvl_of = h.as_sys();
    let gvl = gvl_of.ruby();
    let (hp, ks, v) = (h.proof(), k.as_sys(), v.as_sys());
    call_allocating(gvl, |inside| {
        nupur_sys::raising::rb_hash_aset(inside, hp, ks, v)
    })?
    .map(|_| ())
    .map_err(|why| refusal(h.as_value(), why))
}

/// `rb_hash_lookup2` at `key`, `Ok(None)` for no entry. The key must be a
/// Symbol or a plain String, hashed and compared in C - any other is a
/// `TypeError` here, as [`hash_aset`]'s, since its own `#hash` would run - but
/// a key already IN the Hash may be any object, and one whose hash collides
/// is compared by calling `key.eql?(stored)` (`rb_any_cmp`, then `rb_eql`):
/// Symbol's or String's own, the caller's Ruby where a program redefined it,
/// which can raise or `throw`. That comes back as `Err`,
/// to be passed on: read as "no entry", the exception would be lost and the
/// keyword taken as absent. In the raise sweep's set (`call_allocating`), so
/// that path is run.
pub(crate) fn hash_lookup(h: RHash, key: Value) -> Result<Option<Value>, Error> {
    let gvl_of = h.as_sys();
    let gvl = gvl_of.ruby();
    let (hp, ks) = (h.proof(), key.as_sys());
    let v = call_allocating(gvl, |inside| {
        nupur_sys::raising::rb_hash_lookup2(inside, hp, ks)
    })?
    .map_err(|why| refusal(key, why))?;
    Ok(v.map(Value::from_sys))
}

/// `pairs` as `rb_hash_bulk_insert` takes them: an even count (the keys' own
/// check is the wrapper's).
#[inline]
fn pairs_even(pairs: &[Value]) -> Result<(), Error> {
    if pairs.len().is_multiple_of(2) {
        return Ok(());
    }
    Err(crate::rb::error::arg_error(
        "an odd number of keys and values",
    ))
}

/// A new Hash of `pairs`, whole: `rb_hash_new_capa` and
/// `rb_hash_bulk_insert` in one protected call (`rb_hash_new_of_pairs`): no
/// Ruby code runs between the two, so none can have the Hash before it is
/// whole - and freeze it or walk it, which the bulk insert does not check.
/// Raises `NoMemoryError`.
#[inline]
pub(crate) fn hash_of_pairs(ruby: &Ruby, pairs: &[Value]) -> Result<RHash, Error> {
    let gvl = ruby.sys();
    pairs_even(pairs)?;
    let capa = nupur_sys::int::capacity(pairs.len() / 2);
    let p = c_pairs(pairs, "too many keys and values for one Hash")?;
    let v = call_allocating(gvl, |inside| {
        nupur_sys::raising::rb_hash_new_of_pairs(inside, capa, p)
    })?
    .map_err(|why| refusal(ruby.qnil(), why))?;
    Ok(RHash::from_proof(v))
}

/// An empty [`nupur_sys::hidden::Table`]: raises `NoMemoryError`.
pub(crate) fn table_new(ruby: &Ruby) -> Result<nupur_sys::hidden::Table, Error> {
    call_allocating(ruby.sys(), nupur_sys::hidden::Table::new)
}

/// A Hash being filled, hidden from its first batch ([`of_pairs`]) until
/// it is shown ([`show_with`]): no Ruby code can find it, so nothing
/// freezes it, walks it or writes into it meanwhile - which is what lets
/// [`bulk_insert`] use `rb_hash_bulk_insert`, Ruby's own fill of a Hash it
/// has just made, which checks neither a frozen Hash nor one under
/// iteration. The type is `nupur_sys`'s `Hidden<Hsh>`: shown once, by value.
///
/// [`of_pairs`]: HiddenHash::of_pairs
/// [`show_with`]: HiddenHash::show_with
/// [`bulk_insert`]: HiddenHash::bulk_insert
pub(crate) struct HiddenHash(nupur_sys::hidden::Hidden<nupur_sys::non_raising::Hsh>);

impl HiddenHash {
    /// `pairs` - key, value, key, value - in one call (`rb_hash_bulk_insert`),
    /// a later key's value replacing an earlier one's; a String key is
    /// frozen as `rb_hash_aset` freezes one. A key must be one Ruby hashes
    /// in C, as [`hash_aset`] requires - anything else, or an odd count, is
    /// refused before the call. Raises `NoMemoryError`.
    #[inline]
    pub(crate) fn bulk_insert(&self, ruby: &Ruby, pairs: &[Value]) -> Result<(), Error> {
        pairs_even(pairs)?;
        let p = c_pairs(pairs, "too many keys and values for one Hash")?;
        let hidden = &self.0;
        call_allocating(ruby.sys(), |inside| hidden.bulk_insert(inside, p))?
            .map_err(|why| refusal(ruby.qnil(), why))
    }

    /// A hidden Hash holding `pairs`, made in one protected call and hidden
    /// before any Ruby code runs.
    #[inline]
    pub(crate) fn of_pairs(ruby: &Ruby, pairs: &[Value]) -> Result<HiddenHash, Error> {
        let gvl = ruby.sys();
        pairs_even(pairs)?;
        let capa = pairs.len() / 2;
        let p = c_pairs(pairs, "too many keys and values for one Hash")?;
        let filled = call_allocating(gvl, |inside| {
            nupur_sys::hidden::Hidden::new_filled(inside, capa, p)
        })?;
        filled
            .into_result()
            .map(HiddenHash)
            .map_err(|why| refusal(ruby.qnil(), why))
    }

    /// [`bulk_insert`](Self::bulk_insert) of `pairs`, then shown as a Hash,
    /// in one protected call.
    #[inline]
    pub(crate) fn show_with(self, ruby: &Ruby, pairs: &[Value]) -> Result<RHash, Error> {
        pairs_even(pairs)?;
        let p = c_pairs(pairs, "too many keys and values for one Hash")?;
        let shown = self
            .0
            .bulk_insert_then_reveal(ruby.sys(), p)
            .map_err(error_of)?
            .map_err(|why| refusal(ruby.qnil(), why))?;
        Ok(RHash::from_proof(shown))
    }

    /// How many keys it holds.
    #[inline]
    pub(crate) fn len(&self) -> usize {
        self.0.len()
    }
}

/// A table's value at `n`: a Fixnum hashes and compares by value in C, so
/// no Ruby code runs; protected all the same, and a raise passed on.
#[inline]
pub(crate) fn table_get(t: nupur_sys::hidden::Table, n: u32) -> Result<Option<Value>, Error> {
    let v = call(t.ruby(), |inside| t.get(inside, n))?;
    Ok(v.map(Value::from_sys))
}

/// Set a table's value at `n`: raises `NoMemoryError`.
#[inline]
pub(crate) fn table_set(t: nupur_sys::hidden::Table, n: u32, v: Value) -> Result<(), Error> {
    let v = v.as_sys();
    call_allocating(t.ruby(), |inside| t.set(inside, n, v))?.map_err(|_| {
        Error::new(
            crate::rb::Builtin::RangeError,
            "a table key past a Fixnum (2^30 - 1 on Windows)",
        )
    })
}

/* ---- Ranges ---- */

/// `rb_range_values`: a Range's ends and whether it excludes its end. For a
/// Range (or a subclass's instance) the fields are read, and no Ruby runs.
pub(crate) fn range_values(r: Range) -> Result<(Value, Value, bool), Error> {
    let gvl_of = r.as_sys();
    let gvl = gvl_of.ruby();
    let r = r.proof();
    let (beg, end, excl) = call(gvl, |inside| nupur_sys::raising::rb_range_values(inside, r))?;
    /* The Range's own ends, live while it is. */
    Ok((Value::from_sys(beg), Value::from_sys(end), excl))
}

/* ---- numbers ---- */

/// `rb_ll2inum`: raises `NoMemoryError` for a value past a Fixnum (a Bignum).
#[inline]
pub(crate) fn int_from_i64(ruby: &Ruby, n: i64) -> Result<Integer, Error> {
    /* A Fixnum is the value's own bits: no allocation, nothing to raise, no
     * protected call - the common case (a length, an index, a count). */
    if let Some(v) = ruby.sys().fixnum(n) {
        return Ok(Integer::from_proof(v));
    }
    bignum_from_i64(ruby, n)
}

/// [`int_from_i64`] past a Fixnum, out of line: the Fixnum path, inlined
/// where an Integer is made, then holds no protected call.
#[cold]
#[inline(never)]
fn bignum_from_i64(ruby: &Ruby, n: i64) -> Result<Integer, Error> {
    let gvl = ruby.sys();
    let v = call_allocating(gvl, |inside| nupur_sys::raising::rb_ll2inum(inside, n))?;
    Ok(Integer::from_proof(v))
}

/// `rb_ull2inum`: as [`int_from_i64`].
#[inline]
pub(crate) fn int_from_u64(ruby: &Ruby, n: u64) -> Result<Integer, Error> {
    /* As `int_from_i64`. */
    if let Some(v) = ruby.sys().posfixnum(n) {
        return Ok(Integer::from_proof(v));
    }
    bignum_from_u64(ruby, n)
}

/// [`int_from_u64`] past a Fixnum, out of line as [`bignum_from_i64`].
#[cold]
#[inline(never)]
fn bignum_from_u64(ruby: &Ruby, n: u64) -> Result<Integer, Error> {
    let gvl = ruby.sys();
    let v = call_allocating(gvl, |inside| nupur_sys::raising::rb_ull2inum(inside, n))?;
    Ok(Integer::from_proof(v))
}

/// `rb_float_new`: raises `NoMemoryError` for a value that is not a flonum.
#[inline]
pub(crate) fn float_new(ruby: &Ruby, f: f64) -> Result<Float, Error> {
    /* A flonum is the value's own bits, as a Fixnum is: no allocation,
     * nothing to raise, no protected call. */
    if let Some(v) = ruby.sys().flonum(f) {
        return Ok(Float::from_proof(v));
    }
    heap_float(ruby, f)
}

/// [`float_new`] past a flonum, out of line as [`bignum_from_i64`].
#[cold]
#[inline(never)]
fn heap_float(ruby: &Ruby, f: f64) -> Result<Float, Error> {
    let gvl = ruby.sys();
    let v = call_allocating(gvl, |inside| nupur_sys::raising::rb_float_new(inside, f))?;
    Ok(Float::from_proof(v))
}

/// `rb_big2ll`: raises `RangeError` past an `i64`. Of a Bignum, which
/// `Integer::split` found; a Fixnum is no [`Big`](nupur_sys::non_raising::Big).
pub(crate) fn big2ll(n: nupur_sys::non_raising::Big) -> Result<i64, Error> {
    Ok(i64::from(call(n.as_value().ruby(), |inside| {
        nupur_sys::raising::rb_big2ll(inside, n)
    })?))
}

/// `rb_big2ull`: raises `RangeError` past a `u64`. For a non-negative
/// Bignum only: a negative one would wrap, which `Integer::to_u64`, its one
/// caller, refuses first.
pub(crate) fn big2ull(n: nupur_sys::non_raising::Big) -> Result<u64, Error> {
    Ok(u64::from(call(n.as_value().ruby(), |inside| {
        nupur_sys::raising::rb_big2ull(inside, n)
    })?))
}

/// `rb_big2str(n, 10)`: a Bignum's decimal digits, as a new US-ASCII String.
/// Raises `NoMemoryError`. Of a Bignum, which `Integer::split` found;
/// `Integer::to_decimal` writes a Fixnum itself.
pub(crate) fn big2str(n: nupur_sys::non_raising::Big) -> Result<RString, Error> {
    let v = call_allocating(n.as_value().ruby(), |inside| {
        nupur_sys::raising::rb_big2str(inside, n)
    })?;
    Ok(RString::from_proof(v))
}

/// `rb_str_to_inum(s, 10, 1)`: the Integer `s`'s decimal digits spell, which
/// may be a Bignum. Raises `ArgumentError` for anything but digits and
/// `NoMemoryError`. Its one caller, `build::int_from_decimal`, checks the
/// digits first and hands a String of its own, so no caller's String (whose
/// encoding or subclass the C would read) reaches it.
pub(crate) fn str_to_inum(s: RString) -> Result<Integer, Error> {
    let gvl_of = s.as_sys();
    let gvl = gvl_of.ruby();
    let s = s.proof();
    let v = call_allocating(gvl, |inside| nupur_sys::raising::rb_str_to_inum(inside, s))?;
    Ok(Integer::from_proof(v))
}
