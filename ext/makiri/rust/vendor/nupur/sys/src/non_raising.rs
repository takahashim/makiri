//! Ruby's C that raises nothing, outside the protection, each call taking a
//! proof of the GVL - the value it is about ([`Value`]), or the token
//! ([`Ruby`]) when it takes none. Not all of it reads: some C here writes
//! (`rb_obj_hide`, `rb_gc_adjust_memory_usage`, `ruby_xfree`) or releases the
//! GVL (`rb_thread_call_without_gvl2`); what they share is that none can
//! raise. Here are the C functions the lints' table finds no raise in
//! (`nupur_lints`' `NON_RAISING`, and the one `REVIEWED` for any caller),
//! the inline reads of rb-sys's stable API, and the C globals that hold a
//! class.
//!
//! A function that can raise, but raises nothing under a precondition
//! (`rb_enc_get` of a String, `rb_gc_mark` in a mark callback), is here
//! named for that precondition, which its `unsafe` contract states: a
//! caller inherits no reason it has not shown in its own SAFETY.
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
use crate::value::{Root, Ruby, Value};
use crate::{rb_encoding, ruby_value_type, size_t, ssize_t, ID};
use rb_sys::rb_unblock_function_t;
use rb_sys::VALUE;

macro_rules! with_gvl {
    ($(fn $name:ident($($arg:ident: $ty:ty),*) $(-> $ret:ty)?;)*) => {$(
        #[doc = concat!("`", stringify!($name), "`, with the GVL; raises nothing.")]
        #[inline(always)]
        pub unsafe fn $name(_: &Ruby, $($arg: $ty),*) $(-> $ret)? {
            // SAFETY: the caller's (the module's contract); the token is the
            // GVL.
            unsafe { rb_sys::$name($($arg),*) }
        }
    )*};
}

with_gvl! {
    fn rb_ascii8bit_encindex() -> c_int;
    fn rb_block_given_p() -> c_int;
    fn rb_enc_from_index(idx: c_int) -> *mut rb_encoding;
    fn rb_ext_ractor_safe(flag: bool);
    fn rb_gc_adjust_memory_usage(diff: ssize_t);
    fn rb_keyword_given_p() -> c_int;
    fn rb_thread_call_without_gvl2(
        func: Option<unsafe extern "C" fn(arg1: *mut c_void) -> *mut c_void>,
        data1: *mut c_void,
        ubf: rb_unblock_function_t,
        data2: *mut c_void
    ) -> *mut c_void;
    fn rb_usascii_encindex() -> c_int;
    fn rb_utf8_encindex() -> c_int;
    fn rb_utf8_encoding() -> *mut rb_encoding;
}

/// `rb_enc_to_index`: an encoding's index - a read of the encoding's own
/// struct, which needs no GVL.
///
/// # Safety
///
/// `enc` is one of Ruby's encodings, which live for the process.
#[inline(always)]
#[cfg_attr(
    dylint_lib = "nupur_lints",
    allow(
        ffi_without_gvl_proof,
        reason = "reads a field of an encoding, which lives for the process and is never written"
    )
)]
pub unsafe fn rb_enc_to_index(enc: *const rb_encoding) -> c_int {
    // SAFETY: the contract.
    unsafe { rb_sys::rb_enc_to_index(enc) }
}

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

/// `rb_ary_entry`: element `off`, `nil` past the end.
///
/// # Safety
///
/// `ary` is an Array.
#[inline(always)]
pub unsafe fn rb_ary_entry(ary: Value, off: core::ffi::c_long) -> Value {
    // SAFETY: the contract; the read is bounds-checked by Ruby, and answers
    // an element (live while the Array is) or `nil`.
    unsafe { Value::from_raw(rb_sys::rb_ary_entry(ary.as_raw(), off)) }
}

/// `rb_obj_hide`: take `obj`'s class away.
///
/// # Safety
///
/// `obj` is a heap object no Ruby code holds, and none will be handed while
/// it is hidden.
#[inline(always)]
pub unsafe fn rb_obj_hide(obj: Value) {
    // SAFETY: the contract.
    unsafe { rb_sys::rb_obj_hide(obj.as_raw()) };
}

