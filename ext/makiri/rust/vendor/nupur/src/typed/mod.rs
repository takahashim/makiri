//! The TypedData objects: a Rust struct owned by a Ruby object.
//!
//! What an object holds is `nupur_sys`'s envelope ([`nupur_sys::typed`]):
//! `N` slots for the Ruby values the object keeps alive, `M` slots for the
//! hidden tables it keeps ([`IntTable`]), and its payload - for a
//! [`TypedType`] with the [`External`] it reports memory through. The slots
//! are written once, in the same step as the payload, right after the
//! object's allocation, and never again, and the mark callback marks every
//! one of them pinned. So a payload holds no Ruby value at all, and there
//! is no trace for a payload to forget. A table and a value are slots of
//! their own kinds, so neither is read as the other.
//!
//! That a payload holds no value is its type's: [`Payload`] requires
//! `Send`, which no Ruby value is.
//!
//! ```compile_fail,E0277
//! use nupur::rb::Value;
//! use nupur::typed::{Payload, Shared};
//! struct P(Value);
//! impl Payload for P { type Access = Shared; }
//! ```
//!
//! The GC callbacks, the layout and the one way an object is made are
//! `nupur_sys`'s: this module adds the checks a payload's type asks for
//! (a shareable type's slots), the errors, and the hidden birth.

#![forbid(unsafe_code)]

mod embedded;
// An object kept hidden while its data is completed (`TypedType::wrap_hidden`).
mod hidden;

pub use embedded::EmbeddedType;
pub use nupur_sys::typed::{Access, Exclusive, Payload, Shared, EMBED_ALIGN, EMBED_MAX};

use core::ffi::CStr;

use nupur_sys::typed::{Obj, TypedKind};

use crate::rb::value::AsSys;
use crate::rb::{Error, ReprValue, Value};
use crate::table::IntTable;

/// The bytes an object holds outside Ruby's heap, as reported to the GC -
/// the one way a report is made. Each object of a [`TypedType`] has one,
/// which the layer keeps beside its payload ([`Typed::external`]), so what
/// was reported is always what the free callback gives back, and what the
/// object's size counts.
///
/// Memory Ruby does not allocate is otherwise invisible to it and never
/// triggers a collection.
#[derive(Clone, Copy)]
pub struct External<'a>(&'a nupur_sys::typed::External);

impl External<'_> {
    /// What has been reported and not given back.
    #[inline]
    pub fn reported(self) -> usize {
        self.0.reported()
    }

    /// The object holds `bytes` outside the heap now: the change since the
    /// last report goes to the GC. A change Ruby could not take whole - past
    /// an `ssize_t` - is not reported, and not recorded, so the two never
    /// disagree. Another collector than the default may collect in the
    /// call, so what is borrowed across it must be what a collection
    /// neither frees nor moves: this payload, whose object its caller keeps
    /// (a receiver, a slot's value, a [`Typed`] handle) - never a String's
    /// bytes.
    #[inline]
    pub fn report(self, ruby: &crate::rb::Ruby, bytes: usize) {
        self.0.report(ruby.sys(), bytes);
    }

    /// [`report`](Self::report) `more` bytes than were.
    #[inline]
    pub fn grow(self, ruby: &crate::rb::Ruby, more: usize) {
        self.0.grow(ruby.sys(), more);
    }
}

/// What a new object is made of: its class, its payload, the values its
/// slots keep alive, and the hidden tables it keeps - one value, as they are
/// one object's, which [`TypedType::wrap`] and its kin make and write
/// together.
pub struct Birth<T, R, const N: usize, const M: usize = 0> {
    klass: crate::rb::DataClass,
    data: T,
    roots: [R; N],
    tables: [IntTable; M],
}

impl<T, R: ReprValue, const N: usize> Birth<T, R, N, 0> {
    /// An object of `klass` around `data`, whose slots keep `roots` alive.
    #[inline]
    pub fn new(klass: crate::rb::DataClass, data: T, roots: [R; N]) -> Birth<T, R, N, 0> {
        Birth {
            klass,
            data,
            roots,
            tables: [],
        }
    }

