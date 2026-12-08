//! Releasing the GVL around Ruby-free work.
//!
//! `rb_thread_call_without_gvl` is a raw Ruby C call, and the body it runs is
//! forbidden from touching Ruby state - not a `Value`, not a `Ruby` handle, not
//! anything Ruby owns. There is no way to check that, so it is the caller's
//! contract, stated on [`without_gvl`].
//!
//! `without_gvl` requires a `Send` body, which keeps a `Ruby` handle - and
//! anything else bound to the thread holding the GVL - out of it.

#![allow(unsafe_code)]

use core::ffi::c_void;

/// Run `f` with the GVL released, and return its result - or the exception a
/// pending interrupt raised instead.
///
/// # Contract
/// `f` must touch no Ruby state and allocate no Ruby object. It must also be
/// `Send`, which is what keeps a `Ruby` handle - which is not - out of it. Its
/// argument is
/// typically a slice copied out of Ruby before the call, as a parse of a
/// copied source does.
///
/// A panic inside `f` is CAUGHT and re-raised here, after the GVL is back. It
/// has to be: `f` runs below the GVL-releasing call, a C frame, and unwinding
/// into one aborts the process. A body may be a whole parser, so it can be the single
/// largest piece of Rust that runs under a callback - see [`crate::caught`].
///
/// # Interrupts
/// `rb_thread_call_without_gvl` checks for pending interrupts before and after
/// the body and RAISES there - a longjmp over this frame and its callers, which
/// skips their destructors: whatever the body made and its callers own leaked
/// on every `Timeout`/`Thread#raise` that landed meanwhile (30 interrupted
/// 5 MB parses once grew a process by ~900 MB). The `2` variant never
/// raises: an interrupt pending at the start makes it return without running
/// the body, and it does not check afterwards. So:
///
/// - The body ran: its result is returned. An interrupt that arrived meanwhile
///   is delivered by Ruby's next check, after the result is a Ruby object that
///   the GC owns - nothing leaks.
/// - It did not run: the interrupt is delivered HERE, under `protect`, so it
///   comes back as `Err` through ordinary Rust returns. If delivering it raised
///   nothing (a trap handler that returned), the call is simply made again.
///
/// A non-local exit already pending (`raw`'s `PENDING_JUMP`) is answered
/// at once, the body not run: releasing the GVL would let this thread run
/// interrupts - a trap handler's Ruby among them - whose raises overwrite the
/// error info Ruby resumes the exit from, and could move the Ruby thread to
/// another native thread, which does not see it pending.
pub fn without_gvl<F: FnOnce() -> R + Send, R>(
    ruby: &crate::rb::Ruby,
    f: F,
) -> Result<R, crate::rb::Error> {
    // SAFETY: no unblock function: Ruby's default.
    unsafe { release(ruby, f, None, core::ptr::null_mut()) }
}

/// What a body run by [`without_gvl_cancellable`] asks to learn whether
/// Ruby wants the thread back: `Thread#kill`, `Thread#raise`, a `Timeout`,
/// a signal, the process exiting.
pub struct Cancel(core::sync::atomic::AtomicBool);

impl Cancel {
    /// Whether Ruby has asked the body to stop. A load of one atomic, cheap
    /// enough for a loop to ask every few thousand steps.
    #[inline]
    pub fn requested(&self) -> bool {
        self.0.load(core::sync::atomic::Ordering::Relaxed)
    }
}

