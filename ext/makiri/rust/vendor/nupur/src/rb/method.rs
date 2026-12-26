//! A Rust function as a Ruby method: the body a trampoline runs, and the
//! one place a method's error is turned into how it leaves.
//!
//! `method!(f, n)` / `function!(f, n)` expand to a type whose [`Method`] (or
//! [`MethodArgv`], for -1: Ruby passes `argc`/`argv`) calls `f`, handed to
//! Ruby through `nupur_sys`'s trampoline of that arity
//! (`nupur_sys::entry`), which makes the GVL's token and, once the body has
//! returned, raises its error. Its `finish` catches a panic - which becomes
//! the internal error (`rb::error::INTERNAL_ERROR`) - and makes the `Err`
//! the method answered the exception to raise, or the exit to resume, once
//! `f` and everything it owned have returned and dropped: the raise is a
//! `longjmp` with nothing left to skip.
//!
//! `f` takes `&Ruby` first, then for a method its receiver, then its
//! arguments - each read by [`TryConvert`], which is a `Value`
//! as it is or a receiver type checking its class, never a conversion that
//! runs Ruby - and returns anything [`ReturnValue`].

#![allow(unsafe_code)]

use core::panic::AssertUnwindSafe;
use core::sync::atomic::{AtomicBool, Ordering};
use nupur_sys::entry::Landed;
use nupur_sys::protect::Leave;

use super::convert::{ReturnValue, TryConvert};
use super::error::Error;
use super::ruby::Ruby;
use super::value::{AsSys, Value};

// What a method asks of the call it is running: its block, its keywords.
mod frame;
pub use frame::{
    block_given, keyword_given, yield_dropping_error_for_test, yield_value, yield_values,
};

/// A trampoline and its arity, for `define_method` and its kin.
#[derive(Clone, Copy)]
pub struct Func(pub(crate) nupur_sys::c_args::MethodFn);

/// A method of fixed arity `K`: what `method!` / `function!` expand to,
/// handed the receiver and the `K` arguments.
#[doc(hidden)]
pub trait Method<const K: usize> {
    fn call(ruby: &Ruby, recv: Value, args: [Value; K]) -> Result<Value, Error>;
}

/// A method of arity -1, handed the arguments as a slice of Ruby's array.
#[doc(hidden)]
pub trait MethodArgv {
    fn call(ruby: &Ruby, recv: Value, args: &[Value]) -> Result<Value, Error>;
}

/// The body `nupur_sys`'s trampoline runs for a method `M`: [`finish`]
/// around it.
struct Entry<M>(core::marker::PhantomData<M>);

impl<const K: usize, M: Method<K>> nupur_sys::entry::Fixed<K> for Entry<M> {
    #[inline(always)]
    fn call(
        gvl: &nupur_sys::value::Ruby,
        recv: nupur_sys::value::Value,
        args: [nupur_sys::value::Value; K],
    ) -> Result<nupur_sys::value::Value, Leave> {
        let ruby = Ruby::lent(gvl);
        finish(ruby, || {
            M::call(ruby, Value::from_sys(recv), args.map(Value::from_sys))
        })
    }
}

impl<M: MethodArgv> nupur_sys::entry::Argv for Entry<M> {
    #[inline(always)]
    fn call(
        gvl: &nupur_sys::value::Ruby,
        recv: nupur_sys::value::Value,
        args: &[nupur_sys::value::Value],
    ) -> Result<nupur_sys::value::Value, Leave> {
        let ruby = Ruby::lent(gvl);
        finish(ruby, || {
            M::call(ruby, Value::from_sys(recv), crate::raw::values_of_sys(args))
        })
    }
}

