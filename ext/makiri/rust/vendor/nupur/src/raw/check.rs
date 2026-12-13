//! What a refused C call is answered with ([`refusal`]), and Ruby's own check of a
//! pending interrupt.

#![forbid(unsafe_code)]

use super::*;

/// The `Err` for a wrapper of `nupur_sys` that refused `v`, and why: a frozen
/// object's `FrozenError` (worded here, not by the C's `inspect`), a key that
/// is not one Ruby hashes in C, a hidden object, which no caller of the layer
/// holds.
#[cold]
pub(crate) fn refusal(v: Value, why: nupur_sys::state::Refused) -> Error {
    use nupur_sys::state::Refused;
    match why {
        Refused::Frozen => Error::frozen(v),
        Refused::NotPlainKey => crate::rb::value::not_plain_key(),
        Refused::NotShareable => crate::rb::object::not_shareable(),
        Refused::NoClass => {
            crate::rb::error::internal_error("a hidden object reached a call that needs its class")
        }
        Refused::AlreadyDefined => crate::rb::error::type_error(
            "a class of wrapped objects is made by the extension, not taken over: the name is already defined",
        ),
    }
}

/// `rb_thread_check_ints`: raises a pending interrupt (`Interrupt`,
/// `Thread#raise`'s exception, a `Timeout`), or ends the thread. It also
/// runs what is due on this thread: a `trap` handler, a finalizer, another
/// thread's turn - the caller's Ruby.
#[cfg_attr(
    dylint_lib = "nupur_lints",
    expect(
        runs_callers_ruby,
        reason = "rb_thread_check_ints runs what is due on the thread; each caller allows it"
    )
)]
#[inline]
pub(crate) fn thread_check_ints(ruby: &Ruby) -> Result<(), Error> {
    let gvl = ruby.sys();
    #[allow(
        clippy::redundant_closure,
        reason = "the lint reads calls, not function values"
    )]
    call(gvl, |inside| {
        nupur_sys::raising::rb_thread_check_ints(inside)
    })
}
