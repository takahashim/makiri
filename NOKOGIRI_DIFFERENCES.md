# Differences from Nokogiri

Makiri targets a Nokogiri-compatible API, but a few behaviours differ. Where
they do, Makiri usually follows the web platform - the WHATWG standards and
what browsers do - rather than libxml2. Detailed, test-backed notes live in
`spec/conformance/README.md`.

## XPath

* The `namespace::` axis is not implemented
  * It raises `Makiri::Error` rather than returning a silently-empty result.
  * Nokogiri (libxml2) supports it (for `<svg>` in HTML it yields the `xml` and `svg` namespace nodes).
    For an element's namespace use `namespace-uri()` / `local-name()`, which are implemented.
* Unprefixed name tests are namespace-strict by default (HTML5/WHATWG-faithful, like browsers' `document.evaluate` and `Nokogiri::HTML5`)
  * `//div` matches, but foreign elements need a registered prefix (`//svg:path`).
    Pass `namespace_matching: :lax` to `Node#xpath` / `XPathContext.new` for the
    namespace-agnostic match where `//path` finds an SVG element (the
    `Nokogiri::HTML`/libxml2-HTML4 behaviour). Lax means "as Nokogiri does", so
    on an XML document it changes nothing: `Nokogiri::XML` is namespace-strict too.
* `namespace-uri()` of an HTML element returns the XHTML URI (DOM-correct, as browsers report)
  * `Nokogiri::HTML5` returns `""`.
* Name tests fold ASCII case on HTML elements, like browsers (WPT `domxpath`).
  The HTML Standard's XPath section does not ask for this - it only sets the
  default element namespace - so here Makiri follows the browsers over the text.
  * `//DiV` matches `<div>` and `//div[@Id]` its `id`; SVG / MathML names compare
    exactly (`//*[@refX]`, not `@refx`). Only ASCII folds: `Ø` still differs from `ø`.
    This holds in `namespace_matching: :lax` too.
  * `Nokogiri::HTML5` is case-sensitive there.
* `Node#path` names a node by expanded name where a bare name would not reach it
  * An SVG, MathML or namespaced-XML node, and an HTML name that is no plain
    XPath name (`<o:p>`, `xml:lang`, Vue's `@click`), give
    `*[local-name()='path' and namespace-uri()='http://www.w3.org/2000/svg']`,
    which `#at_xpath` evaluates with no prefix registered. Nokogiri writes
    `svg:svg` or `/*/*[2]` for the first kinds; the paths are equivalent, the
    strings are not.
  * A node not attached to its document answers `"?"`, as a doctype does.
    Nokogiri answers `"/div/p"` for a detached `<div><p>`, which is the path of
    the document's own `/div/p` when it has one.
* A foreign element's namespace declarations are not attributes
  * `<svg xmlns="...">` has no `@xmlns` for `//*[@xmlns]` or `@*`, as in browsers
    and in XPath's data model. An `xmlns` on an HTML element is an ordinary
    attribute and stays visible.

* Arguments are not converted
  * Nokogiri calls `to_s` on an attribute value, text content or a variable
    value (`node["n"] = 1`). Makiri takes a `String` for those, and a `String`
    or a `Symbol` for a name; anything else is a `TypeError`. The parse
    entries still take an IO or anything `String()` converts, and
    `XML::Builder` converts with `to_s` as Nokogiri's does.
  * An index is an `Integer`: `node_set[1.5]` and a Range with a Float end
    are a `TypeError`, where Nokogiri (as `Array#[]`) truncates them.

* Namespace bindings: a Hash key is read as a prefix, with only `xmlns:` taken off
  * `xpath(expr, ns)`, `css(rule, ns)` and `XPathContext#register_namespaces`
    bind `p` for a key `"xmlns:p"`, so the Hash `Node#namespaces` returns can
    be passed as it is, as in Nokogiri. Nokogiri takes off everything up to the
    last `:` of any key (`"xml:p"`, `"a:b:p"` bind `p`); Makiri reads any other
    key as the prefix itself.
  * Keys and values are not converted: a key is a `String` or a `Symbol`, a URI
    a `String`, and anything else is a `TypeError`. Nokogiri's
    `register_namespaces` and `register_variables` call `to_s` on each key, so
    an Integer key binds `"1"` there.
  * `register_namespace` with a single prefix takes `"xmlns:p"` as it is, in
    both.

* `Node#search` / `#at` send more strings to XPath
  * Both treat a string that starts with `/`, `./` or `..`, or is `.` alone,
    as XPath. Makiri also treats one that starts with `(` or `@`, or names an
    axis outside a quoted string, as XPath (`(//a)[1]`, `@href`, `child::p`);
    a CSS pseudo-element (`p::before`) or a `::` in an attribute value stays
    CSS. Nokogiri sends those to its CSS translator, which raises
    `CSS::SyntaxError` for `(//a)[1]` and `child::p`; `@href` happens to come
    out as the same attribute search.

* There are no custom XPath functions
  * Nokogiri answers a function XPath does not define by calling a method of
    a handler object (`xpath("my-fn(.)", handler)`). Makiri runs no Ruby while
    it evaluates: a call to a function XPath 1.0 does not define is an
    `XPath::SyntaxError`, and a handler argument is an `ArgumentError`. The
    exception is Nokogiri's own builtins, `css-class` and `local-name-is`,
    which answer under a prefix bound to Nokogiri's builtin namespace
    (`https://www.nokogiri.org/default_ns/ruby/builtins`).

* A number literal is read as the nearest double; libxml2's own reader is not
  correctly rounded for a literal with more digits than a double holds, so
  `string(0.72609133372266155)` is `0.726091333722662` in Makiri and
  `0.726091333722661` in Nokogiri (the digits differ in the last place). The
  number is then written by libxml2's rule in both (`string(1234567890.5)` is
  `1.2345678905e+09`); only the value read differs.

## XML

* `Makiri::XML` is XML 1.0 (Fifth Edition) only and non-validating.
  * A `version="1.x"` document is read as XML 1.0, as §2.8 says a 1.0 processor
    does; a construct only XML 1.1 allows still fails.
  * The internal DTD subset is checked but never applied. §5.1 requires even
    a non-validating parser to apply its attribute defaults and entities, so a
    document whose DTD would change the tree is refused
    (`Makiri::XML::SyntaxError`, "unsupported DTD construct") rather than parsed
    without them: an attribute default (`"d"` or `#FIXED "d"`), a non-CDATA
    attribute type (`ID`, `NMTOKEN`, an enumeration, ... - they normalize the
    value), a parameter-entity reference, or a reference to an entity the DTD
    declares. Declarations that change nothing (`<!ELEMENT>`, `CDATA #IMPLIED` /
    `#REQUIRED`, unused entity declarations, notations) are accepted.
    Nokogiri/libxml2 by default parses such documents and leaves the defaults and
    entities out (its `DTDATTR` / `NOENT` options apply them).
  * External entities and the external subset are never fetched (no I/O), as
    §5.1 allows a non-validating parser.
  * Mutation supports in-place edits, the node factories, fragments
    (`Document#fragment` / `DocumentFragment.parse`), node insertion, and building
    a document from scratch (`XML::Document.new` + `#root=`); only handing a raw
    markup string straight to `#add_child` is unsupported (parse it into a fragment
    first). (`#to_xml` serialization is supported; HTML serialization - `to_html`
    / `inner_html` / `outer_html` - is not.)
* A processing-instruction target with a colon can be created but not written.
  * The parser rejects `<?a:b ...?>`, as Nokogiri does: Namespaces in XML §7
    requires every Name other than element and attribute names to be an NCName.
  * `create_processing_instruction("a:b", ...)` succeeds, as DOM
    `createProcessingInstruction` does, but `#to_xml` / `#canonicalize` then raise,
    as DOM Parsing's well-formed serializer does. Nokogiri writes `<?a:b ...?>`.
* `#freeze` on a node is ENFORCED, in HTML and XML. Every mutator called on a
  frozen node raises `FrozenError`, as does an edit called on another node that
  would change the frozen one's children, its attributes or, for an Attr, its
  value. Nokogiri reports `frozen?` but every mutator still mutates.
  * When an element is frozen, `remove`, `replace` and `before` on one of its
    children raise; when an element's `href` Attr is frozen, `el["href"] = v`
    does.
  * Inserting a frozen node elsewhere, which relinks it, raises too, and so
    does inserting a fragment it is a child of.
  * As with a frozen Array, the children can still be edited themselves, and
    a frozen child can still be dropped by its parent's `content=` or
    `inner_html=`.

* A node's namespace URI is its identity, not something re-derived from the
  declarations around it - the WHATWG DOM model, measured against Chrome 152
  (`DOMParser` + `XMLSerializer`).
  * Moving a node under an element that binds its prefix to a different URI does
    not change `namespace_uri`; the serializer emits the declaration the
    output needs (`<p:x xmlns:p="urn:a"/>`), and nothing when the destination
    already agrees. libxml2 keeps the URI on an in-document move but does *not*
    emit the declaration, so Nokogiri's tree and its own output disagree there.
  * `#to_xml` on a node below the root is self-contained: it declares the
    prefixes its subtree uses, so the output re-parses to the same namespaces
    standing alone. Nokogiri omits them, and its subtree output does not
    round-trip.
  * Where one prefix would have to mean two things at once, the serializer
    invents one (`ns1`, `ns2`, ...) rather than shadow the other, as browsers do.
  * An element in no namespace stays that way under a default namespace,
    serialized as `xmlns=""`.
  * `create_document_type` takes what the DOM's `createDocumentType` takes -
    any id, and a name without whitespace, NUL or `>` - and `to_xml` refuses a
    doctype XML cannot write (`create_document_type("q", "abcde", %(x"'y))`).
    Nokogiri writes that system id as `"x&quot;'y"`, which parses but reads
    back as the id `x&quot;'y` - a literal expands no references.
  * `set_attribute_ns(XMLNS_NS, "xmlns:foo", "")` - a declaration Namespaces in
    XML forbids, which the DOM's `setAttributeNS` accepts - is kept as an
    attribute that binds nothing, and `to_xml` refuses the tree while it is
    there. `root["xmlns:foo"] = ""` still raises.
  * An attribute in the XML namespace is written as `xml:local`, whatever
    prefix it was given (`set_attribute_ns(XML_NS, "a:bb")`, as the DOM
    allows): Namespaces in XML binds that namespace to `xml` alone. It re-reads
    to the same namespace and local name. `canonicalize` writes it so too.
  * Nodes from the factories (`create_element` and friends) still take their
    namespace from the context they are first inserted into, so a subtree can be
    built detached and attached afterwards. Only later moves carry.
* Inserting a node from another document adopts it (`add_child` / `before` /
  `after` / `replace`): it is brought over and taken out of the document it came
  from, as `appendChild` does in the DOM and in both Chrome and Nokogiri.
  * Each arena owns its own nodes, so the node cannot be relinked across them: it
    is copied here and removed there. The one visible difference from Nokogiri
    and browsers is that the node handed back is a different object than the
    one passed in - use the return value afterwards, not the argument.
  * `Document#import_node` is the copy: it leaves the source alone, like DOM
    `importNode`.
* Otherwise the parsed tree is byte-identical to `Nokogiri::XML`'s (verified by
  the property-based differential), including namespaces, prolog/epilog comments
  and PIs, and adjacent-CDATA coalescing.

