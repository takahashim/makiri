//! How a raise becomes an error value, and how one is raised again: the
//! protection Nupur runs every C call that can raise under ([`call`]), what
//! a protected call that came back with a raise or a non-local exit leaves
//! behind - the thread's error info (`$!`), and an exit pending until the
//! trampoline resumes it - and the calls that leave on purpose ([`Leave`]),
//! which only `crate::entry`'s trampolines make, as their last act.
//!
//! Nothing here knows Nupur's types: a raise comes back as the raw
//! exception ([`Caught`]), which Nupur makes its `Error`. Every public call
//! takes the GVL's token and is safe.

#![allow(unsafe_code)]

use core::ffi::c_int;
use core::marker::PhantomData;

use rb_sys::VALUE;

use crate::value::{Ruby, Value, QNIL};

/// The proof that code runs inside [`call`]'s `rb_protect`, where a raise
/// comes back to the caller instead of `longjmp`ing over its frames.
///
/// Only the thunk makes one, and lends it to the protected closure for the
/// call alone: the closure takes `&Protected` for any lifetime, and its result
/// is a `T` chosen outside, so the reference cannot leave the call. It is
/// neither `Send` nor `Sync`, so a GVL-released body cannot carry it either.
///
/// Not made outside this crate, so a wrapper of [`crate::raising`] cannot be
/// called outside the protection (each names the error it must fail with,
/// which `cargo +nightly test --doc -p nupur_sys` checks; stable's rustdoc
/// does not):
///
/// ```compile_fail,E0451
/// let made = nupur_sys::protect::Protected { _not_send: core::marker::PhantomData };
/// let _ = unsafe { nupur_sys::raising::rb_hash_new(&made) };
/// ```
///
/// kept out of a place that outlives the call:
///
/// ```compile_fail,E0521
/// fn f(ruby: &nupur_sys::value::Ruby) {
///     let kept = core::cell::Cell::new(None);
///     let at = &kept;
///     let _ = unsafe { nupur_sys::protect::call(ruby, move |p| at.set(Some(p))) };
/// }
/// ```
///
/// and from another thread:
///
/// ```compile_fail,E0277
/// fn sent<T: Send>(_: T) {}
/// fn f(ruby: &nupur_sys::value::Ruby) {
///     let _ = unsafe { nupur_sys::protect::call(ruby, |p| sent(p)) };
/// }
/// ```
pub struct Protected {
    _not_send: PhantomData<*mut ()>,
}

impl Protected {
    /// A token with no protection and no Ruby, for a test of code that
    /// takes one and, in the test, calls no C (`value_stack`'s under Miri).
    #[cfg(test)]
    pub(crate) fn for_test() -> Protected {
        Protected {
            _not_send: PhantomData,
        }
    }

    /// The GVL's token, which the protection implies (`rb_protect` runs only
    /// under it), lent for the borrow of this one.
    #[inline(always)]
    pub fn ruby(&self) -> &crate::value::Ruby {
        crate::value::Ruby::lent()
    }
}

/// The `rb_protect` state of a non-local exit that is not a raise caught as an
/// exception (a `break`, a `throw`, a thread kill): never 0, which is
/// `rb_protect`'s "no exit". Made only where a protected call reports one, so
/// `resume` cannot be handed 0 - `rb_jump_tag(0)` is no jump.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct PendingExit(core::num::NonZero<c_int>);

impl PendingExit {
    /// The state, as the C API has it.
    #[inline]
    pub fn state(self) -> c_int {
        self.0.get()
    }
}

/// How an entry leaves when it fails ([`crate::entry`]'s trampolines, as
/// their last act): the two ways a failure leaves the layer.
pub enum Leave {
    /// Raise this exception (`rb_exc_raise`). A value that is not an
    /// exception object is raised as a `TypeError` in its place.
    Raise(Value),
    /// Resume this non-local exit (`rb_jump_tag`).
    Resume(PendingExit),
}

