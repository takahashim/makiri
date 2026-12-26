//! Releasing the GVL around Ruby-free work.
//!
//! The body runs without the GVL, so it must touch no Ruby state - not a
//! `Value`, not a `Ruby` handle, not anything Ruby owns. It is `Send`, which
//! keeps all of those out of it: they are not. `nupur_sys` makes the call,
//! with its own function and unblock function around the body.

#![forbid(unsafe_code)]

use nupur_sys::non_raising::Released;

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
    release(ruby, f, None)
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
    loop {
        let cancel = Cancel(core::sync::atomic::AtomicBool::new(false));
        let out = release(ruby, || f(&cancel), Some(&cancel.0))?;
        if !cancel.requested() {
            return Ok(out);
        }
        #[cfg_attr(
            dylint_lib = "nupur_lints",
            allow(
                runs_callers_ruby,
                reason = "the interrupt a cancelled body waits to deliver: a trap handler, a Timeout, Thread#raise - Ruby's own, run on this thread as it would be at any blocking call"
            )
        )]
        crate::raw::thread_check_ints(ruby)?;
        /* Asked to stop, and nothing to deliver: the answer may be the
         * body's "stopped", so it is dropped and the body run again. */
    }
}

/// [`without_gvl`], with `cancel` set when Ruby asks for the thread back.
fn release<F: FnOnce() -> R + Send, R>(
    ruby: &crate::rb::Ruby,
    f: F,
    cancel: Option<&core::sync::atomic::AtomicBool>,
) -> Result<R, crate::rb::Error> {
    if let Some(exit) = crate::raw::pending_exit() {
        return Err(exit);
    }
    let mut f = f;
    loop {
        match nupur_sys::non_raising::rb_thread_call_without_gvl2(ruby.sys(), f, cancel) {
            Released::Ran(out) => return Ok(out),
            /* Back under the GVL and out of the C frame: safe to unwind from
             * here. */
            Released::Panicked(payload) => std::panic::resume_unwind(payload),
            Released::NotRun(body) => f = body,
            /* A broken invariant of the layer's, not the body's panic. */
            Released::Lost => {
                return Err(crate::rb::error::internal_error(
                    "the GVL-released body left no outcome",
                ))
            }
        }
        /* An interrupt was pending, so the body never started: deliver it. */
        #[cfg_attr(
            dylint_lib = "nupur_lints",
            allow(
                runs_callers_ruby,
                reason = "the pending interrupt: a trap handler, a Timeout, Thread#raise - Ruby's own, run on this thread as at any blocking call"
            )
        )]
        crate::raw::thread_check_ints(ruby)?;
    }
}