* `to_xml` keeps an element's namespace when an `xmlns` attribute on it says
  otherwise
  * `root["xmlns"] = "urn:x"` on an element in no namespace is not written: the
    element stays in no namespace when the output is re-read, as the DOM Parsing
    and Serialization spec asks. Nokogiri writes `<r xmlns="urn:x">`, which moves
    the element into `urn:x` on re-parse. Create the element in the namespace
    instead (`create_element("r", "xmlns" => "urn:x")`, or parse it so).

## HTML parsing

* `<?php ... ?>` in HTML input is a **ProcessingInstruction** node; `#to_html`
  writes it back as `<?php ... ?>`, and `<?` at end of input is ignored.
  * The HTML Standard added processing-instruction tokens and tree-construction
    rules for them, and Makiri's parser follows them. `Nokogiri::HTML5` (gumbo)
    still produces the older bogus comment (`<!--?php ... ?-->`), and
    `Nokogiri::HTML` (libxml2) its own comment.

* A tree deeper than `max_tree_depth` raises **`Makiri::Error`**, where
  `Nokogiri::HTML5` raises `ArgumentError`; the default (400) and boundary are
  Nokogiri's. `inner_html=`, `outer_html=` and `Node#parse` take no keyword.
  `Nokogiri::HTML` (libxml2) instead stops at depth 256 and returns the
  truncated document.

