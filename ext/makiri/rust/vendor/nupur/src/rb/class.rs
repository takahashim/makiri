//! Defining classes, modules and methods - what an extension's `Init_` does.
//!
//! Each definition is a C call that can raise (a name already bound to
//! something else, a frozen target), so each goes through `raw`'s
//! protected wrappers and comes back as `Err`.

#![forbid(unsafe_code)]

use super::error::Error;
use super::method::Func;
use super::ruby::Ruby;
use super::value::{ExceptionClass, RClass, RModule, ReprValue, Value};
use crate::cname::CName;

/// What a class and a module both are: a namespace that holds constants,
/// methods and other classes.
///
/// Sealed: Ruby's C reads its receiver as a class or module unchecked (its
/// method table, its constant table), so only the layer's class and module
/// handles - each made from a value checked to be one - are `Module`s. An
/// extension's own type wrapping any value cannot be one:
///
/// ```compile_fail,E0277
/// use nupur::rb::{class::Module, ReprValue, Value};
/// #[derive(Clone, Copy)]
/// struct Fake(Value);
/// impl ReprValue for Fake {
///     fn as_value(self) -> Value {
///         self.0
///     }
/// }
/// impl Module for Fake {}
/// ```
pub trait Module: ReprValue + sealed::Sealed {
    /// `class name < superclass` under this module.
    #[cfg_attr(
        dylint_lib = "nupur_lints",
        expect(
            runs_callers_ruby,
            reason = "a definition runs the hooks already defined (inherited, method_added, const_added): the caller's Ruby, allowed in Init_; each caller says so"
        )
    )]
    fn define_class(self, name: &str, superclass: RClass) -> Result<RClass, Error> {
        crate::raw::define_class_under(self, &CName::of(name)?, superclass)
    }

    /// A class `name` under this module whose instances are the layer's
    /// wrapped objects ([`DataClass`]): its superclass is `superclass`, or
    /// `Object` for `None`, and its allocator is taken away, so `.new` makes
    /// none of a kind no payload backs.
    ///
    /// The class is made here, never taken over: a `name` this module
    /// already holds - a class Ruby code defined first, or an autoload, which
    /// `rb_define_class_under` would load and then reuse - is a `TypeError`.
    /// A class someone else made could have modules or a Marshal hook that
    /// [`DataClass`] promises its instances never have. What is left open:
    /// `rb_define_class_under` calls the superclass's `inherited` with the
    /// new class, so a hook defined before `Init_` (`Object.inherited`) runs
    /// and may add to it - load-time Ruby the program itself installed,
    /// which other tools that track subclasses rely on being called.
    #[cfg_attr(
        dylint_lib = "nupur_lints",
        expect(
            runs_callers_ruby,
            reason = "a definition runs the hooks already defined (inherited, method_added, const_added): the caller's Ruby, allowed in Init_; each caller says so"
        )
    )]
    fn define_data_class(
        self,
        ruby: &Ruby,
        name: &str,
        superclass: Option<DataClass>,
    ) -> Result<DataClass, Error> {
        let c = CName::of(name)?;
        let id = crate::rb::Id::intern(ruby, &c)?;
        if crate::raw::const_defined_at(self, id)? {
            return Err(crate::rb::error::type_error(format_args!(
                "{name} is already defined: a class of wrapped objects is made by the extension, not taken over"
            )));
        }
        let class = crate::raw::define_data_class_under(self, &c, superclass.map(|d| d.0))?;
        Ok(DataClass(class))
    }

    /// An exception class `name < superclass` under this module.
    #[cfg_attr(
        dylint_lib = "nupur_lints",
        expect(
            runs_callers_ruby,
            reason = "a definition runs the hooks already defined (inherited, method_added, const_added): the caller's Ruby, allowed in Init_; each caller says so"
        )
    )]
    fn define_error(self, name: &str, superclass: ExceptionClass) -> Result<ExceptionClass, Error> {
        let sup = superclass.as_class();
        let class = crate::raw::define_class_under(self, &CName::of(name)?, sup)?;
        /* A class under an exception class is one; checked all the same. */
        ExceptionClass::from_value(class.as_value()).ok_or_else(|| {
            crate::rb::error::internal_error("a class under an exception class is not one")
        })
    }

    /// `module name` under this module.
    #[cfg_attr(
        dylint_lib = "nupur_lints",
        expect(
            runs_callers_ruby,
            reason = "a definition runs the hooks already defined (inherited, method_added, const_added): the caller's Ruby, allowed in Init_; each caller says so"
        )
    )]
    fn define_module(self, name: &str) -> Result<RModule, Error> {
        crate::raw::define_module_under(self, &CName::of(name)?)
    }

    /// The constant `name` = `value`.
    #[cfg_attr(
        dylint_lib = "nupur_lints",
        expect(
            runs_callers_ruby,
            reason = "a definition runs the hooks already defined (inherited, method_added, const_added): the caller's Ruby, allowed in Init_; each caller says so"
        )
    )]
    fn const_set(self, ruby: &Ruby, name: &str, value: impl ReprValue) -> Result<(), Error> {
        crate::raw::const_set(ruby, self, &CName::of(name)?, value.as_value())
    }

    /// A public instance method.
    #[cfg_attr(
        dylint_lib = "nupur_lints",
        expect(
            runs_callers_ruby,
            reason = "a definition runs the hooks already defined (inherited, method_added, const_added): the caller's Ruby, allowed in Init_; each caller says so"
        )
    )]
    fn define_method(self, name: &str, func: Func) -> Result<(), Error> {
        crate::raw::define_method(self, &CName::of(name)?, func, Visibility::Public)
    }

    /// A private instance method.
    #[cfg_attr(
        dylint_lib = "nupur_lints",
        expect(
            runs_callers_ruby,
            reason = "a definition runs the hooks already defined (inherited, method_added, const_added): the caller's Ruby, allowed in Init_; each caller says so"
        )
    )]
    fn define_private_method(self, name: &str, func: Func) -> Result<(), Error> {
        crate::raw::define_method(self, &CName::of(name)?, func, Visibility::Private)
    }

    /// A module function: a private instance method and a singleton method.
    #[cfg_attr(
        dylint_lib = "nupur_lints",
        expect(
            runs_callers_ruby,
            reason = "a definition runs the hooks already defined (inherited, method_added, const_added): the caller's Ruby, allowed in Init_; each caller says so"
        )
    )]
    fn define_module_function(self, name: &str, func: Func) -> Result<(), Error> {
        crate::raw::define_method(self, &CName::of(name)?, func, Visibility::ModuleFunction)
    }

    /// The constant `name`, which the extension's own Ruby defines. Ruby
    /// code may run: an autoload's `require`, a `const_missing` for a name
    /// not there - so a call is allowed where it is made (`rake dylint`'s
    /// `runs_callers_ruby`), with the reason it may run there.
    #[cfg_attr(
        dylint_lib = "nupur_lints",
        expect(
            runs_callers_ruby,
            reason = "rb_const_get: this method is, and its callers allow it"
        )
    )]
    fn const_get(self, ruby: &Ruby, name: &str) -> Result<Value, Error> {
        crate::raw::const_get(ruby, self, &CName::of(name)?)
    }

    /// [`const_get`](Self::const_get) with the name already interned (an
    /// [`IdConst`](crate::rb::call::IdConst) read): no intern on each call.
    #[cfg_attr(
        dylint_lib = "nupur_lints",
        expect(
            runs_callers_ruby,
            reason = "rb_const_get: this method is, and its callers allow it"
        )
    )]
    fn const_get_id(self, id: crate::rb::Id) -> Result<Value, Error> {
        crate::raw::const_get_id(self, id)
    }

    /// Whether this module itself holds a constant `name` - an autoload
    /// counts, and nothing is loaded. For a library the caller may or may
    /// not have required (`JSON::State`).
    fn const_defined(self, ruby: &Ruby, name: &str) -> Result<bool, Error> {
        let id = crate::rb::Id::intern(ruby, &CName::of(name)?)?;
        crate::raw::const_defined_at(self, id)
    }

    /// Include `module`.
    fn include_module(self, module: RModule) -> Result<(), Error> {
        crate::raw::include_module(self, module)
    }
}

