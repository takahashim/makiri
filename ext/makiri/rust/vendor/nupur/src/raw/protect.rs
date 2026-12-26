//! How a raise becomes an `Err`, and how one is raised again, in Nupur's
//! types: the protection every wrapper of [`super`] runs its C call under
//! ([`call`]), the exit a protected call left pending, and `$!`. The calls
//! that leave on purpose are `nupur_sys`'s, at an entry's last act
//! (`nupur_sys::entry`).
//!
//! The protection itself is `nupur_sys::protect`'s - the `rb_protect` thunk,
//! the pending exit, `$!` - and each function here is its safe face: it holds
//! the proof of the GVL its caller has, and makes the raw exception a
//! `nupur_sys` call came back with an [`Error`].
//!
//! The rest of `raw` is the wrappers, every one a C call made inside
//! [`call`]; `rake dylint` holds it to that (`unraising_call_in_raw`).

#![allow(unsafe_code)]

use crate::rb::{Error, Value};
use nupur_sys::protect::{Caught, Protected};

use nupur_sys::protect::injected_raise;
#[cfg(feature = "alloc-inject")]
pub(crate) use nupur_sys::protect::set_raise_injector;

/// The exit pending, as the `Err` that resumes it, or `None`.
#[inline]
pub(crate) fn pending_exit() -> Option<Error> {
    nupur_sys::protect::pending_exit().map(Error::jump)
}

/// Run `f` - one C call, and the `Copy` values it reads - under
/// `nupur_sys::protect::call`; a raise comes back as `Err`, and `$!` is
/// cleared (an error the caller handles rather than raises is run under
/// [`keeping_errinfo`]). `F: Copy` and `T: Plain` are that call's: the
/// thunk's frame owns nothing a skipped destructor would leak. `f` is lent
/// the `&Protected` that `nupur_sys::raising`'s wrappers take.
///
/// That call's contract - `f`'s body makes nothing with a destructor that a
/// raise would skip - is `rake dylint`'s to hold: `drop_in_protected_call`
/// reports a closure passed here, or to the wrappers below, that makes one.
#[inline]
#[cfg_attr(
    dylint_lib = "nupur_lints",
    allow(
        drop_in_protected_call,
        reason = "forwards its caller's `f`, which the lint checks where it is written"
    )
)]
pub(super) fn call<T: nupur_sys::protect::Plain, F: FnOnce(&Protected) -> T + Copy>(
    gvl: &nupur_sys::value::Ruby,
    f: F,
) -> Result<T, Error> {
    // SAFETY: `f` makes nothing with a destructor (the lint, above).
    match unsafe { nupur_sys::protect::call(gvl, f) } {
        Ok(out) => Ok(out),
        Err(caught) => Err(error_of(caught)),
    }
}

/// [`call`], with `state` lent to `f` as well (`nupur_sys::protect::call_with`):
/// what this frame owns and the call changes, which the thunk's frame
/// holds only a borrow of.
#[inline]
#[cfg_attr(
    dylint_lib = "nupur_lints",
    allow(
        drop_in_protected_call,
        reason = "forwards its caller's `f`, which the lint checks where it is written"
    )
)]
pub(super) fn call_with<
    S: ?Sized,
    T: nupur_sys::protect::Plain,
    F: FnOnce(&Protected, &mut S) -> T + Copy,
>(
    gvl: &nupur_sys::value::Ruby,
    state: &mut S,
    f: F,
) -> Result<T, Error> {
    // SAFETY: as `call`'s.
    unsafe { nupur_sys::protect::call_with(gvl, state, f) }.map_err(error_of)
}

/// [`call`] for a C call that allocates, and so can raise `NoMemoryError`:
/// an OOM sweep's raise hook may make it raise before the C call
/// (`injected_raise`), so the path that handles that `Err` is run. A call
/// that cannot raise for want of memory is [`call`]'s.
#[inline]
#[cfg_attr(
    dylint_lib = "nupur_lints",
    expect(
        unraising_call_in_raw,
        reason = "the C call is `f`'s, which the lint checks where `call_allocating` is called"
    )
)]
pub(super) fn call_allocating<T: nupur_sys::protect::Plain, F: FnOnce(&Protected) -> T + Copy>(
    gvl: &nupur_sys::value::Ruby,
    f: F,
) -> Result<T, Error> {
    call(gvl, move |inside| {
        injected_raise(inside);
        f(inside)
    })
}

/// [`call_allocating`], with `state` lent to `f` as well ([`call_with`]).
#[inline]
#[cfg_attr(
    dylint_lib = "nupur_lints",
    expect(
        unraising_call_in_raw,
        reason = "the C call is `f`'s, which the lint checks where `call_allocating_with` is called"
    )
)]
pub(super) fn call_allocating_with<
    S: ?Sized,
    T: nupur_sys::protect::Plain,
    F: FnOnce(&Protected, &mut S) -> T + Copy,
>(
    gvl: &nupur_sys::value::Ruby,
    state: &mut S,
    f: F,
) -> Result<T, Error> {
    call_with(gvl, state, move |inside, state| {
        injected_raise(inside);
        f(inside, state)
    })
}

/// The `Err` a protected call's [`Caught`] stands for.
#[inline]
pub(super) fn error_of(caught: Caught) -> Error {
    match caught {
        Caught::Exception(exc) => Error::exception(Value::from_sys(exc)),
        Caught::Jump(state) => Error::jump(state),
        Caught::NotRun => crate::rb::error::internal_error("a protected call did not run"),
    }
}

/// Run `f`, protected calls whose error the caller handles rather than
/// raises, with `$!` put back as it was after
/// (`nupur_sys::protect::keeping_errinfo`).
#[inline]
pub(crate) fn keeping_errinfo<T>(gvl: &nupur_sys::value::Ruby, f: impl FnOnce() -> T) -> T {
    nupur_sys::protect::keeping_errinfo(gvl, f)
}