* A document's bytes are decoded by the HTML Standard's **encoding sniffing
  algorithm**, with the Encoding Standard's decoders, and `Document#encoding`
  is the encoding they were read in (`"Shift_JIS"`, `"windows-1252"`).
  * A binary (ASCII-8BIT) or US-ASCII String with no `<meta>` charset is read
    as UTF-8 when it is valid UTF-8 and is otherwise detected (Shift_JIS,
    EUC-JP, ISO-2022-JP, ...), as browsers read a local file. One invalid
    byte - a stray one, or a character cut off at the end - rules UTF-8 out,
    and the whole document is read in the detected encoding; pass
    `encoding: "utf-8"` for input known to be UTF-8, and only the bad bytes
    become U+FFFD. `Nokogiri::HTML5` reads it as windows-1252, so valid
    UTF-8 and Shift_JIS alike come out garbled.
  * A `<meta>` charset past the first 1024 bytes re-reads the document in that
    encoding, as browsers do; `Nokogiri::HTML5` ignores it.
  * A String with an encoding is read in that encoding, and `encoding:` gives
    one explicitly; a `<meta>` cannot override either. Both use the Encoding
    Standard's decoders rather than Ruby's transcoders, so `ISO-8859-1` reads
    as windows-1252 (`\x80` is `€`) and Shift_JIS's `0x8160` is U+301C, as in
    browsers.
  * `Nokogiri::HTML5`'s `#encoding` is always `"UTF-8"`.