/// What every object can have: a singleton method.
pub trait Object: ReprValue {
    /// A method on this object alone - a class method, for a class.
    #[cfg_attr(
        dylint_lib = "nupur_lints",
        expect(
            runs_callers_ruby,
            reason = "a definition runs the hooks already defined (inherited, method_added, const_added): the caller's Ruby, allowed in Init_; each caller says so"
        )
    )]
    fn define_singleton_method(self, name: &str, func: Func) -> Result<(), Error> {
        crate::raw::define_singleton_method(self.as_value(), &CName::of(name)?, func)
    }
}

/// A class made by [`Module::define_data_class`]: one whose instances the
/// layer makes, wrapping a payload ([`crate::typed`] takes no other class).
///
/// Its ancestors are `Object` and such classes only, so no instance of it is
/// handed to a C method that assumes another layout - a T_DATA object made
/// with String's class would have `#length` read it as a String. There is no
/// way to make one from an arbitrary class: no `from_value`.
#[derive(Clone, Copy)]
#[repr(transparent)]
pub struct DataClass(nupur_sys::typed::DataCls);

impl ReprValue for DataClass {
    #[inline]
    fn as_value(self) -> Value {
        Value::from_sys(self.0.class().as_value())
    }
}

impl DataClass {
    /// The class, as `nupur_sys` proved it.
    #[inline]
    pub(crate) fn proof(self) -> nupur_sys::typed::DataCls {
        self.0
    }

