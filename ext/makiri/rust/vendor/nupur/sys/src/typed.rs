//! TypedData objects, whole: the data a type's objects hold, laid out here
//! and nowhere else, the GC callbacks over it, the one way an object is made
//! with its data, and the ways its data is read back - each through a proof
//! that the object is one of the type.
//!
//! An object's data is an envelope: `N` slots for the values it keeps
//! alive, `M` slots for the hidden tables it keeps, then - for a
//! [`TypedKind`] - the [`External`] it reports memory through, and its
//! payload. The slots are written once, with the payload, right after the
//! allocation, and the mark callback marks every one of them pinned: a
//! payload holds no Ruby value. A type is tied to its payload and slot
//! counts by its own type parameters, and so is the type it derives from,
//! so an object's data is never read as another type's.
//!
//! An [`EmbeddedKind`]'s envelope lives in the object's own slot, which
//! compaction moves: its data is never lent, only copied out.

#![allow(unsafe_code)]

use core::ffi::{c_void, CStr};
use core::marker::PhantomData;
use core::ptr::NonNull;

use crate::c_args::AsciiName;
use crate::data_type::{Callbacks, DataFlags, DataType, Freeing, GcHooks, Marking};
use crate::hidden::{Hidden, Table};
use crate::ivar::OwnedIvar;
use crate::kind::{Cls, Nsp};
use crate::protect::{self, Caught, Protected};
use crate::raising;
use crate::state::Refused;
use crate::value::{keep_alive, Root, Ruby, Value};

/* ---- what a payload is ---- */

/// A Rust value owned by a Ruby object.
///
/// It is `Send`: the GVL lets its Ractor's threads in one at a time, but
/// each is an OS thread, and the payload is read on whichever calls in and
/// dropped by the free callback on whichever runs it, so a type tied to
/// its thread (a `MutexGuard`) is refused. A type harmless under the GVL's
/// turns is refused too: a raw pointer is kept as an address, an `Rc` as
/// an `Arc`. No Ruby value is `Send`, so it holds none - those are the
/// object's slots.
///
/// ```compile_fail,E0277
/// use nupur_sys::typed::{Payload, Shared};
/// struct P(*const u8);
/// impl Payload for P { type Access = Shared; }
/// ```
///
/// What it owns is released by its ordinary `Drop`, which the free
/// callback runs - inside Ruby's collector, so it must neither panic (one
/// is caught, and the payload leaked) nor call Ruby. Memory it holds outside Ruby's heap is
/// reported through its object's [`External`].
pub trait Payload: Send + Sized + 'static {
    /// How the payload is read: [`Shared`], lent as `&T` for as long as the
    /// caller likes, or [`Exclusive`], lent only inside a closure that can
    /// run no Ruby.
    type Access: Access;

    /// The bytes this object owns, reported to Ruby's GC as its size - not
    /// counting what it reported through its [`External`], which is added.
    fn memsize(&self) -> usize {
        core::mem::size_of::<Self>()
    }
}

mod access {
    pub trait Sealed {}
}

/// How a [`Payload`] is read: [`Shared`] or [`Exclusive`], and no other.
pub trait Access: access::Sealed {}

/// A payload read through `&T`, which stays borrowed across a call into
/// Ruby, and is never lent as `&mut`: what changes is in a cell. A
/// `RefCell` refuses a borrow that Ruby calling back in takes again; the
/// extension keeps its guards from being held across that call
/// (`guard_across_ruby`). `T` need not be `Sync`: an object of a type that
/// is not shareable never leaves its Ractor, whose threads the GVL takes
/// in turn, and a body run without the GVL is `Send`, which a `&T` of a
/// `T` that is not `Sync` is not. Those threads are OS threads, so the
/// payload is handed between them: that is why a [`Payload`] is `Send`.
/// Only a type of this access can be shareable between Ractors, and then
/// `T` is `Sync`.
pub struct Shared;
/// A payload read and changed only inside a closure that is `Send` - so it
/// holds no Ruby value and no `&Ruby`, and runs no Ruby: nothing of the
/// payload is borrowed while Ruby runs.
pub struct Exclusive;
impl access::Sealed for Shared {}
impl access::Sealed for Exclusive {}
impl Access for Shared {}
impl Access for Exclusive {}

