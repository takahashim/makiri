//! [`TypedType::wrap_hidden`]: an object kept hidden from Ruby code while
//! its data is completed, and shown only once it is whole.

#![forbid(unsafe_code)]

use super::{Birth, External, Payload, Typed, TypedType};
use crate::rb::{Error, ReprValue, Value};

impl<T: Payload, const N: usize, const M: usize> TypedType<T, N, M> {
    /// [`wrap`](Self::wrap) an object whose data is not complete when it is
    /// made - one whose content arrives after it - and keep it HIDDEN
    /// (`rb_obj_hide`: no class, so `ObjectSpace` does not list it and no
    /// Ruby code can find it) while `fill` completes the data; then show it
    /// with its class and return it. `fill` is lent the object's
    /// [`External`] beside its data, to report what it fills in.
    ///
    /// The object is never handed out before that: a hidden object has no
    /// class, and Ruby code given one would crash on it. `fill` sees only
    /// the data, and may run anything (a GVL-released parse included),
    /// since nothing can reach the object. An `Err` from `fill`, or a
    /// failure to show the object, leaves it hidden for the GC to free, and
    /// is returned.
    ///
    /// It is not hidden from birth. `ivars`, its hidden ivars (names without
    /// `@`), are written first, while it still has its class - generic ivar
    /// storage may read an object's class - and then it is hidden. What
    /// keeps Ruby code from finding it in between is that none runs there:
    /// the ivar writes may allocate, and so collect, but a collection runs
    /// no Ruby code.
    ///
    /// Nothing but this call refers to the object until it is shown:
    /// `nupur_sys`'s `Fresh` and `HiddenObj` hold it, and hand out its
    /// value only once it is shown.
    pub fn wrap_hidden<R: ReprValue>(
        &'static self,
        ruby: &crate::rb::Ruby,
        birth: Birth<T, R, N, M>,
        ivars: &[(crate::rb::OwnedId, Value)],
        fill: impl FnOnce(&T, External<'_>) -> Result<(), Error>,
    ) -> Result<Typed<T, N, M>, Error> {
        let shareable = self.0.is_frozen_shareable();
        for &(_, v) in ivars {
            super::shareable_or_refuse(shareable, v)?;
        }
        let made = self.make(ruby, birth)?;
        let gvl = ruby.sys();
        let written = ivars
            .iter()
            .try_for_each(|&(id, v)| crate::raw::fresh_ivar_set(&made, gvl, id, v));
        let hidden = made.hide();
        written?;
        fill(hidden.data(), External(hidden.external()))?;
        Ok(Typed(crate::raw::reveal_obj(hidden, gvl)?))
    }
}