    /// The same object, keeping `tables` as well: hidden tables, read back
    /// with [`Typed::table`], never as a value.
    #[inline]
    pub fn with_tables<const M: usize>(self, tables: [IntTable; M]) -> Birth<T, R, N, M> {
        let Birth {
            klass, data, roots, ..
        } = self;
        Birth {
            klass,
            data,
            roots,
            tables,
        }
    }
}

/// For a type whose objects are shareable, `v` - a slot's value, a hidden
/// ivar's - refused unless it is shareable already (`Ractor.shareable?`).
fn shareable_or_refuse(shareable: bool, v: Value) -> Result<(), Error> {
    if shareable && !crate::rb::object::is_shareable(v)? {
        return Err(crate::rb::object::not_shareable());
    }
    Ok(())
}

/// The `TypeError` Ruby's own check raises for `v`, not an object of the
/// type `raw` with its data.
fn not_of_type(v: Value, raw: &'static nupur_sys::data_type::DataType) -> Error {
    match crate::raw::check_typeddata(v.as_sys(), raw) {
        Err(e) => e,
        /* Of the type, so its data was never allocated: a non-embedded
         * type's object is made before its data, and a failed allocation
         * leaves one that `ObjectSpace` can still hand out. */
        Ok(_) => crate::rb::error::type_error("an object whose data was never allocated"),
    }
}

/// A `rb_data_type_t` for a payload `T` with `N` value slots and `M` table
/// slots, whose data is apart from the object: its GC callbacks drive
/// [`Payload`] for `T`, and every way to make or read an object of this
/// type goes through it.
///
/// The type parameters are the point. The raw API took a `*const
/// rb_data_type_t` beside a separate `T`, so wrapping a node's data under a
/// type for another struct - and reading it back as the wrong one - compiled.
/// Here the data type, the struct and the slots are one value, so the
/// pairing cannot be wrong.
///
/// Made by `const fn`s, and kept in a `static` - only a `static`: Ruby knows
/// a type, and the types it derives from, by the address of its
/// `rb_data_type_t`, which a `const` would give anew at each use. Every
/// method takes `&'static self`, which a `const` refuses:
///
/// ```compile_fail,E0716
/// use nupur::typed::{Payload, Shared, TypedType};
/// struct P;
/// impl Payload for P { type Access = Shared; }
/// const T: TypedType<P> = TypedType::base(c"P");
/// fn is_one(v: nupur::rb::Value) -> bool {
///     T.is(v)
/// }
/// ```
pub struct TypedType<T: Payload, const N: usize = 0, const M: usize = 0>(TypedKind<T, N, M>);

impl<T: Payload, const N: usize, const M: usize> TypedType<T, N, M> {
    /// The bytes an object of this type keeps as its data - its envelope,
    /// padding and [`External`] included: what a size ratchet over a
    /// wrapper should measure.
    pub const ENVELOPE_SIZE: usize = TypedKind::<T, N, M>::ENVELOPE_SIZE;

    /// A base type. `name` is what Ruby calls the type in its messages and
    /// `ObjectSpace`, read as a C string for the life of the process.
    pub const fn base(name: &'static CStr) -> TypedType<T, N, M> {
        TypedType(TypedKind::base(name))
    }

