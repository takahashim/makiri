//! The places in the Ruby layer that must not unwind, and the check that they
//! cannot - the layer's own copy of the mechanism. It lives here, under
//! nupur, because the functions Ruby calls do: the protect thunk
//! ([`crate::protect`]), the GC callbacks ([`crate::data_type`]), a method's
//! trampoline and `Init_` ([`crate::entry`]), the GVL-released body and its
//! unblock function, a walk's callback, and this crate's guards' `Drop`s -
//! every site listed below. Nupur declares the few of its own (a guard's
//! `Drop`) with [`no_unwind_sites!`](crate::no_unwind_sites) in
//! `nupur::no_unwind`. An extension keeps its own for its types' `Drop`s,
//! and for code of its built without Ruby, where this module does not exist.
//!
//! With them, what a site that catches a panic hands on ([`Panic`]).
//!
//! An unwind out of an `extern "C"` function aborts the process (Rust stops it
//! at the boundary, since C frames have no unwind tables), and so does a panic
//! in a `Drop` that runs while another panic unwinds - or in a GC free
//! callback, which is both. Each such body is listed here as a [`Site`], and
//! runs inside [`must_not_unwind`].
//!
//! In a normal build that costs nothing: a site's guard is a zero-sized value
//! with no `Drop`. Built with `--cfg nupur_no_unwind` (`rake no_unwind`), each
//! site's guard gets a `Drop` that calls a symbol nobody defines,
//! `nupur_unwinds_<site>` - and the only path that runs it is an unwind out
//! of the body, since a normal return forgets it. The optimizer removes that
//! path exactly when it can prove the body never unwinds, so the symbol is
//! left undefined in the release build precisely for a site that CAN unwind:
//! the check is the compiler's own proof, not a reading of the code. (The
//! `no-panic` crate's technique, without the dependency; macOS links an
//! undefined symbol without complaint, so the task reads them with `nm -u`.)

#![allow(unsafe_code)]

/// A caught panic's payload, as `catch_unwind` answers it: what a site that
/// must not unwind catches inside a C frame (a walk's visit, a GVL-released
/// body, a method's body) and hands back, for its caller to resume once the
/// C frames are gone.
pub type Panic = Box<dyn core::any::Any + Send + 'static>;

/// A body that must not unwind: its guard is armed before the body runs and
/// disarmed after, so only an unwind drops it.
pub trait Site: Sized {
    fn arm() -> Self;
    #[inline(always)]
    fn disarm(self) {
        core::mem::forget(self);
    }
}

/// Run `body` as `S`, a site that must not unwind.
#[inline(always)]
pub fn must_not_unwind<S: Site, R>(body: impl FnOnce() -> R) -> R {
    let armed = S::arm();
    let out = body();
    armed.disarm();
    out
}

/// Declare sites: each a [`Site`] whose guard, in the check build
/// (`--cfg nupur_no_unwind`), calls the undefined symbol named beside it.
/// Exported so that Nupur declares its own sites where they are, and this
/// crate only the ones it holds; the cfg is the crate's that expands it,
/// which the check build sets for both.
#[macro_export]
macro_rules! no_unwind_sites {
    ($($(#[$doc:meta])* $name:ident => $sym:literal,)*) => {$(
        $(#[$doc])*
        pub struct $name(());
        impl $crate::no_unwind::Site for $name {
            #[inline(always)]
            fn arm() -> $name {
                $name(())
            }
        }
        #[cfg(nupur_no_unwind)]
        impl Drop for $name {
            #[inline(always)]
            fn drop(&mut self) {
                unsafe extern "C" {
                    #[link_name = $sym]
                    fn unwinds();
                }
                // SAFETY: never defined, so never called: a build that keeps
                // this call fails the check rather than running it.
                unsafe { unwinds() }
            }
        }
    )*};
}

no_unwind_sites! {
    /// [`crate::protect::call`]'s `rb_protect` thunk.
    ProtectThunk => "nupur_unwinds_protect_thunk",
    /// A type's mark callback (`crate::typed`'s).
    GcMark => "nupur_unwinds_gc_mark",
    /// A non-embeddable type's free callback: the data's drop, and its
    /// `xfree`.
    GcFree => "nupur_unwinds_gc_free",
    /// An embeddable type's free callback.
    GcFreeEmbedded => "nupur_unwinds_gc_free_embedded",
    /// A type's memsize callback.
    GcMemsize => "nupur_unwinds_gc_memsize",
    /// [`crate::raising::rb_hash_foreach`]'s callback.
    HashEach => "nupur_unwinds_hash_each",
    /// [`crate::non_raising::rb_thread_call_without_gvl2`]'s body, run with
    /// the GVL released.
    GvlBody => "nupur_unwinds_gvl_body",
    /// [`crate::non_raising::rb_thread_call_without_gvl2`]'s unblock
    /// function, which Ruby calls from another thread.
    GvlUnblock => "nupur_unwinds_gvl_unblock",
    /// [`crate::typed::Obj`]'s `Drop`, which hands its value to
    /// `keep_alive`.
    DropObj => "nupur_unwinds_drop_obj",
    /// [`crate::non_raising::LockedStr::lend`]'s guard, which unlocks the
    /// String - while a panic unwinds, too.
    DropUnlock => "nupur_unwinds_drop_unlock",
    /// A method's trampoline ([`crate::entry`]).
    Method => "nupur_unwinds_method",
    /// The extension's `Init_` ([`crate::entry::run_init`]).
    Init => "nupur_unwinds_init",
    /// The check's own control (`self_test`): a body that CAN unwind, so a
    /// check build that still works leaves exactly this symbol undefined.
    SelfTest => "nupur_unwinds_self_test",
}

/// The control for `rake no_unwind`, called from the extension's `Init_` in the check
/// build only: were the guard ever optimized away whole, every site would
/// pass, and this one would too - which the task refuses.
#[cfg(nupur_no_unwind)]
#[allow(clippy::panic, reason = "the check's control must be able to unwind")]
pub fn self_test() {
    must_not_unwind::<SelfTest, _>(|| {
        if core::hint::black_box(false) {
            panic!("no_unwind self-test");
        }
    })
}
