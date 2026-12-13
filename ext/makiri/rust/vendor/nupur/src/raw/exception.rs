//! Exceptions: making one, and the load check that a raise is told from a
//! `throw`.

use super::*;

/// An exception of `class` with the UTF-8 message `msg`: `rb_exc_new_str`,
/// which allocates and runs the class's `initialize`, and so raises.
///
/// That `initialize` is Ruby code, which a program may redefine - so this is
/// named among those that run the caller's Ruby (`runs_callers_ruby`), and
/// its callers allow it: making the exception a method raises, as
/// `rb_raise` makes every one.
#[cfg_attr(
    dylint_lib = "nupur_lints",
    expect(
        runs_callers_ruby,
        reason = "the exception's initialize is the caller's Ruby; each caller allows it"
    )
)]
#[inline]
pub(crate) fn exception_new(
    ruby: &Ruby,
    class: ExceptionClass,
    msg: &[u8],
) -> Result<Value, Error> {
    let gvl = ruby.sys();
    let s = utf8_str_new(ruby, msg)?.proof();
    let class = class.proof();
    let exc = call_allocating(gvl, |inside| {
        nupur_sys::raising::rb_exc_new_str(inside, class, s)
    })?;
    Ok(Value::from_sys(exc))
}

/// `FrozenError.new(msg, receiver: receiver)` (`rb_class_new_instance_kw`):
/// the exception `rb_frozen_error_raise` makes, `#receiver` set, without its
/// format string. Allocates, and runs `FrozenError#initialize`, as
/// [`exception_new`] runs its class's.
#[cfg_attr(
    dylint_lib = "nupur_lints",
    expect(
        runs_callers_ruby,
        reason = "FrozenError's initialize is the caller's Ruby; each caller allows it"
    )
)]
#[inline]
pub(crate) fn frozen_error_new(ruby: &Ruby, msg: &[u8], receiver: Value) -> Result<Value, Error> {
    let gvl = ruby.sys();
    let s = utf8_str_new(ruby, msg)?.as_value();
    let kwh = hash_new(ruby)?;
    let key = sym(ruby, "receiver")?.as_sys();
    /* The Hash made just now, unfrozen, and a Symbol key: nothing for
     * `hash_aset`'s checks to refuse. */
    let r = receiver.as_sys();
    call_allocating(gvl, |inside| {
        nupur_sys::raising::rb_hash_aset(inside, kwh.proof(), key, r)
    })?
    .map_err(|_| {
        /* Not `refusal`: this is the raise path, which must not unwind, and a
         * Hash made just now is neither frozen nor hidden. */
        crate::rb::error::internal_error("a Hash made just now was refused")
    })?;
    let (positional, keywords) = (s.as_sys(), kwh.proof());
    let class = ruby.exception_frozen_error().as_class().proof();
    let exc = call_allocating(gvl, |inside| {
        nupur_sys::raising::rb_class_new_instance_kw(inside, class, positional, keywords)
    })?;
    Ok(Value::from_sys(exc))
}

/// Does [`call`] still tell a raise from a `throw` or a `break`? It does by
/// `rb_protect`'s state, `TAG_RAISE`, a number Ruby does not document
/// (`protect`'s own doc), so the extension asks once as it loads: a raise is
/// made under `call` and must come back as an exception. `Ok(false)` is a Ruby
/// whose numbering this was not written for - the exit it left pending is
/// forgotten here, and the caller refuses to load.
#[cfg_attr(
    dylint_lib = "nupur_lints",
    expect(
        runs_callers_ruby,
        reason = "RuntimeError#initialize, once as the extension loads"
    )
)]
pub(crate) fn raise_is_recognised(ruby: &Ruby) -> Result<bool, Error> {
    let exc = exception_new(ruby, ruby.exception_runtime_error(), b"raise self-check")?.as_sys();
    Ok(nupur_sys::protect::raise_round_trips(ruby.sys(), exc))
}
