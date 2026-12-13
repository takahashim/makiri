//! Values kept for the rest of the process ([`Rooted`]): registered with
//! the GC as mark roots, so never collected or moved, and readable from any
//! thread that holds its Ractor's GVL - only a kind every Ractor may read
//! ([`Shareable`]).

#![allow(unsafe_code)]

use crate::kind::{Cls, Exc, Mdl};
use crate::protect::Protected;
use crate::typed::DataCls;
use crate::value::{Ruby, Value};

/// A kind every Ractor may read: a class or a module, which Ruby makes
/// shareable as it creates one (`FL_SHAREABLE`, `class_alloc`). Sealed.
pub trait Shareable: Copy + sealed::Sealed {}

mod sealed {
    pub trait Sealed {
        fn value(self) -> crate::value::Value;
    }
}

macro_rules! shareable {
    ($($t:ty => |$v:ident| $e:expr),* $(,)?) => {$(
        impl sealed::Sealed for $t {
            #[inline(always)]
            fn value(self) -> Value {
                let $v = self;
                $e
            }
        }
        impl Shareable for $t {}
    )*};
}

shareable!(
    Cls => |c| c.as_value(),
    Mdl => |m| m.as_value(),
    Exc => |e| e.as_value(),
    DataCls => |d| d.class().as_value(),
);

/// A [`Shareable`] value rooted with the GC for the rest of the process.
#[derive(Clone, Copy)]
pub struct Rooted<K>(K);

// SAFETY: a `Rooted` is read only through `get`, which takes the GVL's
// token; the value is rooted and pinned by `register`, never released, and
// `Shareable`, so a thread of any Ractor may read it.
unsafe impl<K: Shareable> Send for Rooted<K> {}
// SAFETY: as `Send`.
unsafe impl<K: Shareable> Sync for Rooted<K> {}

impl<K: Shareable> Rooted<K> {
    /// `k`, rooted for the rest of the process (`rb_gc_register_mark_object`):
    /// raises `NoMemoryError` when the root table cannot grow.
    #[inline]
    pub fn register(inside: &Protected, k: K) -> Rooted<K> {
        crate::raising::rb_gc_register_mark_object(inside, sealed::Sealed::value(k));
        Rooted(k)
    }

    /// The value it keeps, read with the GVL held.
    #[inline(always)]
    pub fn get(self, _: &Ruby) -> K {
        self.0
    }
}