    /// The handle of a class `nupur_sys` proved a data class.
    #[inline]
    pub(crate) fn from_proof(cls: nupur_sys::typed::DataCls) -> DataClass {
        DataClass(cls)
    }
}

impl Module for DataClass {}
impl Object for DataClass {}

/// How a method is defined.
#[derive(Clone, Copy)]
pub(crate) enum Visibility {
    Public,
    Private,
    ModuleFunction,
}

/// A class or a module, whichever a value is: a namespace walked by name
/// (`abi::check_undefined`), each step checked to be one.
#[derive(Clone, Copy)]
pub(crate) enum Namespace {
    Class(RClass),
    Module(RModule),
}

impl Namespace {
    /// `v` as a class or a module, or `None` for anything else.
    pub(crate) fn from_value(v: Value) -> Option<Namespace> {
        RClass::from_value(v)
            .map(Namespace::Class)
            .or_else(|| RModule::from_value(v).map(Namespace::Module))
    }
}

impl ReprValue for Namespace {
    #[inline]
    fn as_value(self) -> Value {
        match self {
            Namespace::Class(c) => c.as_value(),
            Namespace::Module(m) => m.as_value(),
        }
    }
}

impl Module for Namespace {}

pub(crate) mod sealed {
    use super::{DataClass, Namespace, RClass, RModule};
    use nupur_sys::non_raising::Nsp;

    /// What makes a [`super::Module`]: the layer's class and module handles
    /// alone, each of which proves it a namespace.
    pub trait Sealed {
        /// The proof that it is a Class or a Module.
        fn namespace(self) -> Nsp;
    }

    impl Sealed for RClass {
        #[inline]
        fn namespace(self) -> Nsp {
            self.proof().namespace()
        }
    }

    impl Sealed for RModule {
        #[inline]
        fn namespace(self) -> Nsp {
            self.proof().namespace()
        }
    }

    impl Sealed for DataClass {
        #[inline]
        fn namespace(self) -> Nsp {
            self.0.class().namespace()
        }
    }

    impl Sealed for Namespace {
        #[inline]
        fn namespace(self) -> Nsp {
            match self {
                Namespace::Class(c) => c.namespace(),
                Namespace::Module(m) => m.namespace(),
            }
        }
    }
}

impl Module for RClass {}
impl Module for RModule {}
impl Object for RClass {}
impl Object for RModule {}
