//! An object hidden from Ruby while it is made whole, and shown once.
//!
//! `rb_obj_hide` takes an object's class away, so `ObjectSpace` does not
//! list it and no Ruby code can find it; `rb_obj_reveal` gives a class back.
//! A hidden object has no class, so Ruby code handed one would crash, and
//! one shown twice, or one that Ruby code already holds, has its class
//! overwritten, and one shown with a class of another kind's - a Hash as
//! a String - is read by that class's methods as what it is not. [`Hidden`]
//! makes that order a type: it is made by hiding an object nothing else
//! holds, keeps the class it took, lends only what a hidden object may be
//! asked, and is consumed by [`reveal`](Hidden::reveal), which gives that
//! class back and answers the object as its kind again. It is not `Copy`,
//! and its object cannot be had in the meantime. No other code of the crate
//! or its users shows a hidden object: `rb_obj_reveal` is called only here.
//!
//! A hidden Hash is also what `rb_hash_bulk_insert` needs: one no Ruby code
//! can have frozen or be walking ([`Hidden::bulk_insert`]).

#![allow(unsafe_code)]

use crate::c_args::CPairs;
use crate::kind::{Cls, Hsh, Str};
use crate::protect::{self, Caught, Plain, Protected};
use crate::raising;
use crate::state::Refused;
use crate::value::{Ruby, Value};

/// A kind of object that may be hidden.
pub trait Hideable: Copy + sealed::Sealed {
    #[doc(hidden)]
    fn value(self) -> Value;
}

mod sealed {
    pub trait Sealed {}
    impl Sealed for super::Hsh {}
    impl Sealed for super::Str {}
    impl Sealed for super::Value {}
}

impl Hideable for Hsh {
    #[inline(always)]
    fn value(self) -> Value {
        self.as_value()
    }
}

impl Hideable for Str {
    #[inline(always)]
    fn value(self) -> Value {
        self.as_value()
    }
}

impl Hideable for Value {
    #[inline(always)]
    fn value(self) -> Value {
        self
    }
}

/// An object `rb_obj_hide` has taken the class of: held only here, with
/// that class, until [`reveal`](Self::reveal) gives it back. Dropped
/// unrevealed it stays hidden, for the GC to free. It owns nothing a
/// `longjmp` would skip, so a protected call may answer one.
pub struct Hidden<K: Hideable> {
    object: K,
    /// The class taken: `None` for an immediate, which has none.
    class: Option<Cls>,
}

impl<K: Hideable> Plain for Hidden<K> {}
impl<K: Hideable> crate::protect::plain::Sealed for Hidden<K> {}

/// What a protected call that fills a hidden Hash answers: the Hash, or why
/// a pair was refused.
pub enum Filled {
    /// Every pair went in.
    Whole(Hidden<Hsh>),
    /// A pair was refused, and nothing was inserted.
    Refused(Refused),
}

impl Plain for Filled {}
impl crate::protect::plain::Sealed for Filled {}

impl Filled {
    /// As a `Result`.
    #[inline(always)]
    pub fn into_result(self) -> Result<Hidden<Hsh>, Refused> {
        match self {
            Filled::Whole(h) => Ok(h),
            Filled::Refused(why) => Err(why),
        }
    }
}

impl<K: Hideable> Hidden<K> {
    /// Hide `object`.
    ///
    /// # Safety
    ///
    /// `object` is one nothing else refers to - no Ruby code holds it, and
    /// none will be handed it while it is hidden. (An immediate has no class
    /// to take and is left as it is.)
    #[inline(always)]
    pub(crate) unsafe fn hide(object: K) -> Hidden<K> {
        /* Read before it is taken: the class it is shown with again. */
        let class = crate::non_raising::header_klass(object.value()).and_then(Cls::new);
        // SAFETY: the caller's contract.
        unsafe { crate::non_raising::rb_obj_hide(object.value()) };
        Hidden { object, class }
    }

    /// The object, for a String `UnfilledStr` abandons: emptied, and never
    /// shown.
    ///
    /// # Safety
    ///
    /// The object is handed to no Ruby code, ever: it has no class.
    #[inline(always)]
    pub(crate) unsafe fn into_kept(self) -> K {
        self.object
    }

    /// Show the object again, with the class `hide` took, and
    /// answer it as its kind. A failure (out of memory: the class is written
    /// with a write barrier) leaves it hidden, for the GC.
    #[inline]
    pub fn reveal(self, gvl: &Ruby) -> Result<K, Caught> {
        let Hidden { object, class } = self;
        // SAFETY: the closure makes nothing with a destructor.
        unsafe {
            protect::call(gvl, move |inside| {
                protect::injected_raise(inside);
                show(inside, object.value(), class);
            })
        }?;
        Ok(object)
    }
}

impl Hidden<Hsh> {
    /// A hidden Hash with room for about `capa` entries, made and hidden
    /// with nothing between.
    #[inline(always)]
    pub fn new_capa(inside: &Protected, capa: usize) -> Hidden<Hsh> {
        let hash = raising::rb_hash_new_capa(inside, crate::int::capacity(capa));
        // SAFETY: the Hash made just now, which nothing else holds.
        unsafe { Hidden::hide(hash) }
    }

