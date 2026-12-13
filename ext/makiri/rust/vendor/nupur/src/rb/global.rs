//! Values kept for the rest of the process, rooted with the GC: [`Opaque`],
//! and [`RbConst`], the class handles an extension defines at `Init_` and
//! reads in its methods.

#![forbid(unsafe_code)]

use std::sync::OnceLock;

use super::class::DataClass;
use super::error::{Builtin, Error};
use super::ruby::Ruby;
use super::value::{ExceptionClass, RClass, RModule, ReprValue, Value};

/// A kind of value every Ractor may read: a class or a module, which Ruby
/// makes shareable as it creates one (`FL_SHAREABLE`, `class_alloc`). What a
/// static may keep - [`Opaque`], [`RbConst`] - since a static is read from
/// whichever Ractor runs the method, each under its own GVL; a String or an
/// Array kept there would be one Ractor's object read by another. Sealed: an
/// extension cannot add a kind.
pub trait Shareable: ReprValue + sealed::Sealed {}

mod sealed {
    /// The handle as `nupur_sys`'s kind, which `nupur_sys::rooted` roots.
    pub trait Sealed: Sized {
        type Sys: nupur_sys::rooted::Shareable;
        fn to_sys(self) -> Self::Sys;
        fn of_sys(k: Self::Sys) -> Self;
    }
}

macro_rules! shareable {
    ($($t:ty => $sys:ty),*) => {
        $(
            impl sealed::Sealed for $t {
                type Sys = $sys;
                #[inline(always)]
                fn to_sys(self) -> $sys {
                    self.proof()
                }
                #[inline(always)]
                fn of_sys(k: $sys) -> $t {
                    <$t>::from_proof(k)
                }
            }
            impl Shareable for $t {}
        )*
    };
}

shareable!(
    RClass => nupur_sys::non_raising::Cls,
    RModule => nupur_sys::non_raising::Mdl,
    ExceptionClass => nupur_sys::non_raising::Exc,
    DataClass => nupur_sys::typed::DataCls
);

/// A value kept for the rest of the process: registered with the GC as a
/// mark root, so it is never collected or moved, and readable from any
/// thread that holds its Ractor's GVL ([`Opaque::get`]) - a [`Shareable`]
/// value, so from any Ractor. What the class table in
/// an extension's `Init_` registers are made of.
/// `Send` and `Sync` as `nupur_sys::rooted::Rooted` is, which holds why.
pub struct Opaque<T: Shareable>(nupur_sys::rooted::Rooted<T::Sys>);

impl<T: Shareable> Clone for Opaque<T> {
    fn clone(&self) -> Opaque<T> {
        *self
    }
}
impl<T: Shareable> Copy for Opaque<T> {}

impl<T: Shareable> Opaque<T> {
    /// `v`, rooted with the GC for the rest of the process.
    pub fn register(v: T) -> Result<Opaque<T>, Error> {
        Ok(Opaque(crate::raw::register_root(v)?))
    }

    /// The value it keeps, read with the GVL held.
    #[inline]
    pub fn get(self, ruby: &Ruby) -> T {
        T::of_sys(self.0.get(ruby.sys()))
    }
}

/// A class, module or exception class an extension's `Init_` defines, for its methods to read.
///
/// Typed: an `RbConst<RClass>` can only ever hold an `RClass`, so a read hands
/// the handle back with no type check to fail. It is written once, at `Init_`,
/// which also registers the object with the GC - so it stays alive and unmoved
/// even if Ruby code removes the constant that named it.
///
/// Unset is the state before the extension's `Init_`, when none of the methods that read
/// one exist yet. A read in that state answers `None` (or the documented
/// fallback of the reader below) rather than panicking.
pub struct RbConst<T: Shareable>(OnceLock<Opaque<T>>);

impl<T: Shareable> Default for RbConst<T> {
    fn default() -> RbConst<T> {
        RbConst::new()
    }
}

impl<T: Shareable> RbConst<T> {
    pub const fn new() -> RbConst<T> {
        RbConst(OnceLock::new())
    }

    /// Record `v`, rooted for the rest of the process. `Init_` is the only
    /// writer, and a second write is refused rather than replacing the first.
    pub fn set(&self, v: T) -> Result<(), Error> {
        const TWICE: &str = "a constant handle was set twice";
        /* Refused before the value is rooted: a root is never released, so
         * rooting one the cell then turns away would keep it for good. (The
         * GVL serialises the two steps.) */
        if self.0.get().is_some() {
            return Err(Error::new(Builtin::RuntimeError, TWICE));
        }
        self.0
            .set(Opaque::register(v)?)
            .map_err(|_| Error::new(Builtin::RuntimeError, TWICE))
    }

    /// The object, or `None` before the extension's `Init_`.
    #[inline]
    pub fn get(&self, ruby: &Ruby) -> Option<T> {
        self.0.get().map(|o| o.get(ruby))
    }

    /// The object, for the registration code `Init_` runs once it is set.
    pub fn defined(&self, ruby: &Ruby) -> Result<T, Error> {
        self.get(ruby).ok_or_else(|| {
            Error::new(
                Builtin::RuntimeError,
                "a constant handle was read before the extension initialised",
            )
        })
    }
}

impl RbConst<ExceptionClass> {
    /// The class to raise. Before the extension's `Init_` - when nothing that raises one
    /// of these can run - it is `RuntimeError`, so a raise still raises.
    #[inline]
    pub fn exception(&self, ruby: &Ruby) -> ExceptionClass {
        self.get(ruby)
            .unwrap_or_else(|| ruby.exception_runtime_error())
    }
}

/// Is `v` an instance of the class in `klass`? `false` before the extension's `Init_`,
/// when no class of ours exists for it to be an instance of.
#[inline]
pub fn is_kind_of<C: Shareable>(ruby: &Ruby, v: Value, klass: &RbConst<C>) -> bool {
    klass.get(ruby).is_some_and(|c| v.is_kind_of(c))
}
