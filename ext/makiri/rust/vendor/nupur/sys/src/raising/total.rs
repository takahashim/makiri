//! The calls whose types are the whole of their precondition: each argument
//! is a kind, a name or a number the C takes as it is, so the wrapper is safe
//! and does nothing but call. What the C reads of a value's state is not one
//! of these (`guarded`).
//!
//! The success path is what files a call here: running no Ruby. The message
//! of a failure (`rb_str_to_inum` and `rb_intern3` on bad input word their
//! `ArgumentError` and `EncodingError` with the string's `inspect`) may call
//! the caller's `inspect` or `to_s`, as the message of any raising call
//! may; `runs_ruby` does not list a call for that.

use super::*;

safe_raising! {
    fn rb_big2ll(arg1: Big) -> core::ffi::c_longlong;
    fn rb_big2ull(arg1: Big) -> core::ffi::c_ulonglong;
    fn rb_enc_from_encoding(enc: Enc) -> Value;
    fn rb_autoload_p(space: Nsp, name: Id) -> Value;
    fn rb_const_defined_at(space: Nsp, name: Id) -> core::ffi::c_int;
    fn rb_undef_alloc_func(klass: Cls);
    fn rb_enc_str_coderange(str_: Str) -> core::ffi::c_int;
    fn rb_float_new(d: f64) -> Flo;
    fn rb_gc_writebarrier_unprotect(obj: Value);
    fn rb_gc_register_mark_object(object: Value);
    fn rb_hash_new() -> Hsh;
    fn rb_id2sym(id: Id) -> Sym;
    fn rb_ll2inum(num: core::ffi::c_longlong) -> Int;
    fn rb_module_new() -> Mdl;
    fn rb_obj_freeze(obj: Value) -> Value;
    fn rb_str_dup(str_: Str) -> Str;
    fn rb_sym2str(symbol: Sym) -> Str;
    fn rb_ull2inum(num: core::ffi::c_ulonglong) -> Int;
}

/// The most room a Hash or an Array is asked for up front: a capacity is a
/// hint, and one past this makes a Hash's table arithmetic wrap in some
/// Rubies (3.3's `st.c`), or an Array's buffer (8 bytes an element) more than
/// the process can give - a count taken from untrusted input is `NoMemoryError`
/// or an `ArgumentError` (past `ARY_MAX_SIZE`) where the hint could have been
/// smaller. Both grow as they are filled.
const CAPA_MAX: core::ffi::c_long = 1 << 24;

/// `rb_ary_new_capa`, inside the protection: an Array with room for about
/// `capa` elements, `capa` held to 2^24 (and 0 from below: a negative one
/// is the C's `ArgumentError`).
#[inline(always)]
pub fn rb_ary_new_capa(_: &Protected, capa: core::ffi::c_long) -> Ary {
    // SAFETY: a count within what the C allocates for; the token is the
    // protection and the GVL.
    unsafe { FromC::from_c(rb_sys::rb_ary_new_capa(capa.clamp(0, CAPA_MAX))) }
}

/// `rb_hash_new_capa`, inside the protection: a Hash with room for about
/// `capa` entries, `capa` held to 2^24 (and 0 from below).
#[inline(always)]
pub fn rb_hash_new_capa(_: &Protected, capa: core::ffi::c_long) -> Hsh {
    // SAFETY: a count within what the C sizes a table for; the token is the
    // protection and the GVL.
    unsafe { FromC::from_c(rb_sys::rb_hash_new_capa(capa.clamp(0, CAPA_MAX))) }
}

/// `rb_ary_new_from_values`, inside the protection.
#[inline(always)]
pub fn rb_ary_new_from_values(_: &Protected, vals: CValues<'_>) -> Ary {
    // SAFETY: `vals` valid for its length, by its type; the token is the
    // protection and the GVL.
    unsafe {
        FromC::from_c(rb_sys::rb_ary_new_from_values(
            vals.len().get(),
            vals.ptr().cast(),
        ))
    }
}

/// `rb_str_locktmp`, inside the protection: Ruby refuses every change to
/// `s` until the [`LockedStr`] is unlocked ([`LockedStr::lend`]). A String
/// already locked raises `RuntimeError`.
///
#[inline(always)]
pub fn rb_str_locktmp(_: &Protected, s: Str) -> LockedStr {
    // SAFETY: a String, by its kind; the token is the protection and the GVL.
    unsafe { rb_sys::rb_str_locktmp(s.into_c()) };
    LockedStr(s)
}

