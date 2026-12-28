# frozen_string_literal: true
#
# A frozen node refuses every edit called on it and keeps what it holds, on
# both backends.
#
#   ruby -Ilib spec/invariants/check_frozen_nodes.rb [documents] [seed] [html|xml]
#
# ## The property
#
# Freezing a node is shallow, as freezing an Array is. An element keeps its
# children and its attributes, a Document or a fragment its children, an Attr
# its value, a Text, Comment, CDATA section or PI its data; what a child holds
# is the child's own. An edit need not name the frozen node to change it:
# `p.remove` takes `p` from its parent, and `el["href"] = v` changes the Attr.
# So no list here says which edit to refuse. Nodes are frozen and edited at
# random, and then the frozen ones are read:
#
#   F1 kept      after every edit, refused or not, a frozen node holds what it
#                held when it was frozen: the same nodes, in the same order
#   F2 whole     an edit refused with FrozenError changed nothing, in either
#                document, and moved no version (`title=` may move one: it sets
#                its new element before putting it in a <head> that is frozen)
#   F3 named     the error's receiver is frozen, and is a node that edit
#                touches - F1 alone would pass if every edit were refused
#   F4 asked     an edit called on a frozen node is refused, whatever it would
#                change: `title=` writes into <head>, which no Document holds
#
# The edits are every public method that changes a node (EDITS), checked against
# the methods the node classes have, so that a new one is not left out.

require_relative "support"

# The methods by the arguments they take, for `arguments` below.
EDITS = {
  nothing: %i[remove unlink],
  node: %i[add_child << before after add_previous_sibling add_next_sibling replace],
  text: %i[content=],
  name_and_value: %i[[]= set_attribute set_loose_dom_attribute],
  namespace_name_and_value: %i[set_attribute_ns],
  name: %i[delete remove_attribute],
  namespace_and_name: %i[remove_attribute_ns],
  classes: %i[add_class append_class remove_class],
  markup: %i[inner_html= outer_html=],
}.freeze
# Called on the Document, whichever node is picked.
DOCUMENT_EDITS = { text: %i[title= meta_encoding=], node: %i[root=] }.freeze
# Called on a set of nodes, one after another: a refusal part-way leaves the
# ones before it done, so F2 does not hold of them.
SET_EDITS = { nothing: %i[remove unlink], name: %i[remove_attr remove_attribute] }.freeze

ATTRS = %w[a b class].freeze
MUTATOR = /[a-z\]]=\z|\A<<\z|\A(add|append|set|remove|delete|replace|insert|prepend|swap|clear)|\A(before|after|unlink)\z/

def build(rng, xml)
  body = Array.new(2) { build_element(rng, 2, xml) }.join
  return "<!--c--><r xmlns:n='urn:n'>#{body}</r>" if xml

  "<!DOCTYPE html><!--c--><html><head></head><body>#{body}<template><b a='1'>t</b></template></body></html>"
end