impl Func {
    #[doc(hidden)]
    pub fn fixed0<M: Method<0>>() -> Func {
        Func(nupur_sys::c_args::MethodFn::fixed0::<Entry<M>>())
    }
    #[doc(hidden)]
    pub fn fixed1<M: Method<1>>() -> Func {
        Func(nupur_sys::c_args::MethodFn::fixed1::<Entry<M>>())
    }
    #[doc(hidden)]
    pub fn fixed2<M: Method<2>>() -> Func {
        Func(nupur_sys::c_args::MethodFn::fixed2::<Entry<M>>())
    }
    #[doc(hidden)]
    pub fn fixed3<M: Method<3>>() -> Func {
        Func(nupur_sys::c_args::MethodFn::fixed3::<Entry<M>>())
    }
    #[doc(hidden)]
    pub fn fixed4<M: Method<4>>() -> Func {
        Func(nupur_sys::c_args::MethodFn::fixed4::<Entry<M>>())
    }
    #[doc(hidden)]
    pub fn argv<M: MethodArgv>() -> Func {
        Func(nupur_sys::c_args::MethodFn::argv::<Entry<M>>())
    }
}

/// Run a method's body: its `Ok` value is the method's result, its `Err`
/// how it leaves, a panic the internal error (`rb::error::INTERNAL_ERROR`).
/// The trampoline raises after this has returned - every destructor of the
/// method's frames has run - and the error's own message has been released
/// ([`leave`]).
#[inline(always)]
fn finish(
    ruby: &Ruby,
    f: impl FnOnce() -> Result<Value, Error>,
) -> Result<nupur_sys::value::Value, Leave> {
    if unfinished() {
        return Err(leave(
            crate::rb::error::internal_error(UNFINISHED_MSG),
            ruby,
        ));
    }
    /* The body's result is taken apart where it lands, and the memory
     * cleared (`nupur_sys::entry::land`). */
    let e = match nupur_sys::entry::land(f) {
        /* An exit the method caught and dropped is resumed, not lost:
         * a `throw`'s catcher is waiting, a killed thread must end. */
        Landed::Ok(v) => match crate::raw::pending_exit() {
            None => return Ok(v.as_sys()),
            Some(exit) => exit,
        },
        Landed::Err(e) => e,
        Landed::Panicked(payload) => panicked(payload),
    };
    Err(leave(e, ruby))
}

/// The internal error a panic becomes, its payload worded and dropped:
/// what a method's body and each phase of `Init_` answer when one unwinds.
/// Inlined into the trampolines, as `panic_message` is, or `rake no_unwind`
/// cannot see that the call does not unwind.
#[inline(always)]
fn panicked(payload: Box<dyn core::any::Any + Send>) -> Error {
    crate::rb::error::internal_error(crate::caught::panic_message(payload))
}

/// How `e` leaves: its exception made, or its exit resumed
/// ([`Error::into_exit`]).
#[inline]
fn leave(e: Error, ruby: &Ruby) -> Leave {
    match e.into_exit(ruby) {
        crate::rb::error::Exit::Exception(v) => Leave::Raise(v.as_sys()),
        crate::rb::error::Exit::Jump(state) => Leave::Resume(state),
    }
}

macro_rules! arity {
    ($n:literal, $method:ident, $function:ident;
     $($a:ident : $t:ident),*) => {

        #[doc(hidden)]
        pub trait $method<S, $($t,)* R> {
            fn invoke(self, ruby: &Ruby, s: Value $(, $a: Value)*) -> Result<Value, Error>;
        }

        impl<F, S, $($t,)* R> $method<S, $($t,)* R> for F
        where
            F: for<'r> Fn(&'r Ruby, S $(, $t)*) -> R,
            S: TryConvert,
            $($t: TryConvert,)*
            R: ReturnValue,
        {
            #[inline]
            fn invoke(self, ruby: &Ruby, s: Value $(, $a: Value)*) -> Result<Value, Error> {
                (self)(ruby, S::try_convert(ruby, s)? $(, $t::try_convert(ruby, $a)?)*).into_return(ruby)
            }
        }

        #[doc(hidden)]
        pub trait $function<$($t,)* R> {
            fn invoke(self, ruby: &Ruby, s: Value $(, $a: Value)*) -> Result<Value, Error>;
        }

        impl<F, $($t,)* R> $function<$($t,)* R> for F
        where
            F: for<'r> Fn(&'r Ruby $(, $t)*) -> R,
            $($t: TryConvert,)*
            R: ReturnValue,
        {
            #[inline]
            fn invoke(self, ruby: &Ruby, _: Value $(, $a: Value)*) -> Result<Value, Error> {
                (self)(ruby $(, $t::try_convert(ruby, $a)?)*).into_return(ruby)
            }
        }
    };
}

