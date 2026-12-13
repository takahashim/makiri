//! Walking a Hash, or several in turn.

#![forbid(unsafe_code)]

use super::*;

/// `rb_hash_foreach` over `h`, `visit` answering after each pair whether to
/// go on. Raises `RuntimeError` when the Hash is changed in a way the walk
/// cannot survive (a key added or the table rehashed).
///
/// `visit` is Rust called from C, inside `rb_hash_foreach`'s frames, so a
/// panic in it must not unwind into them: `nupur_sys` catches it in its
/// callback - the walk stops - and it is resumed here once the C frames are
/// gone. It never raises either: it answers `false` and the caller keeps its
/// own error.
///
/// `visit` takes the pair as `nupur_sys` hands it (a closure of
/// `nupur_sys` values is one), so the walk's callback reaches it in one
/// indirect call, with nothing between.
pub(crate) fn hash_foreach(
    h: RHash,
    visit: &mut dyn nupur_sys::raising::HashVisit,
) -> Result<(), Error> {
    let gvl_of = h.as_sys();
    let gvl = gvl_of.ruby();
    let h = h.proof();
    let mut latch = crate::caught::PanicLatch::new();
    let mut walk = (visit, &mut latch);
    let walked = call_with(gvl, &mut walk, |inside, (visit, latch)| {
        nupur_sys::raising::rb_hash_foreach(inside, h, *visit, latch.slot());
    });
    /* Out of the C frames: safe to unwind from here. */
    latch.resume();
    walked
}

/// The pairs of one Hash of [`hashes_foreach`]'s walk, handed to its
/// `visit` as `Step::Pair`: `pair` is the function the walk's callback
/// calls, where `F` is inlined for a pair alone, with no branch on the step
/// left in it.
struct Pairs<'a, F> {
    visit: &'a mut F,
    stopped: bool,
}

impl<F: FnMut(crate::hash::Step) -> bool> nupur_sys::raising::HashVisit for Pairs<'_, F> {
    fn pair(&mut self, k: nupur_sys::value::Value, v: nupur_sys::value::Value) -> bool {
        let go = (self.visit)(crate::hash::Step::Pair(
            Value::from_sys(k),
            Value::from_sys(v),
        ));
        self.stopped |= !go;
        go
    }
}

/// `rb_hash_foreach` over each of `hashes` in turn, in one protected call:
/// `visit` is told where each begins and ends (`Step::Begin`, `Step::End`)
/// and given its pairs, and answers whether to go on - `false` at a
/// `Begin` stops before that Hash. The Hashes walked whole, in order.
///
/// The begins and ends are visited from the walk's own loop, between the
/// `rb_hash_foreach` calls, never inside one; a raise (as `hash_foreach`'s:
/// the Hash changed under the walk, the walk nested past what Ruby counts)
/// comes from inside a call, after the pair callback returned, so it leaves
/// over the C frames and that loop's frame alone, which holds only borrows.
/// A panic in `visit` is caught - by `nupur_sys`' callback for a pair, by
/// the latch for a begin or an end - and resumed once the C frames are gone.
pub(crate) fn hashes_foreach<F: FnMut(crate::hash::Step) -> bool>(
    ruby: &Ruby,
    hashes: &[RHash],
    visit: &mut F,
) -> Result<usize, Error> {
    use crate::hash::Step;
    let mut latch = crate::caught::PanicLatch::new();
    let mut walk = (visit, &mut latch);
    let walked = call_with(ruby.sys(), &mut walk, |inside, (visit, latch)| {
        let visit: &mut F = visit;
        let latch: &mut crate::caught::PanicLatch = latch;
        let mut done = 0;
        for (i, h) in hashes.iter().enumerate() {
            if !latch.guard(false, || visit(Step::Begin(i))) {
                break;
            }
            let mut pairs = Pairs {
                visit: &mut *visit,
                stopped: false,
            };
            nupur_sys::raising::rb_hash_foreach(inside, h.proof(), &mut pairs, latch.slot());
            if pairs.stopped || latch.caught() || !latch.guard(false, || visit(Step::End(i))) {
                break;
            }
            done = i + 1;
        }
        done
    });
    /* Out of the C frames: safe to unwind from here. */
    latch.resume();
    walked
}
