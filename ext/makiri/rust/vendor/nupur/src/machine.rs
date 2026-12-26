//! A machine that builds Ruby values from a program: many Strings, numbers,
//! Arrays and Hashes made in one protected call, for a parser of a data
//! format, which otherwise pays that call a value or a container.
//!
//! **Unstable**, and behind the `machine` feature for it: one extension
//! uses it (a JSON parser), which is too few to say its steps are any
//! parser's and not JSON's. It may change in any release, or go.
//!
//! The program is data, not code: nothing of the extension's runs inside
//! the protected call, so a raise there (`NoMemoryError`) leaves over no
//! frame of the extension's.

#![forbid(unsafe_code)]

use crate::rb::ReprValue;
use crate::rb::{Error, Ruby, Value};

use super::raw;

/// One step of a [`Machine`]'s program.
#[derive(Clone, Copy)]
pub enum Op<'a> {
    /// Push `v`. A value pushed as it is costs less added to the program
    /// as one ([`Program::value`]), which is no step.
    Value(Value),
    /// Push a UTF-8 String of the bytes, held UTF-8 by the caller and not
    /// checked, as [`string::utf8_str_trusting`](crate::string::utf8_str_trusting).
    Str(&'a [u8]),
    /// Push the frozen, deduplicated UTF-8 String of the bytes (unchecked
    /// as `Str`), as [`string::interned_utf8_trusting`](crate::string::interned_utf8_trusting).
    Interned(&'a [u8]),
    /// Push the Symbol of the UTF-8 bytes (unchecked as `Str`).
    Symbol(&'a [u8]),
    /// Pop `n` values, push an Array of them.
    Array(u32),
    /// Pop `pairs` keys and values (key, value, key, ...), push a Hash of
    /// them, a later key's value replacing an earlier one's. A key is a
    /// String or a Symbol, as for [`aset`](crate::build::aset). `unique`: stop the run with the
    /// Hash pushed ([`Stopped::Duplicate`]) when a key repeated.
    Hash { pairs: u32, unique: bool },
    /// Freeze the value on top (Ruby's C, `rb_obj_freeze`: no `#freeze` is
    /// called).
    Freeze,
}

/// A program for a [`Machine`]: up to `N` steps and up to `V` values that
/// need no making - `nil`, a Fixnum, a flonum, a key made before - gathered
/// to be run at once. A value is no step: it is kept in the program, in
/// order with the steps, and goes on the machine's stack by a copy before
/// the step that follows it, so a parser pays a store for it, not a step.
/// The program is a local of the caller's, on the stack, where the GC
/// sees the values it holds.
///
/// Like the machine's stack, its buffers are not cleared as it is made: a
/// step or a value is read only once written.
pub struct Program<'a, const N: usize, const V: usize> {
    ops: crate::slots::Slots<Op<'a>, N>,
    /// For each step, how many of `values` go on the stack before it.
    takes: crate::slots::Slots<u32, N>,
    values: crate::slots::Slots<Value, V>,
    /// The steps held.
    len: usize,
    /// The values held, and how many of them a step's take counts already.
    held: usize,
    taken: usize,
}

impl<'a, const N: usize, const V: usize> Program<'a, N, V> {
    #[inline(always)]
    pub const fn new() -> Program<'a, N, V> {
        Program {
            ops: crate::slots::Slots::new(),
            takes: crate::slots::Slots::new(),
            values: crate::slots::Slots::new(),
            len: 0,
            held: 0,
            taken: 0,
        }
    }

    /// Add `op` at the end, after the values added so far: `false`, and
    /// nothing added, when the program holds `N` steps already.
    #[inline(always)]
    pub fn push(&mut self, op: Op<'a>) -> bool {
        let take = u32::try_from(self.held - self.taken).unwrap_or(u32::MAX);
        if self.ops.set(self.len, op) && self.takes.set(self.len, take) {
            self.len += 1;
            self.taken = self.held;
            true
        } else {
            false
        }
    }

    /// Add `v`, a value to push as it is, at the end: `false`, and nothing
    /// added, when the program holds `V` values already.
    #[inline(always)]
    pub fn value(&mut self, v: impl ReprValue) -> bool {
        if self.values.set(self.held, v.as_value()) {
            self.held += 1;
            true
        } else {
            false
        }
    }

    /// The steps, in the order they were added.
    #[inline]
    pub fn steps(&self) -> &[Op<'a>] {
        self.ops.prefix(self.len).unwrap_or_default()
    }

    /// How many steps the program holds.
    #[inline]
    pub fn len(&self) -> usize {
        self.len
    }

    /// Whether it holds no step and no value.
    #[inline]
    pub fn is_empty(&self) -> bool {
        self.len == 0 && self.held == 0
    }

    /// Whether it holds `N` steps, as many as it can.
    #[inline]
    pub fn is_full(&self) -> bool {
        self.len >= N
    }

    /// Drop every step and value, for the next program.
    #[inline]
    pub fn clear(&mut self) {
        self.len = 0;
        self.held = 0;
        self.taken = 0;
    }
}

