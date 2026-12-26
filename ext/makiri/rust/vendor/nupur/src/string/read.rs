//! Reading a Ruby String: by copying ([`RString::copy_to`],
//! [`RString::append_to`]), and as text - in its own encoding, transcoded to
//! UTF-8 where it is not read as UTF-8 bytes already, and checked to be UTF-8
//! on a copy ([`read_utf8`]). A slice of a String is handed out only on loan,
//! to a closure, while nothing can change it ([`RString::with_bytes`],
//! [`RString::with_locked_bytes`]).

#[cfg(doc)]
use crate::rb::RString;

// Copied out: no slice of the String handed out.
mod copy;
// Lent to a closure while the String cannot change.
mod lend;
// The String's text as UTF-8: asked of its header or of Ruby, transcoded.
mod transcode;

pub use copy::{read_bytes, read_utf8, read_utf8_within, NoRoom, ReadError};
pub use transcode::{to_utf8, Transcode};
