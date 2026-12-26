//! The heap allocations of the layer's that may fail: room for a copy of
//! some bytes, asked for exactly and answered `false` when there is none,
//! so the caller raises `NoMemoryError` where an infallible allocation
//! would abort the process. An extension's OOM sweep can fail each in turn
//! (`inject::install`). What is copied this way: a String read as text
//! ([`crate::utf8_copy`]) or as bytes (`string::read_bytes`), and an
//! error's formatted message (`rb::error`). std alone, Ruby-free.

#![forbid(unsafe_code)]

/// The function that answers whether the next allocation fails, registered
/// by an extension's OOM sweep ([`set_alloc_injector`]).
#[cfg(feature = "alloc-inject")]
static ALLOC_INJECTOR: std::sync::OnceLock<fn() -> bool> = std::sync::OnceLock::new();

/// Register the OOM sweep's answer, once (`inject::install`, which
/// registers the raise half with it); a second registration is ignored.
#[cfg(feature = "alloc-inject")]
pub(crate) fn set_alloc_injector(fails: fn() -> bool) {
    let _ = ALLOC_INJECTOR.set(fails);
}

/// Room for exactly `len` more bytes in the empty `v`, or `false`: the one
/// allocation of a copy, which the OOM sweep can fail.
pub(crate) fn reserve_exact(v: &mut Vec<u8>, len: usize) -> bool {
    #[cfg(feature = "alloc-inject")]
    if ALLOC_INJECTOR.get().is_some_and(|fails| fails()) {
        return false;
    }
    #[allow(
        clippy::disallowed_methods,
        reason = "std's fallible reserve, with the sweep's hook above: what every other reserve of the layer goes through"
    )]
    v.try_reserve_exact(len).is_ok()
}

/// A copy of `bytes` on the heap, exactly as long, or `None` when there is
/// no memory for it.
pub(crate) fn copy_of(bytes: &[u8]) -> Option<Vec<u8>> {
    let mut v = Vec::new();
    if !reserve_exact(&mut v, bytes.len()) {
        return None;
    }
    #[allow(
        clippy::disallowed_methods,
        reason = "the room was reserved above, so it cannot grow"
    )]
    v.extend_from_slice(bytes);
    Some(v)
}
