//! A String's bytes, lent to a closure while nothing can change them: the
//! one place a slice of a String's buffer is made. Three proofs that the
//! buffer stays put for the call: the closure can touch no Ruby
//! ([`with_bytes`]), the String is frozen ([`with_frozen_bytes`]), or it is
//! locked and the lock is held ([`LockedStr::lend`], which unlocks it
//! after). Each keeps the String alive, and in place, to the end of the
//! call.

#![allow(unsafe_code)]

use crate::kind::Str;
use crate::non_raising::{frozen_value_p, string_parts, LockedStr};
use crate::value::keep_alive;

/// The String's bytes, lent to `f`, then the String kept alive to the end
/// of the call.
///
/// # Safety
///
/// Nothing may change the String while `f` runs.
#[inline(always)]
unsafe fn lend<R>(s: Str, f: impl FnOnce(&[u8]) -> R) -> R {
    let (p, n) = string_parts(s);
    let bytes: &[u8] = if n == 0 || p.is_null() {
        &[]
    } else {
        // SAFETY: a live String's buffer of `n` bytes, unchanged while `f`
        // runs (the caller's), and `s` held to the end below.
        unsafe { core::slice::from_raw_parts(p.cast::<u8>(), n) }
    };
    let r = f(bytes);
    keep_alive(s.as_value());
    r
}

/// `s`'s bytes, lent to `f`, which is `Send`: it can hold no Ruby value and
/// no GVL token - neither is `Send` - and so can run no Ruby, make no
/// object and reach no Ruby value, `s` included. Nothing changes the buffer
/// while it is lent.
#[inline(always)]
pub fn with_bytes<R>(s: Str, f: impl FnOnce(&[u8]) -> R + Send) -> R {
    // SAFETY: `f` touches no Ruby (above).
    unsafe { lend(s, f) }
}

/// `s`'s bytes, lent to `f`, if `s` is frozen: Ruby refuses every change to
/// a frozen String, and a String is never unfrozen. `f` comes back when it
/// is not.
#[inline(always)]
pub fn with_frozen_bytes<R, F: FnOnce(&[u8]) -> R>(s: Str, f: F) -> Result<R, F> {
    if !frozen_value_p(s.as_value()) {
        return Err(f);
    }
    // SAFETY: a frozen String's bytes never change.
    Ok(unsafe { lend(s, f) })
}

impl LockedStr {
    /// The locked String's bytes, lent to `f`, and the String unlocked
    /// after, on every way out - a panic included. Ruby refuses every
    /// change to a String locked with `rb_str_locktmp`, and nothing else
    /// can release the lock while `f` runs: this `LockedStr`, the one
    /// release, is the guard's, and a second lock of the same String is
    /// refused.
    #[inline(always)]
    pub fn lend<R>(self, f: impl FnOnce(&[u8]) -> R) -> R {
        let s = self.0;
        let unlock = Unlock(self);
        // SAFETY: locked until `unlock` drops, after `f` (above).
        let r = unsafe { lend(s, f) };
        drop(unlock);
        r
    }
}

/// Unlocks the String [`LockedStr::lend`] lent, when dropped.
struct Unlock(LockedStr);

impl Drop for Unlock {
    fn drop(&mut self) {
        /* Run while a panic unwinds, too, where a second panic aborts. Not
         * a protected call, which refuses to run while an exit is pending
         * and would leave the String locked: unlocking a String that is
         * locked raises nothing. */
        crate::no_unwind::must_not_unwind::<crate::no_unwind::DropUnlock, _>(|| {
            crate::non_raising::unlock_held(&self.0);
            keep_alive(self.0 .0.as_value());
        })
    }
}
