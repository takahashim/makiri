//! What a value is, proved once: the kinds of a Ruby value ([`Str`], [`Ary`],
//! [`Cls`] ...), each made only of a `Value` found to be one - or of a call
//! that answers one - and holding it; an object's type never changes, so
//! every read of the kind then rests on that test. With them, the encodings
//! ([`Enc`]) and the static Symbol ([`StaticSym`]), which are facts that
//! do not change either. What can change - a frozen flag, a lock - is no
//! kind (`crate::non_raising::LockedStr`).

#![allow(unsafe_code)]

use core::ffi::c_int;

use rb_sys::stable_api::{get_default, StableApiDefinition};
use rb_sys::VALUE;

use crate::non_raising::*;
use crate::value::{Ruby, Value};
use crate::{rb_encoding, ruby_value_type};

macro_rules! kind {
    ($(#[$doc:meta])* $name:ident, $test:expr) => {
        $(#[$doc])*
        #[derive(Clone, Copy)]
        #[repr(transparent)]
        pub struct $name(pub(crate) Value);

        impl $name {
            /// `v` as this kind, found by testing it: the one test, whose
            /// answer every read of the kind then rests on.
            #[inline(always)]
            pub fn new(v: Value) -> Option<$name> {
                let test: fn(Value) -> bool = $test;
                test(v).then_some($name(v))
            }

            /// `v`, which the caller knows to be one.
            ///
            /// # Safety
            ///
            /// `v` is of this kind, and stays so: an object's type never
            /// changes after it is made.
            #[inline(always)]
            #[allow(dead_code, reason = "not every kind is made unchecked")]
            pub(crate) const unsafe fn new_unchecked(v: Value) -> $name {
                $name(v)
            }

            /// The value, as the plain one.
            #[inline(always)]
            pub const fn as_value(self) -> Value {
                self.0
            }
        }

        impl crate::value::kept::Sealed for $name {}
        impl crate::value::Kept for $name {
            #[inline(always)]
            fn word(self) -> VALUE {
                self.0.as_raw()
            }
            #[inline(always)]
            unsafe fn of_word(w: VALUE) -> $name {
                // SAFETY: the caller's: the word was one of this kind.
                $name(unsafe { Value::from_raw(w) })
            }
        }
    };
}

kind!(
    /// A String.
    Str,
    |v| rb_type(v) == ruby_value_type::RUBY_T_STRING
);
kind!(
    /// An Array.
    Ary,
    |v| rb_type(v) == ruby_value_type::RUBY_T_ARRAY
);
kind!(
    /// A Float: a flonum or a heap Float.
    Flo,
    float_type_p
);

kind!(
    /// A Symbol, static or dynamic.
    Sym,
    symbol_p
);
kind!(
    /// A Class.
    Cls,
    |v| rb_type(v) == ruby_value_type::RUBY_T_CLASS
);
kind!(
    /// A Module that is not a Class.
    Mdl,
    |v| rb_type(v) == ruby_value_type::RUBY_T_MODULE
);
kind!(
    /// A Class or a Module: what holds constants and methods.
    Nsp,
    |v| matches!(
        rb_type(v),
        ruby_value_type::RUBY_T_CLASS | ruby_value_type::RUBY_T_MODULE
    )
);

kind!(
    /// A Class deriving from `Exception`: what `rb_exc_new_str` makes an
    /// exception of.
    Exc,
    exception_class_p
);

kind!(
    /// A Range, or an instance of a subclass of it: what `rb_range_values`
    /// reads the fields of, with no method called.
    Rng,
    range_p
);

/// Is `v` a Range (or an instance of a subclass)?
fn range_p(v: Value) -> bool {
    obj_is_kind_of_module(v, rb_cRange(v.ruby()).namespace())
}

/// Is `v` a Class that is `Exception` or derives from it?
fn exception_class_p(v: Value) -> bool {
    let Some(class) = Cls::new(v) else {
        return false;
    };
    let exception = rb_eException(v.ruby()).as_cls().namespace();
    class_inherited_p_of_modules(class.namespace(), exception)
}

impl Exc {
    /// The Class it is: an exception class is a Class by its test.
    #[inline(always)]
    pub const fn as_cls(self) -> Cls {
        Cls(self.0)
    }
}

/// A static Symbol, kept as its bits: the immediate Ruby makes of an
/// interned name (`rb_intern`'s ID). It is no heap object, so the GC neither
/// moves nor frees it, and it is one value in every Ractor for the life of
/// the process; so, unlike a [`Sym`], it may be kept in a `static`.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct StaticSym(pub(crate) VALUE);

impl Sym {
    /// This Symbol as a [`StaticSym`], or `None` for a dynamic one (a heap
    /// object, which the GC may move or free).
    #[inline(always)]
    pub fn pin_static(self) -> Option<StaticSym> {
        let bits = self.0.as_raw();
        get_default().static_sym_p(bits).then_some(StaticSym(bits))
    }
}

impl StaticSym {
    /// The Symbol it was made from.
    #[inline(always)]
    pub fn get(self, _: &Ruby) -> Sym {
        // SAFETY: the bits are a static Symbol's (`pin_static` is the only
        // way to a `StaticSym`): an immediate, which no collection moves or
        // frees, and its ID is never collected. The GVL is held (`&Ruby`),
        // as every `Value` is.
        unsafe { Sym::new_unchecked(Value::from_raw(self.0)) }
    }
}

impl Cls {
    /// The Class as a namespace.
    #[inline(always)]
    pub const fn namespace(self) -> Nsp {
        Nsp(self.0)
    }
}

impl Mdl {
    /// The Module as a namespace.
    #[inline(always)]
    pub const fn namespace(self) -> Nsp {
        Nsp(self.0)
    }
}

kind!(
    /// A Hash.
    Hsh,
    |v| rb_type(v) == ruby_value_type::RUBY_T_HASH
);
kind!(
    /// An Integer: a Fixnum or a Bignum.
    Int,
    integer_type_p
);

/// An Integer found to be a Bignum: a heap object whose header the `big*`
/// calls read. Made only by [`Int::split`].
#[derive(Clone, Copy)]
#[repr(transparent)]
pub struct Big(pub(crate) Value);

impl Big {
    /// The value, as the plain one.
    #[inline(always)]
    pub const fn as_value(self) -> Value {
        self.0
    }
}

/// What an [`Int`] is, found by the one test of its tag.
#[derive(Clone, Copy)]
pub enum IntKind {
    /// A Fixnum, with its value.
    Fixnum(i64),
    /// A Bignum.
    Bignum(Big),
}

impl Int {
    /// A Fixnum with its value, or a Bignum: the Integer's one branch, which
    /// the reads that follow rest on.
    #[inline(always)]
    pub fn split(self) -> IntKind {
        let api = get_default();
        if api.fixnum_p(self.0.as_raw()) {
            IntKind::Fixnum(i64::from(api.fix2long(self.0.as_raw())))
        } else {
            /* An Integer that is no Fixnum is a Bignum. */
            IntKind::Bignum(Big(self.0))
        }
    }
}

/// One of Ruby's encodings: a `rb_encoding` that lives for the process and
/// is complete - an encoding not yet loaded is rewritten when it loads, so
/// none is made of one. Made only of what a call of Ruby's answered with
/// that is loaded: the UTF-8 encoding, a String's (which names one in use),
/// one `rb_enc_find_index` found (it loads), `rb_to_encoding`'s - so it is no
/// pointer of anyone's making, and no field of it is written again.
#[derive(Clone, Copy, PartialEq, Eq)]
pub struct Enc(pub(crate) core::ptr::NonNull<rb_encoding>);

impl Enc {
    /// The encoding at `p`, which a C call answered with.
    #[inline(always)]
    pub(crate) fn from_c(p: *const rb_encoding) -> Option<Enc> {
        core::ptr::NonNull::new(p.cast_mut()).map(Enc)
    }

    #[inline(always)]
    pub(crate) fn as_ptr(self) -> *const rb_encoding {
        self.0.as_ptr()
    }

    /// `rb_enc_to_index`: its index, as a String's flags carry it.
    #[inline(always)]
    #[cfg_attr(
        dylint_lib = "nupur_lints",
        allow(
            ffi_without_gvl_proof,
            reason = "reads a field of an encoding, which lives for the process and is never written"
        )
    )]
    pub fn index(self) -> c_int {
        // SAFETY: one of Ruby's encodings, which live for the process; the
        // read of its index field raises nothing and needs no GVL, for the
        // field is never written.
        unsafe { rb_sys::rb_enc_to_index(self.as_ptr()) }
    }

    /// The encoding's name, as Ruby spells it.
    #[inline]
    pub fn name(self) -> &'static core::ffi::CStr {
        // SAFETY: a live encoding's name is a NUL-terminated C string that
        // lives as long as the encoding, which is the process.
        unsafe { core::ffi::CStr::from_ptr((*self.as_ptr()).name) }
    }
}

