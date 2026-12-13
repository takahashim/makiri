//! Every conversion between Rust's integer widths and C's: the one module
//! that names a C `long` or casts with `as` at the Ruby boundary
//! (`rake dylint`'s `c_integer_outside_int` holds every other one to that).
//! It is `nupur_sys`'s, beside the C types it converts, and Nupur reaches it
//! as `crate::int`.
//!
//! A C `long` is 64 bits on Linux and macOS and 32 bits on Windows (LLP64),
//! and Ruby's integers follow it: a Fixnum is `LONG_MIN / 2 ..= LONG_MAX /
//! 2`, so 2^30 - 1 at most on Windows. `c_long` is an alias, `i64` itself
//! where the code is built and linted, so a truncation there is invisible to
//! rustc and clippy - which is why each Windows bug was found by review. So
//! the rules are written once, over a `Long` of either width, and
//! instantiated at this target's: the tests run them at both widths on any
//! machine, and hold the host's instance to rb-sys's own constants and
//! `long2fix`. `verus/int.rs` proves the rules at both widths for every
//! input (`rake verus`), over copies `rake verus:sync` holds to this file.
//!
//! Everything else converts with `From` / `TryFrom`, which compile to what
//! each target allows and fail where a value does not fit, and never names
//! `c_long`: a length is a `usize`, an index or a count an `i64`.

#![forbid(unsafe_code)]
/* The one module that casts: each cast below is a widening a `const` assert
 * proves, or a test's. */
#![allow(
    clippy::cast_possible_truncation,
    clippy::cast_possible_wrap,
    clippy::cast_sign_loss,
    reason = "the module whose casts are proved or tested; see each"
)]

use core::ffi::c_long;

/// A C `long` of some width: this target's (`c_long`), or the other one, for
/// the tests.
pub(crate) trait Long: Copy + Into<i64> + TryFrom<i64> + TryFrom<u64> {
    const MIN: Self;
    const MAX: Self;
}

impl Long for i32 {
    const MIN: i32 = i32::MIN;
    const MAX: i32 = i32::MAX;
}

impl Long for i64 {
    const MIN: i64 = i64::MIN;
    const MAX: i64 = i64::MAX;
}

/// `n` as a `long` within a Fixnum's range (`RB_FIXABLE`), or `None`: a
/// Fixnum is a `long` less its flag bit, `MIN / 2 ..= MAX / 2`.
#[inline]
pub(crate) fn fixable_in<L: Long>(n: i64) -> Option<L> {
    let (min, max) = (Into::<i64>::into(L::MIN) / 2, Into::<i64>::into(L::MAX) / 2);
    if n < min || n > max {
        return None;
    }
    L::try_from(n).ok()
}

/// [`fixable_in`] for an unsigned value (`RB_POSFIXABLE`).
#[inline]
pub(crate) fn posfixable_in<L: Long>(n: u64) -> Option<L> {
    i64::try_from(n).ok().and_then(fixable_in::<L>)
}

/// `n` as this target's `long`, when it is a Fixnum's.
#[inline]
pub(crate) fn fixable(n: i64) -> Option<c_long> {
    fixable_in::<c_long>(n)
}

/// `n` as this target's `long`, when it is a Fixnum's.
#[inline]
pub(crate) fn posfixable(n: u64) -> Option<c_long> {
    posfixable_in::<c_long>(n)
}

/// The Fixnum `n` is, as Ruby's `LONG2FIX` makes it - `(n << 1) | 1`, the
/// `long` sign-extended to a `VALUE` - or `None` past a Fixnum's range
/// (past 2^30 - 1 on Windows). Built from its bits here, where the tests
/// hold it to rb-sys's `long2fix`, so a caller needs no proof of the GVL for
/// what is arithmetic.
#[inline]
pub(crate) fn fixnum(n: i64) -> Option<rb_sys::VALUE> {
    fixable(n).map(fixnum_bits)
}

/// [`fixnum`] for an unsigned value.
#[inline]
pub(crate) fn posfixnum(n: u64) -> Option<rb_sys::VALUE> {
    posfixable(n).map(fixnum_bits)
}

#[inline]
fn fixnum_bits(l: c_long) -> rb_sys::VALUE {
    ((l as rb_sys::VALUE) << 1) | rb_sys::FIXNUM_FLAG as rb_sys::VALUE
}

