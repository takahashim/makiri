//! A stack of values ([`Stack`]): the first in a buffer of its own, on the
//! native stack where its owner keeps it, then in a Ruby Array of its own,
//! which the GC marks, so it may grow past any buffer on the native stack.
//! A run of C calls over it, in one protected call, holds it as a
//! [`Frame`], which hands out values only as a slice below its top.
//!
//! The Array is hidden (`rb_obj_hide`: no Ruby code can find it), never
//! shown, and write-barrier unprotected (`rb_gc_writebarrier_unprotect`:
//! the GC rescans it whole, so a value is stored into its buffer as a plain
//! store). Its length is its capacity, the slots past what its owner has
//! pushed holding `nil` or a value left from before. Its owner keeps it on
//! the native stack, where the GC's scan pins it: a GC moves neither the
//! Array nor its buffer (embedded in it, or malloc'd); only its growth
//! moves the buffer.

#![allow(unsafe_code)]

use core::marker::PhantomData;
use core::mem::MaybeUninit;

use crate::kind::Ary;
use crate::protect::Protected;
use crate::value::Value;

/// The fewest slots a stack starts with.
const FIRST: usize = 16;

/// A stack this small starts as an Array of `nil`s, made in one call.
const SMALL: usize = 64;

/// The most slots a stack grows to: 2^24, as [`raising::rb_ary_new_capa`]
/// holds an Array's room - 128MB of values.
///
/// [`raising::rb_ary_new_capa`]: crate::raising::rb_ary_new_capa
pub const MAX: usize = 1 << 24;

mod spill {
    use super::*;

    /// Where a [`Stack`] keeps its values past its own buffer: the Array
    /// ([`ValueStack`]), or a test's buffer on the heap, so that Miri runs
    /// the stack without a Ruby. Unnameable outside this module.
    pub trait Spill: Sized {
        /// At least `need` slots, every one holding a value.
        fn new(inside: &Protected, need: usize) -> Self;
        /// Room for at least `need` slots, the slots held keeping their
        /// values; `false`, and nothing changed, past [`MAX`]. The buffer
        /// may move: `parts` is to be read again.
        fn grow(&mut self, inside: &Protected, need: usize) -> bool;
        /// The slots, and how many there are: each holds a value, and may
        /// be read and written until `grow`.
        fn parts(&self) -> (*mut Value, usize);
        /// Slot `i`, if there is one.
        fn get(&self, i: usize) -> Option<Value>;
        /// Store `nil` in the slots below `upto`.
        fn forget(&mut self, upto: usize, nil: Value);
    }

    /// The Array, and its buffer and length as last read.
    pub struct ValueStack {
        pub(super) ary: Ary,
        pub(super) base: *mut Value,
        pub(super) cap: usize,
    }
}

use spill::{Spill, ValueStack};

impl ValueStack {
    fn reread(&mut self) {
        /* The stack's own, written through by its owner: unprotected. */
        self.base = crate::non_raising::array_ptr(self.ary).cast_mut();
        self.cap = crate::non_raising::array_len(self.ary);
    }
}

impl Spill for ValueStack {
    /// A stack of at least `need` slots (16 at the fewest, [`MAX`]
    /// at the most), every one `nil`. Raises `NoMemoryError`.
    fn new(inside: &Protected, need: usize) -> ValueStack {
        let first = need.clamp(FIRST, MAX);
        let nil = inside.ruby().qnil();
        /* A small one made of `nil`s at once, its length its capacity; a
         * larger one grown to it. */
        let ary = if first <= SMALL {
            let nils = [nil; SMALL];
            let vals = crate::c_args::CValues::new(&nils[..first]);
            match vals {
                Some(v) => crate::raising::rb_ary_new_from_values(inside, v),
                None => crate::raising::rb_ary_new_capa(inside, 0),
            }
        } else {
            crate::raising::rb_ary_new_capa(inside, crate::int::capacity(first))
        };
        crate::raising::rb_gc_writebarrier_unprotect(inside, ary.as_value());
        // SAFETY: the Array made just now, which nothing else holds: hidden,
        // it is never shown; unprotected, every store into it is seen by the
        // GC's rescan. Grown to its room, `nil` filled: unfrozen, and the
        // length within `ARY_MAX_SIZE`.
        unsafe {
            crate::non_raising::rb_obj_hide(ary.as_value());
            if first > SMALL {
                crate::raising::rb_ary_resize(inside, ary, crate::int::capacity(first));
            }
        }
        let mut s = ValueStack {
            ary,
            base: core::ptr::null_mut(),
            cap: 0,
        };
        s.reread();
        s
    }

