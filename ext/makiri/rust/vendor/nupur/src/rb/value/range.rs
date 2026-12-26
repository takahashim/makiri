//! The part of a collection a Range selects: its ends read from Ruby, and
//! the selection worked out from them in Rust, where it can be tested
//! without Ruby.

#![forbid(unsafe_code)]

use super::{Integer, Range, ReprValue, Value};
use crate::rb::error::Error;

impl Range {
    /// The part of a collection of `count` elements this Range selects, as
    /// `Array#[]` reads one (`rb_range_component_beg_len` with `err = 0`):
    /// the start and the length, `None` for a start outside the collection,
    /// `RangeError` for a bound past an `i64`, and a `TypeError` for an end
    /// that is not an Integer or nil - whose `to_int` the C would run.
    ///
    /// Worked out here, in `i128`, from the Range's ends: the C's own
    /// arithmetic overflows a `long` for an end of `LONG_MAX`.
    pub fn beg_len(self, count: usize) -> Result<Option<(usize, usize)>, Error> {
        let (beg, end, excl) = self.values()?;
        Ok(select(bound(beg)?, bound(end)?, excl, count))
    }
}

/// An end of a Range as [`select`] takes it: `None` for nil.
fn bound(v: Value) -> Result<Option<i64>, Error> {
    if v.is_nil() {
        return Ok(None);
    }
    let int = Integer::from_value(v).ok_or_else(|| {
        crate::rb::error::type_error("a Range whose ends are Integers (or nil) was expected")
    })?;
    int.to_i64().map(Some)
}

/// The start and length a Range of `beg`, `end` and `excl` selects from
/// `count` elements, `None` for a start outside them: the arithmetic of
/// `rb_range_component_beg_len` with `err = 0`, in `i128` so no end
/// overflows. A nil start is 0; a nil end is the last element, included
/// whatever `excl` says.
fn select(beg: Option<i64>, end: Option<i64>, excl: bool, count: usize) -> Option<(usize, usize)> {
    let count = i128::try_from(count).ok()?;
    let mut beg = i128::from(beg.unwrap_or(0));
    /* An endless Range includes its last element. */
    let excl = excl && end.is_some();
    let mut end = i128::from(end.unwrap_or(-1));
    if beg < 0 {
        beg += count;
        if beg < 0 {
            return None;
        }
    }
    if end < 0 {
        end += count;
    }
    if !excl {
        end += 1;
    }
    if beg > count {
        return None;
    }
    let len = (end.min(count) - beg).max(0);
    /* `beg` is within `0..=count` and `len` within `0..=count - beg`. */
    Some((usize::try_from(beg).ok()?, usize::try_from(len).ok()?))
}

#[cfg(test)]
mod tests {
    use super::select;

    /// A Range's start, end and `excl`, and the part it selects.
    type Case = (Option<i64>, Option<i64>, bool, Option<(usize, usize)>);

    /// What `Array#[]` gives on 5 elements, as Ruby 4.0 answers it.
    #[test]
    fn selects_as_array_index_does() {
        let cases: &[Case] = &[
            (Some(1), Some(3), false, Some((1, 3))),  /* [1..3] */
            (Some(1), Some(3), true, Some((1, 2))),   /* [1...3] */
            (Some(-2), None, false, Some((3, 2))),    /* [-2..] */
            (Some(-2), None, true, Some((3, 2))),     /* [-2...] */
            (None, Some(-2), false, Some((0, 4))),    /* [..-2] */
            (None, Some(-2), true, Some((0, 3))),     /* [...-2] */
            (Some(5), None, false, Some((5, 0))),     /* [5..] */
            (Some(6), None, false, None),             /* [6..] */
            (Some(-6), Some(2), false, None),         /* [-6..2] */
            (Some(3), Some(1), false, Some((3, 0))),  /* [3..1] */
            (Some(0), Some(-6), false, Some((0, 0))), /* [0..-6] */
            (None, None, false, Some((0, 5))),        /* [nil..nil] */
            (Some(0), Some(-1), false, Some((0, 5))), /* [0..-1] */
            (Some(0), Some(-1), true, Some((0, 4))),  /* [0...-1] */
        ];
        for &(beg, end, excl, want) in cases {
            assert_eq!(select(beg, end, excl, 5), want, "{beg:?} {end:?} {excl}");
        }
    }

    /// The ends whose C arithmetic overflows a `long`.
    #[test]
    fn the_widest_ends_do_not_overflow() {
        assert_eq!(select(Some(0), Some(i64::MAX), false, 5), Some((0, 5)));
        assert_eq!(select(Some(0), Some(i64::MAX), true, 5), Some((0, 5)));
        assert_eq!(select(Some(i64::MIN), None, false, 5), None);
        assert_eq!(select(Some(0), Some(i64::MIN), false, 5), Some((0, 0)));
        assert_eq!(select(Some(i64::MAX), None, false, 5), None);
        /* A count past an `i64`: the end of `i64::MAX` is before the start. */
        let big = usize::MAX;
        assert_eq!(select(Some(-1), None, false, big), Some((big - 1, 1)));
        assert_eq!(
            select(Some(-1), Some(i64::MAX), false, big),
            Some((big - 1, 0))
        );
    }

    #[test]
    fn an_empty_collection_has_only_its_start() {
        assert_eq!(select(Some(0), None, false, 0), Some((0, 0)));
        assert_eq!(select(Some(0), Some(-1), false, 0), Some((0, 0)));
        assert_eq!(select(Some(-1), None, false, 0), None);
        assert_eq!(select(Some(1), None, false, 0), None);
    }
}
