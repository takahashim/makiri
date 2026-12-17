//! The calls that take only the GVL's token and nothing a pointer or a
//! value could get wrong, all safe: the token is the whole of their
//! precondition. Releasing the GVL is one, its function and unblock function
//! being this module's own.

#![allow(unsafe_code)]

use super::*;

/// The calls whose arguments are plain values: safe, the token being the
/// whole of what they need.
macro_rules! with_gvl_safe {
    ($(fn $name:ident($($arg:ident: $ty:ty),*) $(-> $ret:ty)?;)*) => {$(
        #[doc = concat!("`", stringify!($name), "`, with the GVL; raises nothing.")]
        #[inline(always)]
        pub fn $name(_: &Ruby, $($arg: $ty),*) $(-> $ret)? {
            // SAFETY: every argument is a plain value (a flag, a count), and
            // the token is the GVL.
            unsafe { rb_sys::$name($($arg),*) }
        }
    )*};
}

with_gvl_safe! {
    fn rb_block_given_p() -> c_int;
    fn rb_ext_ractor_safe(flag: bool);
    fn rb_gc_adjust_memory_usage(diff: ssize_t);
    fn rb_keyword_given_p() -> c_int;
}

/// What [`rb_thread_call_without_gvl2`] came back with.
pub enum Released<F, R> {
    /// The body ran and returned this.
    Ran(R),
    /// The body ran and panicked: the payload, for the caller to resume once
    /// it is back under the GVL and out of the C frame.
    Panicked(crate::raising::Panic),
    /// An interrupt was pending, so the body was not run: it is handed back.
    NotRun(F),
}

/// Where the body is, and then its outcome: lent to the trampoline for the
/// call.
enum Slot<F, R> {
    Waiting(F),
    Ran(R),
    Panicked(crate::raising::Panic),
    Taken,
}

/// `rb_thread_call_without_gvl2`: `body` run with the GVL released, once,
/// unless an interrupt is pending, when it is not run at all. This variant
/// raises nothing: it checks for interrupts only before the body, and
/// answers one by not running it.
///
/// The C calls one function, this module's, handed the body and nothing
/// else, so the two cannot be mismatched. The body is `Send`, which keeps
/// the GVL's token - and a `Value`, a `Root`, all that is not - out of it:
/// what it reaches it reaches without Ruby. A panic of it is caught inside
/// the C frame and handed back as [`Released::Panicked`].
///
/// `cancel`, when given, is Ruby's unblock function: Ruby sets it, from
/// another thread, to ask the body to stop (`Thread#kill`, a signal, a
/// `Timeout`), and the body reads it. Without one Ruby's default stands, and
/// the body runs to its end.
pub fn rb_thread_call_without_gvl2<F: FnOnce() -> R + Send, R>(
    _: &Ruby,
    body: F,
    cancel: Option<&core::sync::atomic::AtomicBool>,
) -> Released<F, R> {
    let mut slot = Slot::<F, R>::Waiting(body);
    let (ubf, ubf_data): (rb_unblock_function_t, *mut c_void) = match cancel {
        Some(flag) => (
            Some(unblock),
            (flag as *const core::sync::atomic::AtomicBool)
                .cast_mut()
                .cast(),
        ),
        None => (None, core::ptr::null_mut()),
    };
    // SAFETY: the function is `run`, handed the `Slot` on this frame, live
    // for the call; the unblock function, when given, is `unblock`, handed
    // the `AtomicBool` borrowed for the call, which it only stores to - from
    // any thread, as an atomic may be. The `2` variant raises nothing, so no
    // Rust frame is jumped; the token is the GVL, which the call releases
    // and takes back.
    unsafe {
        rb_sys::rb_thread_call_without_gvl2(
            Some(run::<F, R>),
            (&mut slot as *mut Slot<F, R>).cast(),
            ubf,
            ubf_data,
        );
    }
    match slot {
        Slot::Waiting(f) => Released::NotRun(f),
        Slot::Ran(out) => Released::Ran(out),
        Slot::Panicked(payload) => Released::Panicked(payload),
        /* `run` leaves an outcome whenever it takes the body: an unwind out
         * of it, the one way past that, aborts the process instead. The
         * payload is zero-sized, so boxing it allocates nothing. */
        Slot::Taken => Released::Panicked(
            #[allow(
                clippy::disallowed_methods,
                reason = "a zero-sized payload: the box allocates nothing"
            )]
            Box::new(NoOutcome),
        ),
    }
}

/// The payload of a body that left no outcome, which cannot happen.
struct NoOutcome;

/// [`rb_thread_call_without_gvl2`]'s function: the body, under
/// `catch_unwind`, which the compiler sees here whole.
unsafe extern "C" fn run<F: FnOnce() -> R, R>(p: *mut c_void) -> *mut c_void {
    crate::no_unwind::must_not_unwind::<crate::no_unwind::GvlBody, _>(|| {
        // SAFETY: `p` is the `Slot` `rb_thread_call_without_gvl2` passed,
        // live and borrowed by nothing else for the call.
        let slot = unsafe { &mut *p.cast::<Slot<F, R>>() };
        let outcome = match core::mem::replace(slot, Slot::Taken) {
            Slot::Waiting(f) => match std::panic::catch_unwind(core::panic::AssertUnwindSafe(f)) {
                Ok(out) => Slot::Ran(out),
                Err(payload) => Slot::Panicked(payload),
            },
            /* Run once only: Ruby calls it once, and any other state is
             * already an outcome. */
            other => other,
        };
        /* `forget(replace)`, not `=`, which would drop the old value - `Taken`,
         * which the compiler cannot see. */
        core::mem::forget(core::mem::replace(slot, outcome));
        core::ptr::null_mut()
    })
}

/// [`rb_thread_call_without_gvl2`]'s unblock function, which Ruby calls from
/// another thread: it sets the flag, and does nothing else.
unsafe extern "C" fn unblock(p: *mut c_void) {
    crate::no_unwind::must_not_unwind::<crate::no_unwind::GvlUnblock, _>(|| {
        // SAFETY: `p` is the `AtomicBool` `rb_thread_call_without_gvl2` was
        // lent, which outlives the blocking region Ruby calls this inside.
        let flag = unsafe { &*p.cast_const().cast::<core::sync::atomic::AtomicBool>() };
        flag.store(true, core::sync::atomic::Ordering::Relaxed);
    });
}
