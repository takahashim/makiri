//! What needs no proof of the GVL: the native thread, the stack, the
//! running Ruby's API version.

#![allow(unsafe_code)]
#![allow(clippy::missing_safety_doc)]

/// `ruby_native_thread_p`: whether this thread is one Ruby made. The one
/// read that needs no proof - it is the question of whether there is one -
/// and is safe from any thread.
#[inline(always)]
#[cfg_attr(
    dylint_lib = "nupur_lints",
    allow(
        ffi_without_gvl_proof,
        reason = "asks whether this is a Ruby thread at all, which any thread may ask"
    )
)]
pub fn ruby_native_thread_p() -> bool {
    // SAFETY: reads the thread-local Ruby keeps for its own threads, and
    // answers 0 on any other.
    unsafe { rb_sys::ruby_native_thread_p() != 0 }
}

/// Whether the stack is nearly spent (`ruby_stack_check`), on a thread Ruby
/// runs - with the GVL or without it, as each reads its own stack's bounds.
/// A thread Ruby does not run has no execution context to read, and is
/// answered "room left", as a build with no probe answers. Safe from any
/// thread, so it takes no proof.
#[inline]
#[cfg_attr(
    dylint_lib = "nupur_lints",
    allow(
        ffi_without_gvl_proof,
        reason = "reads the stack only on a thread Ruby made, with the GVL or without it, as `ruby_native_thread_p` answers first"
    )
)]
pub fn ruby_stack_low() -> bool {
    // SAFETY: `ruby_stack_check` runs only on a thread Ruby made, where it
    // takes no argument, raises nothing, and reads that thread's bounds.
    ruby_native_thread_p() && unsafe { rb_sys::ruby_stack_check() != 0 }
}

/// The running Ruby's API `MAJOR.MINOR`, read from the `ruby_api_version`
/// it exports (three ints, whose layout no Ruby changes). Needs no proof:
/// libruby is loaded before any of this runs.
#[inline]
pub fn running_api_version() -> (i64, i64) {
    // SAFETY: an immutable `const int[3]` libruby exports, read by value.
    let (major, minor) = unsafe { (rb_sys::ruby_api_version[0], rb_sys::ruby_api_version[1]) };
    (i64::from(major), i64::from(minor))
}