/// `rb_typeddata_is_kind_of`: is `obj` a TypedData object of `data_type`?
#[inline(always)]
pub fn rb_typeddata_is_kind_of(obj: Value, data_type: &DataType) -> bool {
    // SAFETY: `obj` is live, and `data_type` a type's own table.
    unsafe { rb_sys::rb_typeddata_is_kind_of(obj.as_raw(), data_type.as_ptr()) != 0 }
}

/// A heap object's header flags word (`RBasic::flags`), as bits.
///
/// # Safety
///
/// `v` is a heap object (not an immediate), whose header is `RBasic`.
#[inline(always)]
pub unsafe fn rbasic_flags(v: Value) -> usize {
    // SAFETY: the contract.
    crate::int::word(unsafe { (*(v.as_raw() as *const rb_sys::RBasic)).flags })
}

/// A heap object's class as its header holds it (`RBasic::klass`): no
/// method call, no singleton class made.
///
/// # Safety
///
/// As [`rbasic_flags`].
#[inline(always)]
pub unsafe fn rbasic_klass(v: Value) -> Value {
    // SAFETY: the contract; the class lives as long as its instance.
    unsafe { Value::from_raw((*(v.as_raw() as *const rb_sys::RBasic)).klass) }
}

/// Whether `v` is a hidden object: a heap object whose header holds no
/// class (`rb_obj_hide`'s), which Ruby code given would crash on. An
/// immediate is not.
#[inline(always)]
pub fn hidden_p(v: Value) -> bool {
    // SAFETY: a live value; a non-immediate has a header to read.
    !special_const_p(v) && unsafe { rbasic_klass(v) }.as_raw() == 0
}

/// Marks a String's bytes known valid in its encoding - all ASCII
/// (`7BIT`) when `ascii`, else `VALID` - so Ruby never scans them for it:
/// `RB_ENC_CODERANGE_SET`, an inline function of Ruby's headers, which
/// replaces the bits under `RUBY_ENC_CODERANGE_MASK` in the header flags.
///
/// # Safety
///
/// `v` is a String that no other thread can see yet, and its bytes are
/// valid in its encoding (and all ASCII when `ascii`). Ruby's string
/// functions take the mark on trust: a wrong one breaks an invariant they
/// rely on.
#[inline]
pub unsafe fn str_mark_coderange(v: Value, ascii: bool) {
    use rb_sys::ruby_coderange_type as cr;
    let mark = if ascii {
        cr::RUBY_ENC_CODERANGE_7BIT
    } else {
        cr::RUBY_ENC_CODERANGE_VALID
    } as VALUE;
    let mask = cr::RUBY_ENC_CODERANGE_MASK as VALUE;
    // SAFETY: the contract: a heap object (a String), seen by this thread
    // alone, whose header is `RBasic`.
    unsafe {
        let basic = v.as_raw() as *mut rb_sys::RBasic;
        (*basic).flags = ((*basic).flags & !mask) | mark;
    }
}

/* ---- the stable API's inline reads ---- */

/// `RB_TEST`: Ruby's truthiness.
#[inline(always)]
pub fn rb_test(v: Value) -> bool {
    get_default().rb_test(v.as_raw())
}

/// `RB_SPECIAL_CONST_P`: an immediate.
#[inline(always)]
pub fn special_const_p(v: Value) -> bool {
    get_default().special_const_p(v.as_raw())
}

/// `RB_FIXNUM_P`.
#[inline(always)]
pub fn fixnum_p(v: Value) -> bool {
    get_default().fixnum_p(v.as_raw())
}

/// `RB_FIX2LONG`, in Rust's width: `v` must be a Fixnum.
#[inline(always)]
pub fn fix2long(v: Value) -> i64 {
    i64::from(get_default().fix2long(v.as_raw()))
}

/// Whether `v` is marked shareable between Ractors: an immediate, or a heap
/// object with `RUBY_FL_SHAREABLE`. A flag read, so `false` is not "not
/// shareable": Ruby marks a frozen object only when it is first asked, and
/// `rb_ractor_shareable_p_continue` (which walks it, allocating) answers
/// one not marked yet.
#[inline(always)]
pub fn marked_shareable_p(v: Value) -> bool {
    const SHAREABLE: usize = rb_sys::ruby_fl_type::RUBY_FL_SHAREABLE as usize;
    // SAFETY: a live value; a non-immediate has a header to read.
    special_const_p(v) || unsafe { rbasic_flags(v) } & SHAREABLE != 0
}

