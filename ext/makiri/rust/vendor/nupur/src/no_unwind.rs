//! The layer's bodies that must not unwind, and the build that checks they
//! cannot (`rake no_unwind`): the guard is `nupur_sys`'s, where the protect
//! thunk runs under it; the sites below are Nupur's own, which that crate
//! does not name.

#[cfg(nupur_no_unwind)]
pub use nupur_sys::no_unwind::self_test;
pub use nupur_sys::no_unwind::{must_not_unwind, Site};
/// The GC callbacks' sites, which `nupur_sys` holds: a payload's `Drop`,
/// run by the free callback, may name the one it runs under.
pub use nupur_sys::no_unwind::{GcFree, GcFreeEmbedded, GcMark, GcMemsize};

nupur_sys::no_unwind_sites! {
    /// `string::utf8_str_filled`'s guard, which empties a String a panic left
    /// unfilled - while that panic unwinds.
    DropUnfilled => "nupur_unwinds_drop_unfilled",
}