/// A value a protected call may answer with: one that owns nothing a
/// `longjmp` over its frame would skip the destructor of. Every `Copy` type
/// is, and so is [`LockedStr`](crate::non_raising::LockedStr), which is a
/// handle with no `Drop`. Sealed: no other type can claim it.
pub trait Plain: plain::Sealed {}

pub(crate) mod plain {
    pub trait Sealed {}
    impl<T: Copy> Sealed for T {}
    impl Sealed for crate::non_raising::LockedStr {}
}

impl<T: Copy> Plain for T {}

impl Plain for crate::non_raising::LockedStr {}

/// What a protected call came back with instead of its value.
#[derive(Clone, Copy)]
pub enum Caught {
    /// A raise: the exception Ruby left in `$!`, taken (`$!` is clear again).
    /// A live value, which the caller keeps on its stack.
    Exception(Value),
    /// Any other non-local exit (a `break` or `throw` out of a block, a thread
    /// kill), by its `rb_protect` state - now pending ([`pending_exit`]).
    Jump(PendingExit),
    /// The closure did not run, though `rb_protect` reported no exit: an
    /// internal error, never an answer.
    NotRun,
}

/// The raise sweep's hook (`script/check_raise_injection.rb`): in an
/// `alloc-inject` build the armed allocating call raises `NoMemoryError` in
/// place of its allocation, as a real failure would - so the sweep can make
/// every one of them raise in turn. Nothing in any other build. It takes the
/// token, so the raise is protected like the call's. Whether a call is armed
/// is the extension's to answer ([`set_raise_injector`]).
#[inline(always)]
pub fn injected_raise(_: &Protected) {
    #[cfg(feature = "alloc-inject")]
    if RAISE_INJECTOR.get().is_some_and(|armed| armed()) {
        /* Raises without allocating: Ruby keeps the exception preallocated.
         * SAFETY: inside the protection, which the token proves. */
        unsafe { rb_sys::rb_memerror() }
    }
}

/// The function that answers whether the next allocating call raises.
#[cfg(feature = "alloc-inject")]
static RAISE_INJECTOR: std::sync::OnceLock<fn() -> bool> = std::sync::OnceLock::new();

/// Register the raise sweep's answer, once (Nupur's `inject::install`, which
/// registers the allocation half with it); a second registration is ignored.
#[cfg(feature = "alloc-inject")]
pub fn set_raise_injector(armed: fn() -> bool) {
    let _ = RAISE_INJECTOR.set(armed);
}

thread_local! {
    /// A non-local exit that is not an exception (a `break` or `throw` out of a
    /// block, a thread kill) a protected call came back with, not yet resumed by
    /// the trampoline: its `rb_protect` state, 0 for none.
    ///
    /// Ruby resumes such an exit (`rb_jump_tag`) from what it left in the
    /// thread's error info - the throw data, a kill's marker - and every raise
    /// overwrites that. So once one is pending, no protected call runs C at
    /// all, each answering the same exit, [`keeping_errinfo`] puts nothing back,
    /// and the GVL is not released (`nupur::gvl::without_gvl` answers the exit
    /// too). The trampoline resumes it however the method ends - an `Err` of
    /// another kind, or an `Ok` from a method that dropped the exit's `Err` -
    /// so it is resumed on the thread that caught it, and none is left behind
    /// for the next method.
    ///
    /// The native thread's own, not the process's: two Ractors run their
    /// methods at once, each under its own GVL, and a global would let one
    /// forget the other's exit or resume it on the wrong thread. Nothing between
    /// the exit and its resumption can release the GVL (only a C call can, and
    /// none runs), so the Ruby thread that caught it is still on this native
    /// thread when it is resumed - with M:N threads too, which switch only where
    /// the GVL is released.
    static PENDING_JUMP: core::cell::Cell<c_int> = const { core::cell::Cell::new(0) };
}

