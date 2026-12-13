//! Reading a String by copying: its bytes copied out with nothing run
//! between the read and the copy ([`RString::copy_to`],
//! [`RString::append_to`]), as they are ([`read_bytes`]), or as checked
//! UTF-8 ([`read_utf8`]). No slice of the String is handed out.

#![forbid(unsafe_code)]

use super::transcode::{to_utf8, Transcode};
use crate::encoding::Unconvertible;
use crate::rb::{Error, RString, Ruby};

/// [`RString::append_to`]'s refusal: the buffer had too little spare room.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct NoRoom;

/* ---- copying a String's bytes out ---- */

impl RString {
    /// Copy the bytes from `offset` (none past the end) into `dst`, as many
    /// as both hold, and say how many.
    ///
    /// The String's buffer is read and copied out of in one step, with
    /// nothing run in between, and no slice of it is handed out: a caller
    /// owns what it reads, so nothing Ruby does afterwards - a GC, the String
    /// rewritten or grown - can reach it.
    #[inline]
    pub fn copy_to(self, offset: usize, dst: &mut [u8]) -> usize {
        nupur_sys::bytes::with_bytes(self.proof(), |b| {
            let src = b.get(offset..).unwrap_or(&[]);
            let n = src.len().min(dst.len());
            if let (Some(d), Some(s)) = (dst.get_mut(..n), src.get(..n)) {
                d.copy_from_slice(s);
            }
            n
        })
    }

    /// Append the bytes from `offset` (none past the end) to `v`, whose spare
    /// capacity must already hold them - the caller reserved it, fallibly -
    /// and say how many. Nothing is allocated here: when the room is short,
    /// `v` is left as it was and the answer is [`NoRoom`]. The read is
    /// [`copy_to`](Self::copy_to)'s, in one step after the room is checked.
    #[inline]
    pub fn append_to(self, offset: usize, v: &mut Vec<u8>) -> Result<usize, NoRoom> {
        nupur_sys::bytes::with_bytes(self.proof(), |b| {
            let src = b.get(offset..).unwrap_or(&[]);
            if v.capacity() - v.len() < src.len() {
                return Err(NoRoom);
            }
            #[allow(
                clippy::disallowed_methods,
                reason = "the room was checked above, so it cannot grow"
            )]
            v.extend_from_slice(src);
            Ok(src.len())
        })
    }
}

/* ---- reading a String's bytes as they are ---- */

/// `s`'s bytes, copied out as they are, whatever the String's encoding - a
/// password, a key, a blob: bytes that are not text and are not checked as
/// any. The one allocation is fallible (`NoMemoryError`, which the OOM sweep
/// can inject), and the copy is [`RString::append_to`]'s, so nothing Ruby
/// does afterwards reaches it. The caller owns the `Vec`, and so decides
/// what becomes of a secret in it (zeroing it, say).
pub fn read_bytes(s: RString) -> Result<Vec<u8>, Error> {
    let len = s.len();
    let mut v = Vec::new();
    if !crate::heap::reserve_exact(&mut v, len) {
        return Err(crate::rb::error::no_memory());
    }
    /* Nothing ran between the length read and the copy, so the room holds
     * the String; a copy that fell short would hand back a truncated secret,
     * which is an invariant broken, never a shorter answer. */
    match s.append_to(0, &mut v) {
        Ok(n) if n == len => Ok(v),
        _ => Err(crate::rb::error::internal_error(
            "a String's length changed under a copy",
        )),
    }
}

/* ---- reading a String as checked UTF-8 ---- */

/// Why [`read_utf8`] gave no copy.
pub enum ReadError<P> {
    /// The caller's own check turned the bytes down (a NUL).
    Refused(P),
    /// The UTF-8 is longer than the reader's cap ([`read_utf8_within`]).
    TooLong,
    /// The bytes are not UTF-8.
    NotUtf8,
    /// The String's encoding has no UTF-8 form for it: Ruby's transcode
    /// raised an `EncodingError`.
    NoUtf8Form,
    /// The copy could not be allocated.
    Oom,
    /// Something not about the String cut the transcode short
    /// (`NoMemoryError`, an interrupt, a `throw`), passed on as it was.
    Raised(Error),
}

/// `s`, read in its own encoding and copied as checked UTF-8: a String in
/// another encoding is transcoded first with no replacement ([`to_utf8`]),
/// the copy of what it became is put
/// to `check` - a reader's own rules, reported ahead of invalid UTF-8 - and
/// then checked to be UTF-8 by std's validator over the copy itself, never by
/// the String's cached coderange. Nothing Ruby does afterwards reaches the
/// copy.
pub fn read_utf8<P>(
    ruby: &Ruby,
    s: RString,
    check: impl FnOnce(&[u8]) -> Option<P>,
) -> Result<crate::utf8_copy::Utf8Copy, ReadError<P>> {
    read_utf8_within(ruby, s, usize::MAX, check)
}

/// [`read_utf8`] under a cap of `max_bytes` on the UTF-8 the String becomes
/// (a UTF-16 String is about twice its UTF-8 length, so the cap is measured
/// after the transcode). An over-long String is refused before it is copied,
/// and the copy is held to the cap again, ahead of `check`.
pub fn read_utf8_within<P>(
    ruby: &Ruby,
    s: RString,
    max_bytes: usize,
    check: impl FnOnce(&[u8]) -> Option<P>,
) -> Result<crate::utf8_copy::Utf8Copy, ReadError<P>> {
    use crate::utf8_copy::{CopyError, FillError, Utf8Copy};
    /* A transcode's UTF-8 is at least a quarter of its source - no encoding
     * takes more than four bytes a character, nor UTF-8 fewer than one - so a
     * String that cannot fit is refused before it is transcoded, whatever
     * its size. (A stateful encoding's escapes make no character, so one
     * padded with them past four times the cap is refused even so: the
     * closed direction.) */
    if s.len() / 4 > max_bytes {
        return Err(ReadError::TooLong);
    }
    /* The common case, a String already read as UTF-8 bytes, asks its flags
     * here and skips `to_utf8`'s `Result`, and its call. */
    let s = if s.reads_as_utf8_bytes() {
        s
    } else {
        match to_utf8(ruby, s, None, Unconvertible::Raise).map_err(ReadError::Raised)? {
            Transcode::AsIs(s) | Transcode::Transcoded(s) => s,
            Transcode::Fault(_handled) => return Err(ReadError::NoUtf8Form),
        }
    };
    if s.len() > max_bytes {
        return Err(ReadError::TooLong);
    }
    let checks = |b: &[u8]| {
        if b.len() > max_bytes {
            Some(ReadError::TooLong)
        } else {
            check(b).map(ReadError::Refused)
        }
    };
    Utf8Copy::from_source(&StrSource(s), checks).map_err(|e| match e {
        FillError::Refused(r) => r,
        FillError::Copy(CopyError::NotUtf8) => ReadError::NotUtf8,
        FillError::Copy(CopyError::Oom) => ReadError::Oom,
    })
}

/// A live String as what a [`Utf8Copy`](crate::utf8_copy::Utf8Copy) copies
/// from: the copying reads, which hand no slice of the String out.
struct StrSource(RString);

impl crate::utf8_copy::Source for StrSource {
    fn byte_len(&self) -> usize {
        self.0.len()
    }

    fn copy_into(&self, dst: &mut [u8]) -> usize {
        self.0.copy_to(0, dst)
    }

    fn append_into(&self, v: &mut Vec<u8>) -> bool {
        self.0.append_to(0, v).is_ok()
    }
}