arity!(0, Method0, Function0;);
arity!(1, Method1, Function1; a0: A0);
arity!(2, Method2, Function2; a0: A0, a1: A1);
arity!(3, Method3, Function3; a0: A0, a1: A1, a2: A2);
arity!(4, Method4, Function4; a0: A0, a1: A1, a2: A2, a3: A3);

/// Arity -1, with a receiver: `f(&Ruby, S, &[Value])`.
#[doc(hidden)]
pub trait MethodCAry<S, R> {
    fn invoke(self, ruby: &Ruby, s: Value, args: &[Value]) -> Result<Value, Error>;
}

impl<F, S, R> MethodCAry<S, R> for F
where
    F: for<'r, 'a> Fn(&'r Ruby, S, &'a [Value]) -> R,
    S: TryConvert,
    R: ReturnValue,
{
    #[inline]
    fn invoke(self, ruby: &Ruby, s: Value, args: &[Value]) -> Result<Value, Error> {
        (self)(ruby, S::try_convert(ruby, s)?, args).into_return(ruby)
    }
}

/// Arity -1, no receiver: `f(&Ruby, &[Value])`.
#[doc(hidden)]
pub trait FunctionCAry<R> {
    fn invoke(self, ruby: &Ruby, s: Value, args: &[Value]) -> Result<Value, Error>;
}

impl<F, R> FunctionCAry<R> for F
where
    F: for<'r, 'a> Fn(&'r Ruby, &'a [Value]) -> R,
    R: ReturnValue,
{
    #[inline]
    fn invoke(self, ruby: &Ruby, _: Value, args: &[Value]) -> Result<Value, Error> {
        (self)(ruby, args).into_return(ruby)
    }
}

/// `method!(f, n)`: `f` as a Ruby method of arity `n` (-1 for `argc`/`argv`),
/// for `define_method`.
#[macro_export]
macro_rules! method {
    ($f:expr, -1) => { $crate::__trampoline!(argv $f, MethodCAry) };
    ($f:expr, 0) => { $crate::__trampoline!($f, 0, fixed0, Method0;) };
    ($f:expr, 1) => { $crate::__trampoline!($f, 1, fixed1, Method1; a0) };
    ($f:expr, 2) => { $crate::__trampoline!($f, 2, fixed2, Method2; a0, a1) };
    ($f:expr, 3) => { $crate::__trampoline!($f, 3, fixed3, Method3; a0, a1, a2) };
    ($f:expr, 4) => { $crate::__trampoline!($f, 4, fixed4, Method4; a0, a1, a2, a3) };
}

/// `function!(f, n)`: `f`, which takes no receiver, as a Ruby method of
/// arity `n` - a singleton method, say.
#[macro_export]
macro_rules! function {
    ($f:expr, -1) => { $crate::__trampoline!(argv $f, FunctionCAry) };
    ($f:expr, 0) => { $crate::__trampoline!($f, 0, fixed0, Function0;) };
    ($f:expr, 1) => { $crate::__trampoline!($f, 1, fixed1, Function1; a0) };
    ($f:expr, 2) => { $crate::__trampoline!($f, 2, fixed2, Function2; a0, a1) };
    ($f:expr, 3) => { $crate::__trampoline!($f, 3, fixed3, Function3; a0, a1, a2) };
    ($f:expr, 4) => { $crate::__trampoline!($f, 4, fixed4, Function4; a0, a1, a2, a3) };
}