    #[inline(always)]
    fn parts(&self) -> (*mut Value, usize) {
        (self.base, self.cap)
    }

    /// Raises `NoMemoryError`.
    fn grow(&mut self, inside: &Protected, need: usize) -> bool {
        if need <= self.cap {
            return true;
        }
        if need > MAX {
            return false;
        }
        let to = need.max(self.cap.saturating_mul(2)).min(MAX);
        // SAFETY: the stack's own Array, never frozen (hidden: no Ruby code
        // has it); a length within `MAX`, below `ARY_MAX_SIZE`.
        unsafe { crate::raising::rb_ary_resize(inside, self.ary, crate::int::capacity(to)) };
        self.reread();
        true
    }

    #[inline(always)]
    fn get(&self, i: usize) -> Option<Value> {
        // SAFETY: `i < cap`, a slot of the buffer.
        (i < self.cap).then(|| unsafe { self.base.add(i).read() })
    }

    /// So what the slots held is not kept alive through a stale reference
    /// to the Array.
    fn forget(&mut self, upto: usize, nil: Value) {
        let n = upto.min(self.cap);
        for i in 0..n {
            // SAFETY: `i < cap`, a slot of the buffer; unprotected, a plain
            // store.
            unsafe { self.base.add(i).write(nil) };
        }
    }
}

/// A stack of values: its first `N` in a buffer inside it - not cleared as
/// it is made, a slot read only once written - and past that in a hidden
/// Array of its own ([`MAX`] at the most). Its owner keeps it on the native
/// stack, where the GC's scan finds the values in its buffer and pins the
/// Array, whose buffer a [`Frame`] writes through.
pub struct Stack<const N: usize, B: Spill = ValueStack> {
    small: [MaybeUninit<Value>; N],
    /// The slots of `small` written: every one below it.
    init: usize,
    big: Option<B>,
    top: usize,
    /// The most values held since the stack was last empty, for
    /// [`truncate`](Self::truncate) to forget.
    high: usize,
}

impl<const N: usize, B: Spill> Default for Stack<N, B> {
    fn default() -> Self {
        Self::new()
    }
}

impl<const N: usize, B: Spill> Stack<N, B> {
    #[inline(always)]
    pub const fn new() -> Self {
        Stack {
            small: [const { MaybeUninit::uninit() }; N],
            init: 0,
            big: None,
            top: 0,
            high: 0,
        }
    }

    /// How many values it holds.
    #[inline(always)]
    pub fn len(&self) -> usize {
        self.top
    }

    #[inline(always)]
    pub fn is_empty(&self) -> bool {
        self.top == 0
    }

    /// The value at `i`, if it is below the top.
    #[inline]
    pub fn get(&self, i: usize) -> Option<Value> {
        if i >= self.top {
            return None;
        }
        match &self.big {
            Some(big) => big.get(i),
            None if i < self.init => {
                let slot = *self.small.get(i)?;
                // SAFETY: below `init`, so written.
                Some(unsafe { slot.assume_init() })
            }
            None => None,
        }
    }

    /// Drop the values from `len` on. Emptied, the slots of the Array it
    /// wrote to are set to `nil`: a stale reference to the Array left on the
    /// native stack then keeps no value it held alive.
    pub fn truncate(&mut self, len: usize, nil: Value) {
        if len < self.top {
            self.top = len;
        }
        if self.top == 0 {
            if let Some(big) = self.big.as_mut() {
                big.forget(self.high, nil);
            }
            self.high = 0;
        }
    }

    /// The stack, held for a run of C calls: [`Frame::finish`] leaves the
    /// top where the run did. A run cut short by a raise leaves it where it
    /// was, every slot below it still one written, and the next
    /// [`truncate`](Self::truncate) to nothing forgets every slot.
    #[inline(always)]
    pub fn frame(&mut self) -> Frame<'_, B> {
        let Stack {
            small,
            init,
            big,
            top,
            high,
        } = self;
        /* The small buffer is reached only through `base` while the frame
         * is out; the other fields, each borrowed on its own. */
        /* Every slot below the top holds a value: on the small buffer,
         * those below `init`, and the frame writes each slot it pushes to. */
        let (base, cap, held) = match big {
            Some(b) => {
                let (base, cap) = b.parts();
                (base, cap, cap)
            }
            None => (small.as_mut_ptr().cast::<Value>(), N, (*init).min(N)),
        };
        let held = (*top).min(held);
        /* Until `finish`, every slot is taken as written: a run a raise
         * cuts short leaves no word of how high it went. */
        let high_before = core::mem::replace(high, usize::MAX);
        Frame {
            high_before,
            init,
            big,
            top_out: top,
            high,
            base,
            cap,
            top: held,
            peak: held,
            _buf: PhantomData,
        }
    }
}

