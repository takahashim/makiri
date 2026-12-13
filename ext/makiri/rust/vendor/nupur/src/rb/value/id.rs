//! Interned names: an [`Id`] as `rb_intern` makes one, and the [`HiddenId`]
//! of an instance variable no Ruby code can reach - and each interned once
//! and kept in a static ([`InternedConst`], [`IdConst`]).

use core::ffi::CStr;
use std::sync::OnceLock;

use crate::rb::error::Error;
use crate::rb::ruby::Ruby;

use super::Symbol;

/// An interned name - a method's, an ivar's, a constant's - as `rb_intern`
/// makes it (`raw::intern`). Only the layer turns one into the raw `ID` it
/// hands C, so a caller can keep and compare one but never forge one.
#[derive(Clone, Copy, PartialEq, Eq, Debug)]
#[repr(transparent)]
pub struct Id(nupur_sys::value::Id);

impl Id {
    /// The interned name `name` (`rb_intern`); a new name grows the symbol
    /// table, so it can raise `NoMemoryError`.
    pub fn intern(ruby: &Ruby, name: &core::ffi::CStr) -> Result<Id, Error> {
        crate::raw::intern_cstr(ruby, name)
    }

    #[inline]
    pub(crate) const fn from_raw(id: nupur_sys::value::Id) -> Id {
        Id(id)
    }

    #[inline]
    pub(crate) const fn as_raw(self) -> nupur_sys::value::Id {
        self.0
    }
}

/// The name of a hidden instance variable: an [`Id`] interned from a name
/// that does not start with `@`, so no Ruby code can read or write it.
///
/// What the ivar reads and writes take ([`crate::rb::object::ivar_get`],
/// [`crate::rb::object::ivar_set`]): Ruby's Ractor checks on an ivar - of a
/// class or module, or of a shareable object, from another Ractor - apply to
/// an `@` name alone (`rb_is_instance_id`, in every release from 3.3), so
/// with one of these the read raises nothing in any Ractor.
#[derive(Clone, Copy, PartialEq, Eq, Debug)]
#[repr(transparent)]
pub struct HiddenId(nupur_sys::ivar::HiddenIvar);

impl HiddenId {
    /// The hidden name `name` (`rb_intern`): `ArgumentError` for one that
    /// starts with `@` or is not UTF-8, and `NoMemoryError` as [`Id::intern`].
    pub fn intern(ruby: &Ruby, name: &core::ffi::CStr) -> Result<HiddenId, Error> {
        crate::raw::intern_hidden(ruby, name).map(HiddenId)
    }

    #[inline]
    pub(crate) const fn as_ivar(self) -> nupur_sys::ivar::HiddenIvar {
        self.0
    }
}

/// What an ivar read takes: a [`HiddenId`] - a name Ruby's own objects may be
/// kept under (`mesg`, `__members__`), read and never written - or an
/// [`OwnedId`], the extension's own.
pub trait HiddenName: sealed::Sealed {
    /// The name, as the read takes it.
    fn hidden(self) -> HiddenId;
}

mod sealed {
    pub trait Sealed {}
    impl Sealed for super::HiddenId {}
    impl Sealed for super::OwnedId {}
}

impl HiddenName for HiddenId {
    #[inline]
    fn hidden(self) -> HiddenId {
        self
    }
}

impl HiddenName for OwnedId {
    #[inline]
    fn hidden(self) -> HiddenId {
        HiddenId(self.0.hidden())
    }
}

/// The name of a hidden instance variable the extension owns: the name it
/// is given, behind a prefix no name Ruby keeps its own state under has, so
/// writing one can never overwrite - or be read as - Ruby's own metadata
/// (an object's encoding, an exception's message). What an ivar is written
/// with ([`crate::rb::object::ivar_set`]); read back with it, or with a
/// [`HiddenId`] of the same spelling it was given with the prefix.
#[derive(Clone, Copy, PartialEq, Eq, Debug)]
#[repr(transparent)]
pub struct OwnedId(nupur_sys::ivar::OwnedIvar);

impl OwnedId {
    /// The extension's own hidden name `name`: `ArgumentError` for one past
    /// 64 bytes or not UTF-8, and `NoMemoryError` as [`Id::intern`].
    pub fn intern(ruby: &Ruby, name: &core::ffi::CStr) -> Result<OwnedId, Error> {
        crate::raw::intern_owned(ruby, name).map(OwnedId)
    }

