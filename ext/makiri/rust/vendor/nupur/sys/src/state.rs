//! What a call refuses, and why: the state a value is in at the call, which
//! no type shows because it can change (a frozen flag) or is a fact of the
//! value's class (a key Ruby hashes in C).
//!
//! A wrapper of [`crate::raising`] that has a precondition of that kind
//! checks it itself, inside the protection, and answers a `Refused` where the
//! C would raise a `FrozenError` worded by the caller's `inspect`, call the
//! key's `#hash`, or send a method to an object that has no class. Nupur
//! makes the `Error` of it (`nupur::raw`); what the C would have done is
//! never run.

/// Why a wrapper did not make its call.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Refused {
    /// The object to be changed is frozen (an immediate is).
    Frozen,
    /// A Hash key Ruby does not hash in C: its `#hash` and `#eql?` would
    /// run, the caller's Ruby.
    NotPlainKey,
    /// A hidden object (`rb_obj_hide`): it has no class, and the C would
    /// read it or send it a method.
    NoClass,
    /// A value an object every Ractor shares - a class, a module, an object
    /// marked shareable - may not keep: it is not marked shareable, and
    /// would reach every Ractor that reads it.
    NotShareable,
    /// The name is bound already: a definition that would take over what
    /// it names - `rb_define_class_under` answers the class there when its
    /// superclass matches, a builtin's (`String`) included - rather than
    /// make it.
    AlreadyDefined,
}

/// `Ok` for an object that may be changed, `Frozen` for one that may not.
#[inline(always)]
pub(crate) fn unfrozen(v: crate::value::Value) -> Result<(), Refused> {
    if crate::non_raising::frozen_value_p(v) {
        Err(Refused::Frozen)
    } else {
        Ok(())
    }
}

/// `Ok` for a value with a class, `NoClass` for a hidden one.
#[inline(always)]
pub(crate) fn classed(v: crate::value::Value) -> Result<(), Refused> {
    if crate::non_raising::hidden_p(v) {
        Err(Refused::NoClass)
    } else {
        Ok(())
    }
}

/// `Ok` for a key Ruby hashes and compares in C
/// ([`crate::non_raising::plain_key_p`]), `NotPlainKey` for any other.
#[inline(always)]
pub(crate) fn plain_key(k: crate::value::Value) -> Result<(), Refused> {
    if crate::non_raising::plain_key_p(k) {
        Ok(())
    } else {
        Err(Refused::NotPlainKey)
    }
}

/// Whether every Ractor may reach `v`: marked shareable, or a class or a
/// module - which Ruby before 4.0 marks only once something asks
/// (`Ractor.shareable?`), though every Ractor shares one from its birth.
#[inline(always)]
pub(crate) fn shared(v: crate::value::Value) -> bool {
    crate::non_raising::marked_shareable_p(v) || crate::non_raising::Nsp::new(v).is_some()
}
