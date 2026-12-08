//! Exceptions: making one, the load check that a raise is told from a
//! `throw`, and a value's class name for a message.

use super::*;

/// An exception of `class` with the UTF-8 message `msg`: `rb_exc_new_str`,
/// which allocates and runs the class's `initialize`, and so raises.
///
/// That `initialize` is Ruby code, which a program may redefine - so this is
/// named among those that run the caller's Ruby (`runs_callers_ruby`), and
/// its callers allow it: making the exception a method raises, as
/// `rb_raise` makes every one.
#[inline]
pub(crate) fn exception_new(
    ruby: &Ruby,
    class: ExceptionClass,
    msg: &[u8],
) -> Result<Value, Error> {
    let s = utf8_str_new(ruby, msg)?.as_sys();
    let class = class.as_sys();
    let exc =
        call_allocating(|inside| unsafe { nupur_sys::raising::rb_exc_new_str(inside, class, s) })?;
    Ok(Value::from_sys(exc))
}

/// `FrozenError.new(msg, receiver: receiver)` (`rb_class_new_instance_kw`):
/// the exception `rb_frozen_error_raise` makes, `#receiver` set, without its
/// format string. Allocates, and runs `FrozenError#initialize`, as
/// [`exception_new`] runs its class's.
#[inline]
pub(crate) fn frozen_error_new(ruby: &Ruby, msg: &[u8], receiver: Value) -> Result<Value, Error> {
    let s = utf8_str_new(ruby, msg)?.as_value();
    let kw = hash_new(ruby)?.as_sys();
    let key = sym(ruby, "receiver")?.as_sys();
    /* The Hash made just now, unfrozen, and a Symbol key: nothing for
     * `hash_aset`'s checks to refuse. */
    let r = receiver.as_sys();
    call_allocating(|inside| unsafe { nupur_sys::raising::rb_hash_aset(inside, kw, key, r) })?;
    let argv = [s, Value::from_sys(kw)];
    let argv = argv.as_ptr().cast::<nupur_sys::value::Value>();
    let class = ruby.exception_frozen_error().as_sys();
    let exc = call_allocating(|inside| unsafe {
        nupur_sys::raising::rb_class_new_instance_kw(inside, 2, argv, class, 1)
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
    let outcome = call::<(), _>(|inside| unsafe { nupur_sys::raising::rb_exc_raise(inside, exc) });
    let recognised = matches!(
        &outcome,
        Err(e) if e.is_kind_of(ruby, crate::rb::Builtin::RuntimeError)
    );
    if !recognised {
        // SAFETY: the exit is this check's own raise, which nobody resumes:
        // the caller refuses to load.
        unsafe { reset_pending_exit() };
        forget_errinfo(ruby);
    }
    Ok(recognised)
}

/// The longest class name [`with_classname`] hands on; a longer one is cut.
const CLASSNAME_MAX: usize = 128;

/// `rb_obj_classname`: the name of `v`'s class, handed to `f` as bytes. Raises
/// `NoMemoryError`: an anonymous class's name (`#<Class:0x...>`) is a String
/// made on each call, referenced by nothing once the call returns - so `f`
/// is handed a copy, up to [`CLASSNAME_MAX`] bytes, and may do anything.
pub(crate) fn with_classname<R>(v: Value, f: impl FnOnce(&[u8]) -> R) -> Result<R, Error> {
    let v = v.as_sys();
    let p = call_allocating(|inside| unsafe { nupur_sys::raising::rb_obj_classname(inside, v) })?;
    if p.is_null() {
        return Ok(f(b"Object"));
    }
    /* Copied out at once, before `f` runs: the name may be a temporary
     * String nothing references, which a collection `f` set off could free.
     * A name past the buffer is cut - it is written into a message. */
    let mut buf = [0u8; CLASSNAME_MAX];
    // SAFETY: a NUL-terminated C string owned by the class or by that
    // temporary String, read and copied here with nothing run between.
    let name = unsafe { core::ffi::CStr::from_ptr(p) }.to_bytes();
    /* At a character boundary, so a cut name ends in a whole character. */
    let n = crate::msg::floor_char_boundary(name, CLASSNAME_MAX);
    if let (Some(d), Some(s)) = (buf.get_mut(..n), name.get(..n)) {
        d.copy_from_slice(s);
    }
    Ok(f(buf.get(..n).unwrap_or_default()))
}
