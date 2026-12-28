# frozen_string_literal: true

# Nokogiri-compatible convenience methods layered (in pure Ruby) over Makiri's
# core API: attribute aliases, CSS class helpers, traversal/predicates, NodeSet
# query/mutation shortcuts, and bulk XPath-context registration.
RSpec.describe "Nokogiri-compatible convenience methods" do
  let(:doc) do
    Makiri::HTML(<<~HTML)
      <html><head></head><body>
        <div id="m" class="a b" data-x="1"><p>hi</p><span>  </span></div>
      </body></html>
    HTML
  end
  let(:el) { doc.at_css("#m") }

  describe "attribute aliases" do
    it "attr / get_attribute return the value; attribute returns the node" do
      expect(el.attr("id")).to eq("m")
      expect(el.get_attribute("data-x")).to eq("1")
      expect(el.attribute("class")).to be_a(Makiri::Attr)
      expect(el.attribute("class").value).to eq("a b")
      expect(el.attribute("nope")).to be_nil
    end

    it "set_attribute / has_attribute? / remove_attribute" do
      el.set_attribute("data-y", "2")
      expect(el["data-y"]).to eq("2")
      expect(el.has_attribute?("data-y")).to be(true)
      expect(el.has_attribute?("nope")).to be(false)
      el.remove_attribute("data-y")
      expect(el["data-y"]).to be_nil
    end
  end

  describe "predicates and name aliases" do
    it "node_name / type / elem? / fragment? / blank?" do
      expect(el.node_name).to eq("div")
      expect(el.type).to eq(1) # element node type
      expect(el.elem?).to be(true)
      expect(el.fragment?).to be(false)
      expect(doc.at_css("span").child.blank?).to be(true)  # whitespace-only text
      expect(doc.at_css("p").child.blank?).to be(false)
    end

  end

  describe "CSS class helpers" do
    it "classes lists the class names" do
      expect(el.classes).to eq(%w[a b])
      expect(doc.at_css("p").classes).to eq([])
    end

    it "add_class only adds classes not already present" do
      expect(el.add_class("a c")).to eq(el)
      expect(el.classes).to eq(%w[a b c])
    end

    it "append_class adds unconditionally (duplicates allowed)" do
      el.append_class("b")
      expect(el["class"]).to eq("a b b")
    end

    it "remove_class removes the named classes, dropping the attribute when empty" do
      el.remove_class("a")
      expect(el.classes).to eq(["b"])
      el.remove_class("b")
      expect(el.key?("class")).to be(false) # attribute gone
    end

    it "remove_class with no argument removes all classes" do
      el.remove_class
      expect(el.key?("class")).to be(false)
    end
  end

  describe "traverse" do
    it "yields every node depth-first, children before self (post-order)" do
      names = []
      el.traverse { |n| names << n.name }
      expect(names).to eq(%w[text p text span div])
    end
  end

  describe "NodeSet shortcuts" do
    let(:set) { doc.css("div, p, span") }

    it "at_css / at_xpath return the first match" do
      expect(set.at_css("p").name).to eq("p")
      expect(set.at_xpath(".//span").name).to eq("span")
    end

    it "remove_attr clears the attribute on every node" do
      doc.css("div").remove_attr("data-x")
      expect(el["data-x"]).to be_nil
    end
  end

  describe "XPathContext bulk registration" do
    it "register_namespaces / register_variables" do
      ctx = Makiri::XPathContext.new(doc)
      ctx.register_namespaces("svg" => "http://www.w3.org/2000/svg")
      ctx.register_variables("want" => "hi")
      expect(ctx.evaluate("$want")).to eq("hi")
    end

    it "takes Symbol keys and binds a declaration key's prefix" do
      xml = Makiri::XML(%(<r xmlns:s="urn:s"><s:p/></r>))
      ctx = Makiri::XPathContext.new(xml)
      ctx.register_namespaces(xml.root.namespaces)
      expect(ctx.evaluate("count(//s:p)")).to eq(1.0)
      ctx.register_namespaces(t: "urn:s")
      ctx.register_variables(n: "2")
      expect(ctx.evaluate("count(//t:p) + $n")).to eq(3.0)
    end

    it "converts no key or value" do
      ctx = Makiri::XPathContext.new(doc)
      expect { ctx.register_namespaces("s" => nil) }.to raise_error(TypeError)
      expect { ctx.register_namespaces("s" => :uri) }.to raise_error(TypeError)
      expect { ctx.register_namespaces(1 => "urn:s") }.to raise_error(TypeError)
      expect { ctx.register_namespaces([%w[s urn:s]]) }.to raise_error(TypeError)
      expect { ctx.register_variables(1 => "x") }.to raise_error(TypeError)
    end

    it "runs no method of a String subclass's key" do
      key = Class.new(String) { def start_with?(*) = raise("ran the caller's Ruby") }.new("xmlns:s")
      xml = Makiri::XML(%(<r xmlns:s="urn:s"><s:p/></r>))
      ctx = Makiri::XPathContext.new(xml)
      expect(ctx.register_namespaces(key => "urn:s")).to equal(ctx)
      expect(ctx.evaluate("count(//s:p)")).to eq(1.0)
    end
  end

  describe "a query's namespace Hash" do
    it "binds a declaration key's prefix, so Node#namespaces can be passed" do
      xml = Makiri::XML(%(<r xmlns:s="urn:s"><s:p/></r>))
      expect(xml.xpath("//s:p", xml.root.namespaces).length).to eq(1)
      expect(xml.css("s|p", xml.root.namespaces).length).to eq(1)
    end
  end

  describe "Document#title=" do
    it "sets the title, creating <title> when absent" do
      doc.title = "Hello"
      expect(doc.title).to eq("Hello")
      expect(doc.at_css("head title")).not_to be_nil
    end

    # Each made its element, put it in <head>, and only then read the value.
    it "leaves the document as it is when the value is no String, as #meta_encoding= does" do
      before = doc.to_html
      expect { doc.title = nil }.to raise_error(TypeError)
      expect { doc.meta_encoding = :utf8 }.to raise_error(TypeError)
      expect(doc.to_html).to eq(before)
    end
  end

  describe "Node#matches?" do
    it "tests the node itself against a CSS selector" do
      expect(el.matches?("div.a")).to be(true)
      expect(el.matches?("span")).to be(false)
      expect(doc.at_css("p").matches?("div > p")).to be(true)
    end

    it "raises on a malformed selector" do
      expect { el.matches?("div[") }.to raise_error(Makiri::CSS::SyntaxError)
    end
  end

  describe "Document#quirks_mode" do
    it "reports the parse mode (0 no-quirks, 1 quirks, 2 limited-quirks)" do
      expect(Makiri::HTML("<!DOCTYPE html><html></html>").quirks_mode).to eq(0)
      expect(Makiri::HTML("<html></html>").quirks_mode).to eq(1)
    end
  end

  describe "Document#create_comment" do
    it "creates a detached comment node" do
      c = doc.create_comment("note <here>")
      expect(c).to be_a(Makiri::Comment)
      expect(c.text).to eq("note <here>")
      el.add_child(c)
      expect(el.inner_html).to end_with("<!--note <here>-->")
    end
  end

  describe "XPathContext#node=" do
    it "rebinds the context node (same document)" do
      ctx = Makiri::XPathContext.new(doc)
      ctx.node = doc.at_css("p")
      expect(ctx.evaluate("string(.)")).to eq("hi")
      ctx.node = el
      expect(ctx.evaluate("count(.//p)")).to eq(1.0)
    end

    it "rejects a node from another document" do
      ctx = Makiri::XPathContext.new(doc)
      expect { ctx.node = Makiri::HTML("<p/>").at_css("p") }
        .to raise_error(Makiri::Error)
    end
  end
end
