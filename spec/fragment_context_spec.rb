# frozen_string_literal: true

require "spec_helper"

# The element a fragment is parsed in the context of, when that element is one
# only the DOM API makes - an element of another document - and a String
# context.
RSpec.describe "fragment parsing in an API-made context" do
  let(:doc) { Makiri::HTML("<html><body></body></html>") }

  describe "an element of another document" do
    it "gives the fragment a namespace of its own document, which outlives the other" do
      frag = nil
      uri = "urn:#{"a" * 64}"
      1.times do
        other = Makiri::HTML("<p>")
        frag = doc.fragment("<qq/>", context: other.create_element_ns(uri, "zzcustom"))
      end
      el = frag.children.first
      GC.start
      GC.start
      # Reuse the memory the other document's tables held.
      _keep = Array.new(500) { |i| Makiri::HTML("<p>").tap { |d| d.create_element_ns("urn:#{"B" * (i % 80 + 1)}", "x#{i}") } }
      expect(el.namespace_uri).to eq(uri)
      expect(el.xpath("namespace-uri(.)")).to eq(uri)
    end

    it "resolves an HTML context the same as one of the target document" do
      td_ctx = Makiri::HTML("<table><tr></tr></table>").at_css("tr")
      expect(doc.fragment("<td>y", context: td_ctx).children.map(&:name)).to eq(["td"])
    end
  end

  describe "a String context" do
    # Names Lexbor's tag table holds for nodes that are not elements.
    ["#text", "#document", "#comment", "!--", "!doctype", "?ProcessingInstruction",
     "#end-of-file", "#fragment-context"].each do |name|
      it "refuses #{name.inspect}" do
        expect { doc.fragment("<b>", context: name) }.to raise_error(ArgumentError, /unknown fragment context/)
        expect { Makiri::DocumentFragment.parse("<b>", context: name) }.to raise_error(ArgumentError)
      end
    end

    # A name that is no built-in tag was looked up in the document's own name
    # table too, so it was a context where the document already held such an
    # element and refused where it did not.
    it "refuses a custom element's name whatever the document holds" do
      with = Makiri::HTML("<my-el></my-el>")
      expect { doc.fragment("<b>", context: "my-el") }.to raise_error(ArgumentError, /unknown fragment context/)
      expect { with.fragment("<b>", context: "my-el") }.to raise_error(ArgumentError, /unknown fragment context/)
      expect { Makiri::DocumentFragment.parse("<b>", context: "my-el") }.to raise_error(ArgumentError)
    end

    it "still takes a built-in tag in any case" do
      expect(doc.fragment("<td>x", context: "TR").children.map(&:name)).to eq(["td"])
    end

    it "takes \"svg\" and \"math\" in any case as the foreign roots" do
      %w[svg SVG Svg].each do |name|
        expect(doc.fragment("<circle/><p>", context: name).children.map(&:name)).to eq(%w[circle p])
      end
      %w[math MATH].each do |name|
        expect(doc.fragment("<mi/><p>", context: name).children.map(&:name)).to eq(%w[mi p])
      end
    end
  end

  # The document behind a standalone fragment is in the mode the fragment is
  # parsed in. It was in quirks mode whatever the context, so `.foo` matched
  # `class="Foo"`, and an `inner_html=` inside the fragment was parsed by the
  # quirks rules when the fragment itself was not.
  describe "the mode of a standalone fragment's document" do
    in_doc = ->(doctype) { Makiri::HTML("#{doctype}<div></div>").at_css("div") }
    {
      "no context"                              => [-> {}, 0],
      "a named context"                         => [-> { "div" }, 0],
      "an element of a no-quirks document"      => [-> { in_doc.("<!DOCTYPE html>") }, 0],
      "an element of a quirks document"         => [-> { in_doc.("") }, 1],
      "an element of a limited-quirks document" =>
        [-> { in_doc.(%(<!DOCTYPE html PUBLIC "-//W3C//DTD XHTML 1.0 Transitional//EN" "x">)) }, 2],
    }.each do |what, (make_context, mode)|
      it "is the mode the fragment is parsed in, for #{what}" do
        context = make_context.call
        frag = Makiri::DocumentFragment.parse(%(<p class="Foo" id="Bar">x</p><div></div>), context: context)
        expect(frag.document.quirks_mode).to eq(mode)

        folded = mode == 1 ? 1 : 0
        expect([frag.css(".Foo").size, frag.css("#Bar").size]).to eq([1, 1])
        expect([frag.css(".foo").size, frag.css("#bar").size]).to eq([folded, folded])

        div = frag.at_css("div")
        div.inner_html = "<p><table></table>"
        parsed = Makiri::DocumentFragment.parse("<p><table></table>", context: context)
        expect(div.inner_html).to eq(parsed.to_html)
      end
    end
  end
end