/// The flonum `f` is - Ruby's immediate Float, the bits
/// `rb_float_new_inline` builds - or `None` where Ruby makes a heap Float
/// instead. Only where a `VALUE` is 64 bits, as Ruby uses flonums only
/// there, and only for a Ruby built with them (`USE_FLONUM`, which the
/// bindings carry from its headers): one built with `USE_FLONUM=0` reads
/// those bits as no Float at all. [`flonum_bits`] is the work, over the
/// double's bits.
#[inline]
pub(crate) fn flonum(f: f64) -> Option<rb_sys::VALUE> {
    #[cfg(target_pointer_width = "64")]
    {
        if rb_sys::USE_FLONUM == 0 {
            return None;
        }
        flonum_bits(f.to_bits())
    }
    #[cfg(not(target_pointer_width = "64"))]
    {
        let _ = f;
        None
    }
}

/// [`flonum`] over a double's bits `t`: `Some` for an exponent in the
/// immediate range (its top three bits 011 or 100) but the one value whose
/// bits collide with a tag, and for +0.0; `None` for the rest (-0.0, a NaN,
/// an infinity, an exponent out of range), which Ruby makes a heap Float.
///
/// `verus/int.rs` proves, for every `t`: a `Some` carries the flonum tag
/// (its low two bits `10`), so Ruby never reads it as a pointer, a Fixnum
/// or a special constant; and Ruby's own decoding (`rb_float_flonum_value`)
/// gives `t` back, bit for bit. The spec of Nupur's test extension holds it
/// to `rb_float_new` value by value.
#[cfg(target_pointer_width = "64")]
#[inline]
pub(crate) fn flonum_bits(t: u64) -> Option<rb_sys::VALUE> {
    let exp = (t >> 60) & 0x7;
    if t != 0x3000_0000_0000_0000 && (exp == 3 || exp == 4) {
        /* Rotated left by three, the low bit cleared and the next set. */
        #[allow(
            clippy::manual_rotate,
            reason = "Verus has no specification of rotate_left; the shifts are what verus/int.rs proves"
        )]
        let v = (((t << 3) | (t >> 61)) & !0x1) | 0x2;
        return Some(v as rb_sys::VALUE);
    }
    if t == 0 {
        /* +0.0 */
        return Some(0x8000_0000_0000_0002_u64 as rb_sys::VALUE);
    }
    None
}

/// A non-negative `long` the C API answered as a length (`RSTRING_LEN`,
/// `RARRAY_LEN`): a `usize`, and 0 for a negative one, which no length is.
#[inline]
pub(crate) fn len(n: c_long) -> usize {
    usize::try_from(n).unwrap_or(0)
}

/// A capacity for the C API: `n`, or the largest `long` for one past it - a
/// hint, which the allocation then refuses.
#[inline]
pub fn capacity(n: usize) -> c_long {
    c_long::try_from(n).unwrap_or(c_long::MAX)
}

/// A length that fits a C `long` (2^31 - 1 on Windows): what a call that
/// takes one is handed, so no `long` is named outside this module.
#[derive(Clone, Copy)]
pub(crate) struct Length(c_long);

impl Length {
    /// `n`, or `None` past a `long`.
    #[inline]
    pub(crate) fn new(n: usize) -> Option<Length> {
        c_long::try_from(n).ok().map(Length)
    }

    /// The C `long`.
    #[inline]
    pub(crate) const fn get(self) -> c_long {
        self.0
    }
}

/// A count as a C `int`, or `None` past one.
#[inline]
pub(crate) fn exact_int(n: usize) -> Option<core::ffi::c_int> {
    core::ffi::c_int::try_from(n).ok()
}

/// A word Ruby hands out (a `VALUE`) as a `usize`: the two are the same
/// width on every target, a `VALUE` being C's `uintptr_t`.
#[inline]
pub(crate) fn word(v: rb_sys::VALUE) -> usize {
    const _: () = assert!(size_of::<rb_sys::VALUE>() == size_of::<usize>());
    v as usize
}

const _: () = assert!(size_of::<rb_sys::VALUE>() == size_of::<usize>());

