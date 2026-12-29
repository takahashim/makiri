//! A Document's edit versions: what an edit changed, as the keys readers'
//! caches are invalidated by.

#![forbid(unsafe_code)]

use crate::bridge::rb::{Error, Value};

use super::*;

/* ---- the edit versions ---- */

/// What an edit changes, and so which version counts it ([`record_edit_in`]).
#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub enum EditKind {
    /// A child list of a node the document owns - attached, detached or inside
    /// a fragment alike: `Document#tree_version`.
    ChildList,
    /// An attribute of an element the document owns - added, removed, its
    /// value set (to the same value too) - or an Attr's value:
    /// `Document#attribute_version`.
    Attributes,
    /// A Text, Comment, CDATA or PI node's data. No version counts it: no
    /// reader has asked for one, and `tree_version` counting it made every
    /// keystroke in a text field refill every child-list cache.
    CharacterData,
}

/// The node an edit changes besides its receiver: the edit is refused when
/// that one is frozen, as it is for a frozen receiver. A frozen node keeps
/// what it holds - its children, its attributes, an Attr its value - as a
/// frozen Array keeps its elements, whichever node the edit is asked of:
/// `p.remove` takes `p` out of its parent's children. What a child holds is
/// its own, so the child of a frozen node is edited freely.
///
/// Each mutator names its reach where it begins the edit (`HtmlEdit`,
/// `Editing`), so none can leave the check out.
#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub enum Reach {
    /// None: the receiver's own children, attributes or data. An Attr's value
    /// is in its owner element's attributes, so an Attr reaches the owner
    /// by any edit.
    Receiver,
    /// Its parent, whose children the receiver is taken from or given a
    /// sibling in.
    Parent,
    /// A `<template>`'s contents fragment, whose children `inner_html=`
    /// replaces instead of the element's own. XML has none.
    Contents,
}

/// Record an edit of `kind` to a node `rb_doc` owns: the one way a version
/// moves. Called where an edit is handed its mutable node (`HtmlEdit`,
/// `Editing`) and for the source document of an adoption, so no mutator can
/// miss it. Dropping what the edit invalidates is the representation's own
/// step, taken beside this one: an HTML document's indexes (dropped by the
/// parse handle's `edit`), the XML arena's name index (the arena's).
///
/// The versions are INVALIDATION keys, not edit counts. The contract, for HTML
/// and XML alike:
///
/// - an unchanged version means the data it keys did not change -
///   `tree_version` the child lists, `attribute_version` the attributes;
/// - a changed one may be conservative: an edit that then fails, or stops
///   part-way, still moved it;
/// - it is recorded once the edit's refusals are past - the frozen checks -
///   and its arguments converted, immediately BEFORE the
///   change, with the representation's indexes dropped at the same point;
/// - no Ruby runs between the record and the change, so nothing can read the
///   tree in between and cache it under the new number.
///
/// Recording after the change instead would miss an edit that panics, or
/// fails having changed something, and leave a reader trusting a stale cache.
///
/// Taken by the Document's handle, which every caller holds for the edit.
pub fn record_edit_in(doc: &DocHandle, kind: EditKind) {
    doc.data().update_edits(|e| e.record(kind));
}

/// `Document#tree_version`: the child lists' invalidation key - unchanged
/// means no child list changed (see the contract above; not a count).
/// `TypeError` for a non-Document.
pub fn tree_version(rb_doc: Value) -> Result<u64, Error> {
    Ok(DOC_TYPE.check(rb_doc)?.data().edits.get().tree_version)
}

/// `Document#attribute_version`: the attributes' invalidation key, as
/// [`tree_version`]'s. `TypeError` for a non-Document.
pub fn attribute_version(rb_doc: Value) -> Result<u64, Error> {
    Ok(DOC_TYPE.check(rb_doc)?.data().edits.get().attribute_version)
}
