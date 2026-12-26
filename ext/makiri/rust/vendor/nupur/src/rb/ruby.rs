//! [`Ruby`]: the proof that this thread holds the GVL.

#![allow(unsafe_code)]

use super::error::Error;
use super::value::{ExceptionClass, RClass, RModule, Value};

/// The GVL, held: a Ruby method's thread, between its entry and its return.
///
/// A zero-sized token, neither `Send` nor `Sync`, so it cannot be carried into
/// a GVL-released body (`gvl::without_gvl`'s `Send` bound). Only the
/// entries Ruby calls make one - a method's trampoline (`method::finish`) and
/// `Init_` (`method::run_init`) - and everything below them is handed it as
/// `&Ruby`: there is no other way to get one. Making an [`Error`] needs none,
/// since its class is read only when it is raised.
///
/// [`Error`]: super::error::Error
///
/// `nupur_sys`'s token underneath, which its calls that take no value take.
///
/// `repr(transparent)`: one is only ever `nupur_sys`'s token, lent by
/// `nupur_sys::entry` where Ruby calls in, borrowed as this type
/// (`Ruby::lent`). No owned one is made.
#[repr(transparent)]
pub struct Ruby(pub(super) nupur_sys::value::Ruby);

macro_rules! globals {
    ($kind:ident: $($method:ident => $global:ident),* $(,)?) => {
        $(
            #[doc = concat!("`", stringify!($global), "`.")]
            #[inline]
            pub fn $method(&self) -> $kind {
                $kind::from_proof(nupur_sys::non_raising::$global(self.sys()))
            }
        )*
    };
}

impl Ruby {
    /// The token `nupur_sys` lends an entry Ruby called (`nupur_sys::entry`),
    /// as this crate's: the same zero-sized proof, by `repr(transparent)`.
    #[inline(always)]
    pub(crate) fn lent(gvl: &nupur_sys::value::Ruby) -> &Ruby {
        crate::raw::ruby_of_sys(gvl)
    }

    /// `nupur_sys`'s token, for its calls.
    #[inline(always)]
    pub(crate) fn sys(&self) -> &nupur_sys::value::Ruby {
        &self.0
    }

    /// `nil`.
    #[inline]
    pub fn qnil(&self) -> Value {
        Value::from_sys(self.0.qnil())
    }

    /// `true`.
    #[inline]
    pub fn qtrue(&self) -> Value {
        Value::from_sys(self.0.qtrue())
    }

    /// `false`.
    #[inline]
    pub fn qfalse(&self) -> Value {
        Value::from_sys(self.0.qfalse())
    }

    /// `true` or `false`, as `b` is.
    #[inline]
    pub fn boolean(&self, b: bool) -> Value {
        if b {
            self.qtrue()
        } else {
            self.qfalse()
        }
    }

    /* The classes an `Error` can name are `error`'s (`builtins!`), which
     * makes their accessors; these two are ancestors no error is made of. */
    /// `rb_eException`.
    #[inline]
    pub fn exception_exception(&self) -> ExceptionClass {
        ExceptionClass::from_proof(nupur_sys::non_raising::rb_eException(self.sys()))
    }

    /// `rb_eStandardError`.
    #[inline]
    pub fn exception_standard_error(&self) -> ExceptionClass {
        ExceptionClass::from_proof(nupur_sys::non_raising::rb_eStandardError(self.sys()))
    }

    globals! { RClass:
        class_array => rb_cArray,
        class_encoding => rb_cEncoding,
        class_float => rb_cFloat,
        class_hash => rb_cHash,
        class_integer => rb_cInteger,
        class_object => rb_cObject,
        class_range => rb_cRange,
        class_string => rb_cString,
        class_symbol => rb_cSymbol,
    }
}

/* What a token defines: modules, at `Init_` (the classes and methods under
 * them are `class`'s, on the module). */
impl Ruby {
    /// A top-level module. A definition runs the hooks already defined
    /// (`const_added`): the caller's Ruby, allowed in `Init_`.
    #[cfg_attr(
        dylint_lib = "nupur_lints",
        expect(
            runs_callers_ruby,
            reason = "a definition runs the hooks already defined (const_added): the caller's Ruby, allowed in Init_; each caller says so"
        )
    )]
    pub fn define_module(&self, name: &str) -> Result<RModule, Error> {
        crate::raw::define_module(self, &crate::cname::CName::of(name)?)
    }

    /// An anonymous module.
    pub fn module_new(&self) -> Result<RModule, Error> {
        crate::raw::module_new(self)
    }
}