/// Forget a pending exit: a new method starts. The trampoline resumes every
/// exit before its method returns, so none is pending here; this is the
/// belt to that brace.
///
/// # Safety
///
/// Nothing pending may be lost: called where a method starts, or where the
/// exit just caught is one the caller made itself and has no one to resume
/// for (the load-time self-check's). A `throw`, `break` or thread kill
/// forgotten anywhere else never reaches its `catch`, its block or its
/// thread.
#[inline]
pub(crate) unsafe fn reset_pending_exit() {
    PENDING_JUMP.set(0);
}

/// The `rb_protect` state of the exit pending, or `None`.
#[inline]
pub fn pending_exit() -> Option<PendingExit> {
    core::num::NonZero::new(PENDING_JUMP.get()).map(PendingExit)
}

/// Leave an entry as `how` says: raise its exception - a value that is not
/// an exception object raised as a `TypeError` in its place - or resume its
/// exit. The one way a failure leaves the layer.
///
/// # Safety
///
/// Under the GVL, as an entry's last act, with nothing owned on the frames
/// the `longjmp` leaves.
#[inline(always)]
pub(crate) unsafe fn leave_entry(how: Leave) -> ! {
    match how {
        Leave::Raise(exc) => {
            let gvl = Ruby::lent();
            let exception = crate::non_raising::rb_eException(gvl).as_cls().namespace();
            if crate::non_raising::obj_is_kind_of_module(exc, exception) {
                // SAFETY: an exception object; the contract.
                unsafe { rb_sys::rb_exc_raise(exc.as_raw()) }
            }
            let type_error = crate::non_raising::rb_eTypeError(gvl).as_value();
            // SAFETY: the contract, of an exception class, with a message
            // that is a C string with no conversion in it.
            unsafe {
                rb_sys::rb_raise(
                    type_error.as_raw(),
                    c"an entry raised a value that is not an exception".as_ptr(),
                )
            }
        }
        Leave::Resume(exit) => {
            /* Resumed right here, so nothing is lost. */
            PENDING_JUMP.set(0);
            // SAFETY: the state is one `rb_protect` reported (`PendingExit`
            // is made nowhere else), and not 0; the contract.
            unsafe { rb_sys::rb_jump_tag(exit.state()) }
        }
    }
}

/// Run `f` - one C call, and the `Copy` values it reads - under a bare
/// `rb_protect`; a raise comes back as [`Caught::Exception`], and `$!` is
/// cleared (an error the caller handles rather than raises is run under
/// [`keeping_errinfo`]). Once an exit is pending, `f` does not run: the call
/// answers that exit.
///
/// `F: Copy` and `T: Plain` keep what the closure captures, and what it
/// answers, free of anything a skipped destructor would leak: a closure is
/// `Copy` only when everything it captures is. What its body makes, no type
/// can bound - hence the contract below. There is no
/// `catch_unwind` here (a raise crossing one is undefined behaviour); a panic
/// in the thunk would abort at its `extern "C"` boundary, and the closures
/// Nupur passes hold no Rust that panics. The one C call that calls back into
/// Rust, `rb_hash_foreach`, catches its visit's panic inside its callback
/// (`raising::rb_hash_foreach`), and the callback raises nothing.
///
/// The GVL is the token's (`&Ruby`): a thread that has none cannot call.
///
/// # Safety
///
/// `f` owns nothing a `longjmp` would skip: no value with a destructor is
/// live in its body across a C call that can raise, since a raise leaves
/// the frame without dropping it - undefined behaviour, not a leak alone.
/// `rake dylint` holds the closures Nupur passes to it
/// (`drop_in_protected_call`).
#[inline]
pub unsafe fn call<T: Plain, F: FnOnce(&Protected) -> T + Copy>(
    _: &Ruby,
    f: F,
) -> Result<T, Caught> {
    struct Slot<F, T> {
        f: F,
        out: Option<T>,
    }
    unsafe extern "C" fn thunk<T: Plain, F: FnOnce(&Protected) -> T + Copy>(arg: VALUE) -> VALUE {
        crate::no_unwind::must_not_unwind::<crate::no_unwind::ProtectThunk, _>(|| {
            // SAFETY: `arg` is the `Slot` `call` passed, live for the call.
            let slot = unsafe { &mut *(arg as *mut Slot<F, T>) };
            let inside = Protected {
                _not_send: PhantomData,
            };
            slot.out = Some((slot.f)(&inside));
            QNIL
        })
    }
    if let Some(state) = pending_exit() {
        return Err(Caught::Jump(state));
    }
    let mut slot = Slot { f, out: None };
    let mut state: c_int = 0;
    // SAFETY: the thunk reads only `slot`, which outlives the call; the GVL
    // is held (the token).
    unsafe {
        rb_sys::rb_protect(
            Some(thunk::<T, F>),
            &mut slot as *mut Slot<F, T> as VALUE,
            &mut state,
        );
    }
    match (core::num::NonZero::new(state), slot.out) {
        (None, Some(out)) => Ok(out),
        (None, None) => Err(Caught::NotRun),
        // SAFETY: a protected call just returned, under the caller's GVL.
        (Some(state), _) => Err(unsafe { caught(PendingExit(state)) }),
    }
}