/// The bytes an object holds outside Ruby's heap, as reported to the GC -
/// the one way a report is made. Each object of a [`TypedKind`] has one,
/// beside its payload, so what was reported is what the free callback gives
/// back, and what the object's size counts. Atomic, so an object read
/// through a shared handle reports, from any Ractor.
pub struct External(core::sync::atomic::AtomicUsize);

impl External {
    const fn new() -> External {
        External(core::sync::atomic::AtomicUsize::new(0))
    }

    /// What has been reported and not given back.
    #[inline]
    pub fn reported(&self) -> usize {
        self.0.load(core::sync::atomic::Ordering::Relaxed)
    }

    /// The object holds `bytes` outside the heap now: the change since the
    /// last report goes to the GC. A change Ruby could not take whole - past
    /// an `ssize_t` - is neither reported nor recorded, so the two never
    /// disagree. Another collector than the default may collect in the
    /// call: what is borrowed across it must be what a collection neither
    /// frees nor moves - a separate payload, whose object its caller keeps.
    pub fn report(&self, gvl: &Ruby, bytes: usize) {
        self.move_to(gvl, |_| bytes);
    }

    /// [`report`](Self::report) `more` bytes than were.
    #[inline]
    pub fn grow(&self, gvl: &Ruby, more: usize) {
        self.move_to(gvl, |then| then.saturating_add(more));
    }

    /// Record `to(then)` in place of `then` and report the difference,
    /// swapped by compare-and-exchange: a shareable payload is reached from
    /// several Ractors at once, and two reports never count one change
    /// twice.
    fn move_to(&self, gvl: &Ruby, to: impl Fn(usize) -> usize) {
        use core::sync::atomic::Ordering::Relaxed;
        let mut then = self.0.load(Relaxed);
        let delta = loop {
            let bytes = to(then);
            let delta = if bytes >= then {
                crate::ssize_t::try_from(bytes - then)
            } else {
                crate::ssize_t::try_from(then - bytes).map(|d| -d)
            };
            let Ok(delta) = delta else { return };
            if delta == 0 {
                return;
            }
            match self.0.compare_exchange_weak(then, bytes, Relaxed, Relaxed) {
                Ok(_) => break delta,
                Err(now) => then = now,
            }
        };
        crate::non_raising::rb_gc_adjust_memory_usage(gvl, delta);
    }
}

/* ---- the classes objects are made as ---- */

/// A class made for wrapped objects: deriving from `Object` or from another
/// such class, with no allocator (`Class#allocate` and `new` refuse). The
/// only class an object of a [`TypedKind`] or [`EmbeddedKind`] is made as:
/// a class of a builtin layout - a String's, an Array's - would read the
/// object's data as that.
#[derive(Clone, Copy)]
#[repr(transparent)]
pub struct DataCls(Cls);

impl DataCls {
    /// `rb_define_class_under` of `name` in `outer`, deriving from
    /// `superclass` (`Object` when `None`), then `rb_undef_alloc_func`.
    /// Raises as the definition does (a constant bound to a class of
    /// another superclass is a `TypeError`), and runs the `inherited` hook
    /// already defined: the caller's Ruby.
    ///
    /// A `name` bound in `outer` already is [`Refused::AlreadyDefined`],
    /// with nothing defined: the C would answer the class there when its
    /// superclass matches - `String` under `Object`, say - and an object
    /// made as one would be read by its methods as what it is not.
    #[cfg_attr(
        dylint_lib = "nupur_lints",
        expect(
            runs_callers_ruby,
            reason = "a definition runs the inherited hook already defined: the caller's Ruby, which the lint reports where this is called"
        )
    )]
    pub fn define(
        inside: &Protected,
        outer: Nsp,
        name: AsciiName<'_>,
        superclass: Option<DataCls>,
    ) -> Result<DataCls, Refused> {
        let sup = match superclass {
            Some(d) => d.0,
            None => crate::non_raising::rb_cObject(inside.ruby()),
        };
        /* Asked as the C asks before it defines (`rb_const_defined_at`),
         * so a class made by someone else is never taken over. */
        let bytes = crate::c_args::CBytes::new(name.bytes()).ok_or(Refused::AlreadyDefined)?;
        let utf8 = crate::non_raising::utf8_encoding(inside.ruby());
        let id = raising::rb_intern3(inside, bytes, utf8);
        if raising::rb_const_defined_at(inside, outer, id) != 0 {
            return Err(Refused::AlreadyDefined);
        }
        let class = raising::rb_define_class_under(inside, outer, name, sup)?;
        raising::rb_undef_alloc_func(inside, class);
        Ok(DataCls(class))
    }

    /// The class.
    #[inline(always)]
    pub fn class(self) -> Cls {
        self.0
    }
}