#[doc(hidden)]
#[macro_export]
macro_rules! __trampoline {
    (argv $f:expr, $trait:ident) => {{
        struct Anon;
        impl $crate::rb::method::MethodArgv for Anon {
            #[inline(always)]
            fn call(
                ruby: &$crate::rb::Ruby,
                rb_self: $crate::rb::Value,
                args: &[$crate::rb::Value],
            ) -> ::core::result::Result<$crate::rb::Value, $crate::rb::Error> {
                #[allow(unused_imports)]
                use $crate::rb::method::$trait as _;
                let f = $f;
                f.invoke(ruby, rb_self, args)
            }
        }
        $crate::rb::method::Func::argv::<Anon>()
    }};
    ($f:expr, $n:literal, $maker:ident, $trait:ident; $($a:ident),*) => {{
        struct Anon;
        impl $crate::rb::method::Method<$n> for Anon {
            #[inline(always)]
            fn call(
                ruby: &$crate::rb::Ruby,
                rb_self: $crate::rb::Value,
                [$($a),*]: [$crate::rb::Value; $n],
            ) -> ::core::result::Result<$crate::rb::Value, $crate::rb::Error> {
                #[allow(unused_imports)]
                use $crate::rb::method::$trait as _;
                let f = $f;
                f.invoke(ruby, rb_self $(, $a)*)
            }
        }
        $crate::rb::method::Func::$maker::<Anon>()
    }};
}

/// `rb_ext_ractor_safe(true)`: every method the running `Init_` defines from
/// here on may be called from any Ractor, where Ruby would refuse it outside
/// the main one (`Ractor::UnsafeError`). Ruby keeps the declaration for the
/// `require` that runs this `Init_` alone. Raises nothing and runs no Ruby.
///
/// The layer's part holds already: what it keeps for the process is
/// [`Shareable`](super::Shareable), a non-local exit is pending per thread,
/// and a wrapped object leaves its Ractor only when its type is shareable
/// (`TypedType::shareable`: frozen, its payload `Sync`); any other is never
/// shareable and, its class having no allocator, cannot be copied or moved
/// to another. The extension's part is its own: its statics, what its
/// methods assume the GVL serialises (only one Ractor's threads now - and a
/// shareable payload is read by several Ractors at once), and no Marshal
/// hook on a class of wrapped objects, through which a Ractor would copy
/// one.
pub fn declare_ractor_safe(ruby: &Ruby) {
    /* Under the GVL (`&Ruby`); sets the running thread's extension config. */
    nupur_sys::non_raising::rb_ext_ractor_safe(ruby.sys(), true)
}

/// Set when `init` stopped half-way ([`run_init`]): the extension's own,
/// as the layer is built into each extension. Read by every method, which
/// then refuses; written once, by the thread that ran `Init_`. A flag of
/// failure rather than of completion, so a method `init` calls on the way
/// (through the extension's own Ruby) runs.
static UNFINISHED: AtomicBool = AtomicBool::new(false);

const UNFINISHED_MSG: &str = "the extension stopped while defining itself and cannot be used; \
     restart the process to load it";

/// Whether `Init_` stopped half-way, leaving the extension unusable.
#[inline]
pub fn unfinished() -> bool {
    UNFINISHED.load(Ordering::Relaxed)
}