    /// The name, as `rb_ivar_set` takes it.
    #[inline]
    pub(crate) const fn as_ivar(self) -> nupur_sys::ivar::OwnedIvar {
        self.0
    }
}

/// A name type an [`InternedConst`] keeps: [`Id`], [`HiddenId`] or
/// [`OwnedId`], each interned by its own `intern`.
pub trait Interned: Copy + interned::Sealed {
    /// The name `name`, interned as the type's own `intern` does.
    fn intern(ruby: &Ruby, name: &'static CStr) -> Result<Self, Error>;
}

mod interned {
    pub trait Sealed {}
    impl Sealed for super::Id {}
    impl Sealed for super::HiddenId {}
    impl Sealed for super::OwnedId {}
}

impl Interned for Id {
    #[inline]
    fn intern(ruby: &Ruby, name: &'static CStr) -> Result<Id, Error> {
        Id::intern(ruby, name)
    }
}

impl Interned for HiddenId {
    #[inline]
    fn intern(ruby: &Ruby, name: &'static CStr) -> Result<HiddenId, Error> {
        HiddenId::intern(ruby, name)
    }
}

impl Interned for OwnedId {
    #[inline]
    fn intern(ruby: &Ruby, name: &'static CStr) -> Result<OwnedId, Error> {
        OwnedId::intern(ruby, name)
    }
}

/// A name interned once and kept: in a static, read with
/// [`get`](InternedConst::get). Only the ID is kept - an interned name is
/// never collected and is the same integer in every Ractor - so the static
/// is shared freely. A name that the type's `intern` refuses, or a failed
/// intern (`NoMemoryError`), is `Err` at the read, and the next read tries
/// again.
pub struct InternedConst<T> {
    name: &'static CStr,
    id: OnceLock<T>,
}

impl<T: Interned> InternedConst<T> {
    pub const fn new(name: &'static CStr) -> InternedConst<T> {
        InternedConst {
            name,
            id: OnceLock::new(),
        }
    }

    /// The interned name.
    #[inline]
    pub fn get(&self, ruby: &Ruby) -> Result<T, Error> {
        if let Some(id) = self.id.get() {
            return Ok(*id);
        }
        let id = T::intern(ruby, self.name)?;
        Ok(*self.id.get_or_init(|| id))
    }

    /// The name, as it was given.
    #[inline]
    pub fn name(&self) -> &'static CStr {
        self.name
    }
}

/// A [`HiddenId`] interned once and kept: `HiddenIdConst::new(c"mesg")`.
pub type HiddenIdConst = InternedConst<HiddenId>;

/// An [`OwnedId`] interned once and kept: `OwnedIdConst::new(c"kept")`.
pub type OwnedIdConst = InternedConst<OwnedId>;

/// A method name interned once and kept, as an [`InternedConst`] keeps one,
/// and its Symbol with it: `IdConst::new(c"to_json")` in a static, read
/// with [`get`](IdConst::get) or [`symbol`](IdConst::symbol).
pub struct IdConst {
    id: InternedConst<Id>,
    /// The name's Symbol, once the first read made it and it was static -
    /// an interned name's is - so a later read makes none.
    sym: OnceLock<nupur_sys::non_raising::StaticSym>,
}

impl IdConst {
    pub const fn new(name: &'static CStr) -> IdConst {
        IdConst {
            id: InternedConst::new(name),
            sym: OnceLock::new(),
        }
    }

    /// The interned name.
    #[inline]
    pub fn get(&self, ruby: &Ruby) -> Result<Id, Error> {
        self.id.get(ruby)
    }

    /// The name's Symbol: made once, from the interned name, and kept. An
    /// interned name's Symbol is a static one, an immediate the GC neither
    /// moves nor frees and every Ractor sees alike; a dynamic one (which an
    /// interned name does not make) is made on each read.
    #[inline]
    pub fn symbol(&self, ruby: &Ruby) -> Result<Symbol, Error> {
        if let Some(kept) = self.sym.get() {
            return Ok(Symbol::from_proof(kept.get(&ruby.0)));
        }
        let sym = crate::raw::id_sym(ruby, self.get(ruby)?)?;
        if let Some(kept) = sym.proof().pin_static() {
            let _ = self.sym.set(kept);
        }
        Ok(sym)
    }

    /// The name, as it was given.
    #[inline]
    pub fn name(&self) -> &'static CStr {
        self.id.name()
    }
}
