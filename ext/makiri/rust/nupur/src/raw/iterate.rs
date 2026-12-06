//! Calling a block and walking a Hash.

use super::*;

/// `rb_yield`: runs the caller's block - Ruby code, which can raise, `break`,
/// `throw` or `return`. Every one of those comes back as `Err` (the
/// non-exception exits as the jump `rb_protect` caught), and is raised again
/// at the method's return, so it reaches the block's caller as it left.
#[cfg_attr(
    dylint_lib = "nupur_lints",
    expect(
        runs_callers_ruby,
        reason = "rb_yield: the wrapper `rb::method::yield_value` is, and its callers allow it"
    )
)]
pub(crate) fn yield_value(_: &Ruby, v: Value) -> Result<Value, Error> {
    let v = v.as_sys();
    let out = call(|inside| unsafe { nupur_sys::raising::rb_yield(inside, v) })?;
    Ok(Value::from_sys(out))
}

/// `rb_yield_values2`: [`yield_value`] with `vals` as the block's separate
/// arguments - what `yield a, b, c` passes, where one Array would be a single
/// argument the block destructures (and a lambda would refuse). Every value
/// is positional: a trailing Hash is never keywords. The block's exits come
/// back as `Err`, as [`yield_value`]'s.
#[cfg_attr(
    dylint_lib = "nupur_lints",
    expect(
        runs_callers_ruby,
        reason = "rb_yield_values2: the wrapper `rb::method::yield_values` is, and its callers allow it"
    )
)]
pub(crate) fn yield_values<const N: usize>(_: &Ruby, vals: [Value; N]) -> Result<Value, Error> {
    /* `N` is a constant, so this folds away; the check stays for the rule
     * that a C integer is made only through a checked conversion. */
    let argc = c_len(N, "too many values to yield")?;
    /* `Value` is transparent over `VALUE`, so the array is the C array. It is
     * this frame's own, taken by value, so it is on the stack, where the GC's
     * scan sees the values, until `rb_yield_values2` returns: wherever the
     * caller kept them, the C call never reads them from a heap buffer. */
    let argv = vals.as_ptr().cast::<nupur_sys::value::Value>();
    let out = call(|inside| unsafe { nupur_sys::raising::rb_yield_values2(inside, argc, argv) })?;
    Ok(Value::from_sys(out))
}

/// [`yield_value`], and what the block's exit or exception came back as
/// DROPPED (`rb::method::yield_dropping_error_for_test`).
#[doc(hidden)]
#[cfg_attr(
    dylint_lib = "nupur_lints",
    expect(
        runs_callers_ruby,
        reason = "the test hook's block, which is the point of it"
    )
)]
#[cfg_attr(
    dylint_lib = "nupur_lints",
    allow(
        discarded_ruby_error,
        reason = "dropping the block's exit is what the test hook is for"
    )
)]
pub(crate) fn yield_dropping_error_for_test(ruby: &Ruby) {
    let _ = yield_value(ruby, ruby.qnil());
}

/// `rb_hash_foreach` over `h`, `visit` answering after each pair whether to
/// go on. Raises `RuntimeError` when the Hash is changed in a way the walk
/// cannot survive (a key added or the table rehashed).
///
/// `visit` is Rust called from C, inside `rb_hash_foreach`'s frames, so a
/// panic in it must not unwind into them: it is latched here - the walk
/// stops - and resumed once the C frames are gone. It never raises either:
/// it answers `false` and the caller keeps its own error.
pub(crate) fn hash_foreach(
    h: RHash,
    visit: &mut dyn FnMut(Value, Value) -> bool,
) -> Result<(), Error> {
    struct Walk<'a> {
        visit: &'a mut dyn FnMut(Value, Value) -> bool,
        latch: crate::caught::PanicLatch,
    }
    unsafe extern "C" fn each(
        k: nupur_sys::value::Value,
        v: nupur_sys::value::Value,
        arg: *mut c_void,
    ) -> c_int {
        const CONTINUE: c_int = nupur_sys::st_retval::ST_CONTINUE as c_int;
        const STOP: c_int = nupur_sys::st_retval::ST_STOP as c_int;
        crate::no_unwind::must_not_unwind::<crate::no_unwind::HashEach, _>(|| {
            // SAFETY: `arg` is the `Walk` `hash_foreach` passed, live for the
            // walk; `k` and `v` are the Hash's, live while it is walked.
            let walk = unsafe { &mut *(arg as *mut Walk<'_>) };
            let (k, v) = (Value::from_sys(k), Value::from_sys(v));
            let visit = &mut walk.visit;
            if walk.latch.guard(false, || visit(k, v)) {
                CONTINUE
            } else {
                STOP
            }
        })
    }
    let mut walk = Walk {
        visit,
        latch: crate::caught::PanicLatch::new(),
    };
    let (h, arg) = (h.as_sys(), (&mut walk as *mut Walk<'_>).cast::<c_void>());
    let walked = call(|inside| unsafe {
        nupur_sys::raising::rb_hash_foreach(inside, h, each, arg);
    });
    /* Out of the C frames: safe to unwind from here. */
    walk.latch.resume();
    walked.map(|_| ())
}
