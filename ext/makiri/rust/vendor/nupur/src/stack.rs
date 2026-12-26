//! What a call makes of its own machine stack: the check an engine's
//! recursion counters ask (`ruby_stack_check`), handed out for a token;
//! clearing the stack below a call, for one whose last run's values would
//! otherwise stay marked there; and a table of values kept on it, where
//! the GC's scan sees them ([`Table`]).

#![forbid(unsafe_code)]

use crate::rb::Ruby;

/// The check "is the current thread's (or Fiber's) Ruby-managed machine stack
/// close to exhausted?" (`ruby_stack_check`), as a plain function pointer for
/// an engine that knows nothing of Ruby to ask from its recursion counters.
///
/// Handed out only for a token. The function reads the calling thread's own
/// stack bounds, so it may be asked from a GVL-released body too (a parse
/// run without the GVL, say); a thread Ruby does not run answers "room
/// left".
pub fn stack_probe(_: &Ruby) -> fn() -> bool {
    stack_low
}

#[cfg_attr(
    dylint_lib = "nupur_lints",
    allow(
        ffi_without_gvl_proof,
        reason = "private: handed out only by `stack_probe`, for a token"
    )
)]
fn stack_low() -> bool {
    /* The pointer outlives the token it was handed out for, so a call can
     * come from a thread Ruby does not run: `ruby_stack_low` answers "room
     * left" there. */
    nupur_sys::non_raising::ruby_stack_low()
}

/// Ruby's margin: `ruby_stack_check` answers "low" this far from the end of
/// the stack (`STACKFRAME_FOR_CALL_CFUNC`, 2048 words).
const MARGIN: usize = 2048 * core::mem::size_of::<usize>();

/// How much deeper than the deepest point Ruby answered "room" a
/// [`StackGuard`] goes before it asks again: well inside the margin.
const STEP: usize = MARGIN / 4;

/// [`stack_probe`]'s check for a recursion that asks it at every level,
/// asking Ruby only as the recursion goes deeper than it has been: past
/// the deepest point where Ruby answered "room" by a quarter of the margin
/// Ruby keeps. A frame no deeper than one Ruby approved has the room that
/// one had, so siblings - the many containers at one depth of a document -
/// ask nothing; asking reads thread-local state, the cost of the check.
///
/// The depth is measured from where the guard was made, on that thread's
/// stack: a guard is not `Send`, and is made where the recursion starts.
pub struct StackGuard {
    base: usize,
    ok: Option<usize>,
    _thread: core::marker::PhantomData<*const ()>,
}

impl StackGuard {
    /// A guard for a recursion that starts in this frame.
    #[inline]
    pub fn new(_: &Ruby) -> StackGuard {
        StackGuard {
            base: stack_here(),
            ok: None,
            _thread: core::marker::PhantomData,
        }
    }

    /// Whether the stack is close to exhausted here, as [`stack_probe`]'s
    /// check answers - asked of Ruby only past the deepest point it
    /// answered "room" by a step.
    #[inline(always)]
    pub fn low(&mut self) -> bool {
        let used = stack_here().abs_diff(self.base);
        if self.ok.is_some_and(|ok| used <= ok.saturating_add(STEP)) {
            return false;
        }
        self.ask(used)
    }

    #[inline(never)]
    fn ask(&mut self, used: usize) -> bool {
        if stack_low() {
            return true;
        }
        self.ok = Some(used);
        false
    }
}

/// Zero up to `bytes` of the machine stack below the caller, stopping
/// where the stack is close to exhausted ([`stack_probe`]'s check).
///
/// Ruby's GC scans the machine stack conservatively: every word between
/// where it stands and the stack's base that looks like an object's
/// address keeps that object. A method that builds a large graph of
/// objects - a parser's document - leaves addresses of it in memory below
/// its frame, in spills and spare slots, and the next call's frames reach
/// that memory without writing every word. Until they do, each GC of that
/// call keeps the last graph whole, though its caller dropped it. Called
/// first, before building its frames there, such a method finds nothing of
/// the last graph below it. Clearing costs about what writing the memory
/// does (some 1us for 64KB): worth it where a run allocates enough to
/// start a GC.
///
/// It goes down a chunk at a time, asking Ruby's check before each, and
/// stops where the check answers "low": a chunk is well inside the margin
/// that check keeps, so the clearing never runs the stack out.
pub fn clear_below(_: &Ruby, bytes: usize) {
    clear_chunks(bytes.div_ceil(CHUNK));
}

/// What [`clear_below`] zeroes per step: a quarter of Ruby's margin.
const CHUNK: usize = MARGIN / 4;

#[inline(never)]
fn clear_chunks(n: usize) {
    if n == 0 || stack_low() {
        return;
    }
    let mut chunk = [0u8; CHUNK];
    core::hint::black_box(&mut chunk);
    clear_chunks(n - 1);
    /* Kept alive past the call, so the call is not made in this frame's
     * place: the next chunk is below this one. */
    core::hint::black_box(&chunk);
}

/// Where the stack is now: the address of a local of this frame.
#[inline(always)]
fn stack_here() -> usize {
    let mark = 0u8;
    core::ptr::addr_of!(mark).addr()
}

/// A table of `N` slots for a call's own stack, each empty until written,
/// written in any order: a cache of the values a call makes, kept where the
/// GC's stack scan sees them. Making one clears a mark a slot, not the
/// slots, so a large table costs a call that uses little of it little: a
/// slot is read only once written.
pub struct Table<T: Copy, const N: usize> {
    slots: crate::slots::Sparse<T, N>,
}

impl<T: Copy, const N: usize> Table<T, N> {
    #[inline(always)]
    pub const fn new() -> Table<T, N> {
        Table {
            slots: crate::slots::Sparse::new(),
        }
    }

    /// The value at `i`: `None` for a slot not written, or past `N`.
    #[inline]
    pub fn get(&self, i: usize) -> Option<T> {
        self.slots.get(i)
    }

    /// Write `t` at `i`: `false`, and nothing written, past `N`.
    #[inline]
    pub fn set(&mut self, i: usize, t: T) -> bool {
        self.slots.set(i, t)
    }

    /// Swap the slots `i` and `j`, written or not: nothing, either past `N`.
    #[inline]
    pub fn swap(&mut self, i: usize, j: usize) {
        self.slots.swap(i, j);
    }
}

impl<T: Copy, const N: usize> Default for Table<T, N> {
    fn default() -> Self {
        Self::new()
    }
}