## HTML mutation

* `Node#traverse` lists the subtree before the first node is yielded
  * Nokogiri reads each node's children as it reaches it, so a block that
    adds a node below or after the current one can have it visited. Makiri
    visits the nodes there were when `traverse` was called, in the same
    order (each node after its children).
* There is no `Node#name=` / `#node_name=` (on HTML or XML nodes). Nokogiri
  renames a node in place and keeps its identity; the DOM has no rename, and
  an element's tag decides what it is (a `<template>` owns its contents), so a
  node cannot change its tag. Create an element of the new name, move the
  attributes and children, and `replace` the old one (see CHANGELOG.md).
* Element and attribute names follow the WHATWG DOM's rules
  * `create_element`, `[]=` and `set_attribute_ns` raise `ArgumentError` for a
    name the DOM refuses - one holding whitespace, `/`, `>` (or `=` for an
    attribute) - where `Nokogiri::HTML5` accepts it and writes it into the
    markup as it stands: `create_element("img src=x onerror=alert(1)")`
    serializes as that tag.
    The names HTML actually uses (`data-*`, `aria-*`, `@click`, `:href`,
    `v-on:x`, custom elements) are accepted.
  * `set_attribute_ns(nil, "x:y")` raises, as the DOM's `setAttributeNS` does:
    a prefix needs a namespace. `[]=` (HTML) and `set_loose_dom_attribute`
    (XML) are the DOM's `setAttribute`, which makes such an attribute.
  * A refused name raises `ArgumentError` - a NUL in it too - and a namespace
    that does not fit the name (`set_attribute_ns`, `create_element_ns`)
    raises `Makiri::Error`. Invalid UTF-8 raises `Makiri::Error` for every
    argument, names included.
  * `create_element_ns` keeps the case of an HTML-namespace name, as the DOM
    does: `create_element_ns(XHTML, "BR")` is an unknown element named `BR`,
    not a void `br`, and type selectors do not match it (XPath name tests do,
    folding case on HTML elements as browsers do). Nokogiri has no
    `create_element_ns`.