/* ---- the envelopes ---- */

/// A [`TypedKind`]'s data. `repr(C)`: the slots first, at a fixed offset.
#[repr(C)]
struct Separate<T, const N: usize, const M: usize> {
    roots: [Root; N],
    tables: [Root<Table>; M],
    external: External,
    data: T,
}

/// An [`EmbeddedKind`]'s data.
#[derive(Clone, Copy)]
#[repr(C)]
struct Embedded<T, const N: usize> {
    roots: [Root; N],
    data: T,
}

/// The strictest alignment `xcalloc`'s data is relied on for: two words,
/// what malloc gives on every target Ruby runs on.
const MALLOC_ALIGN: usize = 2 * core::mem::size_of::<usize>();

/// The largest envelope an embedded type takes: with `RTypedData`'s header
/// it fits the 80-byte slot, so `rb_data_typed_object_zalloc` embeds it.
pub const EMBED_MAX: usize = 40;

/// The strictest alignment an embedded payload may have: its data starts
/// right after `RTypedData`'s header, at an 8-byte boundary only.
pub const EMBED_ALIGN: usize = 8;

/// Drop `p` in place; a panic of the drop is caught and its payload
/// leaked, as dropping it would run its code.
#[inline(always)]
fn drop_quietly<T>(p: *mut T) {
    // SAFETY: the callers' - `p` is live, at its last access.
    let dropped = std::panic::catch_unwind(core::panic::AssertUnwindSafe(|| unsafe {
        core::ptr::drop_in_place(p)
    }));
    if let Err(payload) = dropped {
        core::mem::forget(payload);
    }
}

/// `f`, or `fallback` for a panic, whose payload is leaked.
#[inline(always)]
fn quietly<R>(fallback: R, f: impl FnOnce() -> R) -> R {
    match std::panic::catch_unwind(core::panic::AssertUnwindSafe(f)) {
        Ok(r) => r,
        Err(payload) => {
            core::mem::forget(payload);
            fallback
        }
    }
}

struct SeparateHooks<T, const N: usize, const M: usize>(PhantomData<fn() -> T>);

// SAFETY: a type of these hooks is made only by `TypedKind`, whose objects
// only `TypedKind::make` makes, with `rb_data_typed_object_zalloc` of the
// envelope's size and the envelope written at once: the data is a
// `Separate<T, N, M>` from its writing until the free callback, and `mark`
// marks its slots alone.
unsafe impl<T: Payload, const N: usize, const M: usize> GcHooks for SeparateHooks<T, N, M> {
    #[inline(always)]
    fn mark(data: NonNull<c_void>, marking: &Marking) {
        let e = data.as_ptr() as *const Separate<T, N, M>;
        // SAFETY: the envelope (the impl's contract); only the slots are
        // read, never the payload, which a method may be lent.
        let (roots, tables) = unsafe {
            (
                core::ptr::addr_of!((*e).roots).read(),
                core::ptr::addr_of!((*e).tables).read(),
            )
        };
        for r in roots {
            marking.mark(r);
        }
        for t in tables {
            marking.mark(t.erase());
        }
    }

    #[inline(always)]
    fn free(data: NonNull<c_void>, freeing: &Freeing) {
        let e = data.as_ptr() as *mut Separate<T, N, M>;
        // SAFETY: the envelope, at its last access: the object is being
        // collected. What it reported is read before the drop.
        let reported = unsafe { (*core::ptr::addr_of!((*e).external)).reported() };
        drop_quietly(e);
        freeing.give_back(reported);
    }

