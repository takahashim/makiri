//! Running the caller's Ruby: a method called by name or by id, the
//! question of whether an object responds to one, a block yielded to, and
//! the Enumerator made for a method called without its block. What each
//! runs can raise, `throw` or `break`, which comes back as `Err`; the
//! lints name the callers of these (`runs_callers_ruby`), and each allows
//! its own with the reason it may run Ruby there.

use super::*;

/// `recv.name(*args)` (`rb_funcallv`): the caller's Ruby, which is why each
/// call of it is allowed where it is made (`rake dylint`'s
/// `runs_callers_ruby`), with the reason it may run there.
#[cfg_attr(
    dylint_lib = "nupur_lints",
    expect(
        runs_callers_ruby,
        reason = "rb_funcallv: the wrapper `Module::call_method` is, and its callers allow it"
    )
)]
pub(crate) fn call_method(
    ruby: &Ruby,
    recv: Value,
    name: &core::ffi::CStr,
    args: &[Value],
) -> Result<Value, Error> {
    let id = intern_cstr(ruby, name)?;
    call_id(recv, id, args)
}

/// [`call_method`] with the name already interned.
#[cfg_attr(
    dylint_lib = "nupur_lints",
    expect(
        runs_callers_ruby,
        reason = "rb_funcallv: the wrapper `rb::call::call_method_id` is, and its callers allow it"
    )
)]
pub(crate) fn call_id(recv: Value, id: crate::rb::Id, args: &[Value]) -> Result<Value, Error> {
    let recv_handle = recv;
    let gvl_of = recv.as_sys();
    let gvl = gvl_of.ruby();
    let id = id.as_raw();
    let args = c_args(args, "too many arguments")?;
    let recv = recv.as_sys();
    let v = call_allocating(gvl, |inside| {
        nupur_sys::raising::rb_funcallv(inside, recv, id, args)
    })?
    .map_err(|why| refusal(recv_handle, why))?;
    Ok(Value::from_sys(v))
}

/// `recv.public_send(id, *args)` (`rb_funcallv_public`): only a public
/// method, a private or protected one being `NoMethodError`. The caller's
/// Ruby, as [`call_method`] is.
#[cfg_attr(
    dylint_lib = "nupur_lints",
    expect(
        runs_callers_ruby,
        reason = "rb_funcallv_public: the wrapper `rb::call::public_method` is, and its callers allow it"
    )
)]
pub(crate) fn call_public(recv: Value, id: crate::rb::Id, args: &[Value]) -> Result<Value, Error> {
    let recv_handle = recv;
    let gvl_of = recv.as_sys();
    let gvl = gvl_of.ruby();
    let args = c_args(args, "too many arguments")?;
    let (recv, id) = (recv.as_sys(), id.as_raw());
    let v = call_allocating(gvl, |inside| {
        nupur_sys::raising::rb_funcallv_public(inside, recv, id, args)
    })?
    .map_err(|why| refusal(recv_handle, why))?;
    Ok(Value::from_sys(v))
}

/// Whether `recv` has a public method `id` (`rb_respond_to`): Ruby's own
/// `respond_to?`, which a class may redefine - the caller's Ruby.
#[cfg_attr(
    dylint_lib = "nupur_lints",
    expect(
        runs_callers_ruby,
        reason = "rb_respond_to: the wrapper `rb::call::responds_to` is, and its callers allow it"
    )
)]
pub(crate) fn respond_to(recv: Value, id: crate::rb::Id) -> Result<bool, Error> {
    let gvl_of = recv.as_sys();
    let gvl = gvl_of.ruby();
    let (recv, id) = (recv.as_sys(), id.as_raw());
    call(gvl, |inside| {
        nupur_sys::raising::rb_respond_to(inside, recv, id)
    })
}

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
pub(crate) fn yield_value(ruby: &Ruby, v: Value) -> Result<Value, Error> {
    let gvl = ruby.sys();
    let v = v.as_sys();
    let out = call(gvl, |inside| nupur_sys::raising::rb_yield(inside, v))?;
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
pub(crate) fn yield_values<const N: usize>(ruby: &Ruby, vals: [Value; N]) -> Result<Value, Error> {
    let gvl = ruby.sys();
    /* `N` is a constant, so the length check folds away. */
    /* The array is this frame's own, taken by value, so it is on the stack,
     * where the GC's scan sees the values, until `rb_yield_values2` returns:
     * wherever the caller kept them, the C call never reads them from a heap
     * buffer. */
    let argv = c_args(&vals, "too many values to yield")?;
    let out = call(gvl, |inside| {
        nupur_sys::raising::rb_yield_values2(inside, argv)
    })?;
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

/// `rb_enumeratorize_with_size` with no arguments and no size: raises
/// `NoMemoryError`.
#[inline]
pub(crate) fn enumeratorize(obj: Value, meth: Symbol) -> Result<Value, Error> {
    let gvl_of = obj.as_sys();
    let gvl = gvl_of.ruby();
    let (o, m) = (obj.as_sys(), meth.proof());
    let v = call_allocating(gvl, |inside| {
        nupur_sys::raising::rb_enumeratorize_with_size(inside, o, m)
    })?
    .map_err(|why| refusal(obj, why))?;
    Ok(Value::from_sys(v))
}
