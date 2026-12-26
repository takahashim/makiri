//! A TypedData type's `rb_data_type_t`, built where its layout is known:
//! the callbacks, the flags (`VALUE`-typed bits, which only this crate
//! spells), and the check that the callback table is a layout Nupur has
//! read.

#![allow(unsafe_code)]

use core::ffi::c_void;
use core::marker::PhantomData;
use core::ptr::NonNull;

use crate::value::Root;

use rb_sys::{rb_data_type_t, VALUE};

/// A `rb_data_type_t` that can live in a `static`.
///
/// `rb_data_type_t` holds raw pointers, so it is not `Sync`; these are set at
/// compile time and never written. `repr(transparent)` keeps the layout exactly
/// `rb_data_type_t`, which is what `rb_data_typed_object_wrap` reads.
#[repr(transparent)]
pub struct DataType(rb_data_type_t);

// SAFETY: the contents are set once at compile time and never mutated. Ruby
// reads them from whichever thread holds the GVL.
unsafe impl Sync for DataType {}

/* The table of callbacks, in pointer-sized words: 5 up to Ruby 4.0 (dmark,
 * dfree, dsize, dcompact, reserved[1]) and 12 from 4.1 (+ handle_weak_references,
 * reserved[7]). Zero-initialising it is right for a layout whose extra words
 * are all optional callbacks or zero-filled reserve - which only someone who
 * has read the new header knows - so any other size stops the build here
 * instead of shipping a table nobody has checked. */
const FUNCTION_TABLE_WORDS: usize =
    size_of::<rb_sys::rb_data_type_struct__bindgen_ty_1>() / size_of::<usize>();
const _: () = assert!(
    FUNCTION_TABLE_WORDS == 5 || FUNCTION_TABLE_WORDS == 12,
    "rb_data_type_t's callback table has a layout nupur has not read: check Ruby's \
     include/ruby/internal/core/rtypeddata.h, then list its size here"
);

/// What a type's objects are, for Ruby: the flags of its `rb_data_type_t`,
/// as the choices a type has rather than bits.
///
/// Every type is freed at once when its object is collected
/// (`RUBY_TYPED_FREE_IMMEDIATELY`: the free callback only drops and frees,
/// which needs no deferral). What a type chooses is whether its data may be
/// embedded in the object's own slot (`RUBY_TYPED_EMBEDDABLE`), and whether
/// a frozen object may be shared between Ractors
/// (`RUBY_TYPED_FROZEN_SHAREABLE`). A shareable object can be read from two
/// Ractors at once, so only a payload that is `Sync` may choose it - which
/// Nupur's `TypedType::shareable` holds by its bound; without the flag Ruby
/// refuses to make an object shareable.
#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub(crate) struct DataFlags {
    embeddable: bool,
    shareable: bool,
}

impl DataFlags {
    /// Data apart from the object, in a block of its own.
    pub const SEPARATE: DataFlags = DataFlags {
        embeddable: false,
        shareable: false,
    };
    /// Data that Ruby may embed in the object's own slot.
    pub const EMBEDDABLE: DataFlags = DataFlags {
        embeddable: true,
        shareable: false,
    };

    /// These flags, and a frozen object of the type shareable between
    /// Ractors.
    pub const fn frozen_shareable(self) -> DataFlags {
        DataFlags {
            embeddable: self.embeddable,
            shareable: true,
        }
    }

    /// Whether a frozen object of the type is shareable between Ractors.
    pub const fn is_frozen_shareable(self) -> bool {
        self.shareable
    }