    #[inline(always)]
    fn memsize(data: NonNull<c_void>, _: bool) -> usize {
        let e = data.as_ptr() as *const Separate<T, N, M>;
        // SAFETY: the envelope; the payload read through a shared
        // reference, as a method reads it.
        let (payload, reported) =
            unsafe { (&(*e).data, (*core::ptr::addr_of!((*e).external)).reported()) };
        quietly(0, || {
            payload
                .memsize()
                .saturating_sub(core::mem::size_of::<T>())
                .saturating_add(reported)
                .saturating_add(core::mem::size_of::<Separate<T, N, M>>())
        })
    }
}

struct EmbeddedHooks<T, const N: usize>(PhantomData<fn() -> T>);

// SAFETY: as `SeparateHooks`, for `EmbeddedKind` and `Embedded<T, N>`.
unsafe impl<T: Payload + Copy, const N: usize> GcHooks for EmbeddedHooks<T, N> {
    #[inline(always)]
    fn mark(data: NonNull<c_void>, marking: &Marking) {
        let e = data.as_ptr() as *const Embedded<T, N>;
        // SAFETY: the envelope; only the slots are read.
        let roots = unsafe { core::ptr::addr_of!((*e).roots).read() };
        for r in roots {
            marking.mark(r);
        }
    }

    #[inline(always)]
    fn free(data: NonNull<c_void>, _: &Freeing) {
        /* A `Copy` payload has no `Drop`, and reports nothing. */
        let _ = data;
    }

    #[inline(always)]
    fn memsize(data: NonNull<c_void>, _: bool) -> usize {
        let e = data.as_ptr() as *const Embedded<T, N>;
        // SAFETY: the envelope, copied out (`T: Copy`).
        let payload = unsafe { (*e).data };
        quietly(0, || {
            payload.memsize().saturating_sub(core::mem::size_of::<T>())
        })
    }
}

/// What keeps a kind out of a `const`: a type with interior mutability is
/// never promoted to a `'static` constant, and Ruby knows a type by its
/// address, which a `const` would give anew at each use.
struct StaticOnly(core::cell::UnsafeCell<()>);

// SAFETY: the cell is zero-sized and never read or written.
unsafe impl Sync for StaticOnly {}

const fn static_only() -> StaticOnly {
    StaticOnly(core::cell::UnsafeCell::new(()))
}

/// The data pointer of `v` when it is an object of `raw` (or a type
/// deriving from it) with its data.
#[inline(always)]
fn data_of(v: Value, raw: &DataType) -> Option<NonNull<c_void>> {
    if !crate::non_raising::rb_typeddata_is_kind_of(v, raw) {
        return None;
    }
    // SAFETY: a TypedData object, just tested.
    NonNull::new(unsafe { crate::non_raising::rtypeddata_get_data(v) })
}

/* ---- a type whose data is apart from the object ---- */

/// A data type whose objects hold a `T` with `N` value slots and `M` table
/// slots, in a block of their own that compaction does not move. Kept in a
/// `static`, only: every method takes `&'static self`.
pub struct TypedKind<T: Payload, const N: usize, const M: usize> {
    raw: DataType,
    flags: DataFlags,
    _t: PhantomData<fn() -> T>,
    _static_only: StaticOnly,
}

impl<T: Payload, const N: usize, const M: usize> TypedKind<T, N, M> {
    /// The bytes an object keeps as its data, padding and [`External`]
    /// included.
    pub const ENVELOPE_SIZE: usize = core::mem::size_of::<Separate<T, N, M>>();

    const fn of(name: &'static CStr, parent: Option<&'static DataType>, flags: DataFlags) -> Self {
        const { assert!(core::mem::size_of::<Separate<T, N, M>>() != 0) };
        const { assert!(core::mem::align_of::<Separate<T, N, M>>() <= MALLOC_ALIGN) };
        TypedKind {
            raw: DataType::new(
                name,
                parent,
                Callbacks::of::<SeparateHooks<T, N, M>>(false),
                flags,
            ),
            flags,
            _t: PhantomData,
            _static_only: static_only(),
        }
    }

    /// A base type, named `name` in Ruby's messages and `ObjectSpace`.
    pub const fn base(name: &'static CStr) -> Self {
        Self::of(name, None, DataFlags::SEPARATE)
    }