/// A [`Stack`] held for a run of C calls, inside one protected call: it
/// pushes values and lends those on top, as the C array a call takes, until
/// [`finish`](Self::finish). Its buffer moves only as it makes room, which
/// takes it whole (`&mut`), so no slice it lent is out then.
pub struct Frame<'s, B: Spill = ValueStack> {
    init: &'s mut usize,
    big: &'s mut Option<B>,
    top_out: &'s mut usize,
    high: &'s mut usize,
    /// The stack's `high` before the frame.
    high_before: usize,
    base: *mut Value,
    /// The slots of the buffer.
    cap: usize,
    /// The values held: every slot below it holds one.
    top: usize,
    /// The most it held before a [`cut`](Self::cut): the slots a run wrote,
    /// for [`Stack::truncate`] to forget.
    peak: usize,
    _buf: PhantomData<&'s mut [Value]>,
}

/// [`Frame`]'s refusal: past [`MAX`].
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Past;

impl<B: Spill> Frame<'_, B> {
    /// How many values it holds.
    #[inline(always)]
    pub fn len(&self) -> usize {
        self.top
    }

    #[inline(always)]
    pub fn is_empty(&self) -> bool {
        self.top == 0
    }

    /// Room for `k` more on top, the buffer read again if it moved: the
    /// top they make, which the caller sets once it has written them - so
    /// no add of its own is left to check (an overflow check is a panic
    /// path, and a frame runs inside a protected call, which must not
    /// unwind).
    #[inline(always)]
    fn room(&mut self, inside: &Protected, k: usize) -> Result<usize, Past> {
        let need = self.top.checked_add(k).ok_or(Past)?;
        if need > self.cap {
            self.spill(inside, need)?;
        }
        Ok(need)
    }

    /// Room for `need` values: the Array grown, or made - twice the small
    /// buffer at the least - and the values on top copied into it.
    #[inline(never)]
    fn spill(&mut self, inside: &Protected, need: usize) -> Result<(), Past> {
        match self.big {
            Some(st) => {
                if !st.grow(inside, need) {
                    return Err(Past);
                }
                (self.base, self.cap) = st.parts();
            }
            None => {
                if need > MAX {
                    return Err(Past);
                }
                let st = self
                    .big
                    .insert(B::new(inside, need.max(self.cap.saturating_mul(2))));
                let (base, cap) = st.parts();
                // SAFETY: the `top <= cap` values of the small buffer, every
                // one written, into the Array's, unprotected (plain stores);
                // the two are apart.
                unsafe { core::ptr::copy_nonoverlapping(self.base.cast_const(), base, self.top) };
                (self.base, self.cap) = (base, cap);
            }
        }
        Ok(())
    }

    /// Push `v`.
    #[inline(always)]
    pub fn push(&mut self, inside: &Protected, v: Value) -> Result<(), Past> {
        let top = self.room(inside, 1)?;
        // SAFETY: `top < cap`, inside the buffer.
        unsafe { self.base.add(self.top).write(v) };
        self.top = top;
        Ok(())
    }

    /// Push `src`, by a copy.
    #[inline(always)]
    pub fn give(&mut self, inside: &Protected, src: &[Value]) -> Result<(), Past> {
        let k = src.len();
        let top = self.room(inside, k)?;
        // SAFETY: `top + k <= cap`, inside the buffer, which `src` - borrowed
        // apart from this frame - is no part of. Copied four, then two, then
        // one at a time: sizes the compiler knows, no call to `memcpy`.
        unsafe {
            let (mut from, mut to, mut left) = (src.as_ptr(), self.base.add(self.top), k);
            while left >= 4 {
                core::ptr::copy_nonoverlapping(from, to, 4);
                (from, to, left) = (from.add(4), to.add(4), left - 4);
            }
            if left >= 2 {
                core::ptr::copy_nonoverlapping(from, to, 2);
                (from, to, left) = (from.add(2), to.add(2), left - 2);
            }
            if left == 1 {
                to.write(from.read());
            }
        }
        self.top = top;
        Ok(())
    }

    /// The `n` values on top, bottom first, if it holds them: lent until
    /// the frame is next changed, kept where the GC sees them meanwhile.
    #[inline(always)]
    pub fn top_values(&self, n: usize) -> Option<&[Value]> {
        let from = self.top.checked_sub(n)?;
        // SAFETY: `from + n = top <= cap`: slots of the buffer, every one
        // holding a value, unchanged while `&self` is lent.
        Some(unsafe { core::slice::from_raw_parts(self.base.add(from).cast_const(), n) })
    }

    /// The value on top, if it holds one.
    #[inline(always)]
    pub fn last(&self) -> Option<Value> {
        self.top_values(1).and_then(|v| v.first().copied())
    }

    /// Drop the `n` values on top: `false`, and nothing dropped, if it does
    /// not hold them.
    #[inline(always)]
    pub fn cut(&mut self, n: usize) -> bool {
        match self.top.checked_sub(n) {
            Some(from) => {
                self.peak = self.peak.max(self.top);
                self.top = from;
                true
            }
            None => false,
        }
    }

    /// Leave the stack's top where the run did, and say where.
    #[inline(always)]
    pub fn finish(self) -> usize {
        if self.big.is_none() {
            *self.init = (*self.init).max(self.top);
        }
        *self.top_out = self.top;
        *self.high = self.high_before.max(self.peak).max(self.top);
        self.top
    }
}

