//! A String's text as UTF-8: whether its bytes are read as UTF-8 already,
//! asked of its header ([`RString::reads_as_utf8_bytes`],
//! [`RString::cached_utf8`]) or of Ruby's scan ([`RString::scanned_utf8`]),
//! and Ruby's transcode where they are not ([`to_utf8`]).

#![forbid(unsafe_code)]

use crate::encoding::{Encoding, Unconvertible};
use crate::rb::{Error, RString, Ruby};

impl RString {
    /// Whether this String's text is read as UTF-8 bytes with no transcode -
    /// its encoding UTF-8, US-ASCII or ASCII-8BIT
    /// (`Encoding::is_utf8_ascii_or_binary`) - asked of the String itself, by
    /// index and with no call on the common path: the index is read from the String's
    /// flags, where Ruby keeps it inline for every encoding below
    /// `RUBY_ENCODING_INLINE_MAX` (the builtin three are 0-2), and compared
    /// with the builtin indices (`encoding`'s one table of them). Every strict read asks, so it
    /// is on the hot path: `rb_enc_get` + `rb_utf8_encoding` cost an
    /// attribute read (`Node#[]` in an HTML parser) ~13%.
    #[inline(always)]
    pub fn reads_as_utf8_bytes(self) -> bool {
        crate::encoding::reads_as_utf8_index(self.encoding_index())
    }

    /// Whether this String is ASCII-8BIT, asked as
    /// [`reads_as_utf8_bytes`](Self::reads_as_utf8_bytes) asks: from its
    /// flags, with no call. A reader that takes UTF-8 and US-ASCII as text
    /// but binary only when it is ASCII tells the two apart with it.
    #[inline(always)]
    pub fn is_binary(self) -> bool {
        crate::encoding::is_ascii8bit_index(self.encoding_index())
    }

    /// Whether Ruby has already found this String valid UTF-8, from its
    /// cached coderange: a read of its flags, which never scans and never
    /// allocates - a String not scanned yet answers `false`, which
    /// [`scanned_utf8`](Self::scanned_utf8) would scan to answer. Only a hint - for code that stays safe whatever it says (a
    /// reader that would otherwise repair or check the bytes itself). A wrong
    /// coderange (another C extension's, a Ruby bug) must never decide what a
    /// `&str` holds: that is [`crate::utf8_copy::Utf8Copy`]'s own check.
    #[inline(always)]
    pub fn cached_utf8(self) -> bool {
        match self.enc_coderange() {
            /* Every byte < 0x80 in an ASCII-compatible encoding. */
            crate::rb::value::Coderange::SevenBit => true,
            /* Valid for its own encoding, which has to be UTF-8 for that to
             * mean valid UTF-8 - asked by index, from the flags. */
            crate::rb::value::Coderange::Valid => {
                crate::encoding::is_utf8_index(self.encoding_index())
            }
            _ => false,
        }
    }

    /// Whether Ruby holds this String to be valid UTF-8 (or ASCII in an
    /// ASCII-compatible encoding): its cached coderange
    /// ([`cached_utf8`](Self::cached_utf8)), and where none is cached yet,
    /// Ruby's own scan - which can raise, hence the `Result` - whose answer Ruby then keeps in the
    /// String - so a String is scanned once, however often it is asked
    /// about. This trusts Ruby's validator and cache rather than checking
    /// the bytes with std's: right for a writer whose output keeps the
    /// String's bytes as they are (a JSON generator), never for making a
    /// `&str`, which is `utf8_copy`'s.
    #[inline]
    pub fn scanned_utf8(self) -> Result<bool, Error> {
        if self.cached_utf8() {
            return Ok(true);
        }
        if !matches!(self.enc_coderange(), crate::rb::value::Coderange::Unknown) {
            return Ok(false);
        }
        crate::raw::enc_str_coderange(self)?;
        Ok(self.cached_utf8())
    }
}

/// What [`to_utf8`] made of a String.
pub enum Transcode {
    /// The String itself: its bytes are read as UTF-8 bytes already, and are
    /// whatever they are - checking them is the reader's.
    AsIs(RString),
    /// The new String the transcode made (on this frame, where the GC keeps
    /// it). Under [`Unconvertible::Replace`] it is valid UTF-8, every
    /// invalid or unmappable sequence replaced.
    Transcoded(RString),
    /// The String's own fault: the transcode raised an `EncodingError` - no
    /// converter, an invalid byte sequence, a character with no UTF-8 form
    /// under [`Unconvertible::Raise`]. Handled: the caller's `$!` is as it
    /// was, and the exception is Ruby's own, to word another error with, to
    /// raise as it is, or to drop - it is an exception the String caused,
    /// never an exit, so dropping it loses nothing.
    Fault(Error),
}

/// `s` as UTF-8 text, read as `read_as`'s bytes - the String's own encoding
/// for `None` - and transcoded by Ruby where that encoding is not read as
/// UTF-8 bytes already (UTF-8, US-ASCII, ASCII-8BIT), `on` deciding what an
/// unconvertible sequence becomes.
///
/// The one place a String's transcode is classified: an `EncodingError` is
/// the String's fault ([`Transcode::Fault`]), handled here with the caller's
/// `$!` put back; anything else - `NoMemoryError`, an interrupt, every exit,
/// which no class names - is `Err`, to be passed on. A String already read as
/// UTF-8 bytes costs a read of its flags (`read_as` `None`) or one encoding
/// comparison: no protected call, no call into libruby at all.
pub fn to_utf8(
    ruby: &Ruby,
    s: RString,
    read_as: Option<Encoding>,
    on: Unconvertible,
) -> Result<Transcode, Error> {
    let as_utf8 = match read_as {
        None => s.reads_as_utf8_bytes(),
        Some(enc) => enc.is_utf8_ascii_or_binary(),
    };
    if as_utf8 {
        return Ok(Transcode::AsIs(s));
    }
    /* `$!` is read and put back only here, where a transcode runs: it costs
     * a call into libruby, and a raise that is passed on replaces it anyway. */
    let made = crate::raw::keeping_errinfo(ruby.sys(), || {
        let input = match read_as {
            Some(enc) if enc != Encoding::of(s) => enc.relabel(s)?,
            _ => s,
        };
        Encoding::utf8(ruby).encode(input, on)
    });
    match made {
        Ok(utf8) => Ok(Transcode::Transcoded(utf8)),
        Err(e) if e.is_kind_of(ruby, crate::rb::Builtin::EncodingError) => Ok(Transcode::Fault(e)),
        Err(e) => Err(e),
    }
}
