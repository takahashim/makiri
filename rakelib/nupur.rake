# frozen_string_literal: true

# Take a copy of Nupur into an extension's tree, and keep it honest.
#
# This file is the one canonical copy of the task. An extension copies it to
# rakelib/nupur.rake, changes the settings below and nothing else, and has a
# Rakefile that defines ROOT (the checkout's root).
#
# - nupur:vendor    rebuild vendor/nupur from the pinned tag
# - nupur:check     the copy matches vendor/nupur.sha256 (needs no Nupur checkout)
# - nupur:upstream  the copy matches the pinned commit in a Nupur checkout
# - nupur:lint      run nupur_lints, fetched at the pinned commit, over the extension
# - nupur:try       put an untagged commit's copy in place, to try it (REV=)
# - nupur:try:lint  run the checkout's nupur_lints over the extension, at that commit
#
# Never edit the copy: change Nupur, tag it, and move the pin. The Nupur
# checkout is NUPUR in the environment, else ../nupur. A copy put in place by
# nupur:try is not the pin's, so nupur:check refuses it until nupur:vendor
# puts the pin's back: it cannot be committed by mistake.
require "digest"
require "fileutils"
require "open3"
require "shellwords"

# ---- the extension's settings ----
NUPUR_TAG = "v0.20.0"
NUPUR_COMMIT = "1f5cda3b9bf5f7092d474363ec0d31f3abdf0fd7"
# The extension's crate (cargo's -p) and a source file of it to touch, so a
# lint run checks it afresh.
NUPUR_LINT_PACKAGE = "makiri_rs"
NUPUR_LINT_TOUCH = "ext/makiri/rust/src/lib.rs"
# The manifest holding [workspace.metadata.dylint], relative to ROOT.
NUPUR_LINT_MANIFEST = "ext/makiri/rust/Cargo.toml"
# ---- end of settings ----

NUPUR_REPOSITORY = "https://github.com/takahashim/nupur"
# What is copied: the crate's directory, whole, and the license.
NUPUR_CRATE = "nupur"
NUPUR_LICENSES = %w[LICENSE].freeze
# Makiri's one change to this file: the copy sits inside the cargo workspace
# (ext/makiri/rust), whose members must be below its root.
NUPUR_DIR = File.join(ROOT, "ext/makiri/rust/vendor/nupur")
NUPUR_MANIFEST = File.join(ROOT, "ext/makiri/rust/vendor/nupur.sha256")

def nupur_dir
  # Absolute: nupur:try:lint hands it to cargo dylint, which runs in the
  # manifest's directory, not where rake does.
  dir = File.expand_path(ENV.fetch("NUPUR", File.expand_path("../nupur", ROOT)))
  abort "nupur: no Nupur checkout at #{dir} (set NUPUR)" unless File.directory?(File.join(dir, ".git"))
  dir
end

def nupur_git(*args)
  out, status = Open3.capture2("git", "-C", nupur_dir, *args)
  out.force_encoding(Encoding::UTF_8)
  abort "nupur: git #{args.join(' ')} failed" unless status.success?
  out
end

# [path in the copy, path in Nupur] for everything the copy holds.
def nupur_upstream_files(commit = NUPUR_COMMIT)
  listed = nupur_git("ls-tree", "-r", "--name-only", commit, NUPUR_CRATE).lines.map(&:chomp)
  files = listed.map { |path| [path.delete_prefix("#{NUPUR_CRATE}/"), path] }
  files + NUPUR_LICENSES.map { |name| [name, name] }
end

def nupur_local_files
  Dir.glob("**/*", File::FNM_DOTMATCH, base: NUPUR_DIR).select { |f| File.file?(File.join(NUPUR_DIR, f)) }.sort
end

def nupur_manifest
  lines = File.readlines(NUPUR_MANIFEST, chomp: true, encoding: Encoding::UTF_8).reject { |l| l.empty? || l.start_with?("#") }
  lines.to_h { |l| l.split("  ", 2).reverse }
end

