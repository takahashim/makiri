//! [`Error`]: a Ruby exception to raise, or one that was raised.
//!
//! Nothing here raises until `rb::method::raise`, which only a method's
//! trampoline calls, once every Rust frame of the method has returned. Until
//! then an error is an ordinary value, returned up through `?` with every
//! destructor on the way run.
//!
//! Nothing here allocates either, of Rust's or of Ruby's, until then: a fixed
//! message is a `&'static str`, a formatted one (`format_args!`) is written
//! into a buffer the error holds inline (`crate::msg::Msg`), and the exception
//! is made from either as it is raised, under `rb_protect` - so a failure to
//! make it is Ruby's `NoMemoryError`, never an abort. An error can be made
//! anywhere, an edit's closure that must run no Ruby included.

#![forbid(unsafe_code)]

use core::ffi::c_int;
use core::fmt;

use super::ruby::Ruby;
use super::value::{ExceptionClass, ReprValue, Value};
use crate::rb::global::RbConst;

/// The class of an exception not yet made: named, and read only when the
/// exception is raised (or asked [`Error::is_kind_of`]), by a caller that
/// holds the GVL. So making an [`Error`] reads no Ruby at all - not even a
/// C global - and needs no [`Ruby`] token: an edit's closure, which must run
/// no Ruby, can make one.
#[derive(Clone, Copy)]
pub enum ErrorClass {
    /// One of Ruby's own exception classes.
    Builtin(Builtin),
    /// A class the extension defines at `Init_` and registers;
    /// `RuntimeError` if it is read before it is set.
    Registered(&'static RbConst<ExceptionClass>),
    /// A class value a caller holding the GVL already has.
    Value(ExceptionClass),
}

/// Ruby's own exception classes: each one's [`Builtin`] variant, its
/// accessor on [`Ruby`] and the C global it reads, written once here.
macro_rules! builtins {
    ($($variant:ident => $method:ident => $global:ident),* $(,)?) => {
        /// Ruby's own exception classes an [`Error`] can name without a token.
        #[derive(Clone, Copy)]
        pub enum Builtin {
            $($variant,)*
        }

        impl Builtin {
            /// The class, read with the GVL held.
            #[inline]
            fn class(self, ruby: &Ruby) -> ExceptionClass {
                match self {
                    $(Builtin::$variant => ruby.$method(),)*
                }
            }
        }

        impl Ruby {
            $(
                #[doc = concat!("`", stringify!($global), "`.")]
                #[inline]
                pub fn $method(&self) -> ExceptionClass {
                    ExceptionClass::from_known(Value::from_sys(
                        nupur_sys::non_raising::$global(self.sys()),
                    ))
                }
            )*
        }
    };
}

builtins! {
    RuntimeError => exception_runtime_error => rb_eRuntimeError,
    ArgumentError => exception_arg_error => rb_eArgError,
    TypeError => exception_type_error => rb_eTypeError,
    RangeError => exception_range_error => rb_eRangeError,
    NotImplementedError => exception_not_imp_error => rb_eNotImpError,
    NoMemoryError => exception_no_mem_error => rb_eNoMemError,
    EncodingError => exception_encoding_error => rb_eEncodingError,
    LoadError => exception_load_error => rb_eLoadError,
    KeyError => exception_key_error => rb_eKeyError,
    IndexError => exception_index_error => rb_eIndexError,
    FrozenError => exception_frozen_error => rb_eFrozenError,
    ThreadError => exception_thread_error => rb_eThreadError,
    StopIteration => exception_stop_iteration => rb_eStopIteration,
    ZeroDivisionError => exception_zero_div_error => rb_eZeroDivError,
}

impl ErrorClass {
    /// The class, read with the GVL held.
    #[inline]
    pub fn resolve(self, ruby: &Ruby) -> ExceptionClass {
        match self {
            ErrorClass::Builtin(b) => b.class(ruby),
            ErrorClass::Registered(c) => c.exception(ruby),
            ErrorClass::Value(c) => c,
        }
    }
}

impl From<Builtin> for ErrorClass {
    #[inline]
    fn from(b: Builtin) -> ErrorClass {
        ErrorClass::Builtin(b)
    }
}

impl From<&'static RbConst<ExceptionClass>> for ErrorClass {
    #[inline]
    fn from(c: &'static RbConst<ExceptionClass>) -> ErrorClass {
        ErrorClass::Registered(c)
    }
}

impl From<ExceptionClass> for ErrorClass {
    #[inline]
    fn from(c: ExceptionClass) -> ErrorClass {
        ErrorClass::Value(c)
    }
}

/// What went wrong, as Ruby will see it.
pub struct Error(Kind);

