//! What the layer's lints (`lints/nupur_lints`) must report in the
//! binding layer, the cases only code that names `nupur_sys` can write - the
//! extension cannot, since it does not depend on it. A call of rb-sys's own
//! C cannot be written here at all (`nupur_sys` re-exports no function): its
//! cases are `nupur_sys`'s probe's. Compiled only under
//! `--cfg nupur_lint_probe`, by `rake dylint`, which fails unless the lints
//! report exactly the lines that end in `//~`, each by the lints named
//! after it.
#![allow(dead_code, clippy::all)]

/// `nupur_sys`'s value type on the heap (`ruby_value_on_heap`): it holds a
/// `VALUE` and implements no trait of the layer's, so the lint names it.
struct SysKept {
    values: Vec<nupur_sys::value::Value>, //~ ruby_value_on_heap
}

/// The GVL's token made outside the entries Ruby calls
/// (`gvl_token_outside_entry`): `run_init` outside an `Init_` function, and
/// `nupur_sys`'s outside nupur's.
#[allow(unsafe_code)]
#[rustfmt::skip] // keeps each marker on the line reported
mod entry {
    fn init(check: fn(&crate::rb::Ruby) -> Result<(), crate::rb::Error>) {
        unsafe { crate::rb::method::run_init(check, check) } //~ gvl_token_outside_entry
    }

    fn sys_init() {
        unsafe { nupur_sys::entry::run_init(|_| Ok(())) } //~ ffi_without_gvl_proof gvl_token_outside_entry
    }
}

/// A handle that holds its object forgotten (`forgotten_handle`).
#[rustfmt::skip] // keeps each marker on the line reported
mod handles {
    struct P;
    impl crate::typed::Payload for P {
        type Access = crate::typed::Shared;
    }
    static T: crate::typed::TypedType<P> = crate::typed::TypedType::base(c"lint_probe");

    fn forgotten(v: crate::rb::Value) -> Result<(), crate::rb::Error> {
        let handle = T.check(v)?;
        core::mem::forget(handle); //~ forgotten_handle
        Ok(())
    }

    fn manually(v: crate::rb::Value) -> Result<(), crate::rb::Error> {
        let _kept = core::mem::ManuallyDrop::new(T.check(v)?); //~ forgotten_handle
        Ok(())
    }
}

/// A C integer at the Ruby boundary outside `nupur_sys::int`
/// (`c_integer_outside_int`): an integer `as` cast - which the lint sees
/// even where `c_long` is `i64` itself - and `c_long` named; a `TryFrom`
/// passes.
#[rustfmt::skip] // keeps each marker on the line reported
mod c_integer {
    fn cast(n: usize) -> i64 {
        n as i64 //~ c_integer_outside_int
    }

    fn named(n: i64) -> Option<core::ffi::c_long> { //~ c_integer_outside_int
        n.try_into().ok()
    }

    fn converted(n: usize) -> Option<i64> {
        i64::try_from(n).ok()
    }
}

/// What `raw` holds (`unraising_call_in_raw`), in a stand-in for it: a read
/// that raises nothing, outside `call` or as all a `call` protects, is
/// reported.
#[allow(unsafe_code)]
#[rustfmt::skip] // keeps each marker on the line reported
mod raw {
    fn call<T>(_: &nupur_sys::value::Ruby, f: impl FnOnce() -> T) -> T {
        f()
    }

    /* The protected form, whose closure is lent the token: never run here,
     * only checked. */
    fn call_protected<T>(
        _: &nupur_sys::value::Ruby,
        _: impl FnOnce(&nupur_sys::protect::Protected) -> T,
    ) -> Option<T> {
        None
    }

    fn a_read_in_raw(ruby: &crate::rb::Ruby) -> bool {
        nupur_sys::non_raising::rb_block_given_p(ruby.sys()) != 0 //~ unraising_call_in_raw
    }

    fn protecting_nothing(ruby: &crate::rb::Ruby) -> bool {
        call(ruby.sys(), || nupur_sys::non_raising::rb_block_given_p(ruby.sys()) != 0) //~ unraising_call_in_raw
    }

    /* A call of a raising wrapper is what a protected call is for: passes. */
    fn protecting_a_raise(ruby: &crate::rb::Ruby) {
        let _ = call_protected(ruby.sys(), nupur_sys::raising::rb_hash_new);
    }

    /* What a raise would longjmp over undropped. */
    fn owning_across_a_raise(ruby: &crate::rb::Ruby) {
        let _ = call_protected(ruby.sys(), |inside| {
            let name = String::from("x"); //~ drop_in_protected_call
            nupur_sys::raising::rb_hash_new(inside);
            name.len()
        });
    }