/// `rb_str_new`, inside the protection.
#[inline(always)]
pub fn rb_str_new(_: &Protected, bytes: CBytes<'_>) -> Str {
    // SAFETY: `bytes` valid for its length, by its type; the token is the
    // protection and the GVL.
    unsafe { FromC::from_c(rb_sys::rb_str_new(bytes.ptr(), bytes.len().get())) }
}

/// `rb_utf8_str_new`, inside the protection.
#[inline(always)]
pub fn rb_utf8_str_new(_: &Protected, bytes: CBytes<'_>) -> Str {
    // SAFETY: as `rb_str_new`.
    unsafe { FromC::from_c(rb_sys::rb_utf8_str_new(bytes.ptr(), bytes.len().get())) }
}

/// `rb_enc_interned_str`, inside the protection.
#[inline(always)]
pub fn rb_enc_interned_str(_: &Protected, bytes: CBytes<'_>, enc: Enc) -> Str {
    // SAFETY: `bytes` valid for its length, a live encoding, by their types;
    // the token is the protection and the GVL.
    unsafe {
        FromC::from_c(rb_sys::rb_enc_interned_str(
            bytes.ptr(),
            bytes.len().get(),
            enc.as_ptr(),
        ))
    }
}

/// `rb_intern3`, inside the protection: the name of `bytes` in `enc`.
#[inline(always)]
pub fn rb_intern3(_: &Protected, bytes: CBytes<'_>, enc: Enc) -> Id {
    // SAFETY: as `rb_enc_interned_str`.
    Id::from_raw(unsafe { rb_sys::rb_intern3(bytes.ptr(), bytes.len().get(), enc.as_ptr()) })
}

/// `rb_range_values`, inside the protection: a Range's first end, last end
/// and whether it excludes the last. The fields are read: for a Range, which
/// `Rng` proves, no method is called.
#[inline(always)]
pub fn rb_range_values(_: &Protected, range: Rng) -> (Value, Value, bool) {
    let nil = range.as_value().ruby().qnil();
    let (mut beg, mut end) = (nil.as_raw(), nil.as_raw());
    let mut excl: core::ffi::c_int = 0;
    // SAFETY: a Range, by its kind; the three out-pointers are locals of
    // this frame, live for the call; the token is the protection and the GVL.
    let is_range =
        unsafe { rb_sys::rb_range_values(range.into_c(), &mut beg, &mut end, &mut excl) };
    debug_assert!(is_range != 0);
    // SAFETY: the Range's own ends, or nil: values, never `Qundef`.
    unsafe { (Value::from_raw(beg), Value::from_raw(end), excl != 0) }
}

/// `rb_big2str(x, 10)`, inside the protection: the decimal digits of a
/// Bignum, as a new US-ASCII String. The base is fixed at 10, as every
/// caller has it.
#[inline(always)]
pub fn rb_big2str(_: &Protected, x: Big) -> Str {
    // SAFETY: a Bignum, which `Big` proves; a valid base; the token is the
    // protection and the GVL.
    unsafe { FromC::from_c(rb_sys::rb_big2str(x.into_c(), 10)) }
}

/// `rb_str_to_inum(str, 10, 1)`, inside the protection: the Integer the
/// decimal digits of `str` spell, and `ArgumentError` for anything else. The
/// base is fixed: the C reverses a negative base's sign before it checks it,
/// which overflows for `INT_MIN`.
#[inline(always)]
pub fn rb_str_to_inum(_: &Protected, str_: Str) -> Int {
    // SAFETY: a String, by its kind; base 10 and `badcheck` are the C's own
    // values; the token is the protection and the GVL.
    unsafe { FromC::from_c(rb_sys::rb_str_to_inum(str_.into_c(), 10, 1)) }
}

/// `rb_str_encode` to the encoding `to`, inside the protection, with
/// `ecflags` and no options (`ecopts` is nil, which the C accepts; any other
/// value that is not an options Hash would crash it). Runs Ruby's converters.
/// A converter not loaded yet is loaded by `require_internal`, which sends no
/// method of the caller's (a `$LOAD_PATH` entry that is not a String is the
/// one thing it might `to_path`).
#[inline(always)]
pub fn rb_str_encode(_: &Protected, s: Str, to: Enc, ecflags: core::ffi::c_int) -> Str {
    // SAFETY: a String, an Encoding object made of `to`, and nil for the
    // options, which the C accepts; the token is the protection and the GVL.
    unsafe {
        let to = rb_sys::rb_enc_from_encoding(to.into_c());
        FromC::from_c(rb_sys::rb_str_encode(
            s.into_c(),
            to,
            ecflags,
            crate::value::QNIL,
        ))
    }
}