    /// The `flags` word, as `rb_data_type_t` holds it.
    const fn bits(self) -> VALUE {
        const FREE_IMMEDIATELY: VALUE =
            rb_sys::rbimpl_typeddata_flags::RUBY_TYPED_FREE_IMMEDIATELY as VALUE;
        const EMBEDDABLE: VALUE = rb_sys::rbimpl_typeddata_flags::RUBY_TYPED_EMBEDDABLE as VALUE;
        const SHAREABLE: VALUE =
            rb_sys::rbimpl_typeddata_flags::RUBY_TYPED_FROZEN_SHAREABLE as VALUE;
        let mut bits = FREE_IMMEDIATELY;
        if self.embeddable {
            bits |= EMBEDDABLE;
        }
        if self.shareable {
            bits |= SHAREABLE;
        }
        bits
    }
}

/// What a type's GC callbacks do with its objects' data: the callbacks
/// themselves - the `extern "C"` functions Ruby calls - are this module's
/// ([`Callbacks::of`]), and hand each hook the data pointer (never null:
/// they skip an object with none) and the proof of where it runs.
///
/// # Safety
///
/// Implemented for the data every object of a type made with these hooks
/// holds, made by `rb_data_typed_object_zalloc` (so a non-embeddable type's
/// is `xcalloc`'s, which the free callback gives back to `ruby_xfree`
/// after [`free`](Self::free)): each hook may read `data` as that, and
/// [`mark`](Self::mark) marks only that object's own slots - live values,
/// which the mark keeps so.
pub(crate) unsafe trait GcHooks {
    /// Mark the object's slots, each through `marking`.
    fn mark(data: NonNull<c_void>, marking: &Marking);
    /// Drop what the data holds, in place, giving back what it reported
    /// through `freeing`; its memory is not this hook's to free.
    fn free(data: NonNull<c_void>, freeing: &Freeing);
    /// The bytes the object owns beyond what Ruby counts itself
    /// (`ObjectSpace.memsize_of`); `embeddable` is the type's flag.
    fn memsize(data: NonNull<c_void>, embeddable: bool) -> usize;
}

/// The proof that code runs in a type's mark callback, in Ruby's mark
/// phase, with the GVL: made only by the callback, and lent to
/// [`GcHooks::mark`].
pub(crate) struct Marking {
    _not_send: PhantomData<*mut ()>,
}

impl Marking {
    /// `rb_gc_mark` of `root`, one of the object's slots (`GcHooks`'
    /// contract): marked, and pinned.
    #[inline(always)]
    #[cfg_attr(
        dylint_lib = "nupur_lints",
        allow(
            raising_call_outside_protect,
            reason = "rb_gc_mark raises NoMemoryError only when the mark stack cannot grow, a longjmp the callback's frames lose nothing to and every C extension's dmark is exposed to alike"
        )
    )]
    pub(crate) fn mark(&self, root: Root) {
        // SAFETY: in a mark callback (the token), on a slot of the object
        // (`GcHooks`' contract), which holds a live value or `Qfalse`.
        unsafe { rb_sys::rb_gc_mark(root.as_raw()) }
    }
}

/// The proof that code runs in a type's free callback, on a Ruby thread
/// with the GVL: made only by the callback, and lent to [`GcHooks::free`].
pub(crate) struct Freeing {
    _not_send: PhantomData<*mut ()>,
}

impl Freeing {
    /// `rb_gc_adjust_memory_usage(-n)`: give back the `n` bytes the object
    /// had reported, as Ruby's own `xfree` does from there. Only ever a
    /// subtraction: a report from here could start a GC.
    #[inline(always)]
    pub(crate) fn give_back(&self, n: usize) {
        if n == 0 {
            return;
        }
        let n = rb_sys::ssize_t::try_from(n).unwrap_or(rb_sys::ssize_t::MAX);
        // SAFETY: in a free callback (the token), with the GVL; a counter
        // adjustment that only subtracts.
        unsafe { rb_sys::rb_gc_adjust_memory_usage(-n) }
    }
}

