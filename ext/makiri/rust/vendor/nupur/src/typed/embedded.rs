//! [`EmbeddedType`]: a [`TypedType`](super::TypedType) whose envelope is
//! kept in the object's own slot, and read only by copy.

#![forbid(unsafe_code)]

use core::ffi::CStr;

use nupur_sys::typed::EmbeddedKind;

use super::{Birth, Payload};
use crate::rb::value::AsSys;
use crate::rb::{Error, ReprValue, Value};

/// A [`TypedType`](super::TypedType) whose envelope is kept IN the object's
/// slot (`RUBY_TYPED_EMBEDDABLE`): no allocation beside the object's own,
/// and none to free. Only for a small payload (see
/// [`EMBED_MAX`](super::EMBED_MAX)).
///
/// Compaction moves embedded data with its object, so a `&T` held across
/// anything that can run the collector would point at where the data was.
/// This type has no `get`: a reader takes [`read`](Self::read)'s copy - the
/// payload is `Copy` - and only the GC callbacks see the data in place.
///
/// Its slots keep Ruby values only - no hidden
/// [`IntTable`](crate::table::IntTable) - and a `Copy` payload owns nothing
/// outside Ruby's heap, so its object has no
/// [`External`](super::External).
pub struct EmbeddedType<T: Payload + Copy, const N: usize = 0>(EmbeddedKind<T, N>);

impl<T: Payload + Copy, const N: usize> EmbeddedType<T, N> {
    /// The bytes an object of this type keeps as its data, in its own slot -
    /// its envelope, padding included.
    pub const ENVELOPE_SIZE: usize = EmbeddedKind::<T, N>::ENVELOPE_SIZE;

    /// A base type.
    pub const fn base(name: &'static CStr) -> EmbeddedType<T, N> {
        EmbeddedType(EmbeddedKind::base(name))
    }

    /// A base type whose objects are shared between Ractors, as
    /// [`TypedType::shareable`](super::TypedType::shareable)'s are: its
    /// slots keep only values shareable already.
    pub const fn shareable(name: &'static CStr) -> EmbeddedType<T, N>
    where
        T: Sync,
    {
        EmbeddedType(EmbeddedKind::shareable(name))
    }

    /// A type deriving from `parent`, which holds the same payload and
    /// slots, shareable when `parent`'s objects are.
    pub const fn derived(
        name: &'static CStr,
        parent: &'static EmbeddedType<T, N>,
    ) -> EmbeddedType<T, N> {
        EmbeddedType(EmbeddedKind::derived(name, &parent.0))
    }

    /// Whether `v` is an object of this type or one deriving from it. Never
    /// raises.
    #[inline]
    pub fn is(&'static self, v: Value) -> bool {
        self.0.is(v.as_sys())
    }

    /// A copy of `v`'s payload and slots, or Ruby's own `TypeError`. The
    /// data is read in place and copied out at once: no reference into the
    /// object is held past this call.
    #[inline]
    pub fn read(&'static self, v: Value) -> Result<(T, [Value; N]), Error> {
        match self.0.read(v.as_sys()) {
            Some((data, roots)) => Ok((data, roots.map(Value::from_sys))),
            None => Err(super::not_of_type(v, self.0.data_type())),
        }
    }

    /// [`TypedType::wrap`](super::TypedType::wrap), as a bare `Value`: an
    /// embedded payload is never borrowed (only [`read`](Self::read)'s
    /// copy), so there is nothing for a [`Typed`](super::Typed) to hold.
    pub fn wrap<R: ReprValue>(
        &'static self,
        ruby: &crate::rb::Ruby,
        birth: Birth<T, R, N>,
    ) -> Result<Value, Error> {
        let Birth {
            klass, data, roots, ..
        } = birth;
        let shareable = self.0.is_frozen_shareable();
        for &r in &roots {
            super::shareable_or_refuse(shareable, r.as_value())?;
        }
        let made = crate::raw::embedded_make(
            &self.0,
            ruby.sys(),
            klass.proof(),
            data,
            roots.map(|v| v.as_value().as_sys()),
        )?;
        Ok(Value::from_sys(made))
    }
}