/// A `usize` (a pointer's address) as a `VALUE`, the word C's callback data
/// is: the two are the same width on every target, so it never changes.
#[inline]
pub(crate) fn address(n: usize) -> rb_sys::VALUE {
    n as rb_sys::VALUE
}

/// A `usize` as a `u64`, which holds every one on every target Rust has.
#[inline]
pub fn wide(n: usize) -> u64 {
    const _: () = assert!(usize::BITS <= u64::BITS);
    n as u64
}

#[cfg(test)]
mod tests {
    use super::*;
    use rb_sys::stable_api::{get_default, StableApiDefinition};

    /// `rb_sys::posfixable`'s argument, for the test that holds
    /// [`posfixable`] to it.
    fn as_ulong(n: u64) -> Option<core::ffi::c_ulong> {
        core::ffi::c_ulong::try_from(n).ok()
    }

    /// An address is its own `VALUE`, whole.
    #[test]
    fn an_address_keeps_every_bit() {
        for n in [0, 1, usize::MAX, usize::MAX / 2 + 1] {
            assert_eq!(word(address(n)), n);
        }
    }

    /// A Windows `long`: 2^30 - 1 is the largest Fixnum, and a 64-bit key
    /// with anything in its high half is far past it.
    #[test]
    fn a_32_bit_long_has_31_bit_fixnums() {
        assert_eq!(fixable_in::<i32>((1 << 30) - 1), Some((1 << 30) - 1));
        assert_eq!(fixable_in::<i32>(1 << 30), None);
        assert_eq!(fixable_in::<i32>(-(1 << 30)), Some(-(1 << 30)));
        assert_eq!(fixable_in::<i32>(-(1 << 30) - 1), None);
        assert_eq!(fixable_in::<i32>(1 | (1 << 32)), None);
        assert_eq!(posfixable_in::<i32>(u64::MAX), None);
        assert_eq!(posfixable_in::<i32>(7), Some(7));
    }

    #[test]
    fn a_64_bit_long_has_63_bit_fixnums() {
        assert_eq!(fixable_in::<i64>((1 << 62) - 1), Some((1 << 62) - 1));
        assert_eq!(fixable_in::<i64>(1 << 62), None);
        assert_eq!(fixable_in::<i64>(-(1 << 62)), Some(-(1 << 62)));
        assert_eq!(fixable_in::<i64>(-(1 << 62) - 1), None);
        assert_eq!(posfixable_in::<i64>(1 << 62), None);
    }

    /// This target's instance is rb-sys's: the same bounds as its
    /// `FIXNUM_MIN` / `FIXNUM_MAX`, and the same answer as its `fixable`.
    #[test]
    fn this_targets_long_agrees_with_rb_sys() {
        use rb_sys::special_consts::{FIXNUM_MAX, FIXNUM_MIN};
        let api = get_default();
        let (min, max) = (i64::from(FIXNUM_MIN), i64::from(FIXNUM_MAX));
        for n in [0, 1, -1, max, max + 1, min, min - 1, i64::MAX, i64::MIN] {
            let ours = fixable(n);
            let theirs = c_long::try_from(n).ok().filter(|&l| api.fixable(l));
            assert_eq!(ours, theirs, "{n}");
        }
        for n in [0, 1, max as u64, max as u64 + 1, u64::MAX] {
            let ours = posfixable(n).is_some();
            let theirs = as_ulong(n).is_some_and(|l| api.posfixable(l));
            assert_eq!(ours, theirs, "{n}");
        }
    }

    /// A Fixnum built from its bits is the one `long2fix` makes, and reads
    /// back as the number it was made from.
    #[test]
    fn a_fixnum_is_long2fix() {
        let api = get_default();
        let max = i64::from(rb_sys::special_consts::FIXNUM_MAX);
        let min = i64::from(rb_sys::special_consts::FIXNUM_MIN);
        for n in [0, 1, -1, 42, -42, max, min] {
            let l = fixable(n).unwrap();
            let v = fixnum(n).unwrap();
            assert_eq!(v, api.long2fix(l), "{n}");
            assert_eq!(i64::from(api.fix2long(v)), n, "{n}");
        }
        assert_eq!(posfixnum(max as u64), fixnum(max));
        assert_eq!(posfixnum(max as u64 + 1), None);
        assert_eq!(fixnum(max + 1), None);
        assert_eq!(fixnum(min - 1), None);
    }
}
