//! Making a Ruby String: a copy of some text ([`utf8_str`]) or of bytes
//! the caller holds to be UTF-8 ([`utf8_str_trusting`]), one written
//! in place front to back ([`utf8_str_filled`]) - from several slices at once
//! ([`utf8_str_from_slices`]) - and a frozen, interned name
//! ([`interned_utf8_trusting`]).

#![forbid(unsafe_code)]

use crate::rb::{Error, RString, Ruby, Value};

/// A UTF-8 String holding a copy of `text`; a failed allocation is `Err`
/// (`NoMemoryError`).
///
/// A `&str` is UTF-8 by its type, so the String is marked so (its coderange
/// `7BIT` or `VALID`): Ruby never scans it to find out. A reader with bytes
/// it has checked has a `&str` of them ([`crate::utf8_copy::Utf8Copy`]'s
/// `as_str`, `core::str::from_utf8`); bytes it has not are
/// [`utf8_str_trusting`]'s.
pub fn utf8_str(ruby: &Ruby, text: &str) -> Result<RString, Error> {
    crate::raw::utf8_text_new(ruby, text)
}

/// A UTF-8 String holding a copy of `bytes`, which the caller holds to be
/// UTF-8 by some invariant of its own and does not check (the name says
/// so, as [`nupur_sys::non_raising`]'s names say their preconditions). A
/// failed allocation is `Err` (`NoMemoryError`).
///
/// The String is tagged UTF-8 and its coderange left unknown, so Ruby
/// scans it when it first needs to know: bytes that were not UTF-8 make a
/// String Ruby reports broken (`valid_encoding?` false), never a memory
/// error and never a String marked valid that is not.
pub fn utf8_str_trusting(ruby: &Ruby, bytes: &[u8]) -> Result<RString, Error> {
    crate::raw::utf8_str_new(ruby, bytes)
}

/// [`utf8_str_trusting`] of each of `texts`, the String of `texts[i]` into
/// `out[i]`, in one protected call rather than one a String - for a
/// parser's values, made a container at a time. `out` must be as long as
/// `texts` (an internal error otherwise) and on the stack, where the GC
/// sees it. A failed allocation is `Err` (`NoMemoryError`), with what `out`
/// holds then left to the GC.
pub fn utf8_strs_trusting(ruby: &Ruby, texts: &[&[u8]], out: &mut [Value]) -> Result<(), Error> {
    crate::raw::utf8_strs_new(ruby, texts, out)
}

/// An ASCII-8BIT String holding a copy of `bytes` - a hash, a key, bytes
/// that are not text; a failed allocation is `Err` (`NoMemoryError`). Any
/// bytes are valid in it, so nothing is checked.
pub fn binary_str(ruby: &Ruby, bytes: &[u8]) -> Result<RString, Error> {
    crate::raw::binary_str_new(ruby, bytes)
}

/// A UTF-8 String of exactly `len` bytes, written by `fill` straight into
/// the new String's buffer - one allocation, no intermediate copy. The
/// String's allocation raises `NoMemoryError`; `fill`'s `Err` is returned in
/// its place, as is a `fill` that wrote fewer than `len` bytes - an internal
/// error, since the bytes left would be whatever the allocation held - and
/// the String is emptied and left to the GC, hidden.
///
/// `fill` writes through an [`Unwritten`], front to back, so every byte the
/// String holds was written and none past its end can be. The String is
/// HIDDEN (`rb_obj_hide`) from its allocation until it is whole, so no Ruby
/// code `fill` runs can find it through `ObjectSpace` - to read the bytes not
/// yet written, or to grow it and move the buffer `fill` writes into - and
/// this frame keeps it alive and in place meanwhile (the GC's stack scan pins
/// it). Shown, as a String, only once it is whole.
///
/// The bytes are tagged UTF-8 without a check; bytes that were not would make
/// a wrong String, never a memory error.
pub fn utf8_str_filled(
    ruby: &Ruby,
    len: usize,
    fill: impl FnOnce(&mut Unwritten<'_>) -> Result<(), Error>,
) -> Result<RString, Error> {
    let mut str = Unfilled {
        ruby,
        str: Some(crate::raw::unfilled_str(ruby, len)?),
    };
    if let Some(s) = str.str.as_mut() {
        fill(&mut Unwritten { str: s })?;
    }
    str.finish()
}

/// The String [`utf8_str_filled`] is making (`nupur_sys`' `UnfilledStr`,
/// hidden from its allocation and shown only once whole), held for the
/// frame: given up - emptied, and left hidden for the GC - when it is
/// dropped unshown, by an `Err` or a panic unwinding through the frame.
struct Unfilled<'a> {
    ruby: &'a Ruby,
    /// `None` once it is shown or given up.
    str: Option<nupur_sys::unfilled::UnfilledStr>,
}

