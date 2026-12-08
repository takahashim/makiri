//! The GC callbacks Ruby drives for every [`TypedType`](super::TypedType):
//! the one monomorphised bridge from Ruby's collector to [`Payload`].

#![allow(unsafe_code)]

use core::ffi::c_void;

use super::{Envelope, Payload};

/* The GC callbacks below are the crate's only `extern "C"` functions with no
 * panic latch, and deliberately so. They run from Ruby's collector, where
 * there is no frame to raise into: `mark_cb` cannot report a failure without
 * risking premature collection of what it did not mark, and `free_cb` cannot
 * report one without leaking or freeing twice. So a panic here keeps the old
 * behaviour - Rust turns the unwind at the boundary into an abort - which is
 * the honest answer when the alternative is a corrupted heap. Keep their
 * bodies trivial; that is what makes the choice cheap.
 *
 * Each passes over a null data pointer. `rb_data_typed_object_zalloc` makes
 * the object before it allocates a non-embedded type's data, so a failed
 * allocation leaves an object with none; CRuby's collector does not call a
 * callback for it today, but that is its implementation, not its documented
 * contract, and one branch here means nothing rests on it. */

pub(super) unsafe extern "C" fn mark_cb<T: Payload, const N: usize>(ptr: *mut c_void) {
    crate::no_unwind::must_not_unwind::<crate::no_unwind::GcMark, _>(|| {
        if ptr.is_null() {
            return;
        }
        // SAFETY: Ruby hands back the data pointer of an object `wrap_built`
        // made, which holds a live envelope (see `wrap_built`). Only the slots
        // are read: no reference to the payload is made, which a method may be
        // reading when the collector runs.
        let roots = unsafe { core::ptr::addr_of!((*(ptr as *const Envelope<T, N>)).roots).read() };
        for r in roots {
            // SAFETY: this is a dmark callback, in Ruby's mark phase, with the
            // GVL held; a slot holds a live value (or `Qfalse`); and this
            // frame loses nothing to a longjmp (the no_unwind guard's Drop
            // does nothing unless unwinding).
            unsafe { nupur_sys::non_raising::gc_mark_in_dmark(r) };
        }
    })
}

/// Give back what the payload reported, once it is dropped.
///
/// # Safety
/// From a free callback (`gc_give_back_in_dfree`'s contract).
#[inline]
unsafe fn give_back(reported: usize) {
    if reported != 0 {
        let n = nupur_sys::ssize_t::try_from(reported).unwrap_or(nupur_sys::ssize_t::MAX);
        // SAFETY: from a free callback, the caller's contract.
        unsafe { nupur_sys::non_raising::gc_give_back_in_dfree(n) };
    }
}

pub(super) unsafe extern "C" fn free_cb<T: Payload, const N: usize>(ptr: *mut c_void) {
    crate::no_unwind::must_not_unwind::<crate::no_unwind::GcFree, _>(|| {
        if ptr.is_null() {
            return;
        }
        // SAFETY: as `mark_cb`; the object is being collected, so this is its
        // last access - the payload is dropped exactly once, here, and never
        // read again - and the data came from `rb_data_typed_object_zalloc`'s
        // `xcalloc`, so it goes back to `ruby_xfree`, as
        // `TypedData_Make_Struct`'s data does.
        /* Dropped in place, where the payload lived all its life - not a
         * copy on the collector's stack, whose address would be a stranger's
         * to anything the payload registered itself with - and `quietly`: a
         * type whose drop the compiler cannot show unwind-free (a tree's
         * recursive glue) is caught rather than unwound into the collector. */
        unsafe {
            let data = core::ptr::addr_of_mut!((*(ptr as *mut Envelope<T, N>)).data);
            let reported = crate::caught::quietly(0, || (*data).reported_external());
            crate::caught::quietly((), || core::ptr::drop_in_place(data));
            give_back(reported);
            nupur_sys::non_raising::xfree_in_dfree(ptr);
        }
    })
}

pub(super) unsafe extern "C" fn free_embedded_cb<T: Payload, const N: usize>(ptr: *mut c_void) {
    crate::no_unwind::must_not_unwind::<crate::no_unwind::GcFreeEmbedded, _>(|| {
        if ptr.is_null() {
            return;
        }
        // SAFETY: as `free_cb`, for an embeddable type: the payload is dropped
        // in place and the memory is left to Ruby - the object's own slot
        // when it was embedded, and data Ruby frees after this callback when
        // it was not.
        let data = unsafe { core::ptr::addr_of_mut!((*(ptr as *mut Envelope<T, N>)).data) };
        // SAFETY: as above.
        let reported = crate::caught::quietly(0, || unsafe { (*data).reported_external() });
        // SAFETY: as above; the payload is never read again.
        crate::caught::quietly((), || unsafe { core::ptr::drop_in_place(data) });
        // SAFETY: a free callback.
        unsafe { give_back(reported) };
    })
}

/// The bytes the object owns beyond what Ruby counts itself. For a plain
/// type that is the whole envelope, its padding included, and what the
/// payload owns beyond its struct (Ruby counts its slot, not the data it
/// points at); for an embeddable one Ruby counts the envelope - as part of
/// the slot it is embedded in, or by the allocation's own size when it is
/// not - so only what the payload owns beyond its struct is left.
pub(super) unsafe extern "C" fn memsize_cb<T: Payload, const N: usize, const EMBEDDABLE: bool>(
    ptr: *const c_void,
) -> nupur_sys::size_t {
    crate::no_unwind::must_not_unwind::<crate::no_unwind::GcMemsize, _>(|| {
        if ptr.is_null() {
            return 0;
        }
        /* `quietly`: the size is advisory, so a panic in it - an overflow
         * check in a sum, say - answers 0 rather than unwinding into the
         * collector. (Not so for mark: a value left unmarked is freed while
         * still referenced, so it must be unwind-free itself.) */
        // SAFETY: as `mark_cb`.
        let data = unsafe { &(*(ptr as *const Envelope<T, N>)).data };
        let bytes = crate::caught::quietly(0, || {
            let beyond = data.memsize().saturating_sub(core::mem::size_of::<T>());
            if EMBEDDABLE {
                beyond
            } else {
                beyond.saturating_add(core::mem::size_of::<Envelope<T, N>>())
            }
        });
        nupur_sys::size_t::try_from(bytes).unwrap_or(nupur_sys::size_t::MAX)
    })
}
