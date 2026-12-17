//! The names of the instance variables an extension reads and writes
//! hidden from Ruby code: checked as they are interned, so a name of one of
//! these kinds is one without `@` ([`HiddenIvar`]), or behind the
//! extension's own prefix ([`OwnedIvar`]), by its type.

#![forbid(unsafe_code)]

use crate::value::Id;

/// Why a name was not made an ivar name: nothing was interned.
#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub enum BadName {
    /// It starts with `@`: an ivar Ruby code reads and writes.
    Public,
    /// It is longer than [`OwnedIvar::MAX`] bytes, or than a C `long`.
    TooLong,
}

/// The UTF-8 name `name`, interned (`rb_intern3`): raises `NoMemoryError`.
#[inline(always)]
fn intern_utf8(inside: &crate::protect::Protected, name: &[u8]) -> Result<Id, BadName> {
    let bytes = crate::c_args::CBytes::new(name).ok_or(BadName::TooLong)?;
    let utf8 = crate::non_raising::utf8_encoding(inside.ruby());
    Ok(crate::raising::rb_intern3(inside, bytes, utf8))
}

/// The name of a hidden instance variable: one that does not start with
/// `@`, so no Ruby code can read or write it, and Ruby's Ractor checks on an
/// ivar - which apply to `@` names alone - raise nothing for it. What
/// [`crate::non_raising::attr_get_hidden`] reads; Ruby keeps objects of its
/// own under such names (`mesg`, `__members__`), so it is read, and an
/// [`OwnedIvar`] written.
#[derive(Clone, Copy, PartialEq, Eq, Debug)]
#[repr(transparent)]
pub struct HiddenIvar(Id);

impl HiddenIvar {
    /// The UTF-8 name `name`, interned, inside the protection:
    /// [`BadName::Public`], with nothing interned, for one that starts with
    /// `@`. Raises `NoMemoryError`.
    #[inline(always)]
    pub fn intern(inside: &crate::protect::Protected, name: &str) -> Result<HiddenIvar, BadName> {
        if name.as_bytes().first() == Some(&b'@') {
            return Err(BadName::Public);
        }
        intern_utf8(inside, name.as_bytes()).map(HiddenIvar)
    }

    /// The name, as an `Id`.
    #[inline(always)]
    pub const fn id(self) -> Id {
        self.0
    }
}

/// The name of an instance variable the extension owns: the name it is
/// given behind [`OwnedIvar::PREFIX`], so no `@` - Ruby's Ractor checks on
/// an ivar, which apply to `@` names alone, are not what guards it - and
/// never a name Ruby keeps its own state under (an encoding, an
/// exception's message, which are plain identifiers), so setting one never
/// overwrites Ruby's own. What an ivar is set with
/// ([`crate::raising::rb_ivar_set`]).
#[derive(Clone, Copy, PartialEq, Eq, Debug)]
#[repr(transparent)]
pub struct OwnedIvar(Id);

impl OwnedIvar {
    /// What every owned name starts with.
    pub const PREFIX: &'static [u8] = b"nupur: ";

    /// The longest name [`intern`](Self::intern) takes, the prefix aside.
    pub const MAX: usize = 64;

    /// The extension's own name `name`, behind [`PREFIX`](Self::PREFIX),
    /// interned inside the protection: [`BadName::TooLong`], with nothing
    /// interned, for one past [`MAX`](Self::MAX) bytes. Raises
    /// `NoMemoryError`.
    #[inline(always)]
    pub fn intern(inside: &crate::protect::Protected, name: &str) -> Result<OwnedIvar, BadName> {
        const P: usize = OwnedIvar::PREFIX.len();
        let mut buf = [0u8; P + OwnedIvar::MAX];
        /* Checked, not `+`: under overflow checks an add is a panic path,
         * and this runs inside a protected call, which must not unwind. */
        let spelled = P
            .checked_add(name.len())
            .and_then(|end| buf.get_mut(..end))
            .ok_or(BadName::TooLong)?;
        let (prefix, rest) = spelled.split_at_mut(P);
        prefix.copy_from_slice(OwnedIvar::PREFIX);
        rest.copy_from_slice(name.as_bytes());
        intern_utf8(inside, spelled).map(OwnedIvar)
    }

    /// The name, as an `Id`.
    #[inline(always)]
    pub const fn id(self) -> Id {
        self.0
    }

    /// The name, as a read takes it: no `@`.
    #[inline(always)]
    pub const fn hidden(self) -> HiddenIvar {
        HiddenIvar(self.0)
    }
}