* An HTML `<template>` follows the WHATWG content model, which Nokogiri does
  not: its parsed contents live in the separate fragment `Element#content_fragment`
  returns, `template.children` is empty, and `inner_html` / `inner_html=`
  special-case the contents (the WHATWG DOM special-cases `innerHTML` alone;
  `add_child`, `content=`, and `children` act on the element's own empty
  children, as the specification says). Nokogiri treats `<template>` as an
  ordinary element, with the parsed nodes as its children, so
  `template.inner_html` and `template.children` answer the other way round and
  there is no `content_fragment`.
  * `Makiri::XML` has no template contents: an XHTML `<template>`'s children
    are its children. Crossing into HTML they become its contents, and back
    they become children - what a browser's XML parser, which puts them in the
    contents, and its importNode give for the same document. An XML
    `<template>` whose children should stay children has no way to say so.
* An HTML document has one root element and no text child, as the DOM requires;
  `doc << element` beside an existing root raises.
* An insertion the DOM refuses - a child under a text, comment, PI, doctype
  or attribute node, text under an XML Document, a second root - raises
  `Makiri::Error` in both representations. Nokogiri refuses the same ones with
  `ArgumentError` (or `RuntimeError` for a second XML root).
* Moving HTML into an XML document (`xml_doc.import_node(html_node)`, or
  inserting one) copies it as the DOM's clone does: every element in its
  namespace from the start (an imported `<p>` is XHTML before it is
  inserted), every attribute named as it is, and no `xmlns` attribute added -
  `to_xml` and `canonicalize` write the declarations the output needs.
  Nokogiri's copy of an HTML5 `<div>` is in no namespace, and libxml2
  declares `xmlns:svg` on it for an SVG child (in `namespace_definitions`),
  writing the child as `<svg:svg>`. One XML cannot write that way -
  in no namespace with a colon or no XML name, `v-on:click`, `:href`,
  `@click`, `fb:like` - crosses DOM-loose, and `to_xml` refuses the tree
  while it is there; so does an element named with a colon (`<fb:like>`).
  Nokogiri copies them and writes output that is not namespace-well-formed.
  * One exception to the DOM: an HTML attribute named `xml:lang` (in no
    namespace) becomes the XML namespace's `xml:lang`, as the XML reader reads
    that name, so XHTML-style HTML still writes as XML.
* An XML element with a prefix, imported into HTML, keeps it (`h:div` in
  XHTML has the local name `div`). Two readers then disagree, as they do in
  browsers: CSS's `div` matches it (the matcher compares the local name),
  XPath's `//div` does not (an HTML element's name test reads its qualified
  name). `#to_html` writes the local name (`<div>`), as the HTML standard
  does.

## CSS

