//! Reading a Hash's pairs: the one walk of a Hash, which latches a panic
//! rather than let it unwind into `rb_hash_foreach`'s C frames.

#![forbid(unsafe_code)]

use crate::rb::{Error, RArray, RHash, Ruby, Value};

/// A step of [`foreach_seq`]'s walk.
#[derive(Clone, Copy)]
pub enum Step {
    /// Hash `i` is about to be walked.
    Begin(usize),
    /// A pair of the Hash being walked.
    Pair(Value, Value),
    /// Hash `i` was walked whole.
    End(usize),
}

/// Several Hashes walked in turn - each as [`hash_foreach`] walks one - in
/// one protected call rather than one a Hash: for a writer of an Array of
/// Hashes, which pays that call for each. `f` is told where each Hash
/// begins and ends and given its pairs; `Ok(false)` stops the walk there (at
/// a `Begin`, before that Hash), and the first `Err` stops it and is
/// returned. `Ok(n)`: the first `n` Hashes were walked whole and `f`
/// answered `Ok(true)` at each one's `End` - a Hash whose pair or `End`
/// answered `false` is walked but not counted.
///
/// A begin or an end is visited between the Hashes' walks, so `f` may do
/// there what it does between [`hash_foreach`] calls, Ruby code included -
/// which may change what it walks next: a writer reading a live Array asks
/// it again at each `Begin`, and stops there when it changed.
pub fn foreach_seq(
    ruby: &Ruby,
    hashes: &[RHash],
    mut f: impl FnMut(Step) -> Result<bool, Error>,
) -> Result<usize, Error> {
    let mut failed: Option<Error> = None;
    let done = crate::raw::hashes_foreach(ruby, hashes, &mut |step| match f(step) {
        Ok(go) => go,
        Err(e) => {
            failed = Some(e);
            false
        }
    })?;
    if failed.is_none() {
        return Ok(done);
    }
    failed.map_or(Ok(done), Err)
}

/// `h`'s pairs, each handed to `f` in turn; the first `Err` stops the walk
/// and is returned.
///
/// Over `crate::raw::hash_foreach`, which latches a panic in `f` rather
/// than let it unwind into `rb_hash_foreach`'s C frames, and resumes it once
/// they are gone, where the method's trampoline makes it the internal error.
/// `f`'s own error is kept here rather than raised from inside the walk.
/// `RHash` has no walk of its own, so this is the one way an extension walks
/// a Hash.
pub fn hash_foreach(
    h: RHash,
    mut f: impl FnMut(Value, Value) -> Result<(), Error>,
) -> Result<(), Error> {
    let mut failed: Option<Error> = None;
    crate::raw::hash_foreach(
        h,
        &mut |k, v| match f(Value::from_sys(k), Value::from_sys(v)) {
            Ok(()) => true,
            Err(e) => {
                failed = Some(e);
                false
            }
        },
    )?;
    /* Asked first, so a walk that did not fail moves no `Error`. */
    if failed.is_none() {
        return Ok(());
    }
    failed.map_or(Ok(()), Err)
}

/// `h`'s key-value pairs, copied out before any of them is used.
///
/// Read from the Hash itself, not through a `to_a` a subclass can redefine (a
/// non-pair tripped an `expect`), and handed out only after the walk, so a
/// caller's use of them - which allocates - is outside the iteration. The copy runs no Ruby code of the caller's; the
/// Array holding it is a Ruby object on this frame, so the GC sees it.
pub fn each_pair(
    ruby: &Ruby,
    h: RHash,
    mut f: impl FnMut(Value, Value) -> Result<(), Error>,
) -> Result<(), Error> {
    let capa = h
        .len()
        .checked_mul(2)
        .ok_or_else(|| crate::rb::error::arg_error("hash too large"))?;
    let pairs: RArray = crate::build::ary(ruby, capa)?;
    hash_foreach(h, |k, v| {
        crate::build::push(pairs, k)?;
        crate::build::push(pairs, v)
    })?;
    for i in (0..pairs.len()).step_by(2) {
        f(pairs.entry(i), pairs.entry(i + 1))?;
    }
    Ok(())
}