def build_element(rng, depth, xml)
  tag = rng.pick(%w[div span i])
  attrs = ATTRS.select { rng.chance(1, 2) }.map { |a| %( #{a}="1") }.join
  attrs += ' n:a="1"' if xml && rng.chance(1, 3)
  kids = depth.zero? ? "" : Array.new(rng.next_int(4)) { build_element(rng, depth - 1, xml) }.join
  "<#{tag}#{attrs}>#{"text" if rng.chance(1, 2)}#{kids}#{"<!--c-->" if rng.chance(1, 4)}</#{tag}>"
end

# `node` and every node under it: attributes and a template's contents too.
def nodes(node, found = [])
  found << node
  found.concat(node.attribute_nodes.to_a) if node.element?
  contents = contents_of(node)
  nodes(contents, found) if contents
  node.children.each { |c| nodes(c, found) }
  found
end

def contents_of(node) = (node.content_fragment if node.element? && node.respond_to?(:content_fragment))

# What `node` holds. Nodes compare as the same node of the same document.
def held(node)
  case node
  when Makiri::Attr, Makiri::Text, Makiri::Comment, Makiri::ProcessingInstruction then node.content
  else [node.children.to_a, node.element? ? node.attribute_nodes.map { |a| [a, a.value] } : []]
  end
end

def state(docs, method)
  docs.map do |d|
    versions = [d.tree_version, d.attribute_version] unless DOCUMENT_EDITS[:text].include?(method)
    [d.is_a?(Makiri::XML::Document) ? d.to_xml : d.to_html, versions]
  end
end

def new_node(rng, doc)
  case rng.next_int(3)
  when 0 then doc.create_element("u")
  when 1 then doc.create_text_node("new")
  else doc.fragment("<u>1</u><s>2</s>")
  end
end

def arguments(kind, rng, doc, pool)
  namespace = rng.pick([nil, "urn:n"])
  case kind
  when :nothing then []
  when :node then [rng.chance(1, 3) ? new_node(rng, doc) : rng.pick(pool)]
  when :text, :classes then [rng.pick(%w[x y])]
  when :markup then [rng.pick(["<u>m</u>", ""])]
  when :name then [rng.pick(ATTRS)]
  when :name_and_value then [rng.pick(ATTRS), "v#{rng.next_int(9)}"]
  when :namespace_name_and_value then [namespace, namespace ? "n:a" : "a", "v#{rng.next_int(9)}"]
  when :namespace_and_name then [namespace, "a"]
  end
end

# The nodes an edit of `node` with `args` may change, for F3.
def touched(node, args)
  arg = args.first
  moved = arg.is_a?(Makiri::Node) ? [arg, arg.parent, *(arg.children if arg.fragment?)] : []
  [node, node.parent, contents_of(node), *(node.attribute_nodes if node.element?), *moved].compact
end

class Violation < StandardError; end

# An edit picked at random: what it is called on, the method, its arguments.
def pick_edit(rng, doc, pool)
  node = rng.pick(pool)
  table, target = case rng.next_int(12)
                  when 0 then [DOCUMENT_EDITS, doc]
                  when 1 then [SET_EDITS, node.children]
                  else [EDITS, node]
                  end
  kind, methods = rng.pick(table.to_a)
  # A backend has only some of them (`title=`, `inner_html=`, `root=`).
  method = rng.pick(methods.select { |m| target.respond_to?(m) })
  [target, method, arguments(kind, rng, doc, pool)] if method
end

def apply(target, method, args, docs, frozen)
  touches = case target
            when Makiri::NodeSet then target.flat_map { |n| touched(n, args) }
            when Makiri::Document then docs.flat_map { |d| nodes(d) } + touched(target, args)
            else touched(target, args)
            end
  before = state(docs, method)
  target.public_send(method, *args)
  raise Violation, "F4 a frozen #{target.class} took ##{method}" if target.frozen?

  :applied
rescue FrozenError => e
  raise Violation, "F2 a refused edit changed a document" if !target.is_a?(Makiri::NodeSet) && state(docs, method) != before
  raise Violation, "F3 refused for an unfrozen #{e.receiver.class}" unless e.receiver.frozen?
  raise Violation, "F3 refused for a node it does not touch" unless touches.any? { |n| n.equal?(e.receiver) }

  :refused
rescue Makiri::Error, ArgumentError, TypeError, NotImplementedError
  :invalid
ensure
  frozen.each do |node, before_edit|
    raise Violation, "F1 a frozen #{node.class} changed" unless held(node) == before_edit
  end
end

count   = (ARGV[0] || 500).to_i
seed    = (ARGV[1] || 20_260_911).to_i
backend = (ARGV[2] || "html").downcase
abort "backend must be html or xml" unless %w[html xml].include?(backend)
xml = backend == "xml"
make = xml ? ->(rng) { Makiri::XML(build(rng, true)) } : ->(rng) { Makiri::HTML(build(rng, false)) }

sample = nodes(make.call(Rng.new(seed))) + [make.call(Rng.new(seed)).css("*")]
known = [EDITS, DOCUMENT_EDITS, SET_EDITS].flat_map { |t| t.values.flatten }
left_out = sample.flat_map { |n| n.public_methods - Object.instance_methods }.uniq.grep(MUTATOR) - known
abort "a mutator this check does not call: #{left_out.join(" ")}" if left_out.any?

tally = Hash.new(0)
failures = []

count.times do |i|
  rng = Rng.new(seed + i * 7919)
  docs = [make.call(rng), make.call(rng)]
  pool = docs.flat_map { |d| nodes(d) }
  frozen = []
  log = []
  20.times do
    if rng.chance(1, 3)
      node = rng.pick(pool)
      frozen << [node.freeze, held(node)] unless node.frozen?
      log << "freeze #{node.class}"
    end
    target, method, args = pick_edit(rng, docs.first, pool)
    next unless method

    log << "#{target.class}##{method}(#{args.map { |a| a.is_a?(Makiri::Node) ? a.class : a.inspect }.join(", ")})"
    tally[apply(target, method, args, docs, frozen)] += 1
    pool.concat(args.grep(Makiri::Node).flat_map { |a| nodes(a) }).uniq!
  end
rescue Violation => e
  tally[:broken] += 1
  failures << [i, log, e.message] if failures.length < 5
end

puts "=" * 72
puts "#{backend.upcase} mutation - frozen nodes (#{count} documents)"
puts "  edits applied      : #{tally[:applied]}"
puts "  refused as frozen  : #{tally[:refused]}"
puts "  refused otherwise  : #{tally[:invalid]}"
puts "  documents broken   : #{tally[:broken]}"

failures.each do |(i, log, msg)|
  puts "-" * 72
  puts "##{i}"
  log.last(12).each { |l| puts "  edit  : #{l}" }
  puts "  broke : #{msg}"
end

exit(tally[:broken].positive? || tally[:refused].zero? || tally[:applied].zero? ? 1 : 0)
