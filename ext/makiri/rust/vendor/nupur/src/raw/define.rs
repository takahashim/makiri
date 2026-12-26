//! Class, module and method definitions, and the constants they hang from, at `Init_`.

#![forbid(unsafe_code)]

use super::*;

/// A name `rb_define_*` takes: those intern it with `rb_intern`, as
/// US-ASCII, so a name past ASCII would define a method or constant no Ruby
/// source can name. Refused here, with the reason.
fn ascii_name(name: &core::ffi::CStr) -> Result<nupur_sys::c_args::AsciiName<'_>, Error> {
    nupur_sys::c_args::AsciiName::new(name).ok_or_else(|| {
        crate::rb::error::arg_error("a name to define is ASCII: Ruby's C interns it as US-ASCII")
    })
}

/// `rb_define_class_under`, its superclass `sup`: raises `TypeError` when
/// `name` is bound to something else, to a class with another
/// superclass, or when `sup` was never initialised, and `NoMemoryError`. A name past ASCII and a frozen `outer`
/// are refused before the call.
#[cfg_attr(
    dylint_lib = "nupur_lints",
    expect(
        runs_callers_ruby,
        reason = "a definition runs the hooks already defined (inherited, method_added, const_added): the caller's Ruby, allowed in Init_; each caller says so"
    )
)]
pub(crate) fn define_class_under(
    outer: impl crate::rb::class::Module,
    name: &core::ffi::CStr,
    sup: RClass,
) -> Result<RClass, Error> {
    let gvl_of = outer.as_sys();
    let gvl = gvl_of.ruby();
    let at = outer.as_value();
    let (outer, name, sup) = (outer.namespace(), ascii_name(name)?, sup.proof());
    let v = call_allocating(gvl, |inside| {
        nupur_sys::raising::rb_define_class_under(inside, outer, name, sup)
    })?
    .map_err(|why| refusal(at, why))?;
    Ok(RClass::from_proof(v))
}

/// A class for wrapped objects (`nupur_sys::typed::DataCls::define`):
/// `rb_define_class_under` deriving from `superclass` or `Object`, then
/// its allocator undefined. Raises as [`define_class_under`].
#[cfg_attr(
    dylint_lib = "nupur_lints",
    expect(
        runs_callers_ruby,
        reason = "a definition runs the hooks already defined (inherited, method_added, const_added): the caller's Ruby, allowed in Init_; each caller says so"
    )
)]
pub(crate) fn define_data_class_under(
    outer: impl crate::rb::class::Module,
    name: &core::ffi::CStr,
    superclass: Option<nupur_sys::typed::DataCls>,
) -> Result<nupur_sys::typed::DataCls, Error> {
    let gvl_of = outer.as_sys();
    let gvl = gvl_of.ruby();
    let at = outer.as_value();
    let (outer, name) = (outer.namespace(), ascii_name(name)?);
    call_allocating(gvl, |inside| {
        nupur_sys::typed::DataCls::define(inside, outer, name, superclass)
    })?
    .map_err(|why| refusal(at, why))
}

/// `rb_define_module_under`: raises `TypeError` when `name` is bound to
/// something that is not a module, and `NoMemoryError`; refuses as
/// [`define_class_under`].
#[cfg_attr(
    dylint_lib = "nupur_lints",
    expect(
        runs_callers_ruby,
        reason = "a definition runs the hooks already defined (inherited, method_added, const_added): the caller's Ruby, allowed in Init_; each caller says so"
    )
)]
pub(crate) fn define_module_under(
    outer: impl crate::rb::class::Module,
    name: &core::ffi::CStr,
) -> Result<RModule, Error> {
    let gvl_of = outer.as_sys();
    let gvl = gvl_of.ruby();
    let at = outer.as_value();
    let (outer, name) = (outer.namespace(), ascii_name(name)?);
    let v = call_allocating(gvl, |inside| {
        nupur_sys::raising::rb_define_module_under(inside, outer, name)
    })?
    .map_err(|why| refusal(at, why))?;
    Ok(RModule::from_proof(v))
}