/// `init!(Init_name, check, init)`: the extension's `Init_name`, the
/// function Ruby calls as it loads the extension - `no_mangle`, `extern
/// "C"` - running `check` and then `init` ([`run_init`]). Its `unsafe` is
/// the layer's, in the expansion, so an extension may
/// `forbid(unsafe_code)`: that Ruby calls the function holding the GVL is
/// true of the one Ruby looks up, which is this, and no other function may
/// make the token (`nupur_lints`'s `gvl_token_outside_entry`).
///
/// The function is written inside an anonymous `const`, as a trampoline is
/// inside a block: exported by its symbol for Ruby to look up, but with no
/// name the extension's Rust can call it by - a safe call from a thread
/// without the GVL would otherwise make the token there. `check` and `init`
/// are bound to constants outside that `const`, so neither can name the
/// function either, and are evaluated when the extension compiles: nothing
/// of theirs runs in the function before `run_init` catches what it does.
///
/// ```ignore
/// nupur::init!(Init_my_ext, check, init);
/// ```
///
/// The name is held to what Ruby looks up as it loads an extension -
/// `Init_` and the feature's name, an ASCII identifier - when it compiles,
/// so the function exports no symbol another caller could reach it by:
///
/// ```compile_fail,E0080
/// fn check(_: &nupur::rb::Ruby) -> Result<(), nupur::rb::Error> {
///     Ok(())
/// }
/// nupur::init!(malloc, check, check);
/// ```
///
/// Neither callback can name the function it is run from:
///
/// ```compile_fail,E0425
/// fn check(_: &nupur::rb::Ruby) -> Result<(), nupur::rb::Error> {
///     Ok(())
/// }
/// nupur::init!(Init_leaked, check, |_| {
///     let _: extern "C" fn() = Init_leaked;
///     Ok(())
/// });
/// ```
#[macro_export]
macro_rules! init {
    ($name:ident, $check:expr, $init:expr $(,)?) => {
        const _: () = {
            const _: () = ::core::assert!(
                $crate::rb::method::is_init_name(::core::stringify!($name)),
                "init!: the name is Init_ and the feature's name, an ASCII identifier"
            );
            const CHECK: fn(&$crate::rb::Ruby) -> ::core::result::Result<(), $crate::rb::Error> =
                $check;
            const INIT: fn(&$crate::rb::Ruby) -> ::core::result::Result<(), $crate::rb::Error> =
                $init;
            /* A block of its own, whose items the constants above cannot
             * name. */
            const _: () = {
                #[unsafe(no_mangle)]
                #[allow(non_snake_case)]
                pub extern "C" fn $name() {
                    // SAFETY: this is the `Init_` function Ruby calls as it
                    // loads the extension, on its thread with the GVL held;
                    // nothing else can name it.
                    unsafe { $crate::rb::method::run_init(CHECK, INIT) }
                }
            };
        };
    };
}

/// Whether `name` is one Ruby looks up as it loads an extension: `Init_`
/// and the feature's name, ASCII letters, digits and `_`. For
/// [`init!`](crate::init), which checks its name when it compiles.
#[doc(hidden)]
pub const fn is_init_name(name: &str) -> bool {
    let name = name.as_bytes();
    let prefix = b"Init_";
    if name.len() <= prefix.len() {
        return false;
    }
    let mut i = 0;
    while i < name.len() {
        let b = name[i];
        let fits = if i < prefix.len() {
            b == prefix[i]
        } else {
            b.is_ascii_alphanumeric() || b == b'_'
        };
        if !fits {
            return false;
        }
        i += 1;
    }
    true
}