/// The stack's own logic - its small buffer, the spill past it, a frame's
/// pushes, copies and loans, and what is readable after - run without a
/// Ruby, so that Miri checks its pointers: a heap buffer stands in for the
/// Array, and moves on every growth as the Array's may. Run under Miri by
/// `rake miri`.
#[cfg(test)]
mod tests {
    #![allow(clippy::disallowed_methods)] /* test buffers and inputs */
    use super::*;

    /// The Array's stand-in: a heap buffer, every slot holding a value,
    /// replaced by a new one on every growth.
    struct HeapSpill {
        buf: *mut [Value],
    }

    impl HeapSpill {
        fn alloc(n: usize, fill: &[Value]) -> *mut [Value] {
            let mut v = vec![word(0); n];
            v[..fill.len()].copy_from_slice(fill);
            Box::into_raw(v.into_boxed_slice())
        }

        fn slots(&self) -> &[Value] {
            // SAFETY: the buffer `alloc` made, owned here.
            unsafe { &*self.buf }
        }
    }

    impl Drop for HeapSpill {
        fn drop(&mut self) {
            // SAFETY: the buffer `alloc` made, freed once.
            drop(unsafe { Box::from_raw(self.buf) });
        }
    }

    impl Spill for HeapSpill {
        fn new(_: &Protected, need: usize) -> Self {
            HeapSpill {
                buf: HeapSpill::alloc(need.clamp(FIRST, MAX), &[]),
            }
        }

        fn grow(&mut self, _: &Protected, need: usize) -> bool {
            let cap = self.slots().len();
            if need <= cap {
                return true;
            }
            if need > MAX {
                return false;
            }
            let to = need.max(cap.saturating_mul(2)).min(MAX);
            let moved = HeapSpill::alloc(to, self.slots());
            // SAFETY: the old buffer, freed once; replaced at once.
            drop(unsafe { Box::from_raw(self.buf) });
            self.buf = moved;
            true
        }

        fn parts(&self) -> (*mut Value, usize) {
            (self.buf.cast::<Value>(), self.slots().len())
        }

        fn get(&self, i: usize) -> Option<Value> {
            self.slots().get(i).copied()
        }

        fn forget(&mut self, upto: usize, nil: Value) {
            let (base, cap) = self.parts();
            for i in 0..upto.min(cap) {
                // SAFETY: `i < cap`, a slot of the buffer.
                unsafe { base.add(i).write(nil) };
            }
        }
    }

    /// A value of its own word, never read as an object: a Fixnum's bits.
    fn word(n: usize) -> Value {
        // SAFETY: a Fixnum's bits, which no test reads as an object.
        unsafe { Value::from_raw((n << 1 | 1) as rb_sys::VALUE) }
    }

    fn words(vs: &[Value]) -> Vec<rb_sys::VALUE> {
        vs.iter().map(|v| v.as_raw()).collect()
    }