/// `RB_OBJ_FROZEN` of a heap object.
#[inline(always)]
pub unsafe fn frozen_p(v: Value) -> bool {
    // SAFETY: the caller's: a non-immediate value.
    unsafe { get_default().frozen_p(v.as_raw()) }
}

/// `rb_type`.
#[inline(always)]
pub fn rb_type(v: Value) -> ruby_value_type {
    // SAFETY: a live value, by type.
    unsafe { get_default().rb_type(v.as_raw()) }
}

/// `RB_SYMBOL_P`.
#[inline(always)]
pub fn symbol_p(v: Value) -> bool {
    // SAFETY: a live value, by type.
    unsafe { get_default().symbol_p(v.as_raw()) }
}

/// `RB_INTEGER_TYPE_P`.
#[inline(always)]
pub fn integer_type_p(v: Value) -> bool {
    // SAFETY: a live value, by type.
    unsafe { get_default().integer_type_p(v.as_raw()) }
}

/// `RB_FLOAT_TYPE_P`.
#[inline(always)]
pub fn float_type_p(v: Value) -> bool {
    // SAFETY: a live value, by type.
    unsafe { get_default().float_type_p(v.as_raw()) }
}

/// `RBIGNUM_NEGATIVE_P`.
#[inline(always)]
pub unsafe fn bignum_negative_p(v: Value) -> bool {
    // SAFETY: the caller's: a live Bignum.
    unsafe { get_default().bignum_negative_p(v.as_raw()) }
}

/// `RSTRING_LEN`, as a `usize`.
#[inline(always)]
pub unsafe fn rstring_len(v: Value) -> usize {
    // SAFETY: the caller's: a live String.
    crate::int::len(unsafe { get_default().rstring_len(v.as_raw()) })
}

/// `RSTRING_PTR`.
#[inline(always)]
pub unsafe fn rstring_ptr(v: Value) -> *const core::ffi::c_char {
    // SAFETY: the caller's: a live String.
    unsafe { get_default().rstring_ptr(v.as_raw()) }
}

/// `RARRAY_LEN`, as a `usize`.
#[inline(always)]
pub unsafe fn rarray_len(v: Value) -> usize {
    // SAFETY: the caller's: a live Array.
    crate::int::len(unsafe { get_default().rarray_len(v.as_raw()) })
}

/// `RHASH_SIZE`.
#[inline(always)]
pub unsafe fn rhash_size(v: Value) -> usize {
    // SAFETY: the caller's: a live Hash.
    unsafe { get_default().rhash_size(v.as_raw()) }
}

/// `NUM2DBL` of a Float.
#[inline(always)]
pub unsafe fn num2dbl(v: Value) -> f64 {
    // SAFETY: the caller's: a live Float.
    unsafe { get_default().num2dbl(v.as_raw()) }
}

/// `RTYPEDDATA_GET_DATA`.
#[inline(always)]
pub unsafe fn rtypeddata_get_data(v: Value) -> *mut c_void {
    // SAFETY: the caller's: a live TypedData object.
    unsafe { get_default().rtypeddata_get_data(v.as_raw()) }
}

/* ---- the C globals that hold a class ---- */

macro_rules! globals {
    ($($name:ident,)*) => {$(
        #[doc = concat!("`", stringify!($name), "`, a C global Ruby sets once at boot.")]
        #[inline(always)]
        #[allow(non_snake_case)]
        pub fn $name(_: &Ruby) -> Value {
            // SAFETY: set at boot and never again, to a class that lives as
            // long as the process; a Ruby thread (the token) runs after boot.
            unsafe { Value::from_raw(rb_sys::$name) }
        }
    )*};
}

globals! {
    rb_cArray,
    rb_cEncoding,
    rb_cFloat,
    rb_cHash,
    rb_cInteger,
    rb_cObject,
    rb_cRange,
    rb_cString,
    rb_cSymbol,
    rb_eArgError,
    rb_eEncodingError,
    rb_eException,
    rb_eFrozenError,
    rb_eIndexError,
    rb_eKeyError,
    rb_eLoadError,
    rb_eNoMemError,
    rb_eNotImpError,
    rb_eRangeError,
    rb_eRuntimeError,
    rb_eStandardError,
    rb_eStopIteration,
    rb_eThreadError,
    rb_eTypeError,
    rb_eZeroDivError,
}