* Most jQuery/Nokogiri CSS extensions are not supported (`:gt`, `:lt`, `:eq`, `:first`, ...)
  * Makiri's selector engine is standards-based. Use XPath
    (`xpath("//p[contains(., 'x')]")`) or Enumerable (`css('li')[1]`) for the
    rest.
    Standard Level-4 selectors (`:is` / `:where` / `:has`) are supported; some of which Nokogiri rejects.
  * There is no text-containment pseudo-class. Nokogiri's `:contains()` is
    not supported, and neither is Lexbor's `:lexbor-contains()`: it raises
    `Makiri::CSS::SyntaxError` on HTML and XML alike, like any unknown
    pseudo-class (Lexbor's parser for it had memory-safety bugs, so Makiri
    never lets it run). Use XPath instead:
    `xpath('//p[contains(., "text")]')`.
* Untyped `:*-of-type` (`:first-of-type`, `:nth-of-type(an+b)`, ... with no type
  selector) is supported and correct on both HTML and XML - the "type" is the
  element's own expanded name.
  * Nokogiri (XML and HTML5) mistranslates these to first-/only-child
    (`//*[position()=1]` / `//*[last()=1]`), so it under-matches; Makiri does
    not.
* CSS resolves a namespace prefix against the `{prefix => uri}` Hash
  (`css(selector, ns)`), on HTML and XML alike: `svg|path` is the SVG `path`
  once `svg` is bound, `|path` an element in no namespace, and a prefix the
  Hash does not bind raises `Makiri::CSS::SyntaxError`. `[x|href]` finds the
  XLink `href` once `x` is bound to XLink. The Hash's `"xmlns"` entry is the
  default namespace, as CSS `@namespace` without a prefix sets one: a type or
  universal selector without a prefix is then in it.
  * Without a default, a bare type selector matches its name in any namespace
    (`path` finds the SVG element, `entry` an Atom entry), as a browser's
    `querySelectorAll` does. `Nokogiri::XML` binds a bare name to the root's
    default namespace when no Hash is given, and to no namespace once one is;
    pass `"xmlns" => uri` (or `"xmlns" => ""`) for that reading.
  * `Makiri::XML` does not collect the document's own declarations: a prefix
    is declared by the Hash or not at all. `Nokogiri::XML` collects the
    root's.
  * A bare `*` under a default namespace is in it, as CSS has it;
    `Nokogiri::XML` matches any element.
  * Up to 0.16 HTML accepted the Hash and ignored every prefix, and
    `Makiri::XML` collected the root's declarations as Nokogiri does.
* A selector under a node matches the way `Element#querySelectorAll` does in a
  browser, not scoped to that node, on HTML and XML alike:
  `at_css("#c").css("div p")` finds a `p` inside `#c` when `#c` is itself a
  `div`, since the selector is matched against the whole tree and only the
  results are kept to descendants. `Nokogiri::HTML5` and `Nokogiri::XML` scope
  the selector to the node (`#c` cannot be the `div`), and so did
  `Makiri::XML` up to 0.16. `:scope` is the node the query is made from, as in
  a browser (`at_css("#c").css(":scope > p")`, and the document element when
  the query is made from a document), for a match scoped to it; XPath from the
  node (`xpath(".//div//p")`) is the other way.
* The attribute case modifiers (`[a="x" i]`, `[a="x" s]`) are supported on
  both representations. Nokogiri refuses both on either.
* The form-state and link pseudo-classes (`:checked`, `:disabled`,
  `:enabled`, `:required`, `:optional`, `:placeholder-shown`, `:link`, ...)
  answer on `Makiri::XML` too, for XHTML elements, as browsers do in an XML
  document; on any other element they match nothing. `Nokogiri::XML` refuses
  them.
* A selector `Makiri` cannot run (the column combinator `||`, `:current()`)
  raises `Makiri::CSS::SyntaxError`, as a browser's `querySelectorAll` throws a
  SyntaxError, on both representations.
* `#matches?` answers for a DETACHED node (`document.create_element("p")
  .matches?("p")` is true, on both representations). Nokogiri raises
  `NoMethodError` there - it implements `#matches?` as a search from
  `ancestors.last`, which a detached node does not have.