#[allow(
    clippy::large_enum_variant,
    reason = "an Error holds its message inline (`crate::msg::Msg`), so it is never boxed"
)]
enum Kind {
    /// An exception of `class` with a message, made when it is raised.
    New(ErrorClass, Text),
    /// A `FrozenError` for `receiver`, made when it is raised: its message
    /// worded without a call, as Ruby's own would call `#inspect`.
    Frozen(Value, crate::msg::Msg),
    /// An exception object - one a protected C call caught.
    Exception(Value),
    /// A non-local exit a protected call caught that is not an exception -
    /// a `throw`, a `break` or `return` out of a block, a thread kill - by
    /// its `rb_protect` state, resumed as it was.
    Jump(c_int),
}

/// The message of an exception not yet made: fixed, or formatted into a
/// buffer held inline.
#[allow(
    clippy::large_enum_variant,
    reason = "a formatted message is held inline (`crate::msg::Msg`), so it is never boxed"
)]
enum Text {
    Fixed(&'static str),
    Formatted(crate::msg::Msg),
}

impl Text {
    #[inline]
    fn as_str(&self) -> &str {
        match self {
            Text::Fixed(s) => s,
            Text::Formatted(m) => m.as_str(),
        }
    }

    /// The bytes, as the exception is made from them: no UTF-8 check, which
    /// the raise path - a `no_unwind` site - has no use for.
    #[inline]
    fn as_bytes(&self) -> &[u8] {
        match self {
            Text::Fixed(s) => s.as_bytes(),
            Text::Formatted(m) => m.as_bytes(),
        }
    }
}

/// A message an [`Error`] can carry: a `&'static str`, or `format_args!`.
pub trait Message {
    fn into_error(self, class: ErrorClass) -> Error;
}

impl Message for &'static str {
    #[inline]
    fn into_error(self, class: ErrorClass) -> Error {
        Error(Kind::New(class, Text::Fixed(self)))
    }
}

impl Message for crate::msg::Msg {
    #[inline]
    fn into_error(self, class: ErrorClass) -> Error {
        Error(Kind::New(class, Text::Formatted(self)))
    }
}

impl Message for fmt::Arguments<'_> {
    fn into_error(self, class: ErrorClass) -> Error {
        match self.as_str() {
            Some(s) => Error(Kind::New(class, Text::Fixed(s))),
            None => Error(Kind::New(
                class,
                Text::Formatted(crate::msg::Msg::format(self)),
            )),
        }
    }
}

impl Error {
    /// An exception of `class` carrying `msg`.
    #[inline]
    pub fn new(class: impl Into<ErrorClass>, msg: impl Message) -> Error {
        msg.into_error(class.into())
    }

    /// `FrozenError` for the frozen `receiver` (`raw::check_frozen`):
    /// "can't modify frozen Class", and the value itself where
    /// [`crate::describe::Describe`] writes it without a call (a String, a
    /// Symbol, an immediate).
    #[cold]
    pub(crate) fn frozen(receiver: Value) -> Error {
        use crate::describe::{ClassName, Describe};
        let v = receiver;
        let msg =
            if crate::rb::object::is_immediate(v) || crate::rb::RString::from_value(v).is_some() {
                crate::msg::Msg::format(format_args!(
                    "can't modify frozen {}: {}",
                    ClassName(v),
                    Describe(v)
                ))
            } else {
                crate::msg::Msg::format(format_args!("can't modify frozen {}", ClassName(v)))
            };
        Error(Kind::Frozen(receiver, msg))
    }

    /// The exception a protected call caught (`raw::protect`).
    #[inline]
    pub(crate) fn exception(exc: Value) -> Error {
        Error(Kind::Exception(exc))
    }

    /// The non-local exit `state` stands for.
    #[inline]
    pub(crate) fn jump(state: c_int) -> Error {
        Error(Kind::Jump(state))
    }

    /// An instance of `class`, or one that will be? `false` for an exit that
    /// is not an exception, and for a registered class not yet set, which
    /// names no class (its `RuntimeError` stands in for a raise alone, so a
    /// handler of it must not catch every `RuntimeError`).
    pub fn is_kind_of(&self, ruby: &Ruby, class: impl Into<ErrorClass>) -> bool {
        let class = match class.into() {
            ErrorClass::Registered(c) => match c.get(ruby) {
                Some(c) => c,
                None => return false,
            },
            other => other.resolve(ruby),
        };
        match &self.0 {
            Kind::New(c, _) => {
                crate::rb::object::class_inherits(c.resolve(ruby).as_value(), class.as_value())
            }
            Kind::Frozen(..) => crate::rb::object::class_inherits(
                ruby.exception_frozen_error().as_value(),
                class.as_value(),
            ),
            Kind::Exception(v) => v.is_kind_of(class),
            Kind::Jump(_) => false,
        }
    }

