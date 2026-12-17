//! What a Document reports to the GC of the memory it holds outside Ruby's
//! allocator.

#![forbid(unsafe_code)]

use crate::bridge::rb::{Error, Value};
use crate::bridge::typed::External;

use super::*;

/// Tell the GC how much memory `rb_doc` holds outside Ruby's allocator.
///
/// Neither the HTML arena nor the XML arena is an `xmalloc`, so the GC sees
/// a parsed document as a few dozen bytes: a loop that parses and drops never
/// triggers a collection from memory pressure, RSS climbs by a document per
/// parse, and every parse pays for freshly faulted pages (measured: 2× the
/// parse time, and gigabytes of RSS, on a 280 KB document). This reports the
/// difference since the last call, so it is safe to call again after the
/// document grows.
///
/// May run a collection right here, with `rb_doc`'s data borrowed across it
/// through its handle, which holds the Document meanwhile. Nothing borrowed
/// from a Ruby String may be held across the call.
pub(super) fn account_document(ruby: &crate::bridge::rb::Ruby, rb_doc: Value) -> Result<(), Error> {
    let doc = doc_known(rb_doc)?;
    account_data(ruby, doc.data(), doc.external());
    Ok(())
}

/// [`account_document`] over the wrapper's data, borrowed from a handle that
/// holds the object (`new_document`'s fill, for a Document nothing else
/// refers to yet), and reported through the Document's own `External`.
pub(super) fn account_data(ruby: &crate::bridge::rb::Ruby, d: &DocData, external: External<'_>) {
    /* Content an edit holds is measured at the next report - which no
     * caller reaches with an edit open, since none runs Ruby. */
    let (Some(now), Some(chunks)) = (d.external_bytes(), d.arena_chunks()) else {
        return;
    };
    d.chunks.set(chunks);
    /* The report may run a collection, which reads `d` shared - as it may:
     * nothing holds it `&mut`. */
    external.report(ruby, now);
}

/// Chunks an HTML document's pools must gain before [`account_growth`]
/// measures it again (the HTML arena's stores grow in chunks of tens of KiB).
pub(super) const GROWTH_MIN_CHUNKS: usize = 16;
/// Bytes an XML document must gain before [`account_growth`] reports again.
pub(super) const GROWTH_MIN_BYTES: usize = 512 * 1024;

/// Tell the GC about what `rb_doc` has grown by since its last report, once
/// that is enough to matter ([`DocData::grown_enough`]: an eighth, and a floor).
///
/// A parse reports its document's size once; mutation grows the arena after
/// that - nodes appended in a loop, `inner_html=` of a large string - and
/// without a new report the GC keeps judging a large document by its size at
/// parse time. Measuring an HTML document walks every chunk of its pools, too
/// costly for every edit, so an O(1) chunk count decides when; growth by a
/// fraction also keeps the measurements logarithmic in the final size.
///
/// Called in two places. Where an edit begins (`bridge::html::edit`,
/// `bridge::xml::begin_edit`): the growth it sees is the previous edits', and
/// a document's last edit is reported at its next one or not at all - an
/// under-report, the safe direction. And AFTER a growth no edit follows - a
/// factory's node, an imported copy, a parsed fragment, an adoption's copy
/// (`bridge::html::lend_document` and `insert`,
/// `bridge::xml::new_xml_node`, `fragment_into`, `import_copy` and
/// `insert`) - once the document's loan is over. It may run
/// a collection, so, like [`account_document`], it must be called with
/// `rb_doc` on the caller's stack and no borrowed Ruby String held - which is
/// so at the start of an edit, before any argument is converted, and after a
/// loan, whose arguments were copies.
pub fn account_growth(ruby: &crate::bridge::rb::Ruby, rb_doc: Value) -> Result<(), Error> {
    account_growth_of(ruby, &doc_known(rb_doc)?);
    Ok(())
}

/// [`account_growth`] for a caller that already holds the Document's handle
/// (an edit's receiver, a loan's document), which holds it through the
/// report.
pub fn account_growth_of(ruby: &crate::bridge::rb::Ruby, doc: &DocHandle) {
    if doc.data().grown_enough(doc.external().reported()) {
        account_data(ruby, doc.data(), doc.external());
    }
}

/// Give back to the GC the document-order index an edit of `doc` dropped:
/// [`account_kept_order`] reported it, and no growth report would follow, so
/// the GC (and `ObjectSpace.memsize_of`, which counts what was reported)
/// went on counting it until the document next grew. Measured afresh, once
/// per index an XPath evaluate built - small beside that evaluate's walk.
///
/// Called once the edit's write is over, since the report may run a
/// collection: like [`account_document`], with the Document held (`doc`)
/// and no borrowed Ruby String held.
pub fn account_dropped_order(ruby: &crate::bridge::rb::Ruby, doc: &DocHandle) {
    account_data(ruby, doc.data(), doc.external());
}

/// Tell the GC about the document-order index a read of `rb_doc` built - an
/// XPath evaluate, which reads whether it built one in its own read, before
/// and after the walk (`bridge::xpath`'s `Cx::run`). The index is kept
/// across evaluates, as the arena is, so it is reported as the arena is; the
/// edit that drops it gives it back ([`account_dropped_order`]).
///
/// Called once the evaluate's read is over, since the report may run a
/// collection: like [`account_document`], with `rb_doc` on the caller's stack
/// and no borrowed Ruby String held.
pub fn account_kept_order(ruby: &crate::bridge::rb::Ruby, rb_doc: Value) -> Result<(), Error> {
    account_document(ruby, rb_doc)
}