    /// A base type whose frozen objects Ractors may share: the payload is
    /// `Sync` and lent only as `&T`, and the object keeps no hidden table.
    pub const fn shareable(name: &'static CStr) -> Self
    where
        T: Sync + Payload<Access = Shared>,
    {
        const { assert!(M == 0, "a shareable type keeps no hidden table") };
        Self::of(name, None, DataFlags::SEPARATE.frozen_shareable())
    }

    /// A type deriving from `parent`, which holds the same payload and
    /// slots, shareable when `parent`'s objects are.
    pub const fn derived(name: &'static CStr, parent: &'static TypedKind<T, N, M>) -> Self {
        Self::of(name, Some(&parent.raw), parent.flags)
    }

    /// Whether its objects are made shareable between Ractors.
    #[inline(always)]
    pub fn is_frozen_shareable(&'static self) -> bool {
        self.flags.is_frozen_shareable()
    }

    /// The `rb_data_type_t`, for `rb_check_typeddata`'s message.
    #[inline(always)]
    pub fn data_type(&'static self) -> &'static DataType {
        &self.raw
    }

    /// `v` as an object of this type (or one deriving from it) with its
    /// data, or `None`.
    #[inline]
    pub fn obj(&'static self, v: Value) -> Option<Obj<T, N, M>> {
        data_of(v, &self.raw).map(|_| Obj::new(v))
    }

    /// Make a `klass` object of this type holding `data`, its slots keeping
    /// `roots` and `tables`: `rb_data_typed_object_zalloc`, and the envelope
    /// written at once, inside the same protected call, so no callback sees
    /// the zeroed data. Until then the envelope is on this frame, where the
    /// GC's stack scan keeps the roots; a failed allocation drops it. A
    /// shareable type's roots are each marked shareable already, or
    /// nothing is made.
    pub fn make(
        &'static self,
        gvl: &Ruby,
        klass: DataCls,
        data: T,
        roots: [Value; N],
        tables: [Table; M],
    ) -> Result<Fresh<T, N, M>, Unmade> {
        let shareable = self.is_frozen_shareable();
        if shareable && !all_marked_shareable(&roots) {
            return Err(Unmade::NotShareable);
        }
        let mut pending = Some(Separate {
            roots: roots.map(Root::of),
            tables: tables.map(Root::of),
            external: External::new(),
            data,
        });
        let raw = &self.raw;
        let fill = move |inside: &Protected, pending: &mut Option<Separate<T, N, M>>| {
            let obj = zalloc::<Separate<T, N, M>>(inside, klass, raw)?;
            let p = data_of(obj, raw)?.cast::<Separate<T, N, M>>();
            let envelope = pending.take()?;
            // SAFETY: the data `zalloc` made for this type, of the
            // envelope's size and alignment (checked when the type
            // compiled), zeroed and not yet read by anything.
            unsafe { p.as_ptr().write(envelope) };
            Some(obj)
        };
        // SAFETY: the envelope, which has a destructor, is taken out of
        // `pending` after the last call that can raise (`zalloc`) and
        // written into the object at once: nothing raises while `fill`
        // owns it.
        let made = unsafe { protect::call_with(gvl, &mut pending, fill) }?;
        match made {
            Some(v) => Ok(Fresh {
                obj: Obj::new(v),
                shareable,
            }),
            None => Err(Unmade::NoData),
        }
    }
}

/// `rb_data_typed_object_zalloc` of an `E`'s size.
/// `None`, with nothing made, for a size a `size_t` cannot hold.
#[inline(always)]
fn zalloc<E>(inside: &Protected, klass: DataCls, raw: &'static DataType) -> Option<Value> {
    protect::injected_raise(inside);
    let size = crate::size_t::try_from(core::mem::size_of::<E>()).ok()?;
    // SAFETY: a class made for wrapped objects (`DataCls`), and the size
    // of the envelope this type's callbacks read, which the caller writes
    // at once; the token is the protection and the GVL.
    Some(unsafe { raising::rb_data_typed_object_zalloc(inside, klass.0, size, raw) })
}

/// Why [`TypedKind::make`] or [`EmbeddedKind::make`] made no object.
pub enum Unmade {
    /// The allocation raised (`NoMemoryError`), or another protected step.
    Caught(Caught),
    /// A shareable type's slot was given a value not marked shareable.
    NotShareable,
    /// Ruby made the object without its data, which it never does.
    NoData,
}

impl From<Caught> for Unmade {
    #[inline]
    fn from(c: Caught) -> Unmade {
        Unmade::Caught(c)
    }
}

/// Whether every one of `vs` is marked shareable: what a shareable type's
/// object may keep, so that marking the object walks nothing unfrozen and
/// calls no `#freeze`.
#[inline(always)]
fn all_marked_shareable(vs: &[Value]) -> bool {
    vs.iter()
        .all(|&v| crate::non_raising::marked_shareable_p(v))
}

/// A shareable type's object, complete, all it keeps marked shareable:
/// frozen by Ruby's C, then marked - which walks only it, so runs no Ruby.
#[inline(always)]
#[cfg_attr(
    dylint_lib = "nupur_lints",
    expect(
        runs_callers_ruby,
        reason = "obj is frozen first and all it keeps is marked shareable (each caller checks): the walk calls no #freeze"
    )
)]
fn freeze_and_mark(inside: &Protected, obj: Value) {
    raising::rb_obj_freeze(inside, obj);
    /* It has its class; refused only for a hidden object. */
    let _ = raising::rb_ractor_make_shareable(inside, obj);
}

