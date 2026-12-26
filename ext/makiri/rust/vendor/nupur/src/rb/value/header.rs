//! What a String's object header says of it, read straight from the header:
//! its cached coderange and its encoding index. The one place the layer
//! reads `RBasic`'s flags for a String, so what rests on Ruby's object
//! layout is read here and nowhere else; what a reader makes of the answers
//! (`string::read`, `encoding`) is theirs.

#![allow(unsafe_code)]

use core::ffi::c_int;

use super::RString;

/// A String's coderange, as Ruby caches it.
#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub(crate) enum Coderange {
    Unknown,
    SevenBit,
    Valid,
    Broken,
}

impl RString {
    /// The header's flags word.
    #[inline]
    fn flags(self) -> usize {
        /* Reading a String's flags runs no Ruby. */
        nupur_sys::non_raising::string_flags(self.proof())
    }

    /// The String's cached coderange - a read of its header flags, which
    /// never scans and never allocates.
    #[inline(always)]
    pub(crate) fn enc_coderange(self) -> Coderange {
        const MASK: usize = nupur_sys::ruby_coderange_type::RUBY_ENC_CODERANGE_MASK as usize;
        const SEVEN: usize = nupur_sys::ruby_coderange_type::RUBY_ENC_CODERANGE_7BIT as usize;
        const VALID: usize = nupur_sys::ruby_coderange_type::RUBY_ENC_CODERANGE_VALID as usize;
        const BROKEN: usize = nupur_sys::ruby_coderange_type::RUBY_ENC_CODERANGE_BROKEN as usize;
        match self.flags() & MASK {
            SEVEN => Coderange::SevenBit,
            VALID => Coderange::Valid,
            BROKEN => Coderange::Broken,
            _ => Coderange::Unknown,
        }
    }

    /// The String's encoding index, read from its flags where Ruby keeps it
    /// inline (every encoding below `RUBY_ENCODING_INLINE_MAX`, the builtin
    /// three among them), and looked up only past that.
    #[inline(always)]
    pub(crate) fn encoding_index(self) -> c_int {
        use nupur_sys::ruby_encoding_consts::{
            RUBY_ENCODING_INLINE_MAX, RUBY_ENCODING_MASK, RUBY_ENCODING_SHIFT,
        };
        /* Seven bits, which a `c_int` holds. */
        let bits = (self.flags() & RUBY_ENCODING_MASK as usize) >> RUBY_ENCODING_SHIFT as u32;
        let inline = c_int::try_from(bits).unwrap_or(c_int::MAX);
        if inline == RUBY_ENCODING_INLINE_MAX as c_int {
            nupur_sys::non_raising::string_encoding_index(self.proof())
        } else {
            inline
        }
    }
}