impl<const N: usize, const V: usize> Default for Program<'_, N, V> {
    fn default() -> Self {
        Self::new()
    }
}

/// Why [`Machine::run`] stopped before its program's end.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Stopped {
    /// The step at this index made a Hash, `unique`, that has fewer keys
    /// than the pairs it took: one repeated. The steps after it did not run.
    Duplicate { op: usize },
}

/// The values a [`Machine`] holds on the native stack before it makes its
/// Array: a small document's.
pub(crate) const SMALL: usize = 64;

/// The most values a [`Machine`]'s stack holds.
pub const STACK_MAX: usize = nupur_sys::value_stack::MAX;

/// A stack machine that builds Ruby values from a program of [`Op`]s,
/// running a whole program in one protected call rather than one a value:
/// for a parser, which writes its document as steps and runs them a buffer
/// at a time. Its stack is a small buffer inside it, then a hidden Ruby
/// Array of its own, which the GC marks and which grows as a run needs, to
/// [`STACK_MAX`]: a container's values are all on it before the step that
/// makes it, so every Array and Hash is made at once.
///
/// A `Machine` is a local of the caller's, on the stack: the GC's scan of
/// the stack is what finds the values in its buffer and the Array that
/// holds the rest, and pins that Array, whose buffer a run writes through.
/// Kept anywhere else - a `Box`, a `Vec` - it is `ruby_value_on_heap`'s to
/// report, as any value is.
///
/// Each step is checked against the stack as it runs: one that would take
/// values the stack does not hold, or push past `STACK_MAX`, is refused
/// (`ArgumentError`). A run that fails midway - that, or a key not a String
/// or Symbol - leaves the steps before it done; one that raises
/// (`NoMemoryError`) leaves the machine empty, its values dropped.
pub struct Machine<'r> {
    ruby: &'r Ruby,
    /// The stack: its first [`SMALL`] values on the native stack, where the
    /// GC sees them, and not cleared as it is made (a slot is read only
    /// once written); past that, the Array.
    stack: nupur_sys::value_stack::Stack<SMALL>,
}

impl<'r> Machine<'r> {
    pub fn new(ruby: &'r Ruby) -> Machine<'r> {
        Machine {
            ruby,
            stack: nupur_sys::value_stack::Stack::new(),
        }
    }

    /// How many values the stack holds.
    pub fn len(&self) -> usize {
        self.stack.len()
    }

    /// Whether the stack is empty.
    pub fn is_empty(&self) -> bool {
        self.stack.is_empty()
    }

    /// Run `program`, in one protected call: `Ok(None)` when every step ran
    /// and every value was pushed, `Ok(Some(_))` when a step stopped the
    /// run.
    pub fn run<const P: usize, const V: usize>(
        &mut self,
        program: &Program<'_, P, V>,
    ) -> Result<Option<Stopped>, Error> {
        let code = raw::Code {
            ops: program.ops.prefix(program.len).unwrap_or_default(),
            takes: program.takes.prefix(program.len).unwrap_or_default(),
            values: program.values.prefix(program.held).unwrap_or_default(),
        };
        let halted = match raw::run_ops(self.ruby, code, &mut self.stack) {
            Ok(halted) => halted,
            Err(e) => {
                /* Raised partway: the machine drops every value. */
                self.truncate(0);
                return Err(e);
            }
        };
        match halted {
            None => Ok(None),
            Some((op, raw::Halt::Duplicate)) => Ok(Some(Stopped::Duplicate { op })),
            Some((_, raw::Halt::NotPlainKey)) => Err(crate::rb::value::not_plain_key()),
            Some((_, raw::Halt::Refused(what))) => Err(crate::rb::error::arg_error(format_args!(
                "a machine step that {what}"
            ))),
        }
    }

    /// The value on top, popped: an empty stack is refused
    /// (`ArgumentError`).
    pub fn pop(&mut self) -> Result<Value, Error> {
        let Some(at) = self.stack.len().checked_sub(1) else {
            return Err(crate::rb::error::arg_error("pop from an empty machine"));
        };
        let v = self
            .stack
            .get(at)
            .map(Value::from_sys)
            .unwrap_or_else(|| self.ruby.qnil());
        self.truncate(at);
        Ok(v)
    }

    /// Drop the values from `len` on. Emptied, the machine sets the slots
    /// of its Array it wrote to `nil`: a stale reference to the Array left
    /// on the native stack then keeps no value it held alive.
    pub fn truncate(&mut self, len: usize) {
        self.stack.truncate(len, self.ruby.qnil().0);
    }
}