    type Small = Stack<4, HeapSpill>;

    /// Every value of `st` matches `model`, and nothing past it is held.
    fn check(st: &Small, model: &[Value]) {
        assert_eq!(st.len(), model.len());
        for (i, m) in model.iter().enumerate() {
            assert_eq!(st.get(i).map(|v| v.as_raw()), Some(m.as_raw()), "slot {i}");
        }
        assert!(st.get(model.len()).is_none());
    }

    #[test]
    fn a_frame_on_the_small_buffer_lends_what_it_pushed() {
        let inside = Protected::for_test();
        let mut st = Small::new();
        assert!(st.get(0).is_none());
        let mut f = st.frame();
        assert!(f.top_values(1).is_none() && f.last().is_none());
        f.push(&inside, word(1)).unwrap();
        f.give(&inside, &[word(2), word(3)]).unwrap();
        assert_eq!(words(f.top_values(2).unwrap()), words(&[word(2), word(3)]));
        assert!(f.top_values(4).is_none());
        assert!(f.cut(2));
        assert!(!f.cut(2), "more than it holds");
        assert_eq!(f.last().map(|v| v.as_raw()), Some(word(1).as_raw()));
        assert_eq!(f.finish(), 1);
        check(&st, &[word(1)]);
    }

    #[test]
    fn a_spill_keeps_every_value_as_the_buffer_moves() {
        let inside = Protected::for_test();
        let mut st = Small::new();
        let mut model = Vec::new();
        let mut f = st.frame();
        for n in 0..100 {
            f.push(&inside, word(n)).unwrap();
            model.push(word(n));
            assert_eq!(words(f.top_values(model.len()).unwrap()), words(&model));
        }
        f.finish();
        check(&st, &model);
    }

    #[test]
    fn a_copy_of_each_length_crosses_into_the_spill() {
        let inside = Protected::for_test();
        for start in 0..4 {
            for k in 0..9 {
                let mut st = Small::new();
                let src: Vec<Value> = (0..start + k).map(word).collect();
                let mut f = st.frame();
                f.give(&inside, &src[..start]).unwrap();
                f.give(&inside, &src[start..]).unwrap();
                assert_eq!(words(f.top_values(src.len()).unwrap()), words(&src));
                f.finish();
                check(&st, &src);
            }
        }
    }

    #[test]
    fn frames_in_turn_see_what_the_last_left_and_truncate_forgets() {
        let inside = Protected::for_test();
        let mut st = Small::new();
        let mut model: Vec<Value> = Vec::new();
        /* A small step generator: the same run every time. */
        let mut seed = 0x2545_f491_u32;
        let mut next = move |m: u32| {
            seed ^= seed << 13;
            seed ^= seed >> 17;
            seed ^= seed << 5;
            (seed % m) as usize
        };
        let mut n = 0;
        for _ in 0..12 {
            let mut f = st.frame();
            assert_eq!(f.len(), model.len());
            for _ in 0..25 {
                match next(4) {
                    0 => {
                        n += 1;
                        f.push(&inside, word(n)).unwrap();
                        model.push(word(n));
                    }
                    1 => {
                        let k = next(6);
                        let src: Vec<Value> = (0..k).map(|i| word(n + 1 + i)).collect();
                        n += k;
                        f.give(&inside, &src).unwrap();
                        model.extend_from_slice(&src);
                    }
                    2 => {
                        let k = next(5);
                        match f.top_values(k) {
                            Some(top) => {
                                assert_eq!(words(top), words(&model[model.len() - k..]));
                                assert!(f.cut(k));
                                model.truncate(model.len() - k);
                            }
                            None => assert!(k > model.len()),
                        }
                    }
                    _ => {
                        let last = f.last().map(|v| v.as_raw());
                        assert_eq!(last, model.last().map(|v| v.as_raw()));
                    }
                }
            }
            f.finish();
            check(&st, &model);
        }
        let nil = word(0);
        st.truncate(0, nil);
        check(&st, &[]);
        if let Some(big) = &st.big {
            assert!(big.slots().iter().all(|v| v.as_raw() == nil.as_raw()));
        }
    }