/// An object of a [`TypedKind<T, N, M>`], found or made so: its data read
/// with no further check. Held where the GC's stack scan finds it until
/// dropped - after the last borrow of its data, which is from the handle -
/// so do not `mem::forget` one.
pub struct Obj<T: Payload, const N: usize, const M: usize> {
    v: Value,
    _t: PhantomData<fn() -> T>,
}

impl<T: Payload, const N: usize, const M: usize> Drop for Obj<T, N, M> {
    #[inline(always)]
    fn drop(&mut self) {
        let v = self.v;
        crate::no_unwind::must_not_unwind::<crate::no_unwind::DropObj, _>(|| keep_alive(v))
    }
}

impl<T: Payload, const N: usize, const M: usize> Obj<T, N, M> {
    #[inline(always)]
    fn new(v: Value) -> Self {
        Obj { v, _t: PhantomData }
    }

    /// The object.
    #[inline(always)]
    pub fn value(&self) -> Value {
        self.v
    }

    #[inline(always)]
    fn envelope(&self) -> *mut Separate<T, N, M> {
        // SAFETY: an object of this type with its data (how an `Obj` is
        // made), whose data is the envelope `make` wrote.
        unsafe { crate::non_raising::rtypeddata_get_data(self.v) }.cast()
    }

    /// The envelope, shared, for as long as the handle, which keeps the
    /// object. The one shared reference made of it: an `Exclusive` payload
    /// is lent `&mut` only inside `with_mut`'s `Send` closure, which holds
    /// no handle, so none of these is live then.
    #[inline(always)]
    fn env(&self) -> &Separate<T, N, M> {
        // SAFETY: as above.
        unsafe { &*self.envelope() }
    }

    /// The payload, for as long as the handle: a [`Shared`] one's, which
    /// is never lent `&mut`.
    #[inline(always)]
    pub fn get(&self) -> &T
    where
        T: Payload<Access = Shared>,
    {
        /* A `Shared` payload is never lent `&mut`. */
        &self.env().data
    }

    /// `f` given the payload, for the call alone: `f` is `Send`, so it holds
    /// no handle and runs no Ruby.
    #[inline(always)]
    pub fn with<R>(&self, f: impl FnOnce(&T) -> R + Send) -> R {
        f(&self.env().data)
    }

    /// `f` given the payload to change, for the call alone: an
    /// [`Exclusive`] one's, which is lent no other way.
    #[inline(always)]
    pub fn with_mut<R>(&self, f: impl FnOnce(&mut T) -> R + Send) -> R
    where
        T: Payload<Access = Exclusive>,
    {
        // SAFETY: the envelope; an `Exclusive` payload is lent only inside
        // `with` and here, each for a `Send` closure, which holds no handle
        // and runs no Ruby: so no other reference to it is live. Only the
        // payload field is made a reference.
        f(unsafe { &mut *core::ptr::addr_of_mut!((*self.envelope()).data) })
    }

    /// What the object reports as held outside Ruby's heap.
    #[inline(always)]
    pub fn external(&self) -> &External {
        &self.env().external
    }