/// [`without_gvl`] for a body that can stop part-way: Ruby's request to
/// have the thread back sets the [`Cancel`] the body is lent, and the body
/// asks it as it goes and returns early when it is set - with whatever
/// answer it gives for "stopped" (an `Err` of its own, say). Without one,
/// [`without_gvl`]'s body runs to its end before an interrupt takes effect,
/// however long that is.
///
/// Once the body has returned, a request that came is delivered here, as
/// [`without_gvl`] delivers one that came first: the exception is the
/// `Err`. Ruby asks for the thread back for more than a stop, though - a
/// `Thread#wakeup`, a `Thread#raise` that `Thread.handle_interrupt` holds
/// back, a trap handler that returns - and then delivering raises nothing.
/// The body's "stopped" answer is no answer, so the body is run AGAIN, from
/// the start: it is `FnMut`, and must be one that can be cut short and run
/// afresh (a parse of a copied source, say). A body that was not asked to
/// stop is run once.
pub fn without_gvl_cancellable<F: FnMut(&Cancel) -> R + Send, R>(
    ruby: &crate::rb::Ruby,
    mut f: F,
) -> Result<R, crate::rb::Error> {
    unsafe extern "C" fn unblock(p: *mut c_void) {
        crate::no_unwind::must_not_unwind::<crate::no_unwind::GvlUnblock, _>(|| {
            // SAFETY: `p` is the `Cancel` on `without_gvl_cancellable`'s frame,
            // which outlives the blocking region Ruby calls this inside.
            let cancel = unsafe { &*(p as *const Cancel) };
            cancel.0.store(true, core::sync::atomic::Ordering::Relaxed);
        });
    }
    loop {
        let cancel = Cancel(core::sync::atomic::AtomicBool::new(false));
        let data = &cancel as *const Cancel as *mut c_void;
        // SAFETY: `unblock` only stores to the atomic behind `data`, the
        // `Cancel` on this frame, which lives past the call; it runs nothing
        // else.
        let out = unsafe { release(ruby, || f(&cancel), Some(unblock), data) }?;
        if !cancel.requested() {
            return Ok(out);
        }
        crate::raw::thread_check_ints(ruby)?;
        /* Asked to stop, and nothing to deliver: the answer may be the
         * body's "stopped", so it is dropped and the body run again. */
    }
}

/// [`without_gvl`] with `ubf` as the unblock function, given `ubf_data`.
///
/// # Safety
///
/// `ubf` (when given) is safe to call from another thread, with `ubf_data`,
/// at any time while the body runs, and unwinds into no C frame.
unsafe fn release<F: FnOnce() -> R + Send, R>(
    ruby: &crate::rb::Ruby,
    f: F,
    ubf: Option<unsafe extern "C" fn(*mut c_void)>,
    ubf_data: *mut c_void,
) -> Result<R, crate::rb::Error> {
    if let Some(exit) = crate::raw::pending_exit() {
        return Err(exit);
    }
    struct Slot<F, R> {
        f: Option<F>,
        out: Option<R>,
        panic: crate::caught::PanicLatch,
    }

    unsafe extern "C" fn run<F: FnOnce() -> R, R>(p: *mut c_void) -> *mut c_void {
        crate::no_unwind::must_not_unwind::<crate::no_unwind::GvlBody, _>(|| {
            // SAFETY: `p` is the `&mut Slot` passed below, live for this call.
            let slot = unsafe { &mut *(p as *mut Slot<F, R>) };
            /* Never a panic here: this frame is Ruby's C, outside the guard
             * below, so one would abort the process. The body is present on
             * the first run; if it somehow were not, `out` stays None and the
             * caller reports that under the GVL. */
            let Some(f) = slot.f.take() else {
                return core::ptr::null_mut();
            };
            /* Catch here rather than let the panic reach Ruby's C frame: `out`
             * simply stays None, and the caller re-raises once the GVL is
             * back. */
            let out = &mut slot.out;
            slot.panic.guard((), || *out = Some(f()));
            core::ptr::null_mut()
        })
    }

    let mut slot = Slot {
        f: Some(f),
        out: None,
        panic: crate::caught::PanicLatch::new(),
    };
    loop {
        // SAFETY: the trampoline runs `f` at most once and returns; the unblock
        // function is the caller's, by this function's contract, or Ruby's
        // default (`None`). This variant raises nothing (see above), so no
        // Rust frame is jumped.
        unsafe {
            nupur_sys::non_raising::rb_thread_call_without_gvl2(
                ruby.sys(),
                Some(run::<F, R>),
                &mut slot as *mut Slot<F, R> as *mut c_void,
                ubf,
                ubf_data,
            );
        }
        /* Back under the GVL and out of the C frame: safe to unwind from here. */
        slot.panic.resume();
        if let Some(out) = slot.out.take() {
            return Ok(out);
        }
        if slot.f.is_none() {
            /* It ran and neither answered nor panicked - which `run` cannot do. */
            return Err(crate::rb::error::internal_error(
                "the GVL-released body ran without a result",
            ));
        }
        /* An interrupt was pending, so the body never started: deliver it. */
        crate::raw::thread_check_ints(ruby)?;
    }
}
