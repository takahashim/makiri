//! Lending a String's bytes to a closure while nothing can change them: the
//! only two ways the layer hands out a slice of a String
//! ([`RString::with_bytes`], [`RString::with_locked_bytes`]).

#![forbid(unsafe_code)]

use crate::rb::{Error, RString};

impl RString {
    /// The String's bytes, lent to `f` for the length of the call: one of
    /// the two ways the layer hands out a slice of a String, for a reader that must
    /// not pay for a copy (a JSON generator escaping as it reads).
    ///
    /// `f` is `Send`, so it can hold no Ruby value and no GVL token - neither
    /// is `Send` - and so it can run no Ruby code, make no Ruby object and
    /// reach no Ruby value, this String included: nothing can grow, shrink,
    /// move or free the buffer while it is lent. The String itself is kept
    /// alive, and in place, by this frame, which holds it until `f` returns.
    /// What `f` answers cannot borrow the slice. `rake dylint` holds `f`'s
    /// body as it holds a GVL-released one (`ruby_in_gvl_released_body`).
    #[inline(always)]
    pub fn with_bytes<R>(self, f: impl FnOnce(&[u8]) -> R + Send) -> R {
        nupur_sys::bytes::with_bytes(self.proof(), f)
    }

    /// The String's bytes, lent to `f` while the String cannot change: the
    /// other way a slice is handed out, for
    /// a reader that makes Ruby objects as it goes (a JSON parser), and so
    /// cannot take [`with_bytes`](Self::with_bytes), whose closure may not
    /// touch Ruby.
    ///
    /// A frozen String cannot change: Ruby refuses every change to it, so
    /// it is lent as it is. That is also the only kind another Ractor can
    /// hold - a String shareable between Ractors is frozen - and so the
    /// only kind two Ractors may read at once; nothing is written to it,
    /// so they race on nothing. An unfrozen String, which only its own
    /// Ractor can reach, is locked (`rb_str_locktmp`) for the loan: Ruby
    /// then refuses every change to it (`String#<<`, `replace`, `clear`, ...
    /// raise), whoever asks. Either way the String is kept alive, and in
    /// place, by this frame, which the GC's stack scan sees, until `f`
    /// returns; a lock is released on every way out, a panic included. An
    /// unfrozen String already locked - by another reader, or by `f`
    /// reading it again - is Ruby's `RuntimeError`, returned.
    pub fn with_locked_bytes<R>(self, f: impl FnOnce(&[u8]) -> R) -> Result<R, Error> {
        let f = match nupur_sys::bytes::with_frozen_bytes(self.proof(), f) {
            Ok(r) => return Ok(r),
            Err(f) => f,
        };
        Ok(crate::raw::str_locktmp(self)?.lend(f))
    }
}