/// [`call`], with `state` lent to `f` as well: what the caller's frame owns
/// and the call changes - a walk's visitor, its panic latch. The thunk's
/// frame holds only the borrow, which owns nothing, so a raise that leaves
/// it skips no destructor: `state` is dropped by its owner, after the call.
///
/// # Safety
///
/// As [`call`]'s: `f` owns nothing a `longjmp` would skip. What it takes
/// out of `state` it owns.
#[inline]
pub unsafe fn call_with<S: ?Sized, T: Plain, F: FnOnce(&Protected, &mut S) -> T + Copy>(
    gvl: &Ruby,
    state: &mut S,
    f: F,
) -> Result<T, Caught> {
    let state: *mut S = state;
    // SAFETY: the closure owns only the borrow; what `f` owns is the
    // caller's contract.
    unsafe {
        call(gvl, move |inside| {
            // SAFETY: the `&mut S` lent for this call, and `f` runs once
            // (`FnOnce`, in one thunk): the one reference made of it.
            f(inside, &mut *state)
        })
    }
}

/// Run `f`, protected calls whose error the caller handles rather than
/// raises - a lookup that may fail, a name that may not be made - with `$!`
/// put back as it was after, as Ruby's own C does around one
/// (`load_encoding` saves `rb_errinfo()` and restores it): a caught raise
/// clears it, and a handled one must not clear the caller's. Not every call
/// does this: the read costs a call into libruby, and an error that is raised
/// replaces `$!` anyway.
///
/// Nothing is put back once an exit is pending: Ruby resumes it from the
/// error info the exit left there, which `before` would overwrite.
///
/// The GVL is the token's (`&Ruby`).
#[inline]
pub fn keeping_errinfo<T>(_: &Ruby, f: impl FnOnce() -> T) -> T {
    // SAFETY: under the GVL (the token); a read.
    let before = unsafe { rb_sys::rb_errinfo() };
    let out = f();
    if pending_exit().is_none() {
        // SAFETY: as above; `before` was `$!` a moment ago, kept on this
        // frame's stack since.
        unsafe { restore_errinfo(before) };
    }
    out
}

/// Put `$!` back to `before`. Only nil or an exception goes back, which is
/// all `rb_set_errinfo` takes without raising.
///
/// # Safety
///
/// Under the GVL; `before` a live value.
#[inline]
unsafe fn restore_errinfo(before: VALUE) {
    // SAFETY: live, under the GVL (the contract).
    let v = unsafe { Value::from_raw(before) };
    let exception = crate::non_raising::rb_eException(v.ruby())
        .as_cls()
        .namespace();
    if v.is_nil() || crate::non_raising::obj_is_kind_of_module(v, exception) {
        // SAFETY: nil or an exception, which `rb_set_errinfo` takes
        // without raising.
        unsafe { rb_sys::rb_set_errinfo(before) };
    }
}