/* ---- the C calls that raise, but not under their precondition ---- */
/*
 * Each of these C functions can raise, and raises nothing under one
 * precondition, which the wrapper's name and contract state: the reason is
 * the precondition's, so a caller that upholds it (its `unsafe` block's
 * SAFETY says how) inherits nothing it has not shown. The `allow` is at the
 * one call of the C function, here.
 */

/// `rb_str_unlocktmp` of a String locked with `rb_str_locktmp`: clears the
/// lock flag, and allocates nothing.
///
/// # Safety
///
/// `str` is a String that is locked (`rb_str_locktmp` succeeded on it and
/// it has not been unlocked since).
#[inline(always)]
#[cfg_attr(
    dylint_lib = "nupur_lints",
    allow(
        raising_call_outside_protect,
        reason = "rb_str_unlocktmp raises only for a String that is not locked; the contract is one that is"
    )
)]
pub unsafe fn str_unlocktmp_of_locked(str: Value) {
    // SAFETY: the contract.
    unsafe {
        rb_sys::rb_str_unlocktmp(str.as_raw());
    }
}

/// `rb_enc_get` of a String: the encoding it is tagged with.
///
/// # Safety
///
/// `str` is a String (not a File, whose encoding is a method call, nor
/// a Symbol, whose is a String made).
#[inline(always)]
#[cfg_attr(
    dylint_lib = "nupur_lints",
    allow(
        raising_call_outside_protect,
        reason = "rb_enc_get raises for a File (a method call) or a Symbol (a String made); the contract is a String, whose tag it reads"
    )
)]
pub unsafe fn enc_get_of_string(str: Value) -> *mut rb_encoding {
    // SAFETY: the contract.
    unsafe { rb_sys::rb_enc_get(str.as_raw()) }
}

/// `rb_enc_get_index` of a String: its encoding's index, looked up past
/// the ones its flags hold inline.
///
/// # Safety
///
/// `str` is a String.
#[inline(always)]
#[cfg_attr(
    dylint_lib = "nupur_lints",
    allow(
        raising_call_outside_protect,
        reason = "rb_enc_get_index raises for a File or a Symbol, as rb_enc_get; the contract is a String, whose index is an ivar read when it is not inline"
    )
)]
pub unsafe fn enc_get_index_of_string(str: Value) -> c_int {
    // SAFETY: the contract.
    unsafe { rb_sys::rb_enc_get_index(str.as_raw()) }
}

/// `rb_attr_get` of a hidden ivar: one whose name has no `@`. A hidden
/// object is answered as `nil`, as an ivar never set is: Ruby keeps objects
/// of its own under such names (a Struct class's `__members__`, an Array
/// with no class), and one handed on would crash whoever reads its class.
///
/// # Safety
///
/// `id` is a name without `@` (`rb_is_instance_id` is false for it).
#[inline(always)]
#[cfg_attr(
    dylint_lib = "nupur_lints",
    allow(
        raising_call_outside_protect,
        reason = "rb_attr_get raises only RactorIsolationError, and only for an @ name (rb_is_instance_id) of a class, a module or a shareable object read from another Ractor; the contract is a name without @"
    )
)]
pub unsafe fn attr_get_hidden(obj: Value, id: ID) -> Value {
    // SAFETY: the contract; the ivar's value, live while `obj` is, or `nil`.
    let v = unsafe { Value::from_raw(rb_sys::rb_attr_get(obj.as_raw(), id)) };
    if hidden_p(v) {
        // SAFETY: an immediate.
        return unsafe { Value::from_raw(rb_sys::Qnil as VALUE) };
    }
    v
}

/// `rb_obj_is_kind_of` of a class or module: an instance of `module` or of
/// one deriving from it? Runs no Ruby code.
///
/// # Safety
///
/// `module` is a class or module.
#[inline(always)]
#[cfg_attr(
    dylint_lib = "nupur_lints",
    allow(
        raising_call_outside_protect,
        reason = "its one raise, a non-class, is ruled out by the contract"
    )
)]
pub unsafe fn obj_is_kind_of_module(v: Value, module: Value) -> bool {
    // SAFETY: the contract.
    unsafe { rb_sys::rb_obj_is_kind_of(v.as_raw(), module.as_raw()) == rb_sys::Qtrue as VALUE }
}

