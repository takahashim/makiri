//! What a Hash may be keyed with: a key Ruby hashes in C, and compares in
//! C with a key of its own kind, so no `#hash` or `#eql?` of the caller's
//! runs as it is stored or looked up. The type a lookup takes, the check a
//! store makes, and the error for a key refused, all here.

#![forbid(unsafe_code)]

use super::{RString, ReprValue, Symbol};
use crate::rb::error::Error;

/// A Hash key Ruby hashes in C, and compares in C with a key of its own
/// kind. A String is one only when its class is String itself
/// (`plain_key_p`): Ruby takes the C path for two Strings only then, and
/// calls `eql?` - the caller's Ruby - for a subclass's instance, so the
/// lookup refuses one. A stored key of another kind whose hash collides is
/// still compared by calling the lookup key's `eql?`
/// ([`RHash::get`](super::RHash::get)), which is why the lookup returns
/// `Result`.
pub trait HashKey: ReprValue {}
impl HashKey for Symbol {}
impl HashKey for RString {}

/// The `TypeError` for a key that is not one Ruby hashes in C
/// (`nupur_sys::non_raising::plain_key_p`), which `nupur_sys` refuses.
#[cold]
pub(crate) fn not_plain_key() -> Error {
    crate::rb::error::type_error("a Hash key must be a Symbol or a String (not a subclass's)")
}