    /// Slot `I`.
    #[inline(always)]
    pub fn root<const I: usize>(&self) -> Value {
        const { assert!(I < N, "no such slot") };
        // SAFETY: a slot of a live object (the handle holds it), which its
        // mark keeps.
        unsafe { self.env().roots[I].value() }
    }

    /// Table slot `I`.
    #[inline(always)]
    pub fn table<const I: usize>(&self) -> Table {
        const { assert!(I < M, "no such table") };
        // SAFETY: as `root`.
        unsafe { self.env().tables[I].value() }
    }
}

/// An object [`TypedKind::make`] has just made, which nothing else refers
/// to: its value is not handed out until it is an [`Obj`], so it can be
/// hidden.
pub struct Fresh<T: Payload, const N: usize, const M: usize> {
    obj: Obj<T, N, M>,
    /// Whether its type's objects are frozen and marked shareable once
    /// complete.
    shareable: bool,
}

impl<T: Payload, const N: usize, const M: usize> Fresh<T, N, M> {
    /// The object, complete, to be handed out: a shareable type's frozen
    /// and marked shareable first.
    pub fn publish(self, gvl: &Ruby) -> Result<Obj<T, N, M>, Caught> {
        if self.shareable {
            let v = self.obj.v;
            // SAFETY: the closure makes nothing with a destructor.
            unsafe {
                protect::call(gvl, move |inside| {
                    protect::injected_raise(inside);
                    freeze_and_mark(inside, v);
                })
            }?;
        }
        Ok(self.obj)
    }

    /// `rb_ivar_set` of a hidden ivar on the object, which still has its
    /// class. A shareable type's object keeps only a value marked
    /// shareable already.
    #[inline(always)]
    pub fn set_ivar(&self, inside: &Protected, name: OwnedIvar, v: Value) -> Result<(), Refused> {
        if self.shareable && !crate::non_raising::marked_shareable_p(v) {
            return Err(Refused::NotShareable);
        }
        raising::rb_ivar_set(inside, self.obj.v, name, v).map(|_| ())
    }

    /// Hide the object (`rb_obj_hide`) until [`HiddenObj::reveal`]: no Ruby
    /// code can find it meanwhile.
    #[inline(always)]
    pub fn hide(self) -> HiddenObj<T, N, M> {
        // SAFETY: an object nothing else refers to (a `Fresh`), whose value
        // is handed out only once it is shown again.
        let hidden = unsafe { Hidden::hide(self.obj.v) };
        HiddenObj {
            fresh: self,
            hidden,
        }
    }
}

/// A [`Fresh`] object, hidden: its data lent, its value not handed out.
/// Dropped unshown, it stays hidden for the GC to free.
pub struct HiddenObj<T: Payload, const N: usize, const M: usize> {
    fresh: Fresh<T, N, M>,
    hidden: Hidden<Value>,
}

impl<T: Payload, const N: usize, const M: usize> HiddenObj<T, N, M> {
    /// The payload, of any access: nothing can call back into an object
    /// no Ruby code can find.
    #[inline(always)]
    pub fn data(&self) -> &T {
        /* Nothing else lends it: no Ruby code can find the object. */
        &self.fresh.obj.env().data
    }

    /// The object's [`External`].
    #[inline(always)]
    pub fn external(&self) -> &External {
        self.fresh.obj.external()
    }

    /// Show the object with its class again (`rb_obj_reveal`), then
    /// [`publish`](Fresh::publish) it. A failure (out of memory) leaves it
    /// hidden, or not yet shared.
    pub fn reveal(self, gvl: &Ruby) -> Result<Obj<T, N, M>, Caught> {
        let HiddenObj { fresh, hidden } = self;
        hidden.reveal(gvl)?;
        fresh.publish(gvl)
    }
}

/* ---- a type whose data is in the object's slot ---- */

/// A data type whose objects hold a `Copy` payload `T` and `N` value slots
/// IN the object's own slot (`RUBY_TYPED_EMBEDDABLE`): no allocation
/// beside the object's, none to free. Compaction moves the data with its
/// object, so it is never lent: [`read`](Self::read) copies it out.
pub struct EmbeddedKind<T: Payload + Copy, const N: usize> {
    raw: DataType,
    flags: DataFlags,
    _t: PhantomData<fn() -> T>,
    _static_only: StaticOnly,
}

