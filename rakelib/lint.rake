# frozen_string_literal: true

# The vendored Lexbor, built alone. The extension does not need it - the
# arena DOM and the ported parsers are all Rust - so `rake compile` does not
# build it; what does is everything that compares against Lexbor (the
# reference crate, `reference/`, and the differential fuzz targets), and
# those depend on this. Rebuilds only when the
# install is missing (script/build_lexbor.rb).
desc "Build the vendored Lexbor (the reference the ports are tested against)"
task :lexbor do
  sh FileUtils::RUBY, File.expand_path("script/build_lexbor.rb", ROOT)
end

# The lint gate, with CI's OWN arguments (ci.yml's Clippy, Rust formatting and
# Fuzz crate checks steps, and the lints' fmt in its dylint job). It exists because a narrower spelling
# looks like it passes and is not: a command run in the workspace root reaches
# the root crate alone, so five `clippy.toml` violations in a crate it did not
# reach went unseen locally and turned CI red. So every crate is named here,
# with every configuration it has, rather than left to be remembered.
desc "Clippy and rustfmt exactly as CI runs them (every crate, warnings are errors)"
task lint: :lexbor do
  Dir.chdir("ext/makiri/rust") do
    # The extension, the engine, falloc and the copy of nupur, each with every feature.
    sh "cargo", "clippy", "--workspace", "--all-features", "--tests", "--", "-D", "warnings"
    # The bare engine - no HTML DOM - where code only the DOM
    # uses is dead; and as the extension builds it, where test helpers only
    # the Lexbor reference calls are (`--all-features` sees neither).
    sh "cargo", "clippy", "-p", "makiri_engine", "--no-default-features", "--tests", "--", "-D", "warnings"
    sh "cargo", "clippy", "-p", "makiri_engine", "--tests", "--", "-D", "warnings"
    sh "cargo", "fmt", "--all", "--", "--check"
  end
  # The Lexbor reference is a workspace of its own, which `--workspace` does
  # not reach.
  Dir.chdir("ext/makiri/rust/reference") do
    sh "cargo", "clippy", "--all-features", "--tests", "--", "-D", "warnings"
    sh "cargo", "fmt", "--", "--check"
  end
  # The lints are a workspace of their own (rake dylint builds them); their
  # formatting is checked here, with everything else's.
  Dir.chdir("ext/makiri/rust/lints") do
    sh "cargo", "fmt", "--all", "--", "--check"
  end
  # The fuzz crate is a workspace of its own, which the crate's `--all` does
  # not reach; CI's "Fuzz crate checks" runs these two.
  Dir.chdir("ext/makiri/rust/fuzz") do
    sh "cargo", "fmt", "--", "--check"
    sh "cargo", "clippy", "--all-targets", "--", "-D", "warnings"
  end
end

# `rake dylint` - the crate's own lints: two dylint libraries, loaded together
# on every run. `nupur_lints` holds the binding layer's guarantees -
# `ruby_value_on_heap`, for one: a Ruby value kept where the GC's stack scan
# does not see it (a heap container, a static or thread-local, a wrapped
# object's data outside a traced field), the rule every Ruby extension keeps
# by hand, checked by type - and names nothing of Makiri's: what it knows of
# Makiri is ext/makiri/rust/dylint.toml. It is not here: cargo-dylint fetches
# it from the Nupur repository at the commit `rakelib/nupur.rake` pins, as
# `[workspace.metadata.dylint]` in ext/makiri/rust/Cargo.toml says, and this
# task holds that commit to the pin. `makiri_lints` holds Makiri's own policy
# (its allocation rule, the lines between its glue and bridge), in
# ext/makiri/rust/lints. The lints are rustc plugins, so they build on the
# nightly lints/rust-toolchain.toml pins - which the Nupur commit's own
# must name too - with cargo-dylint and dylint-link installed. The second run
# is the self-test: `lint_probe.rs`, compiled only under
# `--cfg makiri_lint_probe`, ends each line a lint must report with `//~` and
# the lints' names, and the task fails unless exactly those (line, lint) pairs
# are reported - so a lint that has stopped seeing a case cannot pass by
# reporting nothing, nor behind another lint reporting the same line. The
# binding layer's own self-test (its probes, and its tables of named
# functions) is the Nupur repository's.
DYLINT_LIBS = %w[cargo dylint --all --].freeze
DYLINT = [*DYLINT_LIBS, "-p", "makiri_rs"].freeze
# The engine: what it may allocate (`infallible_allocation`), and its `Drop`s
# under its own no-unwind guard (`dylint.toml` declares it Ruby-free, with
# that guard).
DYLINT_ENGINE = [*DYLINT_LIBS, "-p", "makiri_engine"].freeze