/// `rb_define_module`: a top-level module; raises as `define_module_under`.
#[cfg_attr(
    dylint_lib = "nupur_lints",
    expect(
        runs_callers_ruby,
        reason = "a definition runs the hooks already defined (inherited, method_added, const_added): the caller's Ruby, allowed in Init_; each caller says so"
    )
)]
pub(crate) fn define_module(ruby: &Ruby, name: &core::ffi::CStr) -> Result<RModule, Error> {
    let gvl = ruby.sys();
    let name = ascii_name(name)?;
    let v = call_allocating(gvl, |inside| {
        nupur_sys::raising::rb_define_module(inside, name)
    })?
    .map_err(|why| refusal(ruby.class_object().as_value(), why))?;
    Ok(RModule::from_proof(v))
}

/// `rb_module_new`: an anonymous module. Raises `NoMemoryError`.
pub(crate) fn module_new(ruby: &Ruby) -> Result<RModule, Error> {
    let gvl = ruby.sys();
    let v = call_allocating(gvl, nupur_sys::raising::rb_module_new)?;
    Ok(RModule::from_proof(v))
}

/// `rb_include_module`: raises `ArgumentError` for a cyclic include, and
/// `NoMemoryError`; a frozen class is refused before the call.
pub(crate) fn include_module(
    klass: impl crate::rb::class::Module,
    module: RModule,
) -> Result<(), Error> {
    let gvl_of = klass.as_sys();
    let gvl = gvl_of.ruby();
    let at = klass.as_value();
    let (klass, module) = (klass.namespace(), module.proof());
    call_allocating(gvl, |inside| {
        nupur_sys::raising::rb_include_module(inside, klass, module)
    })?
    .map_err(|why| refusal(at, why))
}

/// `rb_define_method` / `_private_method` / `_module_function`: raise
/// `NoMemoryError`; a frozen target and a name past ASCII are refused before
/// the call. The target is a class or module by its type, as the C reads its
/// method table unchecked.
#[cfg_attr(
    dylint_lib = "nupur_lints",
    expect(
        runs_callers_ruby,
        reason = "a definition runs the hooks already defined (inherited, method_added, const_added): the caller's Ruby, allowed in Init_; each caller says so"
    )
)]
pub(crate) fn define_method(
    target: impl crate::rb::class::Module,
    name: &core::ffi::CStr,
    func: crate::rb::method::Func,
    visibility: crate::rb::class::Visibility,
) -> Result<(), Error> {
    let gvl_of = target.as_sys();
    let gvl = gvl_of.ruby();
    use crate::rb::class::Visibility;
    let at = target.as_value();
    let (target, name, func) = (target.namespace(), ascii_name(name)?, func.0);
    let made = match visibility {
        Visibility::Public => call_allocating(gvl, |inside| {
            nupur_sys::raising::rb_define_method(inside, target, name, func)
        }),
        Visibility::Private => call_allocating(gvl, |inside| {
            nupur_sys::raising::rb_define_private_method(inside, target, name, func)
        }),
        Visibility::ModuleFunction => call_allocating(gvl, |inside| {
            nupur_sys::raising::rb_define_module_function(inside, target, name, func)
        }),
    }?;
    made.map_err(|why| refusal(at, why))
}

/// `rb_define_singleton_method` on any object: raises `TypeError` for one
/// that can have no singleton class (an immediate), and `NoMemoryError`; a
/// frozen object and a name past ASCII are refused before the call.
#[cfg_attr(
    dylint_lib = "nupur_lints",
    expect(
        runs_callers_ruby,
        reason = "a definition runs the hooks already defined (inherited, method_added, const_added): the caller's Ruby, allowed in Init_; each caller says so"
    )
)]
pub(crate) fn define_singleton_method(
    obj: Value,
    name: &core::ffi::CStr,
    func: crate::rb::method::Func,
) -> Result<(), Error> {
    let gvl_of = obj.as_sys();
    let gvl = gvl_of.ruby();
    let at = obj;
    let (obj, name, func) = (obj.as_sys(), ascii_name(name)?, func.0);
    call_allocating(gvl, |inside| {
        nupur_sys::raising::rb_define_singleton_method(inside, obj, name, func)
    })?
    .map_err(|why| refusal(at, why))
}