impl<T: Payload + Copy, const N: usize> EmbeddedKind<T, N> {
    /// The bytes an object keeps as its data, padding included.
    pub const ENVELOPE_SIZE: usize = core::mem::size_of::<Embedded<T, N>>();

    const fn of(name: &'static CStr, parent: Option<&'static DataType>, flags: DataFlags) -> Self {
        const { assert!(core::mem::size_of::<Embedded<T, N>>() != 0) };
        const { assert!(core::mem::size_of::<Embedded<T, N>>() <= EMBED_MAX) };
        const { assert!(core::mem::align_of::<Embedded<T, N>>() <= EMBED_ALIGN) };
        EmbeddedKind {
            raw: DataType::new(
                name,
                parent,
                Callbacks::of::<EmbeddedHooks<T, N>>(true),
                flags,
            ),
            flags,
            _t: PhantomData,
            _static_only: static_only(),
        }
    }

    /// A base type.
    pub const fn base(name: &'static CStr) -> Self {
        Self::of(name, None, DataFlags::EMBEDDABLE)
    }

    /// A base type whose frozen objects Ractors may share.
    pub const fn shareable(name: &'static CStr) -> Self
    where
        T: Sync,
    {
        Self::of(name, None, DataFlags::EMBEDDABLE.frozen_shareable())
    }

    /// A type deriving from `parent`, which holds the same payload and
    /// slots.
    pub const fn derived(name: &'static CStr, parent: &'static EmbeddedKind<T, N>) -> Self {
        Self::of(name, Some(&parent.raw), parent.flags)
    }

    /// Whether its objects are made shareable between Ractors.
    #[inline(always)]
    pub fn is_frozen_shareable(&'static self) -> bool {
        self.flags.is_frozen_shareable()
    }

    /// The `rb_data_type_t`, for `rb_check_typeddata`'s message.
    #[inline(always)]
    pub fn data_type(&'static self) -> &'static DataType {
        &self.raw
    }

    /// Whether `v` is an object of this type (or one deriving from it).
    #[inline]
    pub fn is(&'static self, v: Value) -> bool {
        data_of(v, &self.raw).is_some()
    }

    /// A copy of `v`'s payload and slots, when it is an object of this
    /// type: read in place and copied out at once.
    #[inline]
    pub fn read(&'static self, v: Value) -> Option<(T, [Value; N])> {
        let p = data_of(v, &self.raw)?.cast::<Embedded<T, N>>();
        // SAFETY: the envelope of an object of this type, copied out
        // (`T: Copy`) with nothing run between; the slots hold live values
        // `v` keeps marked.
        let (data, roots) = unsafe { ((*p.as_ptr()).data, (*p.as_ptr()).roots) };
        keep_alive(v);
        // SAFETY: as above.
        Some((data, roots.map(|r| unsafe { r.value() })))
    }

    /// Make a `klass` object of this type, as [`TypedKind::make`], and hand
    /// it out at once, as its data is never lent: a shareable type's frozen
    /// and marked shareable in the same protected call.
    pub fn make(
        &'static self,
        gvl: &Ruby,
        klass: DataCls,
        data: T,
        roots: [Value; N],
    ) -> Result<Value, Unmade> {
        let shareable = self.is_frozen_shareable();
        if shareable && !all_marked_shareable(&roots) {
            return Err(Unmade::NotShareable);
        }
        let envelope = Embedded {
            roots: roots.map(Root::of),
            data,
        };
        let raw = &self.raw;
        let fill = move |inside: &Protected| {
            let obj = zalloc::<Embedded<T, N>>(inside, klass, raw)?;
            let p = data_of(obj, raw)?.cast::<Embedded<T, N>>();
            // SAFETY: as `TypedKind::make`'s.
            unsafe { p.as_ptr().write(envelope) };
            if shareable {
                freeze_and_mark(inside, obj);
            }
            Some(obj)
        };
        // SAFETY: the envelope `fill` moves is `Copy` (`T: Copy`): nothing
        // with a destructor.
        let made = unsafe { protect::call(gvl, fill) }?;
        made.ok_or(Unmade::NoData)
    }
}