/// An interned name - a method's, an ivar's, a constant's - as `rb_intern3`
/// makes it. Made only by that call's wrapper
/// ([`crate::raising::rb_intern3`]), so an `ID` that is no name's cannot be
/// handed to a call that reads one.
#[derive(Clone, Copy, PartialEq, Eq, Debug)]
#[repr(transparent)]
pub struct Id(rb_sys::ID);

impl Id {
    #[inline(always)]
    pub(crate) const fn from_raw(id: rb_sys::ID) -> Id {
        Id(id)
    }

    #[inline(always)]
    pub(crate) const fn as_raw(self) -> rb_sys::ID {
        self.0
    }
}

/// A value by the type its tag says, each arm the kind it proves: one read
/// of the tag, for a writer that asks it of every value it writes.
#[derive(Clone, Copy)]
pub enum Tagged {
    Nil,
    True,
    False,
    Fixnum(Int),
    Bignum(Int),
    Float(Flo),
    String(Str),
    Symbol(Sym),
    Array(Ary),
    Hash(Hsh),
    /// Anything else: an object, a class, a Range, ...
    Other,
}

/// `v` by its tag ([`Tagged`]).
#[inline(always)]
pub fn tagged(v: Value) -> Tagged {
    use ruby_value_type as T;
    /* Each arm's tag was just read: the value is of that type, which never
     * changes. */
    // SAFETY (every arm): as the match says.
    unsafe {
        match rb_type(v) {
            T::RUBY_T_NIL => Tagged::Nil,
            T::RUBY_T_TRUE => Tagged::True,
            T::RUBY_T_FALSE => Tagged::False,
            T::RUBY_T_FIXNUM => Tagged::Fixnum(Int::new_unchecked(v)),
            T::RUBY_T_BIGNUM => Tagged::Bignum(Int::new_unchecked(v)),
            T::RUBY_T_FLOAT => Tagged::Float(Flo::new_unchecked(v)),
            T::RUBY_T_STRING => Tagged::String(Str::new_unchecked(v)),
            T::RUBY_T_SYMBOL => Tagged::Symbol(Sym::new_unchecked(v)),
            T::RUBY_T_ARRAY => Tagged::Array(Ary::new_unchecked(v)),
            T::RUBY_T_HASH => Tagged::Hash(Hsh::new_unchecked(v)),
            _ => Tagged::Other,
        }
    }
}
