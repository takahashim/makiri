//! A UTF-8 String made with its bytes unwritten, written front to back, and
//! shown only once every byte is.
//!
//! `rb_utf8_str_new(NULL, len)` makes a String whose buffer holds whatever
//! its allocation held. [`UnfilledStr`] makes that String and hides it in one
//! protected call, so no Ruby code can find it while it is part-written - to
//! read the bytes not yet written, scan them for a coderange that Ruby would
//! then keep, or grow it and move the buffer being written. It is written
//! only by [`push`](UnfilledStr::push), which keeps count of what it wrote,
//! and shown by [`finish`](UnfilledStr::finish) only when that count is its
//! length. Nothing else of the crate or its users makes such a String.

#![allow(unsafe_code)]

use core::mem::MaybeUninit;

use crate::hidden::Hidden;
use crate::kind::Str;
use crate::protect::{Caught, Plain, Protected};
use crate::value::Ruby;

/// A hidden UTF-8 String of a fixed length, the bytes before `at` written.
/// A local of the frame that writes it, as every Ruby value is: the GC's
/// stack scan keeps the String alive and in place, so its buffer does not
/// move. Dropped unfinished it stays hidden, for the GC.
pub struct UnfilledStr {
    hidden: Hidden<Str>,
    /// The String's buffer, `len` bytes.
    buf: *mut MaybeUninit<u8>,
    len: usize,
    at: usize,
}

impl Plain for UnfilledStr {}
impl crate::protect::plain::Sealed for UnfilledStr {}

/// What [`UnfilledStr::make`] answers in a protected call: the String, or
/// nothing made for a length a C `long` cannot hold.
pub enum Made {
    /// The String, hidden.
    Unfilled(UnfilledStr),
    /// The length a C `long` cannot hold.
    TooLong,
}

impl Plain for Made {}
impl crate::protect::plain::Sealed for Made {}

impl Made {
    /// As an `Option`.
    #[inline(always)]
    pub fn into_option(self) -> Option<UnfilledStr> {
        match self {
            Made::Unfilled(str) => Some(str),
            Made::TooLong => None,
        }
    }
}

impl UnfilledStr {
    /// A hidden UTF-8 String of `len` bytes, none written: made and hidden
    /// with nothing between. [`Made::TooLong`], with nothing made, for a
    /// length a C `long` cannot hold. Raises `NoMemoryError`.
    #[inline(always)]
    pub fn make(inside: &Protected, len: usize) -> Made {
        // SAFETY: the String is hidden below, with nothing between, and
        // written only by `push`, shown only by `finish` once whole.
        let Some(str) = (unsafe { crate::raising::rb_utf8_str_new_unwritten(inside, len) }) else {
            return Made::TooLong;
        };
        let buf = crate::non_raising::string_parts(str).0 as *mut MaybeUninit<u8>;
        // SAFETY: the String made just now, which nothing else holds.
        let hidden = unsafe { Hidden::hide(str) };
        Made::Unfilled(UnfilledStr {
            hidden,
            buf,
            len,
            at: 0,
        })
    }

    /// Append `src`; `false`, with nothing written, when it does not fit.
    #[inline]
    pub fn push(&mut self, src: &[u8]) -> bool {
        let Some(end) = self.at.checked_add(src.len()).filter(|&e| e <= self.len) else {
            return false;
        };
        if src.is_empty() {
            return true;
        }
        if self.buf.is_null() {
            /* No buffer, so never whole: `finish` keeps it hidden. */
            return false;
        }
        // SAFETY: `at..end` is within the String's `len` bytes (above), its
        // buffer, which nothing else holds and nothing moves while it is
        // hidden on this frame; seen as `MaybeUninit`, so nothing reads it.
        let dst = unsafe { core::slice::from_raw_parts_mut(self.buf.add(self.at), src.len()) };
        // SAFETY: `u8` and `MaybeUninit<u8>` have one layout, and every `u8`
        // is a valid `MaybeUninit<u8>`; the view is only read.
        let src: &[MaybeUninit<u8>] = unsafe { &*(src as *const [u8] as *const [MaybeUninit<u8>]) };
        copy_small(dst, src);
        self.at = end;
        true
    }

    /// Whether every byte is written.
    #[inline(always)]
    pub fn is_whole(&self) -> bool {
        self.at == self.len
    }

    /// The String, shown as a String now that every byte is written: `Err`
    /// with it still hidden when one is not. A failed showing (out of
    /// memory) is the inner `Err`, and leaves it hidden, for the GC.
    #[inline]
    pub fn finish(self, gvl: &Ruby) -> Result<Result<Str, Caught>, UnfilledStr> {
        if !self.is_whole() {
            return Err(self);
        }
        Ok(self.hidden.reveal(gvl))
    }

    /// Give it up: its length set to 0, so even a heap dump never reads the
    /// bytes it was not given; it stays hidden, for the GC.
    #[inline]
    pub fn abandon(self, _: &Ruby) {
        // SAFETY: the String `make` made, unfrozen (hidden, so no Ruby code
        // can freeze it), and held only here; the token is the GVL.
        unsafe { crate::non_raising::str_empty_unfrozen(self.hidden.into_kept()) };
    }
}

/// `dst.copy_from_slice(src)` for slices of one length, with no `memcpy`
/// call for 16 elements or fewer: two fixed-size copies that overlap. Text
/// slices are mostly a few bytes, and a `memcpy` call each measured
/// `doc.text` ~50% slower.
#[inline(always)]
#[allow(
    clippy::indexing_slicing,
    reason = "dst and src are one length, at least K"
)]
fn copy_small<T: Copy>(dst: &mut [T], src: &[T]) {
    #[inline(always)]
    fn two<const K: usize, T: Copy>(dst: &mut [T], src: &[T]) {
        let n = src.len();
        dst[..K].copy_from_slice(&src[..K]);
        dst[n - K..n].copy_from_slice(&src[n - K..]);
    }
    match src.len() {
        0 => {}
        1 => dst[0] = src[0],
        2..=3 => two::<2, T>(dst, src),
        4..=7 => two::<4, T>(dst, src),
        8..=16 => two::<8, T>(dst, src),
        _ => dst.copy_from_slice(src),
    }
}
