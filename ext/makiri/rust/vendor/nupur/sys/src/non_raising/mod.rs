//! Ruby's C that raises nothing, outside the protection, each call taking a
//! proof of the GVL - the value it is about ([`Value`]), or the token
//! ([`Ruby`]) when it takes none. Not all of it reads: some C here writes
//! (`rb_obj_hide`, `rb_gc_adjust_memory_usage`) or releases the GVL
//! (`rb_thread_call_without_gvl2`); what they share is that none can
//! raise. Here are the C functions the lints' table finds no raise in
//! (`nupur_lints`' `NON_RAISING`, and the one `REVIEWED` for any caller),
//! the inline reads of rb-sys's stable API, and the C globals that hold a
//! class.
//!
//! A function that can raise, but raises nothing under a precondition
//! (`rb_enc_get` of a String, `rb_str_unlocktmp` of a locked one), is here
//! named for that precondition, which its argument's kind proves or its
//! `unsafe` contract states: a caller inherits no reason it has not shown
//! in its own SAFETY. Each is with what it is about, where a module below
//! is about that (`rb_enc_get` in `encoding`, `rb_absint_size` in
//! `reads`).
//!
//! By what each is about (the modules are private; every item is
//! re-exported here, so `non_raising::name` is the path):
//!
//! - `gvl`: the token's own calls. Those with plain arguments
//!   (`rb_block_given_p`, `rb_gc_adjust_memory_usage`) are safe, and the call
//!   that releases the GVL is not.
//! - `header` and `inline`: a heap object's header, and the stable API's
//!   inline reads of a value's kind and flags.
//! - `reads`: a value proved to be of a kind (a String's bytes, an Array's
//!   elements, a Hash's size, a Bignum's sign).
//! - `encoding`: the encodings, the builtin indices and a String's own.
//! - `globals`: the C globals that hold a class.
//! - `precondition`: the calls that raise nothing under a precondition
//!   and are about none of the above: a String's lock and its emptying, a
//!   hidden ivar, how two classes are related.
//! - `process`: what needs no proof of the GVL.
//!
//! What a TypedData type's GC callbacks call (`rb_gc_mark`, `ruby_xfree`)
//! is not here: it is [`crate::data_type`]'s, behind the tokens those
//! callbacks are handed.
//!
//! The stable API's lengths come back in Rust's widths (`usize`, `i64`),
//! through [`crate::int`]. The C functions keep their C signatures.
//!
//! # Safety
//!
//! A function is an `unsafe fn` for what its types cannot show: a value of
//! the kind the C function names (a String, a Bignum), a pointer to memory
//! it may read (or write, or free) for the call. A value being live, and the
//! GVL held, are the [`Value`]'s and the [`Ruby`]'s.

#![allow(unsafe_code)]
#![allow(clippy::missing_safety_doc)]

use core::ffi::{c_int, c_void};

use rb_sys::stable_api::{get_default, StableApiDefinition};

use crate::data_type::DataType;
use crate::value::{Ruby, Value, QTRUE};
use crate::{ruby_value_type, size_t, ssize_t};
use rb_sys::rb_unblock_function_t;
use rb_sys::VALUE;

mod encoding;
mod globals;
mod gvl;
mod header;
mod inline;
mod precondition;
mod process;
mod reads;

pub use encoding::*;
pub use globals::*;
pub use gvl::*;
pub use header::*;
pub use inline::*;
pub use precondition::*;
pub use process::*;
pub use reads::*;

/* The kinds are `crate::kind`'s; re-exported, so each stays reachable here. */
pub use crate::kind::{
    Ary, Big, Cls, Enc, Exc, Flo, Hsh, Int, IntKind, Mdl, Nsp, Rng, StaticSym, Str, Sym,
};
