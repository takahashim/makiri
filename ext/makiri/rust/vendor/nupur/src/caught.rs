//! Catching a panic at a C boundary, and re-raising it once past one.
//!
//! The crate unwinds, so a panic normally becomes a Ruby exception on the
//! thread that raised it. That stops being true the moment a C frame is in the
//! way: Rust turns an unwind at an `extern "C"` boundary into an ABORT, because
//! unwinding through frames compiled without unwind tables is undefined
//! behaviour. A C library an extension calls can call back into Rust - and so
//! does Ruby, through
//! `rb_protect` and `rb_thread_call_without_gvl`. A panic in any of those would
//! take the host down, which is exactly what `panic = "unwind"` exists to stop.
//!
//! So a callback does not panic INTO C. It catches the panic, latches it, and
//! returns the status that asks C to stop. The caller, once C has unwound
//! normally and every resource it owns is released, calls [`PanicLatch::resume`]
//! and the panic continues from a frame that has only Rust above it.
//!
//! Deferred, not swallowed: `resume_unwind` re-raises the ORIGINAL payload, so
//! the message and the exception Ruby finally sees are the ones the panic
//! carried. The only difference from panicking directly is that the C frames
//! were unwound by C, in the way C expects.
//!
//! This is the same shape a callback uses for any other reason to stop - a
//! limit reached, an allocation failure - latch a flag, return STOP, report after the walk - and
//! it is deliberately the same, because a panic has no better claim than an OOM
//! to be handled mid-traversal.

use core::any::Any;
use core::panic::AssertUnwindSafe;

/// A caught panic, waiting for a frame where re-raising it is safe.
#[derive(Default)]
pub struct PanicLatch(Option<Box<dyn Any + Send + 'static>>);

impl PanicLatch {
    pub const fn new() -> PanicLatch {
        PanicLatch(None)
    }

    /// Whether a panic has been caught. Callers test this the way they test
    /// their `oom` flag: it means "stop, the result is not usable".
    #[inline]
    pub fn caught(&self) -> bool {
        self.0.is_some()
    }

    /// Run `f`; if it panics, latch the panic and return `stop` instead.
    ///
    /// The FIRST panic is the one kept. A traversal can call back many times,
    /// and the later ones are consequences of stopping, not new information.
    /// Always inlined: inside an `extern "C"` callback, where nothing may
    /// unwind (`crate::no_unwind`), the compiler shows the catch complete
    /// only when it sees it in place.
    #[inline(always)]
    pub fn guard<R>(&mut self, stop: R, f: impl FnOnce() -> R) -> R {
        match std::panic::catch_unwind(AssertUnwindSafe(f)) {
            Ok(v) => v,
            Err(payload) => {
                /* The first panic is the one kept; a later one is dropped -
                 * through `quietly`, as a payload's drop is its own code. */
                if self.0.is_none() {
                    /* `replace`, not `=`: an assignment drops the old value,
                     * which the compiler cannot see is `None`. */
                    core::mem::forget(self.0.replace(payload));
                } else {
                    quietly((), || drop(payload));
                }
                stop
            }
        }
    }

    /// Where a panic caught elsewhere is kept: `nupur_sys`' Hash walk
    /// catches its visit's in its own callback, and puts it here.
    #[inline(always)]
    pub(crate) fn slot(&mut self) -> &mut Option<Box<dyn Any + Send + 'static>> {
        &mut self.0
    }

    /// Re-raise the latched panic, if there is one.
    ///
    /// Call this only where no C frame is left on the stack - that is the whole
    /// point - and after anything the interrupted work owned has been released.
    #[inline]
    pub fn resume(&mut self) {
        if let Some(payload) = self.0.take() {
            std::panic::resume_unwind(payload);
        }
    }
}

/// Run `f` where nothing may unwind: a panic in it is caught and answered
/// by `fallback`, and its payload is leaked rather than dropped - a payload's
/// drop is its own type's code, which could panic in turn. A few bytes, on a
/// path that is already a bug.
///
/// For the code the compiler cannot show unwind-free (`crate::no_unwind`): a
/// payload's drop or its `downcast` (calls through its vtable), a tree's
/// recursive drop glue, the GC's advisory size.
#[inline(always)]
pub fn quietly<R>(fallback: R, f: impl FnOnce() -> R) -> R {
    match std::panic::catch_unwind(AssertUnwindSafe(f)) {
        Ok(v) => v,
        Err(payload) => {
            core::mem::forget(payload);
            fallback
        }
    }
}

/// The message a panic payload carries, as `panic!` and the standard library's
/// own panics produce it. `"a panic"` when it is neither of the two shapes the
/// runtime uses, which no panic in this crate is.
#[inline]
pub fn message(payload: &(dyn Any + Send)) -> &str {
    if let Some(s) = payload.downcast_ref::<&'static str>() {
        s
    } else if let Some(s) = payload.downcast_ref::<String>() {
        s.as_str()
    } else {
        "a panic"
    }
}

/// A caught panic's [`message`], copied into a `Msg` for the exception
/// raised in its place, and the payload dropped - both [`quietly`], since a
/// payload's `downcast` and its drop are calls through its vtable, which the
/// compiler cannot show unwind-free. What the trampolines (`rb::method`'s
/// `finish` and `run_init`) make of a panic; inlined into them, or
/// `rake no_unwind` cannot see that the call does not unwind.
#[inline(always)]
pub(crate) fn panic_message(payload: Box<dyn Any + Send>) -> crate::msg::Msg {
    let msg = quietly(crate::msg::Msg::copy("a panic"), || {
        crate::msg::Msg::copy(message(payload.as_ref()))
    });
    quietly((), || drop(payload));
    msg
}

#[cfg(test)]
mod tests {
    use super::*;

    fn payload_of(f: impl FnOnce()) -> Box<dyn Any + Send> {
        std::panic::catch_unwind(AssertUnwindSafe(f)).err().unwrap()
    }

    #[test]
    fn a_message_is_read_from_either_shape_panic_makes() {
        assert_eq!(message(payload_of(|| panic!("static")).as_ref()), "static");
        let n = 7;
        assert_eq!(
            message(payload_of(|| panic!("formatted {n}")).as_ref()),
            "formatted 7"
        );
        let other = payload_of(|| std::panic::panic_any(42_u8));
        assert_eq!(message(other.as_ref()), "a panic");
    }

    #[test]
    fn a_latch_keeps_the_first_panic_and_resumes_it() {
        let mut latch = PanicLatch::new();
        assert_eq!(latch.guard(0, || 1), 1);
        assert!(!latch.caught());
        assert_eq!(latch.guard(0, || panic!("first")), 0);
        assert_eq!(latch.guard(0, || panic!("second")), 0);
        assert!(latch.caught());
        let resumed = payload_of(|| latch.resume());
        assert_eq!(message(resumed.as_ref()), "first");
        assert!(!latch.caught());
        latch.resume(); /* nothing latched: a no-op */
    }

    #[test]
    fn quietly_answers_its_fallback_for_a_panic() {
        assert_eq!(quietly(5, || 6), 6);
        assert_eq!(quietly(5, || panic!("swallowed")), 5);
    }
}