/// The callbacks the GC calls on a type's objects: this module's own, over
/// a type's [`GcHooks`].
#[derive(Clone, Copy)]
pub(crate) struct Callbacks {
    mark: unsafe extern "C" fn(*mut c_void),
    free: unsafe extern "C" fn(*mut c_void),
    size: unsafe extern "C" fn(*const c_void) -> rb_sys::size_t,
}

impl Callbacks {
    /// The callbacks of `H`, for a type whose data is `embeddable` or not:
    /// the free callback of a non-embeddable one frees the data, after
    /// `H::free`.
    pub(crate) const fn of<H: GcHooks>(embeddable: bool) -> Callbacks {
        Callbacks {
            mark: mark_cb::<H>,
            free: if embeddable {
                free_cb::<H, true>
            } else {
                free_cb::<H, false>
            },
            size: if embeddable {
                size_cb::<H, true>
            } else {
                size_cb::<H, false>
            },
        }
    }
}

/* The callbacks Ruby's collector calls. A panic in one has no frame to
 * raise into, so each runs as a site that must not unwind
 * (`crate::no_unwind`): the hooks keep their bodies trivial, or catch what
 * may panic. Each passes over a null data pointer: `rb_data_typed_object_zalloc`
 * makes the object before a non-embedded type's data, so a failed
 * allocation leaves an object with none. */

unsafe extern "C" fn mark_cb<H: GcHooks>(ptr: *mut c_void) {
    crate::no_unwind::must_not_unwind::<crate::no_unwind::GcMark, _>(|| {
        if let Some(data) = NonNull::new(ptr) {
            H::mark(
                data,
                &Marking {
                    _not_send: PhantomData,
                },
            );
        }
    })
}

unsafe extern "C" fn free_cb<H: GcHooks, const EMBEDDABLE: bool>(ptr: *mut c_void) {
    let free = || {
        let Some(data) = NonNull::new(ptr) else {
            return;
        };
        H::free(
            data,
            &Freeing {
                _not_send: PhantomData,
            },
        );
        if !EMBEDDABLE {
            // SAFETY: the data `rb_data_typed_object_zalloc`'s `xcalloc`
            // made (`GcHooks`' contract), at its last access: the object is
            // being collected. An embeddable type's memory is Ruby's.
            unsafe { rb_sys::ruby_xfree(ptr) }
        }
    };
    if EMBEDDABLE {
        crate::no_unwind::must_not_unwind::<crate::no_unwind::GcFreeEmbedded, _>(free)
    } else {
        crate::no_unwind::must_not_unwind::<crate::no_unwind::GcFree, _>(free)
    }
}

unsafe extern "C" fn size_cb<H: GcHooks, const EMBEDDABLE: bool>(
    ptr: *const c_void,
) -> rb_sys::size_t {
    crate::no_unwind::must_not_unwind::<crate::no_unwind::GcMemsize, _>(|| {
        let bytes = match NonNull::new(ptr.cast_mut()) {
            Some(data) => H::memsize(data, EMBEDDABLE),
            None => 0,
        };
        rb_sys::size_t::try_from(bytes).unwrap_or(rb_sys::size_t::MAX)
    })
}

impl DataType {
    /// A type named `name` (what Ruby calls it in its messages and
    /// `ObjectSpace`), deriving from `parent` (`None` for a base type), with
    /// its GC [`Callbacks`] and its [`DataFlags`].
    pub(crate) const fn new(
        name: &'static core::ffi::CStr,
        parent: Option<&'static DataType>,
        callbacks: Callbacks,
        flags: DataFlags,
    ) -> DataType {
        /* Zero first, then set only the fields used: Ruby's partial-initialiser
         * convention (`reserved` "must be filled with zeros"), and what keeps
         * this compiling when Ruby adds a callback to the table, as 4.1 did
         * (`handle_weak_references`, `reserved[1]` -> `reserved[7]`). The
         * layout check above is what turns a layout nobody has read into a
         * build failure, not a silent one. */
        // SAFETY: `rb_data_type_t` is plain C data - pointers, options of
        // function pointers and an integer - for which all-zero is valid, and
        // is Ruby's own initial state for the fields not set below.
        let mut t: rb_data_type_t = unsafe { core::mem::zeroed() };
        t.wrap_struct_name = name.as_ptr();
        t.function.dmark = Some(callbacks.mark);
        t.function.dfree = Some(callbacks.free);
        t.function.dsize = Some(callbacks.size);
        /* No compaction callback (`dcompact` stays None): an object's only
         * values are its slots, marked pinned. */
        t.parent = match parent {
            Some(p) => p.as_ptr(),
            None => core::ptr::null(),
        };
        t.data = core::ptr::null_mut();
        t.flags = flags.bits();
        DataType(t)
    }