/// `rb_const_set`: raises `NoMemoryError`. A frozen namespace is refused
/// before the call, whose `FrozenError` would be worded with its `#to_s`.
#[cfg_attr(
    dylint_lib = "nupur_lints",
    expect(
        runs_callers_ruby,
        reason = "a definition runs the hooks already defined (inherited, method_added, const_added): the caller's Ruby, allowed in Init_; each caller says so"
    )
)]
pub(crate) fn const_set(
    ruby: &Ruby,
    outer: impl crate::rb::class::Module,
    name: &core::ffi::CStr,
    v: Value,
) -> Result<(), Error> {
    let gvl = ruby.sys();
    let id = intern_cstr(ruby, name)?.as_raw();
    let at = outer.as_value();
    let (outer, v) = (outer.namespace(), v.as_sys());
    call_allocating(gvl, |inside| {
        nupur_sys::raising::rb_const_set(inside, outer, id, v)
    })?
    .map_err(|why| refusal(at, why))
}

/// The constant `name` of `outer` (`rb_const_get`): raises `NameError` for
/// none, and runs Ruby code - an autoload's `require`, a `const_missing` -
/// so it is named among those that run the caller's Ruby.
#[cfg_attr(
    dylint_lib = "nupur_lints",
    expect(
        runs_callers_ruby,
        reason = "rb_const_get: the wrapper `Module::const_get` is, and its callers allow it"
    )
)]
pub(crate) fn const_get(
    ruby: &Ruby,
    outer: impl crate::rb::class::Module,
    name: &core::ffi::CStr,
) -> Result<Value, Error> {
    let id = intern_cstr(ruby, name)?;
    const_get_id(outer, id)
}

/// [`const_get`] with the name already interned.
#[cfg_attr(
    dylint_lib = "nupur_lints",
    expect(
        runs_callers_ruby,
        reason = "rb_const_get: an autoload or const_missing is the caller's Ruby; each caller allows it"
    )
)]
pub(crate) fn const_get_id(
    outer: impl crate::rb::class::Module,
    id: crate::rb::Id,
) -> Result<Value, Error> {
    let gvl_of = outer.as_sys();
    let gvl = gvl_of.ruby();
    let (outer, id) = (outer.namespace(), id.as_raw());
    let v = call(gvl, |inside| {
        nupur_sys::raising::rb_const_get(inside, outer, id)
    })?;
    Ok(Value::from_sys(v))
}

/// Whether `outer` itself holds a constant `id` (`rb_const_defined_at`),
/// an autoload counting as one; nothing is loaded. Raises nothing in
/// practice; protected as every C call that is not classified.
pub(crate) fn const_defined_at(
    outer: impl crate::rb::class::Module,
    id: crate::rb::Id,
) -> Result<bool, Error> {
    let gvl_of = outer.as_sys();
    let gvl = gvl_of.ruby();
    let (outer, id) = (outer.namespace(), id.as_raw());
    let r = call(gvl, |inside| {
        nupur_sys::raising::rb_const_defined_at(inside, outer, id)
    })?;
    Ok(r != 0)
}

/// Whether `outer`'s constant `id` is an autoload not yet loaded
/// (`rb_autoload_p`, whose answer is the feature to require or `nil`);
/// nothing is loaded. Protected as every C call that is not classified.
pub(crate) fn autoload_pending(
    outer: impl crate::rb::class::Module,
    id: crate::rb::Id,
) -> Result<bool, Error> {
    let gvl_of = outer.as_sys();
    let gvl = gvl_of.ruby();
    let (outer, id) = (outer.namespace(), id.as_raw());
    let v = call(gvl, |inside| {
        nupur_sys::raising::rb_autoload_p(inside, outer, id)
    })?;
    Ok(!crate::rb::ReprValue::is_nil(Value::from_sys(v)))
}