    /* Reading what the caller owns: passes. */
    fn reading_across_a_raise(ruby: &crate::rb::Ruby, name: &String) {
        let _ = call_protected(ruby.sys(), |inside| {
            nupur_sys::raising::rb_hash_new(inside);
            name.len()
        });
    }
}

/// Stands in for the layer's Ruby-free module, `utf8_copy`:
/// `ruby_in_ruby_free_module` treats `lint_probe::ruby_free` as one.
#[rustfmt::skip] // keeps each marker on the line reported
mod ruby_free {
    pub fn names_the_ruby_layer() -> crate::rb::Error { //~ ruby_in_ruby_free_module
        crate::rb::error::type_error("x") //~ ruby_in_ruby_free_module
    }

    pub fn names_only_std(b: &[u8]) -> bool {
        core::str::from_utf8(b).is_ok()
    }
}

/// The raw wrappers that run the caller's Ruby, at their own level
/// (`runs_callers_ruby`): written here because the extension cannot name
/// them, and the layer's functions over them `expect` the lint.
#[rustfmt::skip] // keeps each marker on the line reported
fn callers_ruby(
    ruby: &crate::rb::Ruby,
    v: crate::rb::Value,
    id: crate::rb::Id,
    f: crate::rb::method::Func,
) -> Result<(), crate::rb::Error> {
    crate::raw::call_method(ruby, v, c"to_s", &[])?; //~ runs_callers_ruby
    crate::raw::thread_check_ints(ruby)?; //~ runs_callers_ruby
    crate::raw::call_id(v, id, &[])?; //~ runs_callers_ruby
    crate::raw::call_public(v, id, &[])?; //~ runs_callers_ruby
    crate::raw::respond_to(v, id)?; //~ runs_callers_ruby
    crate::raw::const_get(ruby, ruby.class_object(), c"X")?; //~ runs_callers_ruby
    crate::raw::const_get_id(ruby.class_object(), id)?; //~ runs_callers_ruby
    crate::raw::exception_new(ruby, ruby.exception_runtime_error(), b"x")?; //~ runs_callers_ruby
    crate::raw::frozen_error_new(ruby, b"x", v)?; //~ runs_callers_ruby
    crate::raw::yield_value(ruby, v)?; //~ runs_callers_ruby
    crate::raw::yield_values(ruby, [v, v])?; //~ runs_callers_ruby
    crate::raw::enc_find(ruby, c"UTF-8")?; //~ runs_callers_ruby
    crate::raw::to_encoding(ruby, v)?; //~ runs_callers_ruby
    crate::encoding::Encoding::find(ruby, b"UTF-8")?; //~ runs_callers_ruby
    crate::encoding::to_encoding(ruby, v)?; //~ runs_callers_ruby
    crate::raw::define_module(ruby, c"X")?; //~ runs_callers_ruby
    crate::raw::define_class_under(ruby.class_object(), c"X", ruby.class_object())?; //~ runs_callers_ruby
    crate::raw::define_data_class_under(ruby.class_object(), c"X", None)?; //~ runs_callers_ruby
    crate::raw::define_module_under(ruby.class_object(), c"X")?; //~ runs_callers_ruby
    crate::raw::define_method(ruby.class_object(), c"x", f, crate::rb::class::Visibility::Public)?; //~ runs_callers_ruby
    crate::raw::define_singleton_method(v, c"x", f)?; //~ runs_callers_ruby
    crate::raw::const_set(ruby, ruby.class_object(), c"X", v)?; //~ runs_callers_ruby
    Ok(())
}

/// A guard held across a call that runs the caller's Ruby: bound by a `let`
/// and not dropped, a temporary of the same statement, one in a `match`
/// scrutinee; and what is not one (`drop`ped, a copy taken out, a closure).
#[rustfmt::skip] // keeps each marker on the line reported
fn guard_held(
    v: crate::rb::Value,
    id: crate::rb::Id,
    cell: &core::cell::RefCell<u32>,
) -> Result<(), crate::rb::Error> {
    let held = cell.borrow();
    crate::raw::call_id(v, id, &[])?; //~ runs_callers_ruby guard_across_ruby
    drop(held);
    crate::raw::call_id(v, id, &[])?; //~ runs_callers_ruby
    let n = *cell.borrow();
    crate::raw::call_id(v, id, &[])?; //~ runs_callers_ruby
    let _ = n;
    let _ = (cell.borrow().clone(), crate::raw::call_id(v, id, &[])?); //~ runs_callers_ruby guard_across_ruby
    match cell.borrow().clone() {
        _ => { crate::raw::call_id(v, id, &[])?; } //~ runs_callers_ruby guard_across_ruby
    }
    let _ignored = cell.borrow_mut();
    let later = || crate::raw::call_id(v, id, &[]); //~ runs_callers_ruby
    let _ = later;
    Ok(())
}