# Write the copy of Nupur at `commit`, recorded under `label` (a tag, or
# what nupur:try names a commit by), and its manifest; the count of files.
def nupur_write_copy(commit, label)
  FileUtils.rm_rf(NUPUR_DIR)
  entries = nupur_upstream_files(commit).sort.map do |local, upstream|
    content = nupur_git("show", "#{commit}:#{upstream}")
    path = File.join(NUPUR_DIR, local)
    FileUtils.mkdir_p(File.dirname(path))
    File.binwrite(path, content)
    "#{Digest::SHA256.hexdigest(content)}  #{local}"
  end
  header = ["# The contents of the copy of Nupur. Written by rake nupur:vendor; do not edit.",
            "# #{NUPUR_REPOSITORY} #{label} #{commit}"]
  File.write(NUPUR_MANIFEST, "#{(header + entries).join("\n")}\n")
  entries.length
end

# The commit the copy's manifest records.
def nupur_recorded_commit
  File.read(NUPUR_MANIFEST, encoding: Encoding::UTF_8)[/^# #{Regexp.escape(NUPUR_REPOSITORY)} \S+ (\h{40})$/, 1]
end

# Abort unless the copy's files are those its manifest records, unedited;
# the count of files.
def nupur_verify_copy
  manifest = nupur_manifest
  local = nupur_local_files
  extra = local - manifest.keys
  missing = manifest.keys - local
  abort "nupur: the copy has extra files: #{extra.join(', ')}" unless extra.empty?
  abort "nupur: the copy lacks files: #{missing.join(', ')}" unless missing.empty?
  changed = local.reject { |f| Digest::SHA256.file(File.join(NUPUR_DIR, f)).hexdigest == manifest[f] }
  abort "nupur: the copy was edited: #{changed.join(', ')}. Change Nupur, tag it, and move the pin" unless changed.empty?
  local.length
end

# Run cargo dylint as `cmd` in the workspace of NUPUR_LINT_MANIFEST, which
# need not be at ROOT, the extension's crate checked afresh; abort unless it
# checked the crate and found nothing.
def nupur_run_dylint(cmd)
  # cargo reuses its last check when only the lint library changed; a touch
  # makes every run check afresh.
  FileUtils.touch(File.join(ROOT, NUPUR_LINT_TOUCH))
  puts cmd.shelljoin
  dir = File.dirname(File.join(ROOT, NUPUR_LINT_MANIFEST))
  out, status = Open3.capture2e({ "RUSTFLAGS" => "-D unfulfilled_lint_expectations" }, *cmd, chdir: dir)
  puts out
  abort "nupur: cargo dylint failed" unless status.success?
  # dylint exits 0 when it found no library (a metadata table in the wrong
  # manifest) or no package: only a crate it checked counts. A crate with a
  # build script is "Compiling" on a first run, its script built, and
  # "Checking" after. Read without colour: under CARGO_TERM_COLOR=always an
  # escape code splits the word from the crate's name.
  plain = out.gsub(/\e\[[0-9;]*m/, "")
  abort "nupur: dylint found no nupur_lints to run" if plain.include?("No libraries were found")
  checked = /(?:Checking|Compiling) #{Regexp.escape(NUPUR_LINT_PACKAGE)} v/
  abort "nupur: dylint did not check #{NUPUR_LINT_PACKAGE}" unless plain.match?(checked)
end

namespace :nupur do
  desc "Rebuild the copy of Nupur from #{NUPUR_TAG}"
  task :vendor do
    resolved = nupur_git("rev-parse", "#{NUPUR_TAG}^{commit}").strip
    abort "nupur: #{NUPUR_TAG} is #{resolved}, the pin is #{NUPUR_COMMIT}" unless resolved == NUPUR_COMMIT
    count = nupur_write_copy(NUPUR_COMMIT, NUPUR_TAG)
    puts "nupur: copied #{count} files from #{NUPUR_TAG}"
  end

  # A release candidate is tried in the extension before it is tagged: the
  # copy is put in place from any commit of the checkout (REV, a commit or a
  # branch), the extension built and its checks run, and the pin's copy put
  # back with nupur:vendor. The pin and the extension's Cargo.toml are left
  # alone.
  desc "Put the copy of Nupur at REV (an untagged commit) in place, to try it"
  task :try do
    rev = ENV.fetch("REV") { abort "nupur: name the commit to try (REV=<commit>)" }
    commit = nupur_git("rev-parse", "#{rev}^{commit}").strip
    count = nupur_write_copy(commit, "try")
    puts "nupur: copied #{count} files from #{rev} (#{commit[0, 12]}), to try; rake nupur:vendor puts #{NUPUR_TAG} back"
  end

  namespace :try do
    # The lints of the commit tried, built from the checkout, which must have
    # it checked out: nupur:lint fetches the pin's, which would not see what
    # the commit changed.
    desc "Run the checkout's nupur_lints over the extension, at the commit nupur:try copied"
    task :lint do
      recorded = nupur_recorded_commit
      head = nupur_git("rev-parse", "HEAD").strip
      abort "nupur: the checkout is at #{head[0, 12]}, the copy is of #{recorded.to_s[0, 12]}: check it out" unless head == recorded
      dirty = nupur_git("status", "--porcelain", "--", "lints").strip
      abort "nupur: the checkout's lints/ has changes of its own" unless dirty.empty?
      nupur_verify_copy
      nupur_run_dylint(["cargo", "dylint", "--path", File.join(nupur_dir, "lints"), "--pattern", "nupur_lints",
                        "--", "-p", NUPUR_LINT_PACKAGE, "--all-features"])
      puts "nupur: the extension passed nupur_lints at #{recorded[0, 12]}"
    end
  end

  desc "Check the copy against the recorded contents"
  task :check do
    recorded = nupur_recorded_commit
    abort "nupur: the manifest records #{recorded.inspect}, the pin is #{NUPUR_COMMIT}" unless recorded == NUPUR_COMMIT
    count = nupur_verify_copy
    puts "nupur: the copy's #{count} files match the record (#{NUPUR_TAG})"
  end

  desc "Check the copy against the pinned commit of a Nupur checkout"
  task upstream: :check do
    manifest = nupur_manifest
    upstream = nupur_upstream_files.to_h
    abort "nupur: the files copied differ from the pinned commit's" unless upstream.keys.sort == manifest.keys.sort
    changed = upstream.reject { |local, path| Digest::SHA256.hexdigest(nupur_git("show", "#{NUPUR_COMMIT}:#{path}")) == manifest[local] }
    abort "nupur: the record differs from the pinned commit: #{changed.keys.join(', ')}" unless changed.empty?
    puts "nupur: the copy matches Nupur #{NUPUR_COMMIT[0, 8]}"
  end

  # Rules no type can state (no Ruby runs with the GVL released, no Ruby value
  # kept on the heap, ...) are checked by nupur_lints, which is not copied:
  # cargo-dylint fetches it from this repository at the commit the extension's
  # Cargo.toml names (see tools/dylint/README.md), and this task holds that
  # commit to the pin. The lints are rustc plugins, so this needs cargo-dylint,
  # dylint-link and the nightly lints/rust-toolchain.toml pins.
  desc "Run nupur_lints over the extension"
  task lint: :check do
    manifest = File.read(File.join(ROOT, NUPUR_LINT_MANIFEST), encoding: Encoding::UTF_8)
    entry = manifest[/\{[^{}]*#{Regexp.escape(NUPUR_REPOSITORY)}[^{}]*\}/m] or
      abort "nupur: #{NUPUR_LINT_MANIFEST} has no [workspace.metadata.dylint] library from #{NUPUR_REPOSITORY}"
    rev = entry[/\brev\s*=\s*"(\h{40})"/, 1]
    abort "nupur: the dylint library is at #{rev.inspect}, the pin is #{NUPUR_COMMIT}" unless rev == NUPUR_COMMIT
    nupur_run_dylint(["cargo", "dylint", "--all", "--", "-p", NUPUR_LINT_PACKAGE, "--all-features"])
    puts "nupur: the extension passed nupur_lints"
  end
end