    /// The raw pointer the Ruby API wants - this crate's alone: its
    /// wrappers take `&DataType`.
    #[inline]
    pub(crate) const fn as_ptr(&self) -> *const rb_data_type_t {
        self as *const DataType as *const rb_data_type_t
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    unsafe extern "C" fn mark(_: *mut c_void) {}
    unsafe extern "C" fn free(_: *mut c_void) {}
    unsafe extern "C" fn size(_: *const c_void) -> rb_sys::size_t {
        0
    }

    /// A type of `flags`, with callbacks that do nothing: set by hand (this
    /// module's own fields), so the test links without Ruby.
    fn a_type(flags: DataFlags) -> DataType {
        DataType::new(c"nupur::test", None, Callbacks { mark, free, size }, flags)
    }

    /// The table's words past the three callbacks `DataType::new` sets are
    /// all zero - `dcompact`, the reserve (`reserved[1]` up to Ruby 4.0), and on
    /// 4.1 `handle_weak_references` and `reserved[7]` too - since a non-zero
    /// reserve is a callback Ruby would call.
    #[test]
    fn the_callback_table_leaves_what_it_does_not_set_zero() {
        let ty = a_type(DataFlags::SEPARATE);
        let table = &ty.0.function;
        assert!(table.dmark.is_some() && table.dfree.is_some() && table.dsize.is_some());
        assert!(table.dcompact.is_none());
        // SAFETY: the table is `FUNCTION_TABLE_WORDS` pointer-sized words of
        // plain data, read here as such.
        let words = unsafe {
            core::slice::from_raw_parts(table as *const _ as *const usize, FUNCTION_TABLE_WORDS)
        };
        assert!(words[3..].iter().all(|&w| w == 0), "{words:?}");
        assert_eq!(ty.0.flags, VALUE::from(FREE_IMMEDIATELY_FLAG));
    }

    /// Either kind of type that asks is one Ruby may make shareable.
    #[test]
    fn a_type_that_asks_is_frozen_shareable() {
        const SHAREABLE_BIT: VALUE =
            rb_sys::rbimpl_typeddata_flags::RUBY_TYPED_FROZEN_SHAREABLE as VALUE;
        for flags in [DataFlags::SEPARATE, DataFlags::EMBEDDABLE] {
            let asked = a_type(flags.frozen_shareable());
            assert_eq!(asked.0.flags & SHAREABLE_BIT, SHAREABLE_BIT);
        }
    }

    /// Neither kind of type is one Ruby may make shareable unless it asks.
    #[test]
    fn no_type_is_frozen_shareable_unless_asked() {
        const SHAREABLE: VALUE =
            rb_sys::rbimpl_typeddata_flags::RUBY_TYPED_FROZEN_SHAREABLE as VALUE;
        for flags in [DataFlags::SEPARATE, DataFlags::EMBEDDABLE] {
            let ty = a_type(flags);
            assert_eq!(ty.0.flags & SHAREABLE, 0);
        }
    }

    const FREE_IMMEDIATELY_FLAG: u32 =
        rb_sys::rbimpl_typeddata_flags::RUBY_TYPED_FREE_IMMEDIATELY as u32;
}
