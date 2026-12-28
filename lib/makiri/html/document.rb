# frozen_string_literal: true

module Makiri
  module HTML
    # Root container for a parsed HTML document. Construction, serialization and
    # the HTML-only conveniences (body/head/title/encoding) live here, not on the
    # abstract Makiri::Document.
    class Document
      # Parse +source+ as HTML5 and return a Makiri::HTML::Document.
      #
      # +source+ may be a String or any object responding to +#read+ (e.g. an
      # IO). Source locations for {Node#line} are always tracked (the cost is
      # negligible).
      #
      # The bytes are decoded as the HTML Standard's encoding sniffing
      # algorithm decides, with the Encoding Standard's decoders: a byte
      # order mark first; then +encoding+, or else the String's own encoding
      # - both read alike: an encoding Ruby knows means what a String tagged
      # with it means (BINARY and US-ASCII - what File.read gives any bytes
      # under LANG=C - declare nothing, one the
      # Encoding Standard has no decoder for such as UTF-32 is transcoded by
      # Ruby), and a name only the Encoding Standard knows ("latin1") is its
      # label; for binary input, a
      # <meta charset> in the first 1024 bytes, else UTF-8 if the bytes are
      # valid UTF-8, else a detected encoding - and a <meta> found while
      # parsing that names another one re-reads the document in it. The
      # encoding used is #encoding.
      #
      # +max_tree_depth+ bounds how deeply elements may nest, as in
      # Nokogiri::HTML5: the depth counts elements from the root, +<html>+
      # being 1, and a document deeper than the limit raises Makiri::Error
      # ("document tree depth limit exceeded (400)"). The default is 400; a
      # negative Integer disables the limit.
      #
      # +max_amplification+ bounds how large a document may grow against its
      # input: at most that many times the input's bytes, and never less than
      # 64 MiB. A larger one raises Makiri::Error ("document size limit
      # exceeded"). The HTML Standard re-creates every unclosed formatting
      # element (+<b>+, +<i>+, ...) before each character, so a short input
      # can otherwise build a document thousands of times its size; ordinary
      # documents build 10-50 times theirs. The default is 256; a negative
      # Integer disables the limit.
      #
      # @param source [String, #read]
      # @param max_tree_depth [Integer, nil] nil for the default
      # @param max_amplification [Integer, nil] nil for the default
      # @param encoding [String, Encoding, nil] the transport layer's
      #   encoding; a name neither Ruby nor the Encoding Standard knows
      #   raises ArgumentError
      # @return [Makiri::HTML::Document]
      def self.parse(source, max_tree_depth: nil, max_amplification: nil, encoding: nil)
        source = source.read if source.respond_to?(:read)
        _parse(String(source), max_tree_depth, max_amplification, encoding&.to_s)
      end

      # An independent copy of the whole document (like Nokogiri's Document#dup):
      # an empty document in the same quirks mode, given a deep copy of each of
      # this one's children (+import_node+, which carries a <template>'s
      # contents too), so the copy shares no nodes with the original and has
      # the same tree - whatever shape it was built into, which a re-parse of
      # +to_html+ would not keep (a Document.new without an <html> root gained
      # the html/head/body shell and quirks mode). Node#dup's clone_node
      # delegation is wrong for a document node, hence this override. Any
      # level argument is ignored. #clone is this too (see {CloneViaDup}).
      #
      # Node#line is nil on the copy: its nodes were not parsed from a source.
      def dup(*)
        _empty_copy.tap do |copy|
          children.each { |child| copy.add_child(copy.import_node(child, true)) }
        end
      end

      # Whether the document is in quirks mode - the mode a missing or legacy
      # doctype puts it in. Limited-quirks mode is not quirks mode here, as the
      # DOM's +compatMode+ has it. (#quirks_mode is the raw value: 0 no-quirks,
      # 1 quirks, 2 limited-quirks.)
      # @return [Boolean]
      def quirks_mode?
        quirks_mode == 1
      end

      # The DOM's +document.compatMode+: "BackCompat" in quirks mode, else
      # "CSS1Compat".
      # @return [String]
      def compat_mode
        quirks_mode? ? "BackCompat" : "CSS1Compat"
      end

      # The document's <body> element, or nil.
      # @return [Makiri::Element, nil]
      def body
        at_css("body")
      end

      # The document's <head> element, or nil.
      # @return [Makiri::Element, nil]
      def head
        at_css("head")
      end

      # Set the document title, creating <title> (in <head>) if absent. A
      # document with no <head> - a Document.new one before it has one - is
      # left as it is, as the DOM's title setter leaves it.
      # @param text [String]
      # @return [String]
      def title=(text)
        set_in_head("title", "title") { |title| title.content = text }
        text
      end

      # The charset declared in the document's markup, or nil. Reads
      # <meta charset> first, then <meta http-equiv="Content-Type">.
      # @return [String, nil]
      def meta_encoding
        if (m = at_css("meta[charset]"))
          return m["charset"]
        end

        css("meta").each do |meta|
          http_equiv = meta["http-equiv"]
          next unless http_equiv&.downcase == "content-type"

          content = meta["content"].to_s
          return Regexp.last_match(1) if content =~ /charset\s*=\s*"?([^\s;"]+)/i
        end
        nil
      end

      # Set (or insert, in <head>) a <meta charset> declaration. Like #title=,
      # it leaves a document with no <head> as it is.
      # @param value [String]
      # @return [String]
      def meta_encoding=(value)
        set_in_head("meta[charset]", "meta") { |meta| meta["charset"] = value }
        value
      end

      private

      # Yield the element #title= or #meta_encoding= is to set: the first one
      # matching +css_query+, or else a new <+tag+>. The new one goes into
      # <head> after the block has set it, so a value the block refuses leaves
      # the document as it is. With neither a match nor a head nothing is
      # yielded - never an element put straight under the root, which the DOM's
      # title setter does not do either.
      def set_in_head(css_query, tag)
        check_frozen
        found = at_css(css_query)
        return yield(found) if found

        parent = head
        return unless parent

        element = Element.new(tag, self)
        yield element
        parent.add_child(element)
      end
    end
  end
end
