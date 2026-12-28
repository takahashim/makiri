//! The node table: one Ruby wrapper per node of a Document, kept in the
//! Document's slot 0, and what is asked of it - the wrapper for a node, made
//! once and handed out ever after, and whether that wrapper is frozen.

#![forbid(unsafe_code)]

use crate::bridge::rb::Ruby;
use crate::bridge::rb::{Error, Value};
use crate::bridge::ruby::internal_error;
use crate::bridge::typed::Birth;
use crate::dom_rules::Tree;
use crate::node_type::NodeType;

use super::*;

/// The one wrapper for `node`, a node of `document`: the cached one, or a
/// fresh one of its leaf class, then cached. A DOCUMENT node maps back onto
/// the Ruby Document rather than getting a second wrapper. The one wrap of
/// both representations ([`NodeHandleSource`] supplies what differs).
///
/// The table is asked first, so a node wrapped before costs no read of the
/// document. A node `document` does not have - another document's, or a
/// stale word - is `InternalError`, never a wrapper.
///
/// One wrapper per node: navigating to a node twice must give the SAME object,
/// or everything that lives on a Ruby object is silently lost - `equal?`, an
/// instance variable, a singleton method, `freeze`. A Document is already its
/// own wrapper, which is why it needs no entry. So a wrapper is handed out
/// only once it is in the table: `Err` (`NoMemoryError`) when the entry
/// cannot be made, and the fresh wrapper, which nothing refers to, is left
/// for the GC - never an object outside the table.
pub(in crate::bridge) fn wrap_dom_node<N: NodeHandleSource>(
    ruby: &Ruby,
    node: N,
    document: Value,
) -> Result<Value, Error> {
    wrap_dom_node_typed(ruby, node, None, document)
}

/// [`wrap_dom_node`] for a caller that read the node's type already, in the read
/// it found the node in - one read the fewer on a miss.
pub(in crate::bridge) fn wrap_dom_node_of_type<N: NodeHandleSource>(
    ruby: &Ruby,
    node: N,
    node_type: NodeType,
    document: Value,
) -> Result<Value, Error> {
    wrap_dom_node_typed(ruby, node, Some(node_type), document)
}

fn wrap_dom_node_typed<N: NodeHandleSource>(
    ruby: &Ruby,
    node: N,
    known: Option<NodeType>,
    document: Value,
) -> Result<Value, Error> {
    let doc = DOC_TYPE.check(document)?;
    let Some((table, key)) = table_and_key(&doc, &node) else {
        return Err(internal_error("a node of another document"));
    };
    if let Some(cached) = table.get(key)? {
        return Ok(cached);
    }
    let node_type = match known {
        Some(t) => t,
        None => node
            .node_type(document)?
            .ok_or_else(|| internal_error("a node its document does not have"))?,
    };
    match node_type {
        NodeType::Document => return Ok(document),
        NodeType::Attribute => doc.data().attr_wrapped.set(true),
        _ => {}
    }
    let klass = N::classes().class_for(ruby, node_type)?;
    let fresh = N::wrapper_type().wrap(
        ruby,
        Birth::new(
            klass,
            NodeData {
                node: node.into_handle(document),
            },
            [document],
        ),
    )?;
    /* The table entry: a Ruby reference, which the GC marks and moves
     * itself. A failure leaves `fresh` unseen and unreferenced. */
    table.set(key, fresh)?;
    Ok(fresh)
}

/// `doc`'s node table and `source`'s key in it - its index - or `None` for a
/// node of another document, whose index names another node here.
#[inline]
fn table_and_key(
    doc: &DocHandle,
    source: &impl NodeHandleSource,
) -> Option<(crate::nupur::table::IntTable, u32)> {
    let (index, stamp) = source.index_and_stamp();
    (doc.data().stamp() == stamp).then(|| (doc.table::<0>(), index))
}

/// Whether an Attr of `doc` was ever wrapped: when none was, none is frozen,
/// and [`check_node_frozen`] of an attribute need not be asked.
#[inline]
pub(in crate::bridge) fn has_attr_wrapper(doc: &DocHandle) -> bool {
    doc.data().attr_wrapped.get()
}

/// `FrozenError` when the wrapper of `source`, a node of type `ty` of `doc`,
/// is frozen. A document node's is the Ruby Document, which the table has no
/// entry for; a node with no wrapper yet cannot have been frozen. For an edit
/// that changes a node other than its receiver ([`Reach`]).
pub(in crate::bridge) fn check_node_frozen(
    doc: &DocHandle,
    source: impl NodeHandleSource,
    ty: NodeType,
) -> Result<(), Error> {
    let wrapper = match table_and_key(doc, &source) {
        _ if ty == NodeType::Document => Some(doc.value()),
        Some((table, key)) => table.get(key)?,
        None => None,
    };
    wrapper.map_or(Ok(()), crate::bridge::rb::ReprValue::check_frozen)
}

/// `FrozenError` when inserting `n` somewhere would change a frozen node
/// besides `n`: its parent, which `n` leaves, or for a fragment, which is
/// spliced, one of its children, each relinked. An attribute has neither, and
/// the insertion rules refuse it. `check` is [`check_node_frozen`] of a node
/// of `tree` and its type.
pub(in crate::bridge) fn check_insertion_frozen<T: Tree>(
    tree: &T,
    n: T::Node,
    check: impl Fn(T::Node, NodeType) -> Result<(), Error>,
) -> Result<(), Error> {
    let check = |n| check(n, tree.node_type(n));
    if tree.node_type(n) == NodeType::DocumentFragment {
        return core::iter::successors(tree.first_child(n), |&c| tree.next_sibling(c))
            .try_for_each(check);
    }
    tree.tree_parent(n).map_or(Ok(()), check)
}