desc "Run the crate's own lints (nupur_lints, makiri_lints; needs cargo-dylint and its nightly)"
task dylint: "nupur:check" do
  require "json"
  require "open3"
  # The Nupur lints are fetched at the commit the manifest names: it must be
  # the one the copy of Nupur was taken at.
  manifest = File.read("ext/makiri/rust/Cargo.toml")
  rev = manifest[/\{[^{}]*github\.com\/takahashim\/nupur[^{}]*\}/m].to_s[/\brev\s*=\s*"(\h{40})"/, 1]
  abort "dylint: ext/makiri/rust/Cargo.toml's dylint library is at #{rev.inspect}, the pin is #{NUPUR_COMMIT}" unless rev == NUPUR_COMMIT
  Dir.chdir("ext/makiri/rust") do
    # cargo keeps the crate's last check when only the lint library changed,
    # and dylint then answers from it - the old lints' verdict. A touch makes
    # every run check afresh.
    #
    # Each crate is touched just before its own run: a run checks the crates
    # it depends on without the lints (`--no-deps`), and cargo then counts
    # that check as fresh, so the engine's own run, after the extension's,
    # linted nothing.
    [["src/lib.rs", DYLINT], ["engine/src/lib.rs", DYLINT_ENGINE]].each do |root, cmd|
      FileUtils.touch(root)
      # An `expect` of a lint that no longer fires is an error: the entry it
      # rests on stopped matching.
      sh({ "RUSTFLAGS" => "-D unfulfilled_lint_expectations" }, *cmd)
    end
    # The self-test: the extension's probe. Each `//~` names the lints that
    # must report its line, and the reports must be exactly those pairs:
    # matched by line alone, a line that two lints report kept passing with
    # one of them dead.
    probe = "src/lint_probe.rs"
    FileUtils.touch("src/lib.rs")
    expected = File.readlines(probe).each_with_index.flat_map do |line, i|
      names = line[%r{//~((?: [a-z_]+)*)\s*\z}, 1] or next []
      abort "dylint self-test: #{probe}:#{i + 1}'s //~ names no lint" if names.strip.empty?
      names.split.map { |lint| [i + 1, lint] }
    end.sort
    out, = Open3.capture2e({ "RUSTFLAGS" => "--cfg makiri_lint_probe -D unfulfilled_lint_expectations" }, *DYLINT,
                           "--message-format=json")
    messages = out.lines.filter_map do |l|
      m = JSON.parse(l) if l.start_with?("{")
      m["message"] if m && m["reason"] == "compiler-message"
    end
    reported = messages.filter_map do |m|
      at = m["spans"].find { |sp| sp["is_primary"] }
      [at["line_start"], m.dig("code", "code")] if at && at["file_name"] == probe && m["code"]
    end.uniq.sort
    unless reported == expected
      messages.each { |m| puts m["rendered"] }
      abort "dylint self-test on #{probe}: missing #{(expected - reported).inspect}, " \
            "unexpected #{(reported - expected).inspect} ([line, lint])"
    end
    puts "dylint: self-test reported all #{expected.size} cases"
  end
end