/// `rb_utf8_str_new` of `text`, inside the protection, its coderange marked
/// `VALID` (`7BIT` when all ASCII): text a `&str` lent is UTF-8 by its type,
/// so Ruby never scans it to find out. Marked as it is made, while only
/// this call holds the String.
#[inline(always)]
pub fn rb_utf8_str_new_text(inside: &Protected, text: CText<'_>) -> Str {
    let s = rb_utf8_str_new(inside, text.bytes());
    // SAFETY: the String made just now, which nothing else holds; its bytes
    // are `text`'s, UTF-8 by `CText`'s making (all ASCII when it says so).
    unsafe { crate::non_raising::str_mark_coderange(s, text.ascii()) };
    s
}

/// A panic caught in [`rb_hash_foreach`]'s visit, for the caller to resume
/// once the C frames are gone.
pub type Panic = Box<dyn core::any::Any + Send + 'static>;

/// What [`rb_hash_foreach`] hands each pair to: answers whether to go on.
/// Any `FnMut(Value, Value) -> bool` is one; a type of its own makes its
/// `pair` the one function the walk's callback calls, with nothing between.
pub trait HashVisit {
    fn pair(&mut self, key: Value, val: Value) -> bool;
}

impl<F: FnMut(Value, Value) -> bool> HashVisit for F {
    #[inline(always)]
    fn pair(&mut self, key: Value, val: Value) -> bool {
        self(key, val)
    }
}

/// What `rb_hash_foreach`'s callback is handed as its own data: the visit
/// and where a panic of it goes, lent for the walk.
struct Walk<'a> {
    visit: &'a mut dyn HashVisit,
    panicked: &'a mut Option<Panic>,
}

/// `rb_hash_foreach`, inside the protection: `visit` handed each pair of
/// `hash` in turn, answering whether to go on. Raises `RuntimeError` when
/// the Hash is changed in a way the walk cannot survive (a key added, the
/// table rehashed) - from the C, after `visit` returned.
///
/// The C calls one callback, this module's, which is handed `visit` and
/// nothing else, so the callback and its data cannot be mismatched. `visit`
/// runs inside the C's frames, where nothing may unwind: a panic of it is
/// caught there and stops the walk, and is put in `panicked` (when that is
/// empty; a later one is leaked, never dropped there) for the caller to
/// resume once the call is over. The C runs no Ruby; what `visit` runs is
/// the caller's own.
#[inline(always)]
pub fn rb_hash_foreach(
    _: &Protected,
    hash: Hsh,
    visit: &mut dyn HashVisit,
    panicked: &mut Option<Panic>,
) {
    let mut walk = Walk { visit, panicked };
    let arg: *mut Walk<'_> = &mut walk;
    // SAFETY: a Hash, by its kind; the callback is `each`, and its data the
    // `Walk` on this frame, live for the call, made an integer as C's
    // `VALUE`-wide argument carries it; the token is the protection and the
    // GVL.
    unsafe {
        rb_sys::rb_hash_foreach(
            hash.into_c(),
            Some(each),
            crate::int::address(arg.expose_provenance()),
        )
    };
}

/// [`rb_hash_foreach`]'s callback: a pair handed to the walk's visit, under
/// `catch_unwind`, which the compiler sees here whole.
unsafe extern "C" fn each(key: VALUE, val: VALUE, arg: VALUE) -> c_int {
    use crate::st_retval::{ST_CONTINUE, ST_STOP};
    crate::no_unwind::must_not_unwind::<crate::no_unwind::HashEach, _>(|| {
        // SAFETY: `arg` is what `rb_hash_foreach` above passed: the exposed
        // pointer to its `Walk`, live and borrowed by nothing else for the
        // walk.
        let walk = unsafe {
            &mut *core::ptr::with_exposed_provenance_mut::<Walk<'_>>(crate::int::word(arg))
        };
        // SAFETY: the Hash's key and value, live while it is walked.
        let (k, v) = unsafe { (Value::from_raw(key), Value::from_raw(val)) };
        let visit = &mut walk.visit;
        let go = match std::panic::catch_unwind(core::panic::AssertUnwindSafe(|| visit.pair(k, v)))
        {
            Ok(go) => go,
            Err(payload) => {
                /* Kept, or leaked: dropping a payload runs its code. And
                 * `replace`, forgotten, not `=`, which would drop the old
                 * value (the compiler cannot see it is `None`). */
                if walk.panicked.is_none() {
                    core::mem::forget(walk.panicked.replace(payload));
                } else {
                    core::mem::forget(payload);
                }
                false
            }
        };
        (if go { ST_CONTINUE } else { ST_STOP }) as c_int
    })
}