    /// A base type whose objects are shared between Ractors: each is
    /// frozen and marked shareable as it is made ([`wrap`](Self::wrap)), so
    /// any Ractor may read it at once - which the payload's `Sync` bound
    /// makes sound; nothing of the layer mutates a payload.
    ///
    /// What its slots keep must be shareable already (`Ractor.shareable?`),
    /// or the wrap is a `TypeError`. One Ruby has not marked yet is walked
    /// by Ruby's C, which runs no Ruby code. A hidden [`IntTable`], which no
    /// Ractor may share, is refused when it compiles: a shareable type has
    /// no table slot. The object itself is frozen by Ruby's C
    /// (`rb_obj_freeze`), never through a `#freeze` its class could
    /// redefine, and only then marked.
    ///
    /// ```compile_fail,E0080
    /// use nupur::typed::{Payload, Shared, TypedType};
    /// struct P;
    /// impl Payload for P { type Access = Shared; }
    /// static T: TypedType<P, 0, 1> = TypedType::shareable(c"P");
    /// ```
    pub const fn shareable(name: &'static CStr) -> TypedType<T, N, M>
    where
        T: Sync + Payload<Access = Shared>,
    {
        TypedType(TypedKind::shareable(name))
    }

    /// A type deriving from `parent`, which holds the same payload and
    /// slots: an object of this type is also one of `parent`'s, and is
    /// shareable between Ractors when `parent`'s are.
    pub const fn derived(
        name: &'static CStr,
        parent: &'static TypedType<T, N, M>,
    ) -> TypedType<T, N, M> {
        TypedType(TypedKind::derived(name, &parent.0))
    }

    /// Whether `v` is an object of this type or one deriving from it, with
    /// its data - what [`check`](Self::check) accepts. Never raises.
    #[inline]
    pub fn is(&'static self, v: Value) -> bool {
        self.0.obj(v.as_sys()).is_some()
    }

    /// `Ok` for an object of this type (or one deriving from it), else Ruby's
    /// own `TypeError` - a type check that borrows nothing.
    #[inline]
    pub fn ensure(&'static self, v: Value) -> Result<(), Error> {
        self.check(v).map(|_| ())
    }

    /// `v` checked once to be an object of this type (or one deriving from
    /// it), or Ruby's own `TypeError`: a [`Typed`], which holds the object and
    /// reads the data and the slots with no check of its own.
    ///
    /// The type is tested first, so a well-typed object makes no protected
    /// call; only a mismatch runs `rb_check_typeddata`, which keeps the
    /// error message Ruby's own.
    #[inline]
    pub fn check(&'static self, v: Value) -> Result<Typed<T, N, M>, Error> {
        match self.0.obj(v.as_sys()) {
            Some(obj) => Ok(Typed(obj)),
            None => Err(not_of_type(v, self.0.data_type())),
        }
    }

    /// The object `birth` describes, not yet frozen or shareable, nor
    /// handed out: what a shareable type's slots keep is checked (and
    /// marked) first, so that marking the object walks nothing unfrozen.
    fn make<R: ReprValue>(
        &'static self,
        ruby: &crate::rb::Ruby,
        birth: Birth<T, R, N, M>,
    ) -> Result<nupur_sys::typed::Fresh<T, N, M>, Error> {
        let Birth {
            klass,
            data,
            roots,
            tables,
        } = birth;
        let shareable = self.0.is_frozen_shareable();
        for &r in &roots {
            shareable_or_refuse(shareable, r.as_value())?;
        }
        crate::raw::typed_make(
            &self.0,
            ruby.sys(),
            klass.proof(),
            data,
            roots.map(|v| v.as_value().as_sys()),
            tables.map(|t| t.0),
        )
    }

    /// Make the object `birth` describes, of this type: its payload wrapped
    /// as an instance of its class, its roots and tables kept alive in its
    /// slots. A failed allocation is `Err`, the payload dropped.
    ///
    /// The payload is built, and the roots held, before the object exists:
    /// they are on this frame through the allocation, and both are written
    /// into the object right after it, with nothing run between.
    ///
    /// The object comes back as a [`Typed`]: nothing but this frame refers
    /// to it yet, and the handle holds it while its data is borrowed.
    pub fn wrap<R: ReprValue>(
        &'static self,
        ruby: &crate::rb::Ruby,
        birth: Birth<T, R, N, M>,
    ) -> Result<Typed<T, N, M>, Error> {
        let made = self.make(ruby, birth)?;
        Ok(Typed(crate::raw::publish(made, ruby.sys())?))
    }
}

/// An object of a [`TypedType<T, N, M>`], its type established - checked by
/// [`TypedType::check`], or made by [`TypedType::wrap`] - and the handle its
/// data is borrowed through. The handle holds the object where the GC sees
/// it until the handle is dropped, which is after the last borrow of
/// [`data`](Self::data): borrow from the handle, not from a copy of its
/// [`value`](Self::value), and do not `mem::forget` it.
///
/// A hot path that reads an object's data and slots several times pays for
/// the check once. Sound with no further check because an object's type
/// never changes after it is made, its data was found allocated (and is
/// never freed before the object), and the data is its own allocation,
/// which compaction does not move.
pub struct Typed<T: Payload, const N: usize, const M: usize = 0>(Obj<T, N, M>);

impl<T: Payload, const N: usize, const M: usize> Typed<T, N, M> {
    /// The object, for handing to Ruby or storing where Ruby keeps it.
    #[inline]
    pub fn value(&self) -> Value {
        Value::from_sys(self.0.value())
    }

