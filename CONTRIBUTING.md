# Contributing to powerlevel11k

[中文](CONTRIBUTING.zh.md)

Thanks for your interest.

The project is in early development. These rules are deliberately small and will grow with the codebase.

## Development environment

Everything the build and the tests need is pinned in `flake.nix`. The demo recorder needs extra tools, listed under [Demo images](#demo-images). Enter the devShell and use the recipes in `justfile`. `just` on its own lists all of them.

```bash
nix develop
just fast-check    # lint + library unit tests
just full-check    # lint + all tests + deny
just build         # the binary: p11k
```

CI runs the same recipes through its entry points: `just ci-lint` once on x86_64, `just ci-test` on x86_64 and aarch64 Linux and on Intel and Apple Silicon macOS, `just ci-msrv`, and `just ci-render` on Linux. Nightly and release runs execute `just ci-nix` on all four supported Nix platforms; nightly also runs `just nix-check` on both Linux architectures. A workflow step that does not call `just` is a defect, apart from checking out the repository, classifying the change list and publishing a release. The recipes in detail:

- `just lint`: formatting, nix formatting, clippy, typos, actionlint, zizmor and schema freshness
- `just test`: workspace tests, release-config tests without `test-segments`, and the root-required tests
- `just test-lib`: library unit tests only, used by `just fast-check`
- `just deny`: dependency licences, bans and advisories
- `just spell`: typos alone
- `just changelog`: regenerate `CHANGELOG.md` from the commit history
- `just demo`: re-record `docs/images/`
- `just dist <triple>`: the release artifacts; see [Releases](#releases)
- `just msrv`: the check with the MSRV from `Cargo.toml`. It needs rustup, so run it outside the devShell
- `just nix-package`: build the Nix package and check the binary inside it
- `just nix-check`: run the test suite inside the Nix sandbox

The devShell exports `LOCALE_ARCHIVE` on Linux so the proxy tests can run under `C.UTF-8`. On macOS the devShell and the Nix check use the pinned `nixpkgs-26.05-darwin` input because nixpkgs-unstable no longer supports Intel macOS; Linux stays on unstable. That branch is the last release supporting `x86_64-darwin`, so Intel macOS support will need a replacement when it goes away. Both platforms use the same pinned `ble.sh` revision (`nix/blesh.nix`): the Darwin branches ship an older release whose transient-prompt behaviour differs from the OSC tests.

`p11k-gitstatus` is the in-process git status crate used by the VCS segment. It has no daemon, protocol or command-line interface; it builds on Linux and macOS and is tested with the rest of the workspace.

CI installs Nix 2.35 on macOS because Nix 2.36 has no x86_64-darwin installer. Its `nix develop` resolves `nixpkgs#bashInteractive` from the flake's `nixpkgs` input before starting the shell; that input is unstable, which has no x86_64-darwin, so on Intel macOS it falls back to macOS bash 3.2 and fails to parse the nixpkgs stdenv setup script. The macOS CI steps therefore put the Nix bash 5 from the installer closure first on `PATH` before running `nix develop`. PR CI no longer builds the Nix package; nightly runs `just ci-nix` on all four supported platforms and `just nix-check` on both Linux architectures, and release requires the four-platform `just ci-nix` package matrix before publishing.

To run the engine straight from a build:

```bash
P11K_USER_RC=/path/to/your/rc target/debug/p11k --shell <bash/fish/pwsh/zsh>
target/debug/p11k --shell zsh --config path/to/theme.kdl
```

## Benchmarks

Two harnesses measure `p11k-gitstatus::VcsCache::query`, the call a prompt makes on every precmd:


```bash
just bench       # wall-clock milliseconds, criterion
just bench-iai   # instruction counts, Callgrind
```

`just bench` prints milliseconds. Quote the machine with any number you take from it: load, frequency and cache pressure all show up in wall-clock time.

`just bench-iai` prints instruction counts. The counts repeat between runs of the same binary. The two 50-file cases repeat exactly, and the 5000-file case stays within 0.03%, because `readdir` order depends on the file system. Judge a change by these counts, and treat differences below 0.1% as noise.

Both harnesses build their fixture in the temporary directory, so they need no environment variable. They also need no repository outside this one. CI compiles them through `cargo clippy --all-targets` but does not run them: benchmark timing belongs on a quiet machine.

The devShell provides Valgrind and `iai-callgrind-runner`. Outside Nix, install them yourself:

```bash
cargo install iai-callgrind-runner --version 0.16.2   # must match iai-callgrind in Cargo.toml
# plus your distribution's valgrind package
```

## Commit conventions

- [Conventional Commits](https://www.conventionalcommits.org/en/v1.0.0/) (`feat:`, `fix:`, `chore:`, `docs:`, `refactor:`, `test:`, `perf:`, `build:`, `deps:`, ...). A `!` marks breaking changes. `deps:` covers dependency additions, removals and version bumps.
- Commit messages in English.
- One commit carries one logical change. Unrelated work must not be bundled. A commit that mixes a refactor with a feature will be asked to be split.
- The subject is at most 72 characters and completes the sentence "if applied, this commit will ...". The body states *why* and does not restate the diff.
- Install the check once with `git config core.hooksPath .githooks`. The hook runs `cargo xtask commit-msg`, the same code the `lint` job runs.

## Code style

- Run `just fmt` before every commit. `just fast-check` verifies the formatting along with the lint and the library tests; `just full-check` adds the full test suite and dependency audit.
- `unsafe` is not permitted unless a comment justifies it and a test or benchmark backs it up. The git status core may need it for direct `fstatat`/`MetadataExt` access. That is a sanctioned exception, not a precedent for the rest of the crate.
- Public API requires doc comments. The git status core keeps its `unsafe` syscall wrappers in one module and documents each safety argument there.

## Config language

The theme config language has its own spec, maintained in step with the engine: [docs/design/config.md](docs/design/config.md). Changing config parsing or rendering must follow it.

## Demo images

`docs/images/` is generated. `tools/demo/capture.sh` builds a small git repository with a staged, an unstaged, an untracked and a stashed change. It then runs the engine in a pty of a fixed size and keeps what the terminal would have shown.

The still images come from tmux pane dumps, because fish asks the terminal questions at startup that a bare pty does not answer.

The keystrokes are in `tools/demo/scenes/demo.json`, the theme in `tools/demo/demo.kdl`, and `tools/demo/presets/` holds the files behind the presets image.

Re-recording needs a built `p11k` (`cargo build --release -p p11k-engine`) and the devShell for zsh, bash, fish, python3 and tmux. `just demo` pulls agg, ImageMagick and fontconfig through `nix shell`. The images use the Maple Mono Nerd Font. Set `FONT_FILE` to another font file when `fc-match` does not find it.

After re-recording, check four things. The font is the intended one. No glyph is missing. The zsh, bash and fish panes all look right. The layout holds at more than one width.

## Translations

English is the working language of this repository: code, comments, commit messages and documentation are written in English. The maintainer keeps the Chinese version in sync. Terminology follows [docs/reference/glossary.md](docs/reference/glossary.md).

The author is not a native English speaker, so the English text may contain translation errors. When the English text disagrees with the code's behaviour, the code wins. Point out the mismatch in a pull request or issue.

User-facing text uses Fluent: message ids in the code, messages in `crates/p11k-engine/locales/`. When adding, removing or rewording user-facing text:

1. Add or update the message in `locales/en.ftl`. The id is stable and the value is the English text. Write it like a message id: lowercase start, no closing period, details after a colon.
2. Add the same id to `locales/zh-CN.ftl` with the Chinese text.
3. Use the id at the call site: `t("wizard-yes")`. A message with variables takes them from the call site: `t_args("cli-unknown-shell", &[("shell", name)])`; the `.ftl` value places `{ $shell }`.
4. `cargo test -p p11k-engine` fails when the two catalogues disagree, when a source references an id that `en.ftl` does not define, or when a message is not referenced anywhere.
5. Adding a language: create `locales/<lang>.ftl` with the same ids. The language comes from `P11K_LANG`, `LANGUAGE`, `LC_ALL`, `LC_MESSAGES` or `LANG` (see the README for the order), and the build script rebuilds the crate when `locales/` changes, so adding the file needs no code change. English is the fallback. `P11K_LOCALEDIR` can point at a directory of `.ftl` files to test a catalogue without rebuilding.

The catalogues are embedded in the binary: a release needs no data files and no external translation tools.

The `p11k-xtask` developer binary has its own catalogues in `crates/p11k-xtask/locales/` (`en.ftl`
and `zh-CN.ftl`). Keep those two files in sync when adding, removing or rewording an xtask message.
xtask reuses the engine's language selection but loads its own message catalogue.

## AI policy

This repository accepts AI-assisted development, on the following terms. Ignoring them may result in restrictions on, or a ban from, contributing to this repository.

- Contributors must understand, and take responsibility for, every line they submit. Pointless or harmful submissions are not allowed.
- Understanding the code is not enough. Developing with generative AI without supervision is discouraged. Submissions with obvious defects, or that do not match what they claim to do, will be rejected.
- A submitter using AI assistance is responsible for verifying the result. Do not submit code you have not run, or cannot explain how to verify.

## Releases

A `v*` tag publishes. The `build` workflow builds six targets: x86_64 and aarch64 Linux with gnu and musl libc, and Intel and Apple Silicon macOS. Every target attaches a `p11k` tarball; Linux targets also attach a `.deb`. `assemble` merges all targets into one `SHA256SUMS` and one `runtime-dependencies.md`. A `nightly` prerelease follows `main`; it is skipped when `main` has not moved since the last successful run.

Before tagging:

1. Run `just changelog v<version>` and commit the result. `CHANGELOG.md` is generated from the Conventional Commit history; without the tag argument the entries stay under `Unreleased`.
2. Set `[workspace.package] version` in `Cargo.toml`. The tag must match it.
3. Run `just release-check v<version>`. It checks the tag against the manifest and the changelog.
4. Push the tag.

The build is reproducible: the glibc floor is 2.17 and lives in the build command (`crates/p11k-xtask/src/target.rs`), the tarballs fix owner, group and timestamp, `dist` fails when the Debian `Depends` field disagrees with the target, and it fails again when a binary needs a `GLIBC_` symbol newer than the floor. A musl build links statically and declares no runtime dependency. macOS has no glibc floor and no Debian package; it builds natively on the matching runner. Its tarball must run on a Mac without Nix, so the macOS link removes the Nix linker search paths and `just dist` rejects a binary that links a `/nix/store` library; `runtime-dependencies.md` lists only system libraries. `just dist <triple>` produces the same artifacts locally, into `target/dist/<triple>/`; the accepted triples include `x86_64-unknown-linux-gnu`, `aarch64-unknown-linux-gnu`, the two musl targets, `x86_64-apple-darwin` and `aarch64-apple-darwin`.

## Reporting issues

Reports must be specific. A good report contains: OS and shell versions (`zsh --version`), the p11k version, the terminal emulator, and the smallest config that reproduces the problem. Configuration questions will be redirected to Discussions.

## Pull requests

1. Fork, branch, and commit per the rules above.
2. One PR carries one change. State the motivation in the description.
3. Test the patch locally at least once before submitting. A patch that does not compile or cannot run wastes review time. Repeated low-quality submissions may lead to contribution restrictions.
4. Put the evidence in the description: the commands you ran and a summary of their output. If a check could not run, say why and write down how the maintainer can run it locally.
5. Describe the change and its commits in terms of the repository: project commands, repository files and public links. Do not mention drafts in `.cache/`, local scripts or plans outside the repository.
6. A change to `docs/images/` or to its generator must pass the generator's prechecks, and a human review of the result. Record the review in the description.
7. The maintainer may close a pull request without review. This applies when the change does not meet these requirements, or does not match what it claims to do.
8. Follow the [AI policy](#ai-policy) above.
9. Submitting a PR licenses the contribution under LGPL-3.0-or-later.

## License

Everything in this repository, contributions included, is LGPL-3.0-or-later.