/// The `rb_protect` state of a raise (`TAG_RAISE` in CRuby's `vm_core.h`).
/// Not part of the documented API - the state is called opaque - but it is
/// how a raise is told from a `throw` or a `break`, whose state must be
/// resumed untouched; magnus reads the same value. Unchanged since 1.9.
const TAG_RAISE: c_int = 6;

/// `$!`, taken: the exception a raise left there, with `$!` set back to
/// `nil` (`rb_errinfo`, `rb_set_errinfo`). Raises nothing.
///
/// # Safety
///
/// Under the GVL.
#[inline]
unsafe fn take_errinfo() -> VALUE {
    // SAFETY: under the GVL (the contract); both read or write the current
    // thread's error info.
    unsafe {
        let exc = rb_sys::rb_errinfo();
        rb_sys::rb_set_errinfo(QNIL);
        exc
    }
}

/// Clear the error info a protected call left behind: [`call`] takes it only
/// for a raise it recognises, so an exit it did not (the load-time self-check
/// under a Ruby that numbers its states otherwise) leaves the exception there,
/// to become the `cause` of whatever is raised next.
///
/// The GVL is the token's (`&Ruby`).
#[inline]
pub fn forget_errinfo(_: &Ruby) {
    // SAFETY: under the GVL (the token).
    let _ = unsafe { take_errinfo() };
}

/// Does [`call`] still tell a raise from a `throw` or a `break`? It does by
/// `rb_protect`'s state, `TAG_RAISE`, a number Ruby does not document, so
/// the extension asks once as it loads: `exc`, an exception object, raised
/// under `call`, must come back as itself. `false` is a Ruby whose
/// numbering this was not written for: the exit it left pending, and `$!`,
/// are forgotten, as nobody resumes this check's own raise. With an exit
/// pending already, nothing is asked and the answer is `false`: the exit is
/// someone else's, and is left pending for its owner to resume.
#[cfg_attr(
    dylint_lib = "nupur_lints",
    expect(
        runs_callers_ruby,
        reason = "the raise of an exception object Nupur made, once as the extension loads: its `exception` and `backtrace` are Ruby's own"
    )
)]
pub fn raise_round_trips(gvl: &Ruby, exc: Value) -> bool {
    let exception = crate::non_raising::rb_eException(gvl).as_cls().namespace();
    if !crate::non_raising::obj_is_kind_of_module(exc, exception) {
        return false;
    }
    /* `call` would answer that exit without running, and the reset below
     * would lose it. */
    if pending_exit().is_some() {
        return false;
    }
    // SAFETY: an exception object, checked above, with a class; the
    // closure owns nothing.
    let outcome = unsafe {
        call(gvl, move |inside| -> () {
            crate::raising::rb_exc_raise(inside, exc)
        })
    };
    #[cfg_attr(
        dylint_lib = "nupur_lints",
        allow(
            discarded_ruby_error,
            reason = "the check's own raise: what it caught is the answer, and forgotten below when it is not the exception raised"
        )
    )]
    let ok = matches!(outcome, Err(Caught::Exception(v)) if v.as_raw() == exc.as_raw());
    if !ok {
        // SAFETY: the exit is this check's own raise, which nobody resumes.
        unsafe { reset_pending_exit() };
        forget_errinfo(gvl);
    }
    ok
}

/// What a non-zero `rb_protect` state stands for: the exception Ruby left in
/// `$!` for a raise (taken, so `$!` is clear again), or the state itself for
/// any other exit - which is then pending ([`PENDING_JUMP`]).
///
/// # Safety
///
/// Under the GVL, right after the protected call returned.
#[inline]
unsafe fn caught(state: PendingExit) -> Caught {
    if state.state() == TAG_RAISE {
        // SAFETY: the contract.
        let exc = unsafe { take_errinfo() };
        if exc != QNIL {
            // SAFETY: the exception Ruby just left in `$!`, taken, under
            // the caller's GVL.
            return Caught::Exception(unsafe { Value::from_raw(exc) });
        }
    }
    PENDING_JUMP.set(state.state());
    Caught::Jump(state)
}
