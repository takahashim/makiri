//! A [`Machine`](crate::machine::Machine)'s program run: every step in one
//! protected call, each checked against the stack as it runs.

#![forbid(unsafe_code)]

use super::*;
use crate::machine::Op;
use crate::machine::SMALL;
use nupur_sys::value_stack::Stack;

/// Why a run stopped before its last step.
#[derive(Clone, Copy)]
pub(crate) enum Halt {
    /// A unique Hash came out with fewer keys than pairs: a key repeated.
    Duplicate,
    /// A Hash's key was not one Ruby hashes in C ([`crate::rb::value::plain_key`]).
    NotPlainKey,
    /// A step the stack does not allow: `"a machine step that {_}"`.
    Refused(&'static str),
}

/// What a run runs: the steps; for each, how many of `values` - taken in
/// order - go on the stack before it; and those values, the ones a program
/// holds that need no making, pushed by a copy, not a step each. Those no
/// step takes are pushed after the last.
#[derive(Clone, Copy)]
pub(crate) struct Code<'a, 'o> {
    pub(crate) ops: &'a [Op<'o>],
    pub(crate) takes: &'a [u32],
    pub(crate) values: &'a [Value],
}

const NOT_HELD: Halt = Halt::Refused("takes values the stack does not hold");
const PAST: Halt = Halt::Refused("pushes past the stack");

/// Run `code` over `stack` in one protected call: each step pushes a value
/// it makes or makes one of values it pops, as [`Op`] says. Each is checked
/// before it is taken - its values are on the stack, the stack grows no
/// further than [`MAX`](nupur_sys::value_stack::MAX), a text's length fits
/// a `long` - and one that fails stops the run there, the steps before it
/// done: the answer is that step and why. The stack's top is left where the
/// run left it.
///
/// No Ruby code runs: every step is a C call that allocates and calls no
/// method (a key that would have its `#hash` called stops the run first).
pub(crate) fn run_ops(
    ruby: &Ruby,
    code: Code<'_, '_>,
    stack: &mut Stack<SMALL>,
) -> Result<Option<(usize, Halt)>, Error> {
    use nupur_sys::c_args::{CBytes, CPairs, CValues};
    use nupur_sys::raising as c;
    let Code { ops, takes, values } = code;
    let values = c_sys_values(values);
    call_allocating_with(ruby.sys(), stack, |inside, stack| {
        let utf8 = nupur_sys::non_raising::utf8_encoding(inside.ruby());
        let mut on = stack.frame();
        /* The next of `values` to go on the stack. */
        let mut next = 0usize;
        for i in 0..=ops.len() {
            let stepped = (|| -> Result<(), Halt> {
                let k = match takes.get(i) {
                    Some(&k) => usize::try_from(k).unwrap_or(usize::MAX),
                    /* After the last step: the values left. */
                    None => values.len().saturating_sub(next),
                };
                if k > 0 {
                    /* `next` moves to the checked end, not by an add, whose
                     * overflow check would be a panic path here. */
                    let Some((src, end)) = next
                        .checked_add(k)
                        .and_then(|end| Some((values.get(next..end)?, end)))
                    else {
                        return Err(Halt::Refused("takes values the program does not hold"));
                    };
                    on.give(inside, src).map_err(|_| PAST)?;
                    next = end;
                }
                let Some(&op) = ops.get(i) else {
                    return Ok(());
                };
                let text = |t| CBytes::new(t).ok_or(Halt::Refused("makes a string too large"));
                let made = match op {
                    Op::Value(v) => v.as_sys(),
                    Op::Str(t) => c::rb_utf8_str_new(inside, text(t)?).as_value(),
                    Op::Interned(t) => c::rb_enc_interned_str(inside, text(t)?, utf8).as_value(),
                    Op::Symbol(t) => {
                        let id = c::rb_intern3(inside, text(t)?, utf8);
                        c::rb_id2sym(inside, id).as_value()
                    }
                    Op::Array(n) => {
                        let n = usize::try_from(n).map_err(|_| NOT_HELD)?;
                        let vals = CValues::new(on.top_values(n).ok_or(NOT_HELD)?)
                            .ok_or(Halt::Refused("makes an Array too large"))?;
                        let a = c::rb_ary_new_from_values(inside, vals);
                        on.cut(n);
                        a.as_value()
                    }
                    Op::Hash { pairs, unique } => {
                        let n = usize::try_from(pairs)
                            .ok()
                            .and_then(|p| p.checked_mul(2))
                            .ok_or(NOT_HELD)?;
                        let pairs = CPairs::new(on.top_values(n).ok_or(NOT_HELD)?)
                            .ok_or(Halt::Refused("makes a Hash too large"))?;
                        let hs =
                            c::rb_hash_new_of_pairs(inside, nupur_sys::int::capacity(n / 2), pairs)
                                .map_err(|_| Halt::NotPlainKey)?;
                        on.cut(n);
                        if unique && nupur_sys::non_raising::hash_len(hs) != n / 2 {
                            /* Pushed, as the run stops. */
                            on.push(inside, hs.as_value()).map_err(|_| PAST)?;
                            return Err(Halt::Duplicate);
                        }
                        hs.as_value()
                    }
                    Op::Freeze => {
                        let v = on.last().ok_or(Halt::Refused("freezes no value"))?;
                        c::rb_obj_freeze(inside, v);
                        return Ok(());
                    }
                };
                on.push(inside, made).map_err(|_| PAST)
            })();
            if let Err(halt) = stepped {
                on.finish();
                return Some((i, halt));
            }
        }
        on.finish();
        None
    })
}