    /// Handle this error, if it is an exception of one of `classes` (or of
    /// a class deriving from one): `Ok` with a [`Rescued`], which can be
    /// dropped. Anything else comes back as the `Err` it was - another
    /// exception, and every non-local exit (a `throw`, a `break`, a thread
    /// kill), which no class names - to be passed on with `?`.
    ///
    /// The way an `Err` becomes "no answer" (`rake dylint`'s
    /// `discarded_ruby_error` refuses the others; the one exception is
    /// [`crate::describe`]'s wording of a message), so a handler names what
    /// it handles, and an exit cannot be handled by mistake.
    pub fn rescue<C: Into<ErrorClass> + Copy>(
        self,
        ruby: &Ruby,
        classes: &[C],
    ) -> Result<Rescued, Error> {
        if classes.iter().any(|&c| self.is_kind_of(ruby, c)) {
            Ok(Rescued(()))
        } else {
            Err(self)
        }
    }

    /// The message, for wording another error with it - "error" for an exit
    /// that carries none. Reads an exception's message without calling it,
    /// as it is written out.
    pub fn wording<'a>(&'a self, ruby: &'a Ruby) -> Wording<'a> {
        Wording(self, ruby)
    }

    /// What raising it leaves by: the exception, made now, or the exit
    /// to resume. Only a method's trampoline calls this, for its last act
    /// (`rb::method::raise`, which `longjmp`s).
    ///
    /// An exit still pending ([`crate::raw::pending_exit`]) goes first,
    /// whatever this error is: the method dropped the exit's own `Err`, and
    /// a `throw` or a kill must not be lost for the error that followed it.
    #[inline]
    #[cfg_attr(
        dylint_lib = "nupur_lints",
        expect(
            runs_callers_ruby,
            reason = "the exception class's initialize, as rb_raise runs it for every C extension's raise"
        )
    )]
    pub(crate) fn into_exit(self, ruby: &Ruby) -> Exit {
        let mut e = crate::raw::pending_exit().unwrap_or(self);
        loop {
            /* Made under `rb_protect`: the String and the object are
             * allocations, and an exception class's `initialize` is Ruby's.
             * A failure there is raised in its place. */
            let made = match e.0 {
                Kind::Jump(state) => return Exit::Jump(state),
                Kind::Exception(v) => return Exit::Exception(v),
                Kind::New(class, msg) => {
                    crate::raw::exception_new(ruby, class.resolve(ruby), msg.as_bytes())
                }
                Kind::Frozen(receiver, msg) => {
                    crate::raw::frozen_error_new(ruby, msg.as_bytes(), receiver)
                }
            };
            match made {
                Ok(v) => return Exit::Exception(v),
                Err(again) => e = again,
            }
        }
    }
}

/// How a method leaves when it fails ([`Error::into_exit`]).
pub(crate) enum Exit {
    /// Raise this exception (`rb_exc_raise`).
    Exception(Value),
    /// Resume this non-local exit (`rb_jump_tag`).
    Jump(c_int),
}

/// An exception [`Error::rescue`] handled: proof that what was dropped was
/// one of the classes its handler named, never a non-local exit. Carries
/// nothing; dropping it is the point.
pub struct Rescued(());

/// An [`Error`]'s message, as [`Error::wording`] writes it.
pub struct Wording<'a>(&'a Error, &'a Ruby);

impl fmt::Display for Wording<'_> {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match &self.0 .0 {
            Kind::New(_, msg) => f.write_str(msg.as_str()),
            Kind::Frozen(_, msg) => f.write_str(msg.as_str()),
            Kind::Exception(v) => crate::describe::ExceptionText(self.1, *v).fmt(f),
            Kind::Jump(_) => f.write_str("error"),
        }
    }
}

impl core::fmt::Debug for Error {
    fn fmt(&self, f: &mut core::fmt::Formatter<'_>) -> core::fmt::Result {
        match &self.0 {
            Kind::New(_, msg) => write!(f, "Error({:?})", msg.as_str()),
            Kind::Frozen(_, msg) => write!(f, "Error({:?})", msg.as_str()),
            Kind::Exception(_) => f.write_str("Error(<exception>)"),
            Kind::Jump(state) => write!(f, "Error(<jump {state}>)"),
        }
    }
}

/* ---- the errors every layer makes ---- */

/// The internal error: the class a broken invariant of the layer raises, as
/// the extension registers it ([`RbConst::set`](crate::rb::global::RbConst::set)),
/// and `RuntimeError` until it does.
pub static INTERNAL_ERROR: RbConst<ExceptionClass> = RbConst::new();

/// An internal error carrying `msg`: a broken invariant, which a bare
/// `rescue` (StandardError) passes through - the registered class
/// ([`INTERNAL_ERROR`]), or `RuntimeError` before one is.
pub fn internal_error(msg: impl crate::rb::Message) -> Error {
    Error::new(&INTERNAL_ERROR, msg)
}

/// A `TypeError` with `msg`.
pub fn type_error(msg: impl crate::rb::Message) -> Error {
    Error::new(Builtin::TypeError, msg)
}

/// An `ArgumentError` with `msg`.
pub fn arg_error(msg: impl crate::rb::Message) -> Error {
    Error::new(Builtin::ArgumentError, msg)
}