    /// A frame dropped unfinished - as a raise's `longjmp` leaves one -
    /// leaves the top where it was, and every slot to be forgotten.
    #[test]
    fn an_unfinished_frame_leaves_every_slot_to_forget() {
        let inside = Protected::for_test();
        let mut st = Small::new();
        let model: Vec<Value> = (0..3).map(word).collect();
        let mut f = st.frame();
        f.give(&inside, &model).unwrap();
        f.finish();
        {
            let mut f = st.frame();
            for n in 10..40 {
                f.push(&inside, word(n)).unwrap();
            }
            assert!(f.cut(30));
        }
        check(&st, &model);
        let nil = word(0);
        st.truncate(0, nil);
        if let Some(big) = &st.big {
            assert!(big.slots().iter().all(|v| v.as_raw() == nil.as_raw()));
        }
    }

    /// A small xorshift: the same run for a seed, so a failure names it.
    struct Rng(u64);

    impl Rng {
        fn below(&mut self, m: usize) -> usize {
            self.0 ^= self.0 << 13;
            self.0 ^= self.0 >> 7;
            self.0 ^= self.0 << 17;
            usize::try_from(self.0 % u64::try_from(m).unwrap_or(u64::MAX)).unwrap_or(0)
        }
    }

    /// Random runs of frames - finished, abandoned as a raise leaves one,
    /// and cut by `truncate` to any length - agree with a `Vec` at every
    /// step, and whenever the stack is emptied no slot of the Array still
    /// holds a value (a stale reference to it would keep that alive).
    #[test]
    fn random_runs_agree_with_a_vec_and_retain_nothing_once_emptied() {
        let inside = Protected::for_test();
        let nil = word(0);
        let seeds: u64 = if cfg!(miri) { 4 } else { 300 };
        for seed in 1..=seeds {
            let mut rng = Rng(seed.wrapping_mul(0x9e37_79b9_7f4a_7c15) | 1);
            let mut st = Small::new();
            let mut model: Vec<Value> = Vec::new();
            let mut n = 0;
            for round in 0..if cfg!(miri) { 6 } else { 30 } {
                let ctx = format!("seed {seed} round {round}");
                let abandoned = rng.below(4) == 0;
                let mut run = model.clone();
                let mut f = st.frame();
                assert_eq!(f.len(), run.len(), "{ctx}");
                for _ in 0..rng.below(40) {
                    match rng.below(5) {
                        0 => {
                            n += 1;
                            f.push(&inside, word(n)).unwrap();
                            run.push(word(n));
                        }
                        1 => {
                            let k = rng.below(70);
                            let src: Vec<Value> = (0..k).map(|i| word(n + 1 + i)).collect();
                            n += k;
                            f.give(&inside, &src).unwrap();
                            run.extend_from_slice(&src);
                        }
                        2 => {
                            let k = rng.below(9);
                            assert_eq!(f.cut(k), k <= run.len(), "{ctx}");
                            if k <= run.len() {
                                run.truncate(run.len() - k);
                            }
                        }
                        3 => assert_eq!(
                            f.last().map(|v| v.as_raw()),
                            run.last().map(|v| v.as_raw()),
                            "{ctx}"
                        ),
                        _ => {
                            let k = rng.below(run.len() + 2);
                            assert_eq!(
                                f.top_values(k).map(words),
                                (k <= run.len()).then(|| words(&run[run.len() - k..])),
                                "{ctx}"
                            );
                        }
                    }
                    assert_eq!(f.len(), run.len(), "{ctx}");
                }
                if abandoned {
                    /* Not finished, as a raise leaves it: the frame has no Drop, so its
                     * borrow of the stack ends here. */
                    let _unfinished = f;
                    /* The top stays; the slots below it may have been
                     * written over (a cut, then pushes), each still one
                     * written: take what they hold. */
                    assert_eq!(st.len(), model.len(), "{ctx}");
                    model = (0..st.len()).map(|i| st.get(i).unwrap()).collect();
                } else {
                    f.finish();
                    model = run;
                }
                check(&st, &model);
                if rng.below(3) == 0 {
                    let to = rng.below(model.len() + 2);
                    st.truncate(to, nil);
                    model.truncate(to);
                    check(&st, &model);
                    if model.is_empty() {
                        if let Some(big) = &st.big {
                            assert!(
                                big.slots().iter().all(|v| v.as_raw() == nil.as_raw()),
                                "{ctx}"
                            );
                        }
                    }
                }
            }
            st.truncate(0, nil);
            if let Some(big) = &st.big {
                assert!(
                    big.slots().iter().all(|v| v.as_raw() == nil.as_raw()),
                    "seed {seed}"
                );
            }
        }
    }
}