/// `rb_class_inherited_p` of two classes or modules: is `sub` `sup` or a
/// descendant of it? Runs no Ruby code.
///
/// # Safety
///
/// `sub` and `sup` are classes or modules.
#[inline(always)]
#[cfg_attr(
    dylint_lib = "nupur_lints",
    allow(
        raising_call_outside_protect,
        reason = "its one raise, a non-class, is ruled out by the contract"
    )
)]
pub unsafe fn class_inherited_p_of_modules(sub: Value, sup: Value) -> bool {
    // SAFETY: the contract.
    unsafe { rb_sys::rb_class_inherited_p(sub.as_raw(), sup.as_raw()) == rb_sys::Qtrue as VALUE }
}

/// `rb_absint_size` of an Integer: the bytes its magnitude takes. Reads its
/// digits, converts nothing.
///
/// # Safety
///
/// `v` is an Integer.
#[inline(always)]
#[cfg_attr(
    dylint_lib = "nupur_lints",
    allow(
        raising_call_outside_protect,
        reason = "its raise is for a non-Integer, converted by `#to_int`; the contract is an Integer"
    )
)]
pub unsafe fn absint_size_of_integer(v: Value) -> size_t {
    // SAFETY: the contract.
    unsafe { rb_sys::rb_absint_size(v.as_raw(), core::ptr::null_mut()) }
}

/// `rb_str_set_len(str, 0)` of an unfrozen String: empty it.
///
/// # Safety
///
/// `str` is an unfrozen String.
#[inline(always)]
#[cfg_attr(
    dylint_lib = "nupur_lints",
    allow(
        raising_call_outside_protect,
        reason = "rb_str_set_len raises for a frozen String or a length past its room; the contract is unfrozen, and 0 is within any"
    )
)]
pub unsafe fn str_empty_unfrozen(str: Value) {
    // SAFETY: the contract.
    unsafe { rb_sys::rb_str_set_len(str.as_raw(), 0) }
}

/// `rb_gc_mark`, from a TypedData type's mark callback.
///
/// # Safety
///
/// Called from a `dmark` callback in Ruby's mark phase, on one of the
/// object's slots (a live value, or `Qfalse`, which a mark ignores), with
/// nothing on the frames above it that a `longjmp` would leak.
#[inline(always)]
#[cfg_attr(
    dylint_lib = "nupur_lints",
    allow(
        raising_call_outside_protect,
        reason = "rb_gc_mark raises NoMemoryError only when the mark stack cannot grow, a longjmp the contract's frame loses nothing to and every C extension's dmark is exposed to alike"
    )
)]
pub unsafe fn gc_mark_in_dmark(root: Root) {
    // SAFETY: the contract.
    unsafe { rb_sys::rb_gc_mark(root.as_raw()) }
}

/// `rb_gc_adjust_memory_usage(-n)`, from a TypedData type's free callback:
/// give back the `n` bytes the object had reported, as Ruby's own `xfree`
/// does from there. Takes no token: the callback is an entry Ruby calls,
/// and its contract is what proves the GVL.
///
/// # Safety
///
/// Called from a `dfree` callback, which the GC runs on a Ruby thread
/// holding the GVL.
#[inline(always)]
#[cfg_attr(
    dylint_lib = "nupur_lints",
    allow(ffi_without_gvl_proof, reason = "the dfree contract is the proof")
)]
pub unsafe fn gc_give_back_in_dfree(n: ssize_t) {
    // SAFETY: the contract; a counter adjustment that only subtracts.
    unsafe { rb_sys::rb_gc_adjust_memory_usage(n.saturating_neg()) }
}

/// `ruby_xfree`, from a TypedData type's free callback: free the data
/// `rb_data_typed_object_zalloc`'s `xcalloc` made.
///
/// # Safety
///
/// Called from a `dfree` callback (as [`gc_give_back_in_dfree`]), on that
/// object's data, once.
#[inline(always)]
#[cfg_attr(
    dylint_lib = "nupur_lints",
    allow(ffi_without_gvl_proof, reason = "the dfree contract is the proof")
)]
pub unsafe fn xfree_in_dfree(ptr: *mut c_void) {
    // SAFETY: the contract.
    unsafe { rb_sys::ruby_xfree(ptr) }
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