    /// The payload, borrowed for as long as the handle is: for a payload
    /// of [`Shared`] access, which is never lent as `&mut` - Ruby calling
    /// back into the object reads it as this does. What changes is in a
    /// cell, whose guard is not held across a call that runs the caller's
    /// Ruby (`guard_across_ruby`); a `RefCell`'s refuses a second borrow
    /// that the call takes. `T` need not be `Sync` (see [`Shared`]); a `&T`
    /// of one that is not cannot enter a body run without the GVL:
    ///
    /// ```compile_fail,E0277
    /// use nupur::rb::{Error, Ruby};
    /// use nupur::typed::{Payload, Shared, Typed};
    /// struct P(core::cell::Cell<u32>);
    /// impl Payload for P { type Access = Shared; }
    /// fn f(ruby: &Ruby, t: &Typed<P, 0>) -> Result<u32, Error> {
    ///     let p = t.data();
    ///     nupur::gvl::without_gvl(ruby, || p.0.get()) // `&P` is not `Send`
    /// }
    /// ```
    #[inline]
    pub fn data(&self) -> &T
    where
        T: Payload<Access = Shared>,
    {
        self.0.get()
    }

    /// `f` given the payload, borrowed for the call alone. `f` is `Send`, so
    /// it holds no Ruby value and no `&Ruby` (neither is), and can run no
    /// Ruby: nothing of the object is borrowed when Ruby runs.
    ///
    /// ```compile_fail,E0277
    /// use nupur::rb::{prelude::*, Ruby, Value};
    /// use nupur::typed::{Exclusive, Payload, Typed};
    /// struct P(core::cell::Cell<u32>);
    /// impl Payload for P { type Access = Exclusive; }
    /// fn f(ruby: &Ruby, t: &Typed<P, 0>, v: Value) {
    ///     t.with(|_| v.is_nil()); // a Value is not `Send`
    /// }
    /// ```
    #[inline]
    pub fn with<R>(&self, f: impl FnOnce(&T) -> R + Send) -> R {
        self.0.with(f)
    }

    /// `f` given the payload to change, for the call alone: as
    /// [`with`](Self::with), `f` runs no Ruby, so nothing else holds the
    /// payload and no `&mut` is ever live twice. For a payload of
    /// [`Exclusive`] access alone: a [`Shared`] one is lent as `&T` across
    /// Ruby calls, which a `&mut` would alias.
    ///
    /// ```compile_fail,E0271
    /// use nupur::typed::{Payload, Shared, Typed};
    /// struct P;
    /// impl Payload for P { type Access = Shared; }
    /// fn f(t: &Typed<P, 0>) {
    ///     t.with_mut(|_| ()); // a Shared payload is never lent as `&mut`
    /// }
    /// ```
    #[inline]
    pub fn with_mut<R>(&self, f: impl FnOnce(&mut T) -> R + Send) -> R
    where
        T: Payload<Access = Exclusive>,
    {
        self.0.with_mut(f)
    }

    /// What the object reports to the GC as held outside Ruby's heap, which
    /// its free callback gives back.
    #[inline]
    pub fn external(&self) -> External<'_> {
        External(self.0.external())
    }

    /// Slot `I` (`I < N`, checked when it compiles). A table slot is not
    /// one, and does not compile:
    ///
    /// ```compile_fail,E0080
    /// use nupur::typed::{Payload, Shared, Typed};
    /// struct P;
    /// impl Payload for P { type Access = Shared; }
    /// fn slot(t: &Typed<P, 0, 1>) -> nupur::rb::Value {
    ///     t.root::<0>()
    /// }
    /// fn main() {
    ///     let _: fn(&Typed<P, 0, 1>) -> nupur::rb::Value = slot;
    /// }
    /// ```
    #[inline]
    pub fn root<const I: usize>(&self) -> Value {
        Value::from_sys(self.0.root::<I>())
    }

    /// Table slot `I` (`I < M`, checked when it compiles): the hidden
    /// [`IntTable`] the object was made with.
    #[inline]
    pub fn table<const I: usize>(&self) -> IntTable {
        IntTable(self.0.table::<I>())
    }
}
