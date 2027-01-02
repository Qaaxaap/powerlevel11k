# p11k task runner. `just` with no recipe lists these; `just full-check` is the full local gate.
# Nothing here is CI-only: the workflows call these recipes and add nothing beyond checking out
# the repository and uploading the artifacts they produce.
set shell := ["bash", "-eu", "-o", "pipefail", "-c"]

# List the recipes.
default:
    @just --list

# --- Formatting, static checks and dependency audit ------------------------------------------

# Format the workspace.
fmt:
    cargo fmt --all

# Verify the formatting without writing.
fmt-check:
    cargo fmt --all -- --check

# Verify the Nix files are formatted (the flake formatter is nixfmt).
nix-fmt-check:
    nixfmt --check flake.nix

# Check spelling.
spell:
    typos

# Check the workflow files and scripts: actionlint, zizmor and classifier regression cases.
workflows:
    actionlint .github/workflows/*.yml
    zizmor --min-severity medium .github/workflows
    sh tools/ci/classify-changes-test.sh

# Static checks: formatting, Nix formatting, spelling, workflows, schema freshness and clippy.
lint: fmt-check nix-fmt-check spell workflows schema-check
    cargo xtask lint

# Check the Conventional Commit subjects in a range. Defaults to the last commit.
commit-msg range="HEAD~1..HEAD":
    cargo xtask commit-msg --range {{ range }}

# Check dependency licences, bans and advisories.
deny:
    cargo deny check

# Write the generated configuration schema.
schema:
    cargo xtask schema

# Check that the committed configuration schema is current.
schema-check:
    cargo xtask schema --check

# --- Tests -----------------------------------------------------------------------------------

# Run the library unit tests with the test-only segments compiled in.
test-lib:
    cargo test --workspace --lib --locked --features p11k-engine/test-segments

# Run the full workspace test suite with the test-only segments compiled in.
test-workspace:
    cargo test --workspace --locked --features p11k-engine/test-segments

# Run the library unit tests that compile without the test-only segments.
test-no-segments:
    cargo test -p p11k-engine --lib --locked

# Run only the ignored root-required tests with temporary privilege elevation.
test-root:
    cargo xtask test-root

# Run all tests: library/e2e suites, the release-config tests and the root-required tests.
test: test-workspace test-no-segments test-root

# Check the workspace with the MSRV Cargo.toml declares.
#
# This recipe needs rustup and therefore runs outside the devShell, whose toolchain is a plain
# build. `just msrv` in a devShell fails with "no such command: +1.95".
msrv:
    cargo xtask msrv

# --- Local gates -----------------------------------------------------------------------------

# Fast local gate: static checks plus library unit tests, without the e2e suite.
fast-check: lint test-lib

# Full local gate: static checks, all tests and the dependency audit.
full-check: lint test deny

# --- CI entry points -------------------------------------------------------------------------

# CI lint job: static checks, commit messages and dependency audit.
ci-lint range="HEAD~1..HEAD":
    just lint
    just commit-msg {{ range }}
    just deny

# CI test job: all tests.
ci-test: test

# CI MSRV job; run outside the devShell through nix shell, like `msrv`.
ci-msrv: msrv

# CI/nightly Nix package build and binary check.
ci-nix: nix-package

# CI render job.
ci-render: render-check

# --- Packaging, Nix and releases -------------------------------------------------------------

# Build the binaries.
build:
    cargo build --release --locked

# Build one target's release artifacts into target/dist/<triple>. The target is a triple such as
# x86_64-unknown-linux-gnu or aarch64-apple-darwin; see `target.rs` for the accepted set.
dist target:
    cargo xtask dist --target {{ target }}

# Merge the checksums and dependency lists of every built target into target/dist.
assemble:
    cargo xtask assemble

# Check a release tag against Cargo.toml and CHANGELOG.md before pushing it.
release-check tag:
    cargo xtask release-check {{ tag }}

# Check that HEAD is the commit the release tag points at.
release-commit tag:
    TAG={{ quote(tag) }} sh -c 'test "$(git rev-parse HEAD)" = "$(git rev-parse "$TAG^{commit}")"'

# Build the Nix package and check that it holds the binary.
nix-package:
    #!/usr/bin/env bash
    set -euo pipefail
    out=$(nix build --no-link --print-out-paths)
    test -x "$out/bin/p11k"
    "$out/bin/p11k" --version

# Build through Nix, the way a release does.
nix-build:
    nix build

# Build the checks derivation (the test suite inside the nix sandbox).
nix-check:
    nix flake check

# --- Rendering, benchmarks and maintenance ---------------------------------------------------

# Run the wall-clock benchmark. Quote its numbers with the machine they came from; the machine's
# load shows up in them.
bench:
    cargo bench -p p11k-gitstatus --bench query_criterion

# Run the instruction-count benchmark. Callgrind counts do not move with the machine, so this is
# what judges a change. The devShell provides valgrind and the iai-callgrind runner. Linux only.
bench-iai:
    cargo bench -p p11k-gitstatus --bench query_iai

# Regenerate CHANGELOG.md from the Conventional Commit history. Pass a tag to write that
# version's section instead of Unreleased: `just changelog v1.0.0`.
changelog tag="":
    git-cliff --output CHANGELOG.md {{ if tag != "" { "--tag " + tag } else { "" } }}

# Re-record the demo captures. agg, ImageMagick and fontconfig are pulled on demand: they are
# heavy, and CI never runs this recipe. Set FONT_FILE to a font file when fc-match does not
# find the default Maple Mono family.
demo:
    nix shell nixpkgs#agg nixpkgs#imagemagick nixpkgs#fontconfig --command tools/demo/capture.sh

# Capture the reference prompt in a real terminal and compare the pixels with the committed
# reference frame. The build uses the default devShell so cargo caches apply; the capture and the
# comparison run in the visual devShell with --ignore-environment, so nothing comes from the
# caller. Linux only. See tools/visual/README.md.
render-check *args:
    cargo build -p p11k-engine --bin p11k --locked
    nix develop .#visual --ignore-environment --command bash tools/visual/check.sh {{ args }}

# Capture new frames after a deliberate rendering change. The captures go to
# tools/visual/expected-pending. They are not references until a person reviews and accepts
# them. Pass -j/--jobs N to change the bats parallelism.
render-update *args:
    cargo build -p p11k-engine --bin p11k --locked
    nix develop .#visual --ignore-environment --command bash tools/visual/check.sh --update {{ args }}

# Copy the reviewed pending frames into tools/visual/expected. Run this only after a person
# checks each image against the intended layout. The frames then become the reference that CI
# compares against.
render-accept:
    bash tools/visual/accept.sh