/// What the extension's `Init_` runs its two phases through, in the
/// expansion of [`init!`](crate::init) alone.
///
/// `check` runs first and defines nothing - a check that the binary suits
/// the running Ruby, say - so its `Err` is raised as it is: a `LoadError`
/// a caller may rescue, with nothing of the extension left behind.
///
/// Once `init` has begun to define the extension, whatever stops it - an
/// exception (a `Timeout`, a hook of the program's that raised), a
/// non-local exit (a `throw`, a thread kill), a panic - leaves an extension
/// half-defined: classes without their methods, a registered constant not
/// yet set. That is the thread's to see, not the process's end: the
/// exception is raised and the exit resumed, as a method's are, and the
/// extension is marked unfinished ([`unfinished`]), so every method of its
/// refuses to run from then on. A second `require` runs `Init_` again, which
/// the extension's `check` refuses ([`crate::abi::check_undefined`]).
///
/// # Safety
/// Called only from the extension's `Init_` function, which Ruby calls on its
/// thread with the GVL held: as [`finish`], this makes the token. Only
/// [`init!`](crate::init)'s expansion calls it (`nupur_lints`).
#[doc(hidden)]
pub unsafe fn run_init(
    check: fn(&Ruby) -> Result<(), Error>,
    init: fn(&Ruby) -> Result<(), Error>,
) {
    let body = |gvl: &nupur_sys::value::Ruby| {
        let ruby = Ruby::lent(gvl);
        if let Err(e) = phase(|| check(ruby), || ()) {
            /* Nothing is defined yet: raised as it is, as a method's. */
            return Err(leave(e, ruby));
        }
        let defined = phase(
            || {
                /* What the layer asks Ruby once, before any of the extension
                 * runs - and after `check`, which is the first thing to touch
                 * the interpreter. */
                crate::encoding::init(ruby);
                init(ruby)
            },
            /* A panic is marked before its payload is dropped. */
            mark_unfinished,
        );
        match defined {
            /* Complete. An exit `init` dropped is still resumed, as
             * `finish` resumes a method's: a `throw`'s catcher waits, a
             * killed thread must end. */
            Ok(()) => match crate::raw::pending_exit() {
                None => Ok(()),
                Some(exit) => Err(leave(exit, ruby)),
            },
            /* Stopped half-way: marked, then raised (an exit pending goes
             * first, `leave`). */
            Err(e) => {
                mark_unfinished();
                Err(leave(e, ruby))
            }
        }
    };
    // SAFETY: the caller's: Ruby is calling the extension's `Init_`.
    unsafe { nupur_sys::entry::run_init(body) }
}

/// Run one phase of `Init_`: its answer, or the internal error for a panic
/// ([`panicked`]) - so whatever stops a phase is an `Err` to raise.
/// `caught` runs as soon as a panic is caught, before its payload is
/// dropped: the drop is the extension's code, which must find the state
/// the panic left already recorded.
#[inline(always)]
fn phase(f: impl FnOnce() -> Result<(), Error>, caught: impl FnOnce()) -> Result<(), Error> {
    std::panic::catch_unwind(AssertUnwindSafe(f)).unwrap_or_else(|payload| {
        caught();
        Err(panicked(payload))
    })
}

/// Mark the extension unfinished ([`unfinished`]): `init` stopped half-way.
#[inline(always)]
fn mark_unfinished() {
    UNFINISHED.store(true, Ordering::Relaxed);
}

#[cfg(test)]
mod tests {
    use super::*;
    use core::sync::atomic::AtomicBool;

    static CAUGHT: AtomicBool = AtomicBool::new(false);
    static CAUGHT_WHEN_DROPPED: AtomicBool = AtomicBool::new(false);

    /// A panic's payload whose drop records whether the catch ran first.
    struct Payload;

    impl Drop for Payload {
        fn drop(&mut self) {
            CAUGHT_WHEN_DROPPED.store(CAUGHT.load(Ordering::SeqCst), Ordering::SeqCst);
        }
    }

    #[test]
    fn an_init_name_is_init_and_an_ascii_identifier() {
        assert!(is_init_name("Init_nupur_json"));
        assert!(is_init_name("Init_x2"));
        for name in [
            "Init_",
            "Init",
            "malloc",
            "init_x",
            "Init_caf\u{e9}",
            "r#Init_x",
        ] {
            assert!(!is_init_name(name), "{name}");
        }
    }

    #[test]
    fn a_phase_records_a_panic_before_its_payload_is_dropped() {
        let stopped = phase(
            || std::panic::panic_any(Payload),
            || CAUGHT.store(true, Ordering::SeqCst),
        );
        assert!(stopped.is_err());
        assert!(CAUGHT_WHEN_DROPPED.load(Ordering::SeqCst));
    }
}
