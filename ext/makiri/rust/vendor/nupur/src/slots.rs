//! Fixed buffers of `Copy` values whose slots never written stay
//! uninitialized: one of thousands on the stack costs nothing to make,
//! where an initialized one is cleared on every call that makes it.
//! [`Slots`], filled from the front - a `Program`'s steps (the `machine`
//! feature) - and [`Sparse`], written in any order: a
//! [`Table`](crate::stack::Table). Ruby-free: what is kept in one is the
//! user's to keep where the GC sees it.

#![allow(unsafe_code)]

use core::mem::MaybeUninit;

/// `N` slots, every one below `init` written.
#[cfg(feature = "machine")]
pub(crate) struct Slots<T: Copy, const N: usize> {
    buf: [MaybeUninit<T>; N],
    /// The slots written: every one below it, never past `N`.
    init: usize,
}

#[cfg(feature = "machine")]
impl<T: Copy, const N: usize> Slots<T, N> {
    #[inline(always)]
    pub(crate) const fn new() -> Self {
        Slots {
            buf: [const { MaybeUninit::uninit() }; N],
            init: 0,
        }
    }

    /// The first `n` values, if they were all written.
    #[inline]
    pub(crate) fn prefix(&self, n: usize) -> Option<&[T]> {
        if n > self.init {
            return None;
        }
        let s: &[MaybeUninit<T>] = self.buf.get(..n)?;
        // SAFETY: every slot below `n <= init` is written, and a
        // `MaybeUninit<T>` is laid out as a `T`.
        Some(unsafe { &*(core::ptr::from_ref(s) as *const [T]) })
    }

    /// Write `t` at `i`, at most one past the slots written: `false`, and
    /// nothing written, past that or past `N`.
    #[inline]
    pub(crate) fn set(&mut self, i: usize, t: T) -> bool {
        if i > self.init {
            return false;
        }
        let Some(slot) = self.buf.get_mut(i) else {
            return false;
        };
        slot.write(t);
        if i == self.init {
            self.init = i + 1;
        }
        true
    }
}

/// `N` slots written in any order, each marked as it is: making one clears
/// its `N` marks, not its slots.
pub(crate) struct Sparse<T: Copy, const N: usize> {
    buf: [MaybeUninit<T>; N],
    /// Whether each slot is written.
    set: [bool; N],
}

impl<T: Copy, const N: usize> Sparse<T, N> {
    #[inline(always)]
    pub(crate) const fn new() -> Self {
        Sparse {
            buf: [const { MaybeUninit::uninit() }; N],
            set: [false; N],
        }
    }

    /// The value at `i`, if it was written.
    #[inline]
    pub(crate) fn get(&self, i: usize) -> Option<T> {
        if !*self.set.get(i)? {
            return None;
        }
        let slot = *self.buf.get(i)?;
        // SAFETY: marked, so written.
        Some(unsafe { slot.assume_init() })
    }

    /// Write `t` at `i`: `false`, and nothing written, past `N`.
    #[inline]
    pub(crate) fn set(&mut self, i: usize, t: T) -> bool {
        let (Some(slot), Some(mark)) = (self.buf.get_mut(i), self.set.get_mut(i)) else {
            return false;
        };
        slot.write(t);
        *mark = true;
        true
    }

    /// Swap the slots `i` and `j`, written or not; nothing past `N`.
    #[inline]
    pub(crate) fn swap(&mut self, i: usize, j: usize) {
        if i < N && j < N {
            self.buf.swap(i, j);
            self.set.swap(i, j);
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[cfg(feature = "machine")]
    #[test]
    fn slots_read_only_what_was_written() {
        let mut s: Slots<u32, 4> = Slots::new();
        assert_eq!(s.prefix(1), None);
        assert!(!s.set(1, 7), "a slot past the first unwritten one");
        assert!(s.set(0, 5) && s.set(1, 6) && s.set(0, 9));
        assert_eq!(s.prefix(2), Some(&[9, 6][..]));
        assert_eq!(s.prefix(3), None);
        assert!(s.set(2, 1) && s.set(3, 2));
        assert!(!s.set(4, 3), "past N");
        assert_eq!(s.prefix(4), Some(&[9, 6, 1, 2][..]));
    }

    #[test]
    fn sparse_reads_only_what_was_written() {
        let mut s: Sparse<u32, 4> = Sparse::new();
        assert_eq!(s.get(2), None);
        assert!(s.set(2, 5));
        assert_eq!(s.get(2), Some(5));
        s.swap(2, 3);
        assert_eq!((s.get(2), s.get(3)), (None, Some(5)));
        s.swap(3, 4);
        assert_eq!(s.get(3), Some(5), "a swap past N does nothing");
        assert!(!s.set(4, 1));
        assert_eq!(s.get(4), None);
    }
}
