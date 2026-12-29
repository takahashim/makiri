# frozen_string_literal: true

# The differential against the C build, recorded so it survives the C's removal.
# See spec/differential/run.rb for why this is worth keeping as a fixture.
desc "Compare this build's answers against the recorded C-build baseline"
task diff: :compile do
  sh FileUtils::RUBY, "spec/differential/run.rb"
end

# There is no `diff:record` any more, and there cannot be one. Re-recording
# meant building the C and asking it - and the C is gone, so the baselines under
# spec/differential/baseline/ are now a historical fixture rather than something
# regenerable. That is exactly why they were recorded: `rake diff` still answers
# "does this build agree with what the C answered", which is the one question
# the port had to keep answering after its second implementation disappeared.
#
# A baseline that no longer matches is therefore a finding to investigate, never
# something to refresh. If a difference is genuinely intended (a deliberate
# behaviour change), edit the baseline in the same commit that changes the
# behaviour, so the diff is reviewable as a behaviour change rather than as a
# regenerated blob.

# The API surface manifest. Unlike the differential above, this one IS
# regenerable - it describes the current build, not a vanished one - so the
# discipline is different: re-record it in the same commit as the API change, so
# the diff reviews as an API change rather than as a regenerated blob.
# `spec/api_surface_spec.rb` is what compares it, so `rake spec` covers it.
namespace :api do
  desc "Re-record the API surface manifest (spec/api_surface.txt)"
  task record: :compile do
    sh FileUtils::RUBY, "-Ilib", "script/api_manifest.rb", "--record"
  end

  desc "Print the API surface manifest of this build"
  task show: :compile do
    sh FileUtils::RUBY, "-Ilib", "script/api_manifest.rb"
  end
end

# `rake clean` (from rake-compiler) removes the ext build dir under tmp/,
# including the generated Makefile. The next `rake compile` re-runs extconf, so
# a changed configure step (a new env flag, a different Ruby) is picked up. The
# Rust crate's sources do not need this - cargo finds a module from its `mod`
# declaration - but the crate is handed to cargo by that Makefile, so a stale
# one is still worth clearing.
#
# It also removes every cargo workspace's target dir, so no per-directory
# `cargo clean` is needed any more: the extension workspace at
# `ext/makiri/rust/` (whose members - the extension, the engine, falloc and
# the copy of nupur - share its one target dir, which also holds
# `rake no_unwind`'s `target/no_unwind`), and the three workspaces of their
# own that it excludes: `reference/` (the Lexbor reference), `fuzz/`
# (cargo-fuzz) and `lints/` (makiri_lints, on its pinned nightly).
# These are removed as plain `rm_rf`s (the CLEAN list, like rake-compiler's
# own entries) rather than by invoking `cargo clean` in each workspace: no
# workspace here redirects its target dir (no `CARGO_TARGET_DIR`, no
# `target-dir` config), and `rm_rf` needs no cargo - so it works, and stays
# fast, even when a workspace's toolchain is unavailable.
#
# The vendored Lexbor build is deliberately NOT wiped by `rake clean` (it is
# slow to rebuild and rarely changes, and `rake clean compile` - the fast
# path the sanitize/debug/oom tasks use to restore a normal build - would
# pay for a full Lexbor rebuild every time); it is in CLOBBER instead, so
# `rake clobber` is the one-shot return to a pristine tree (it also takes
# the built extension, `pkg/` and the whole of `tmp/`, via rake-compiler and
# bundler). `rake clean:lexbor` remains the targeted wipe. The fuzz crate's
# accumulated corpus and crash artifacts are in neither list: they are
# gathered inputs and findings, not build output - `cargo clean` would not
# touch them either.
#
#   rake clean compile     # regenerate ext Makefile + recompile (fast)
#   rake clean:lexbor      # force a full Lexbor rebuild next `rake lexbor`
#   rake clobber           # pristine tree: clean + Lexbor build + pkg/ + tmp/
require "rake/clean"

CLEAN.include(
  # Every cargo workspace's target dir (see above).
  "ext/makiri/rust/target",
  "ext/makiri/rust/reference/target",
  "ext/makiri/rust/fuzz/target",
  "ext/makiri/rust/lints/target",
  # extconf run in place (a source install stages its copy under tmp/ and
  # rake-compiler's CLEAN entries take that one; this is the in-tree one).
  "ext/makiri/rust/Makefile",
  "ext/makiri/rust/mkmf.log",
  "ext/makiri/rust/makiri-exported.sym",
)
CLOBBER.include("vendor/lexbor/build", "vendor/lexbor/dist")

namespace :clean do
  desc "Remove the vendored Lexbor build/install output (forces a full rebuild)"
  task :lexbor do
    require "fileutils"
    FileUtils.rm_rf("vendor/lexbor/build")
    FileUtils.rm_rf("vendor/lexbor/dist")
  end
end