* Type selectors in an HTML document follow the HTML Standard's
  case-sensitivity rule, as browsers do: lower-cased for an HTML element (`LI`
  matches `<li>`), as written for any other (`feGaussianBlur` matches the SVG
  element, `fegaussianblur` does not). An HTML element named in upper case
  (`create_element_ns(XHTML, "DIV")`, which keeps its name as the DOM does)
  therefore matches no type selector.
  * `Nokogiri::HTML5` is case-sensitive on HTML elements too, so `LI` does not
    match `<li>` there. `Makiri::XML`'s `#css` is case-sensitive, as XML names
    are - an XHTML element's included, as in a browser's XML document - and so
    are its attribute values, the HTML Standard's case-insensitive list of
    attributes applying only to an HTML document.

## Serialization

* Comment data is written literally, as the WHATWG serialization algorithm
  says and as browsers do: `comment.content = "a-->b"` serializes to
  `<!--a-->b-->`, which re-parses as the comment `"a"` followed by text.
  * `Nokogiri::HTML5` escapes it to `<!--a--&gt;b-->` instead. That does not
    round-trip either - comments do not decode entities, so the data comes back
    as `"a--&gt;b"`. Neither library round-trips this; Makiri matches Chrome.
* The same applies to the children of `style` / `script` / `xmp` / `iframe` /
  `noembed` / `noframes` / `plaintext`, which the algorithm also writes
  literally. `noscript` is escaped, because Makiri parses it with scripting
  disabled (its children are elements, not raw text) and escaping is what makes
  that round-trip; `Nokogiri::HTML5` writes it literally and contradicts its own
  parser there.
* An Attr serializes to the empty string (`attr.to_s`, `NodeSet#to_s` over
  attributes, and in HTML `#to_html`), as DOM Parsing's algorithm and Firefox
  have it, in HTML and XML. Nokogiri's `Attr#to_s` is the value (`"a"`) and
  its `#to_html` the markup (`id="a"`); use `#value` for the value.

## Text input (mutation APIs)

* Programmatic string arguments must be valid UTF-8 (invalid bytes raise
  `Makiri::Error`, never silently repaired - unlike HTML *parsing*, which decodes
  leniently to U+FFFD).
* An embedded NUL (U+0000) is accepted in HTML data-family content -
  text/comment node content (`create_text_node`, `create_comment`, `content=`)
  and attribute values (`[]=`, `set_attribute_ns`) - and stored/read back
  verbatim, matching the WHATWG DOM / browsers (`document.createTextNode("\0")`).
  It is still rejected in names, tag names, namespaces, PI target/data, CSS
  selectors, and XPath expressions/variable names. A NUL in a name given to a
  factory or setter (element, attribute, doctype and PI target names) raises
  `ArgumentError`, as any other refused name does; anywhere else it raises
  `Makiri::Error`.
  * On re-parse, the HTML tokenizer replaces a U+0000 in text/attributes with
    U+FFFD (WHATWG), so a serialized-then-reparsed round-trip is not byte-identical.
  * `Makiri::XML` holds the character data the DOM holds, NUL included:
    text or an attribute value with a character XML has no `Char` for (`\f`,
    U+0001, U+0000), a comment with `--`. Nokogiri takes the same, but NUL
    (`ArgumentError`, a Ruby C-string limit). Where they part is the output. `to_xml` / `canonicalize` raise for such a tree; Nokogiri writes
    `\f` in text as U+FFFD (the data changes) and a comment's `--` or an
    attribute value's `\f` as it stands (the output does not parse).
    `create_cdata` refuses `]]>` and `create_processing_instruction` `?>`,
    raising `ArgumentError` as the DOM's factories do; Nokogiri takes the PI
    and writes `<?t a?>b?>`, which re-reads as another tree.