    /// `rb_hash_bulk_insert` of `pairs`: a key that is not one Ruby hashes
    /// in C is refused before anything is inserted. The Hash is one no Ruby
    /// code can have frozen or be walking - it is hidden.
    #[inline(always)]
    pub fn bulk_insert(&self, inside: &Protected, pairs: CPairs<'_>) -> Result<(), Refused> {
        // SAFETY: a hidden Hash: nothing can have frozen it or be walking it.
        unsafe { raising::rb_hash_bulk_insert(inside, pairs, self.object) }
    }

    /// A hidden Hash holding `pairs`, made in one protected call: made,
    /// hidden, and filled with nothing between.
    #[inline(always)]
    pub fn new_filled(inside: &Protected, capa: usize, pairs: CPairs<'_>) -> Filled {
        let hash = Hidden::new_capa(inside, capa);
        match hash.bulk_insert(inside, pairs) {
            Ok(()) => Filled::Whole(hash),
            Err(why) => Filled::Refused(why),
        }
    }

    /// [`bulk_insert`](Self::bulk_insert) of `pairs`, then
    /// [`reveal`](Hidden::reveal), in one protected call: the Hash is shown
    /// only if every pair went in.
    #[inline]
    pub fn bulk_insert_then_reveal(
        self,
        gvl: &Ruby,
        pairs: CPairs<'_>,
    ) -> Result<Result<Hsh, Refused>, Caught> {
        let Hidden {
            object: hash,
            class,
        } = self;
        let fill = move |inside: &Protected| {
            protect::injected_raise(inside);
            // SAFETY: a hidden Hash (`Hidden`): nothing can have frozen it
            // or be walking it.
            let filled = unsafe { raising::rb_hash_bulk_insert(inside, pairs, hash) };
            if filled.is_ok() {
                show(inside, hash.as_value(), class);
            }
            filled
        };
        // SAFETY: `fill` makes nothing with a destructor.
        unsafe { protect::call(gvl, fill) }.map(|filled| filled.map(|()| hash))
    }

    /// How many keys it holds.
    #[inline(always)]
    pub fn len(&self) -> usize {
        crate::non_raising::hash_len(self.object)
    }

    /// Whether it holds no key.
    #[inline(always)]
    pub fn is_empty(&self) -> bool {
        self.len() == 0
    }
}

/// `rb_obj_reveal` of `object`, hidden by [`Hidden::hide`], with the class
/// it took: the one way to show an object again, so an object is shown only
/// once and only as what it was.
#[inline(always)]
fn show(inside: &Protected, object: Value, class: Option<Cls>) {
    if let Some(class) = class {
        // SAFETY: hidden by `hide` (its contract: nothing else refers to it)
        // and shown once, as its `Hidden` is consumed; with the class it
        // had.
        unsafe { raising::rb_obj_reveal(inside, object, class) };
    }
}

/// A Hash hidden for good: an object's private table from small
/// non-negative integers to values, kept only in its owner's slot
/// (`Root<Table>`). It is never shown, and its value is never handed out:
/// a hidden object has no class, and Ruby code given one would crash. Its
/// keys are Fixnums, which Ruby hashes and compares in C.
#[derive(Clone, Copy)]
#[repr(transparent)]
pub struct Table(Hsh);

/// A [`Table`] key past a Fixnum (past 2^30 - 1 on Windows): refused,
/// never wrapped round.
#[derive(Clone, Copy, Debug)]
pub struct KeyPastFixnum;

impl Table {
    /// An empty table, made and hidden with nothing between.
    #[inline(always)]
    pub fn new(inside: &Protected) -> Table {
        let hash = raising::rb_hash_new_capa(inside, crate::int::capacity(0));
        // SAFETY: the Hash made just now, which nothing else holds, and
        // never shown.
        unsafe { crate::non_raising::rb_obj_hide(hash.as_value()) };
        Table(hash)
    }

    /// The GVL, which the table's being a live value proves.
    #[inline(always)]
    pub fn ruby(&self) -> &Ruby {
        /* A value is live only on a Ruby thread holding the GVL. */
        Ruby::lent()
    }

    /// The value at `n`, or `None` - also for an `n` past a Fixnum, which
    /// no entry can have.
    #[inline(always)]
    pub fn get(self, inside: &Protected, n: u32) -> Option<Value> {
        let key = inside.ruby().fixnum(i64::from(n))?;
        /* A Fixnum key is never refused. */
        raising::rb_hash_lookup2(inside, self.0, key.as_value())
            .ok()
            .flatten()
    }

    /// Set the value at `n`.
    #[inline(always)]
    pub fn set(self, inside: &Protected, n: u32, v: Value) -> Result<(), KeyPastFixnum> {
        let key = inside.ruby().fixnum(i64::from(n)).ok_or(KeyPastFixnum)?;
        /* Neither frozen (hidden, so nothing could freeze it) nor refused
         * for its key (a Fixnum). */
        let _ = raising::rb_hash_aset(inside, self.0, key.as_value(), v);
        Ok(())
    }
}

impl crate::value::kept::Sealed for Table {}
impl crate::value::Kept for Table {
    #[inline(always)]
    fn word(self) -> rb_sys::VALUE {
        self.0.as_value().as_raw()
    }
    #[inline(always)]
    unsafe fn of_word(w: rb_sys::VALUE) -> Table {
        // SAFETY: the caller's: a word `word` gave, a table's.
        Table(unsafe { <Hsh as crate::value::Kept>::of_word(w) })
    }
}