impl Unfilled<'_> {
    /// The String, shown as a String now that every byte is written; one
    /// left part-written is an internal error, and is given up. A failed
    /// showing (out of memory) leaves it hidden and filled, for the GC.
    #[inline]
    fn finish(mut self) -> Result<RString, Error> {
        let Some(str) = self.str.take() else {
            return Err(crate::rb::error::internal_error("a String was shown twice"));
        };
        match crate::raw::finish_unfilled(str, self.ruby) {
            Ok(shown) => shown,
            Err(part) => {
                part.abandon(self.ruby.sys());
                Err(crate::rb::error::internal_error(
                    "a String was left part-written",
                ))
            }
        }
    }
}

impl Drop for Unfilled<'_> {
    fn drop(&mut self) {
        let Some(str) = self.str.take() else {
            return;
        };
        let gvl = self.ruby.sys();
        /* Run while a panic unwinds, too, where a second panic aborts. */
        crate::no_unwind::must_not_unwind::<crate::no_unwind::DropUnfilled, _>(|| {
            str.abandon(gvl);
        })
    }
}

/// The buffer of a String [`utf8_str_filled`] is making, written front to
/// back: the bytes written so far are counted, the rest cannot be read.
pub struct Unwritten<'a> {
    str: &'a mut nupur_sys::unfilled::UnfilledStr,
}

impl Unwritten<'_> {
    /// Append `src`; `false`, with nothing written, when it does not fit.
    #[inline]
    pub fn push(&mut self, src: &[u8]) -> bool {
        self.str.push(src)
    }
}

/// Join `slices`, totalling `total` bytes, into one UTF-8 String: one
/// allocation of exactly `total` and one copy run into it
/// ([`utf8_str_filled`]), with no intermediate buffer.
///
/// `total` is the caller's bookkeeping, and is held to it both ways: a slice
/// that would run past it, and a sum that falls short of it, are an internal
/// error rather than a String past or short of its allocation. The bytes are
/// tagged UTF-8 without a check; bytes that were not would make a wrong
/// String, never a memory error.
pub fn utf8_str_from_slices<'a>(
    ruby: &Ruby,
    slices: impl Iterator<Item = &'a [u8]>,
    total: usize,
) -> Result<RString, Error> {
    utf8_str_filled(ruby, total, |out| {
        for s in slices {
            /* `push` writes nothing past the String's end. */
            if !out.push(s) {
                return Err(crate::rb::error::internal_error(
                    "a String's slices ran past their total",
                ));
            }
        }
        /* A short sum is `utf8_str_filled`'s to refuse. */
        Ok(())
    })
}

/// A frozen, deduplicated UTF-8 String of `bytes` - Ruby's own `-"name"`
/// (`rb_enc_interned_str`), so every read of one name answers the same
/// object and allocates nothing once Ruby has it. For names, never for
/// character data a caller may expect to edit. `bytes` are the caller's to
/// hold UTF-8 (the name says so, as [`utf8_str_trusting`]'s does): they are
/// copied unchecked, and bytes that were not would make a wrong String,
/// never a memory error.
pub fn interned_utf8_trusting(ruby: &Ruby, bytes: &[u8]) -> Result<RString, Error> {
    crate::raw::enc_interned_str(ruby, bytes, crate::encoding::Encoding::utf8(ruby))
}
