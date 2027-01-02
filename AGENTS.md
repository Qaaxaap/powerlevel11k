# p11k agent guide

p11k (powerlevel11k) is a prompt engine written in Rust. The engine runs as a long-lived process and proxies a pty. When a shell prints a prompt, the engine takes over and draws the header.

## Before you start

1. Read the commit conventions, the code style and the AI policy in `CONTRIBUTING.md`.
2. Enter the nix devShell. Run every build, test and lint there, not against the system tools of the same name.

   ```bash
   nix develop
   ```

3. Use the project recipes. `just fast-check` runs static checks plus library unit tests; `just full-check` adds the full test suite and `deny`. Running `just full-check` usually only takes about 1 min; please run it unless you have special requirements.

   ```bash
   nix develop --command just full-check
   ```

4. Install the commit message hook once: `git config core.hooksPath .githooks`. It runs the same
   check as CI (`cargo xtask commit-msg`).

CI calls the recipes as separate jobs through `just ci-lint`, `just ci-test`, `just ci-msrv`
and `just ci-render`. Nightly and release run `just ci-nix` on the four Nix platforms, and
nightly also runs `just nix-check` on both Linux architectures. The workflow files add nothing
beyond checking out the repository and uploading artifacts. A `run:` step that does not call
`just` is a defect in review, with two exceptions: the change classifier in `tools/ci/`, and
publishing a release.

## Completion claims

- Include the command and its output in a completion claim. A claim without output evidence is not a completion.
- Write unverified parts in this format:

  ```text
  Unverified: <what>
  Reason: <missing environment, missing credentials, interactive operation>
  Local check: <command or steps>
  ```

- Add a test for each behaviour change. Check first that the test fails without the change.
- Treat an unstable test as a defect. Fix the cause. Do not hide it with retries.

## Do not

- Do not degrade silently. That covers `|| true`, `2>/dev/null`, a fallback when a font or a tool is missing, and a swallowed error. Let failures surface. If an error must be ignored, write the reason in a comment and record it in the pull request.
- Do not make unrelated refactors. Do not format whole files. Do not leave debug output or temporary files.
- Do not commit `.cache/`, `target/`, or agent directories for one tool (`.dsh/`, `.claude/`, `.cursor/`). The project agent assets are this file, `docs/reference/glossary.md` and `.agents/skills/`.
- Do not change generated files (`docs/images/`) without saying so. Change a generated file only by running its generator.
- Do not avoid adding dependencies. When you need a new feature, first look for a crate according to the following criteria; if no suitable one exists, then write it by hand.

## Decisions

- Ask the maintainer before a change to public behaviour, an interface, the config language or the release process.
- Ask when a trade-off is unclear. Do not lower the specification or drop options by guessing.

## Dependencies

- Use a maintained crate instead of hand-writing general-purpose code. Argument parsing, JSON, date and time formatting, glob matching, version parsing and process control are solved problems.
- The size of the dependency tree is not a constraint. Avoiding a well-maintained dependency is not a goal of this project. A hand-written reimplementation carries its own maintenance cost, and is usually the worse trade.
- A new dependency needs no prior approval. It must pass `just deny` (licences, bans, advisories) and build with the MSRV in `rust-toolchain.toml`. State it in the pull request.
- Ask before a dependency that changes the build environment, such as a new system library or a toolchain requirement.

## Text

- English is the working language of this repository. Write code, comments, commit messages, the interface and the documentation in English. The maintenance notes under `docs/design/notes/` are the exception: they are maintained in Chinese only.
- The maintainer maintains the Chinese documentation and the Chinese interface. Chinese documents are synced periodically, not necessarily with every English change. Do not change the Chinese versions without permission.
- Terminology follows `docs/reference/glossary.md`.
- Comments explain causes, constraints, units and failure modes. Do not restate what the code already says.
- User-facing strings are Fluent messages: keys live in `crates/p11k-engine/locales/en.ftl` and `locales/zh-CN.ftl`. The English value follows the original style: lowercase start, no closing period, details after a colon.
- When the English text disagrees with the code's behaviour, the code wins. Point out the mismatch in the pull request.

## Pull request and commit text

- Cite only what the repository contains. Reviewers cannot see drafts in `.cache/`, scripts from a local skill, or a plan outside the repository.
- Put project commands in the verification evidence, such as `just full-check` and `just spell`. Do not cite helper scripts that are not in the repository.
- Do not write internal plan numbers, phase names or task codes. A commit message follows the same rules.

## Interactive environment

- The engine depends on a real terminal: kitty, tmux, the user's zsh config. Mark behaviour you cannot reproduce locally as unverified. The maintainer does not accept unverified behaviour. The user must test it before you open a pull request.
- Run terminal experiments in a controlled session. Do not touch the user's terminal windows. Do not `pkill` the engine. Please switch to exact matching for one or more PIDs to avoid killing user shells.

## Project skills

Project agent skills live in `.agents/skills/`. Each skill is a directory with a `SKILL.md` entry point. Harnesses that support the Agent Skills directory load these skills automatically. Other harnesses do not load them. Read the `SKILL.md` directly when a task matches.

## Releases

`just dist <triple>` builds one target's artifacts into `target/dist/<triple>/`: a `p11k`
tarball for every target, a `.deb` as well on Linux, plus a dependency list. The targets are the
four Linux triples and the two macOS triples. `just assemble` merges every target's checksums and
dependency list. `just release-check v<version>` validates a tag against `Cargo.toml` and
`CHANGELOG.md` before it is pushed.

The glibc floor (2.17, the oldest Rust supports) is part of the build command in
`crates/p11k-xtask/src/target.rs`; `dist` checks the Debian `Depends` field against it and the
built binary's symbol versions against the floor. A change to the artifact layout, the packaging
metadata or the dependency list belongs in the xtask, not in the workflow.

## Routing

- Contribution process, code style, commit conventions, AI policy: `CONTRIBUTING.md`
- Config language: `docs/design/config.md`
- Terminology: `docs/reference/glossary.md`
- Demo images: the Demo images section of `CONTRIBUTING.md`
