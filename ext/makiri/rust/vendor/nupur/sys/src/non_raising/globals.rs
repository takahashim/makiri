//! The C globals that hold a class, set once at boot: the classes and the
//! exception classes.

#![allow(unsafe_code)]
#![allow(clippy::missing_safety_doc)]

use super::*;

macro_rules! globals {
    ($($name:ident,)*) => {$(
        #[doc = concat!("`", stringify!($name), "`, a C global Ruby sets once at boot.")]
        #[inline(always)]
        #[allow(non_snake_case)]
        pub fn $name(_: &Ruby) -> Cls {
            // SAFETY: set at boot and never again, to a class that lives as
            // long as the process; a Ruby thread (the token) runs after boot.
            unsafe { Cls::new_unchecked(Value::from_raw(rb_sys::$name)) }
        }
    )*};
}

globals! {
    rb_cArray,
    rb_cEncoding,
    rb_cFloat,
    rb_cHash,
    rb_cFalseClass,
    rb_cInteger,
    rb_cNilClass,
    rb_cObject,
    rb_cRange,
    rb_cString,
    rb_cSymbol,
    rb_cTrueClass,
}

macro_rules! exception_globals {
    ($($name:ident,)*) => {$(
        #[doc = concat!("`", stringify!($name), "`, an exception class Ruby sets once at boot.")]
        #[inline(always)]
        #[allow(non_snake_case)]
        pub fn $name(_: &Ruby) -> Exc {
            // SAFETY: set at boot and never again, to a class deriving from
            // `Exception` that lives as long as the process; a Ruby thread
            // (the token) runs after boot.
            unsafe { Exc::new_unchecked(Value::from_raw(rb_sys::$name)) }
        }
    )*};
}

exception_globals! {
    rb_eArgError,
    rb_eEncodingError,
    rb_eException,
    rb_eFrozenError,
    rb_eIndexError,
    rb_eKeyError,
    rb_eLoadError,
    rb_eNoMemError,
    rb_eNotImpError,
    rb_eRangeError,
    rb_eRuntimeError,
    rb_eStandardError,
    rb_eStopIteration,
    rb_eThreadError,
    rb_eTypeError,
    rb_eZeroDivError,
}
