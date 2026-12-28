# frozen_string_literal: true

# A mutator on a frozen node fails with the FrozenError Ruby's own check gives:
# the message names the receiver and `#receiver` is set. The check returns the
# error rather than raising it through the extension's frames, and that must not
# thin the exception out.
RSpec.describe "FrozenError from a frozen node's mutators" do
  def frozen_error(node)
    node.freeze
    yield node
    nil
  rescue FrozenError => e
    e
  end

  shared_examples "Ruby's own FrozenError" do
    it "names the receiver and sets #receiver" do
      e = frozen_error(node) { |n| mutate.(n) }
      expect(e).to be_a(FrozenError)
      expect(e.message).to eq("can't modify frozen #{node.class}")
      expect(e.receiver).to equal(node)
    end
  end

  context "an XML element, setting an attribute" do
    let(:node) { Makiri::XML("<r a='1'><c/></r>").root }
    let(:mutate) { ->(n) { n["a"] = "2" } }
    include_examples "Ruby's own FrozenError"
  end

  context "an XML element, removing it" do
    let(:node) { Makiri::XML("<r><c/></r>").root.children.first }
    let(:mutate) { ->(n) { n.remove } }
    include_examples "Ruby's own FrozenError"
  end

  context "an HTML element, setting an attribute" do
    let(:node) { Makiri::HTML("<p id='x'>t</p>").at_css("p") }
    let(:mutate) { ->(n) { n["id"] = "y" } }
    include_examples "Ruby's own FrozenError"
  end

  context "an HTML element, adding a child" do
    let(:node) { Makiri::HTML("<p>t</p>").at_css("p") }
    let(:mutate) { ->(n) { n.add_child(n.document.create_element("b")) } }
    include_examples "Ruby's own FrozenError"
  end

  it "leaves an unfrozen node mutable" do
    node = Makiri::XML("<r a='1'/>").root
    node["a"] = "2"
    expect(node["a"]).to eq("2")
  end

  # Asked of the methods the classes have, not of a list, so that a mutator
  # added later is held to this too: one that works through another node, as
  # `title=` does through the <title>, is refused only if it asks for itself.
  # The arguments are objects no mutator takes, so one that looked at them
  # before the receiver raises something else.
  describe "a mutator called on a frozen object" do
    mutator = /[a-z\]]=\z|\A<<\z|\A(add|append|set|remove|delete|replace|insert|prepend|register|unlink|before|after)/
    html = -> { Makiri::HTML("<!DOCTYPE html><!--c--><p a='1'>t</p><?pi d?>") }
    xml = -> { Makiri::XML("<!DOCTYPE r><r a='1'>t<!--c--><![CDATA[d]]><?pi d?></r>") }
    nodes = {
      "Document"              => ->(d) { d },
      "Element"               => ->(d) { d.at_xpath("//*[@a]") },
      "Attr"                  => ->(d) { d.at_xpath("//@a") },
      "Text"                  => ->(d) { d.at_xpath("//text()") },
      "Comment"               => ->(d) { d.at_xpath("//comment()") },
      "ProcessingInstruction" => ->(d) { d.at_xpath("//processing-instruction()") },
      "DocumentType"          => ->(d) { d.internal_subset },
      "DocumentFragment"      => ->(d) { d.fragment("<b/>") },
    }
    objects = { "HTML" => html, "XML" => xml }.flat_map do |kind, make|
      nodes.map { |name, pick| ["#{kind}::#{name}", -> { pick.call(make.call) }] }
    end.to_h
    objects["XML::CDATASection"] = -> { xml.call.root.children.find(&:cdata?) }
    objects["XPathContext"] = -> { Makiri::XPathContext.new(html.call) }

    objects.each do |name, make|
      it "is refused before its arguments are read, on #{name}" do
        object = make.call.freeze
        expect(object.class.name).to eq("Makiri::#{name}")
        mutators = object.public_methods.grep(mutator).map { |m| object.method(m) }
        mutators.select! { |m| m.owner.name.start_with?("Makiri::") }
        expect(mutators.size).to be >= 5

        let_through = mutators.reject do |m|
          m.call(*Array.new(m.arity.negative? ? ~m.arity : m.arity) { Object.new })
          false
        rescue FrozenError => e
          e.receiver.equal?(object) && e.message == "can't modify frozen #{object.class}"
        rescue StandardError
          false
        end
        expect(let_through.map(&:name)).to eq([])
      end
    end

    it "is not a Document's factory, which changes no node" do
      [html.call, xml.call].each do |doc|
        doc.freeze
        before = doc.tree_version
        expect(doc.create_element("b").name).to eq("b")
        expect(doc.fragment("<b/>").children.size).to eq(1)
        expect(doc.import_node(doc.root, true).name).to eq(doc.root.name)
        expect(doc.tree_version).to eq(before)
      end
    end

    it "is not NodeSet#remove, which edits the nodes of the set" do
      doc = html.call
      doc.css("p").freeze.remove_attr("a").remove
      expect(doc.body.children.size).to eq(1)
    end
  end

  # The contract is "a mutator on a frozen node raises FrozenError", and it used
  # to hold only for the RECEIVER. Inserting a node relinks the node PASSED too -
  # its parent, prev and next all change, and an adoption takes it out of its own
  # document - so the same effect on the same node raised through `a.remove` and
  # did not through `b.add_child(a)`.
  describe "a frozen node passed as the argument" do
    it "refuses a move within one XML document" do
      doc = Makiri::XML("<r><a/><b/></r>")
      a, b = doc.root.children[0], doc.root.children[1]
      a.freeze
      %i[add_child add_previous_sibling add_next_sibling replace].each do |verb|
        expect { b.public_send(verb, a) }.to raise_error(FrozenError)
      end
      expect(doc.root.to_xml).to eq("<r><a/><b/></r>") # nothing moved
    end

    it "refuses an adoption out of another XML document" do
      src = Makiri::XML("<s><m/></s>")
      dst = Makiri::XML("<d/>")
      m = src.root.children.first
      m.freeze
      expect { dst.root.add_child(m) }.to raise_error(FrozenError)
      expect(src.root.to_xml).to eq("<s><m/></s>") # the source is intact
    end

    it "refuses a move within one HTML document" do
      doc = Makiri::HTML("<div><p>x</p><span>y</span></div>")
      para = doc.at_css("p")
      para.freeze
      expect { doc.at_css("span").add_child(para) }.to raise_error(FrozenError)
      expect(doc.at_css("div").inner_html).to eq("<p>x</p><span>y</span>")
    end

    it "still moves a node that is not frozen" do
      doc = Makiri::XML("<r><a/><b/></r>")
      a, b = doc.root.children[0], doc.root.children[1]
      b.add_child(a)
      expect(doc.root.to_xml).to eq("<r><b><a/></b></r>")
    end

    # A fragment argument is spliced: its children are relinked, so a frozen
    # child refuses the insertion as a frozen argument does. The child's wrapper
    # is found through the document's node table, and a child that never had
    # one cannot have been frozen.
    describe "a fragment argument with a frozen child" do
      it "refuses a splice within one XML document" do
        doc = Makiri::XML("<r/>")
        frag = doc.fragment("<f/><g/>")
        frag.children.last.freeze
        expect { doc.root.add_child(frag) }.to raise_error(FrozenError)
        expect(doc.root.to_xml).to eq("<r/>")
        expect(frag.children.map(&:name)).to eq(%w[f g])
      end

      it "refuses an adoption out of another XML document" do
        src = Makiri::XML("<s/>")
        frag = src.fragment("<f/>")
        frag.children.first.freeze
        dst = Makiri::XML("<d/>")
        expect { dst.root.add_child(frag) }.to raise_error(FrozenError)
        expect(dst.root.to_xml).to eq("<d/>")
      end

      it "refuses a splice within one HTML document" do
        doc = Makiri::HTML("<div></div>")
        frag = doc.fragment("<p>x</p><span>y</span>")
        frag.children.first.freeze
        expect { doc.at_css("div").add_child(frag) }.to raise_error(FrozenError)
        expect(doc.at_css("div").inner_html).to eq("")
        expect(frag.children.map(&:name)).to eq(%w[p span])
      end

      it "refuses an adoption out of another HTML document" do
        frag = Makiri::HTML::DocumentFragment.parse("<p>x</p>")
        frag.children.first.freeze
        doc = Makiri::HTML("<div></div>")
        expect { doc.at_css("div").add_child(frag) }.to raise_error(FrozenError)
        expect(doc.at_css("div").inner_html).to eq("")
      end

      it "still splices a fragment none of whose children is frozen" do
        doc = Makiri::XML("<r/>")
        frag = doc.fragment("<f/><g/>")
        frag.children.first # a wrapper made, not frozen
        doc.root.add_child(frag)
        expect(doc.root.children.map(&:name)).to eq(%w[f g])
        html = Makiri::HTML("<div></div>")
        html.at_css("div").add_child(html.fragment("<p>x</p>"))
        expect(html.at_css("div").inner_html).to eq("<p>x</p>")
      end
    end
  end

  # What a frozen node holds stays as it is, as what a frozen Array holds does,
  # whichever node the edit is asked of: `p.remove` takes `p` out of its
  # parent's child list as surely as an edit of the parent would.
  describe "a frozen node changed through another node" do
    html = -> { Makiri::HTML("<!DOCTYPE html><!--c--><body><div><p>x</p><i>y</i></div><section></section></body>") }
    xml = -> { Makiri::XML("<!--c--><r><div><p>x</p><i>y</i></div><section/></r>") }

    def markup(node)
      node.is_a?(Makiri::XML::NodeMethods) ? node.to_xml : node.to_html
    end

    # Refused, naming the frozen node, with nothing changed and no version moved.
    def refuses(frozen, documents)
      state = -> { documents.map { |d| [markup(d), d.tree_version, d.attribute_version] } }
      before = state.call
      expect { yield }.to raise_error(FrozenError) { |e| expect(e.receiver).to equal(frozen) }
      expect(state.call).to eq(before)
    end

    { "HTML" => html, "XML" => xml }.each do |kind, make|
      context "in #{kind}" do
        let(:doc) { make.call }
        let(:div) { doc.at_xpath("//div") }
        let(:para) { doc.at_xpath("//p") }
        let(:section) { doc.at_xpath("//section") }

        {
          "a child's remove"                  => ->(d, c) { c.remove },
          "a child's replace"                 => ->(d, c) { c.replace(d.create_element("b")) },
          "a child's add_previous_sibling"    => ->(d, c) { c.add_previous_sibling(d.create_element("b")) },
          "a child's add_next_sibling"        => ->(d, c) { c.add_next_sibling(d.create_element("b")) },
          "a fragment put beside a child"     => ->(d, c) { c.after(d.fragment("<b/>")) },
          "an adoption beside a child"        => ->(d, c) { c.before(d.class.parse("<b/>").at_xpath("//b")) },
          "a move of a child elsewhere"       => ->(d, c) { d.at_xpath("//section").add_child(c) },
          "a move of a child beside another"  => ->(d, c) { d.at_xpath("//section").before(c) },
          "NodeSet#remove of its children"    => ->(d, _) { d.xpath("//div/*").remove },
        }.each do |what, edit|
          it "refuses #{what} when the parent is frozen" do
            div.freeze
            para # its wrapper made before the edit
            refuses(div, [doc]) { edit.call(doc, para) }
          end
        end

        it "refuses an adoption that takes a child out of a frozen parent" do
          other = make.call
          div.freeze
          refuses(div, [doc, other]) { other.at_xpath("//section").add_child(para) }
        end

        it "refuses it when the parent is a frozen fragment" do
          frag = doc.fragment("<b></b><u></u>").freeze
          first = frag.children.first
          refuses(frag, [doc]) { first.remove }
          refuses(frag, [doc]) { section.add_child(first) }
          expect(frag.children.map(&:name)).to eq(%w[b u])
        end

        it "refuses it when the parent is the frozen Document" do
          comment = doc.root.previous
          doc.freeze
          refuses(doc, [doc]) { doc.root.remove }
          refuses(doc, [doc]) { doc.root.replace(doc.create_element("z")) }
          refuses(doc, [doc]) { comment.after(doc.create_comment("d")) }
          refuses(doc, [doc]) { section.add_child(comment) }
        end

        # As `a.freeze; a[0] << "x"`: freeze is shallow.
        it "leaves the children of a frozen parent mutable themselves" do
          div.freeze
          para["class"] = "c"
          para.content = "new"
          para.add_child(doc.create_element("b"))
          para.children.first.remove
          empty = kind == "HTML" ? "<b></b>" : "<b/>"
          expect(markup(div)).to eq(%(<div><p class="c">#{empty}</p><i>y</i></div>))
        end

        # As `[s].clear` with `s` frozen: the element is let go, not changed.
        it "lets an unfrozen parent drop a frozen child, which keeps what it holds" do
          para.freeze
          div.content = ""
          expect([div.children.size, para.parent, markup(para)]).to eq([0, nil, "<p>x</p>"])
        end

        it "still refuses the frozen child's own remove" do
          para.freeze
          refuses(para, [doc]) { para.remove }
        end

        # An Attr is the attribute itself, so a new value given through the
        # element is a change of the Attr.
        {
          "[]="                     => ->(e, v) { e["a"] = v },
          "set_attribute"           => ->(e, v) { e.set_attribute("a", v) },
          "set_attribute_ns"        => ->(e, v) { e.set_attribute_ns(nil, "a", v) },
          "set_loose_dom_attribute" => ->(e, v) { e.set_loose_dom_attribute("a", v) },
        }.each do |what, set|
          it "refuses the element's #{what} over a frozen Attr" do
            div["a"] = "1"
            attr = div.attribute_nodes.first.freeze
            refuses(attr, [doc]) { set.call(div, "2") }
            expect(attr.value).to eq("1")
          end

          it "takes the element's #{what} beside a frozen Attr of another name" do
            div["a"] = "1"
            div["b"] = "1"
            div.attribute_nodes.last.freeze
            set.call(div, "2")
            expect([div["a"], div["b"]]).to eq(%w[2 1])
          end
        end

        it "refuses set_attribute_ns over a frozen Attr in the namespace, and not beside it" do
          div.set_attribute_ns("urn:n", "n:a", "1")
          attr = div.attribute_node_ns("urn:n", "a").freeze
          refuses(attr, [doc]) { div.set_attribute_ns("urn:n", "m:a", "2") }
          div.set_attribute_ns("urn:other", "o:a", "2")
          div["a"] = "3"
          expect([attr.value, div.attribute_value_ns("urn:other", "a"), div["a"]]).to eq(%w[1 2 3])
        end

        # As `h.delete(k)` with a frozen value.
        it "lets the element take off a frozen Attr, which keeps its value" do
          div["a"] = "1"
          div.set_attribute_ns("urn:n", "n:b", "2")
          a = div.attribute_nodes[0].freeze
          b = div.attribute_nodes[1].freeze
          div.delete("a")
          div.remove_attribute_ns("urn:n", "b")
          expect([a.value, b.value, div.attribute_nodes.size]).to eq(["1", "2", 0])
          div["a"] = "3" # a new attribute, not the one taken off
          expect([a.value, div["a"]]).to eq(%w[1 3])
        end
      end
    end

    it "refuses outer_html= when the parent is frozen" do
      doc = html.call
      div = doc.at_css("div").freeze
      para = doc.at_css("p")
      refuses(div, [doc]) { para.outer_html = "<b>z</b>" }
    end

    # They write into <head>, which the Document does not hold itself.
    {
      "with the element there"    => "<title>T</title><meta charset='a'>",
      "with the element to make"  => "",
    }.each do |state, head|
      it "refuses title= and meta_encoding= on a frozen HTML Document, #{state}" do
        doc = Makiri::HTML("<head>#{head}</head>").freeze
        refuses(doc, [doc]) { doc.title = "x" }
        refuses(doc, [doc]) { doc.meta_encoding = "x" }
      end
    end

    # A version may move: the new element is set before it is put in.
    it "refuses them when the <head> to put the element in is frozen" do
      doc = Makiri::HTML("<p>x</p>")
      head = doc.head.freeze
      before = doc.to_html
      [-> { doc.title = "x" }, -> { doc.meta_encoding = "x" }].each do |edit|
        expect(&edit).to raise_error(FrozenError) { |e| expect(e.receiver).to equal(head) }
      end
      expect(doc.to_html).to eq(before)
    end

    it "refuses XML Document#root= on a frozen Document" do
      doc = xml.call
      doc.root
      doc.freeze
      refuses(doc, [doc]) { doc.root = doc.create_element("z") }
    end

    it "matches a frozen Attr as the HTML setter does, by its folded name" do
      doc = Makiri::HTML(%(<div data-a="1"></div>))
      div = doc.at_css("div")
      attr = doc.at_xpath("//@data-a").freeze
      expect { div["DATA-A"] = "2" }.to raise_error(FrozenError) { |e| expect(e.receiver).to equal(attr) }
    end

    describe "a <template>'s frozen contents" do
      let(:doc) { Makiri::HTML("<!DOCTYPE html><template><b>a</b></template>") }
      let(:template) { doc.at_css("template") }
      let(:contents) { template.content_fragment.freeze }

      it "refuses the template's inner_html=, which replaces them" do
        refuses(contents, [doc]) { template.inner_html = "<u>new</u>" }
      end

      it "refuses their own children's remove" do
        child = contents.children.first
        refuses(contents, [doc]) { child.remove }
      end

      it "leaves a frozen template's contents mutable" do
        inner = template.content_fragment
        template.freeze
        inner.children.first.remove
        expect(inner.children.size).to eq(0)
        expect { template.inner_html = "<u></u>" }.to raise_error(FrozenError)
      end
    end
  end
end
