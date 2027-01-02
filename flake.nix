{
  description = "powerlevel11k (p11k) — a Rust successor to powerlevel10k";

  inputs.nixpkgs.url = "github:NixOS/nixpkgs/nixos-unstable";
  # nixpkgs-unstable no longer supports x86_64-darwin. The Darwin outputs use the dedicated
  # 26.05-darwin maintenance branch, so an Intel Mac can run the same devShell and check as Apple
  # Silicon. Linux stays on unstable. Drop this input once both Darwin architectures are on the
  # same nixpkgs.
  inputs.nixpkgs-darwin.url = "github:NixOS/nixpkgs/nixpkgs-26.05-darwin";
  # The devShell pins the MSRV from `rust-toolchain.toml`; the release workflow uses the same
  # version through rustup. nixpkgs alone would drift to whatever Rust it packages.
  inputs.rust-overlay = {
    url = "github:oxalica/rust-overlay";
    inputs.nixpkgs.follows = "nixpkgs";
  };

  outputs =
    {
      self,
      nixpkgs,
      nixpkgs-darwin,
      rust-overlay,
    }:
    let
      linuxSystems = [
        "x86_64-linux"
        "aarch64-linux"
      ];
      darwinSystems = [
        "x86_64-darwin"
        "aarch64-darwin"
      ];
      systems = linuxSystems ++ darwinSystems;
      version = (builtins.fromTOML (builtins.readFile ./Cargo.toml)).workspace.package.version;
      pkgsFor =
        system:
        import (if builtins.elem system darwinSystems then nixpkgs-darwin else nixpkgs) {
          inherit system;
          overlays = [
            (import rust-overlay)
            # Both Darwin branches ship the older ble.sh release; pin the revision the OSC tests
            # exercise on Linux so the shell-integration tests see one blesh on every platform.
            (final: prev: { blesh = prev.callPackage ./nix/blesh.nix { }; })
          ];
        };
      eachSystem = f: nixpkgs.lib.genAttrs systems (system: f (pkgsFor system));
      # The package and check builds use the same pinned toolchain as the devShell. nixos-25.11
      # ships Rust 1.91 for Darwin, older than the manifest's 1.95 MSRV; nixos-unstable ships
      # 1.97 for Linux. One pinned toolchain keeps both Darwin architectures and Linux on the
      # version the manifest names.
      rustToolchain = pkgs: pkgs.rust-bin.fromRustupToolchainFile ./rust-toolchain.toml;
      rustPlatformFor =
        pkgs:
        pkgs.makeRustPlatform {
          cargo = rustToolchain pkgs;
          rustc = rustToolchain pkgs;
        };
      localesOf =
        pkgs:
        pkgs.glibcLocales.override {
          allLocales = false;
          locales = [
            "C.UTF-8/UTF-8"
            "en_US.UTF-8/UTF-8"
            # The shell bootstrap tests read EPOCHREALTIME under a comma locale.
            "it_IT.UTF-8/UTF-8"
            "zh_CN.UTF-8/UTF-8"
          ];
        };
      # iai-callgrind's harness shells out to this runner, and its version has to match the
      # `iai-callgrind` dependency in `crates/p11k-gitstatus/Cargo.toml`. nixpkgs does not
      # package it, so the flake builds it from the crate. Bump both together.
      iaiCallgrindRunner =
        pkgs:
        pkgs.rustPlatform.buildRustPackage rec {
          pname = "iai-callgrind-runner";
          version = "0.16.2";
          src = pkgs.fetchCrate {
            inherit pname version;
            hash = "sha256-7gDxj+tzxF//QbiZbXKrcXt0Q9oNZPWaHrXfCDYanXM=";
          };
          cargoHash = "sha256-3WZRGlW/5KoPRFyxUAh9dWSGQ8e2iYEB5i9I/Gmromw=";
          doCheck = false;
        };

      # The visual render check runs p11k inside a real kitty terminal in a headless sway
      # compositor. It has its own devShell: sway, kitty and grim are heavy, and only the render
      # check needs them. The check enters that devShell with `--ignore-environment` so the run
      # cannot pick anything up from the caller.
      #
      # kitty is a GL client and the compositor has no GPU on a runner without /dev/dri, so the
      # renderer driver paths have to be injected on non-NixOS systems.
      glWrap =
        pkgs: pkg:
        pkgs.writeShellScriptBin (pkgs.lib.getName pkg) ''
          export LD_LIBRARY_PATH=${pkgs.mesa}/lib:${pkgs.libglvnd}/lib
          export __EGL_VENDOR_LIBRARY_FILENAMES=${pkgs.mesa}/share/glvnd/egl_vendor.d/50_mesa.json
          export LIBGL_DRIVERS_PATH=${pkgs.mesa}/lib/dri
          export GBM_BACKENDS_PATH=${pkgs.mesa}/lib/gbm
          export __GLX_VENDOR_LIBRARY_NAME=mesa
          exec ${pkg}/bin/${pkgs.lib.getName pkg} "$@"
        '';

      # The captured frames contain the font raster, so the family is part of the fixed
      # environment. Maple Mono NF is the family the reference frames are made with; DejaVu
      # covers characters outside the family.
      #
      # The file must not include /etc/fonts/conf.d: that directory differs between the local
      # host and the CI runner, and the hinting/subpixel settings in it change the glyph raster.
      # The raster settings are pinned here instead.
      visualFontsConf =
        pkgs:
        pkgs.writeText "p11k-visual-fonts.conf" ''
          <?xml version="1.0" encoding="UTF-8"?>
          <!DOCTYPE fontconfig SYSTEM "urn:fontconfig:fonts.dtd">
          <fontconfig>
            <dir>${pkgs.dejavu_fonts}/share/fonts</dir>
            <dir>${pkgs.maple-mono."NF"}/share/fonts</dir>
            <cachedir>/tmp/p11k-visual-fontconfig</cachedir>
            <match target="font">
              <edit name="antialias" mode="assign"><bool>true</bool></edit>
              <edit name="hinting" mode="assign"><bool>true</bool></edit>
              <edit name="hintstyle" mode="assign"><const>hintslight</const></edit>
              <edit name="rgba" mode="assign"><const>none</const></edit>
              <edit name="lcdfilter" mode="assign"><const>lcdnone</const></edit>
            </match>
          </fontconfig>
        '';

    in
    {
      devShells = eachSystem (
        pkgs:
        {
          default = pkgs.mkShell (
            {
              packages =
                (with pkgs; [
                  (rust-bin.fromRustupToolchainFile ./rust-toolchain.toml)
                  rust-analyzer
                  zsh
                  # The engine's bash tests drive readline: the placeholder protocol, clear-screen and
                  # the completion pager. nixpkgs' default `bash` is the non-interactive build (no
                  # readline, no `bind`), so the proxy tests would fail on it for the wrong reason.
                  bashInteractive
                  # The recursion fallback test checks that an sh ENV file is not inherited; dash
                  # reads ENV on interactive startup.
                  dash
                  # The engine proxies fish and pwsh too, and their protocol layers are exercised by
                  # tests/proxy.rs: the shells have to come from here rather than from whatever happens
                  # to be on a developer's PATH.
                  fish
                  powershell
                  # pwsh's PSReadLine asks the terminal for the cursor position on every keystroke and
                  # blocks until the reply arrives, so its tests drive a tmux session: a bare pty never
                  # answers, and without the answer pwsh's redraws land on wrong coordinates.
                  tmux
                  # Task runner, changelog generator, and the dependency and spelling checks:
                  # `just fast-check`, `just changelog`, `just deny`, `just spell`. They live here so CI
                  # runs the same commands a developer runs.
                  just
                  git-cliff
                  cargo-deny
                  typos
                  # `just lint` also checks the workflow files: actionlint for the syntax, zizmor for
                  # the security audits. The severity floor is medium: that tier covers credentials
                  # and caches, while low is advisory.
                  actionlint
                  zizmor
                  # `just nix-fmt-check` checks the flake itself.
                  nixfmt
                  # `just demo` runs tools/demo/capture.sh; its other tools (agg, ImageMagick,
                  # fontconfig) are heavy and are pulled on demand by that recipe instead of sitting
                  # in every devShell. python3 is small and runs record.py.
                  python3
                  git
                  pkg-config
                  cmake
                  # The issue #29 regression case drives zsh-autocomplete and zsh-syntax-highlighting.
                  # Without these the tests skip, and a local run would not match CI.
                  zsh-autocomplete
                  zsh-syntax-highlighting
                  # The bash + ble.sh transient prompt path loads ble.sh from the test environment;
                  # plain bash has no transient prompt.
                  blesh
                  # The prompt-state tests load the real bash-preexec library to exercise the
                  # preexec hook registration instead of a stand-in.
                  bash-preexec
                ])
                ++ pkgs.lib.optionals pkgs.stdenv.hostPlatform.isLinux (
                  with pkgs;
                  [
                    # `just dist` builds Linux release artifacts: zig links against the pinned glibc,
                    # cargo-zigbuild drives it, and cargo-deb writes the Debian packages.
                    zig
                    cargo-zigbuild
                    cargo-deb
                    # `just bench-iai` counts instructions with Callgrind: the harness needs the runner,
                    # and the runner needs valgrind. Both come from here so no setup step is involved.
                    valgrind
                    # `just test-root` prefers an unprivileged user namespace on Linux; take
                    # `unshare` from the devShell instead of the host PATH.
                    util-linux
                    (iaiCallgrindRunner pkgs)
                  ]
                );
              shellHook = ''
                # p11k reads TERMINFO_DIRS, but .NET's console (PowerShell and PSReadLine) looks
                # terminfo up through TERMINFO and the system directories. macOS has no system
                # terminfo for the Nix `screen` entry, so pwsh loses cursor positioning without
                # this; the shell tests then see a broken prompt.
                export TERMINFO=${pkgs.ncurses.out}/share/terminfo
                export TERMINFO_DIRS=${pkgs.ncurses.out}/share/terminfo
                export P11K_TEST_ZSH_AUTOCOMPLETE=${pkgs.zsh-autocomplete}/share/zsh-autocomplete/zsh-autocomplete.plugin.zsh
                export P11K_TEST_ZSH_SYNTAX_HIGHLIGHTING=${pkgs.zsh-syntax-highlighting}/share/zsh-syntax-highlighting/zsh-syntax-highlighting.zsh
                export P11K_TEST_BLESH=${pkgs.blesh}/share/blesh/ble.sh
                export P11K_TEST_BASH_PREEXEC=${pkgs.bash-preexec}/share/bash/bash-preexec.sh
              '';
              RUST_BACKTRACE = "1";
            }
            // pkgs.lib.optionalAttrs pkgs.stdenv.hostPlatform.isLinux {
              LOCALE_ARCHIVE = "${localesOf pkgs}/lib/locale/locale-archive";
            }
          );

          # The render check's toolchain. `just render-check` enters this shell with
          # `--ignore-environment` for the test half, so everything the run needs is set here and
          # nothing comes from the caller. The build half stays in the default devShell so cargo
          # uses the same source/target caches.
        }
        // pkgs.lib.optionalAttrs pkgs.stdenv.hostPlatform.isLinux {
          # The render check needs Linux-only sway, kitty and grim; it is not part of macOS.
          visual = pkgs.mkShell {
            packages = [
              (pkgs.rust-bin.fromRustupToolchainFile ./rust-toolchain.toml)
              (glWrap pkgs pkgs.sway)
              pkgs.sway
              # sway starts through dbus-run-session; without dbus in PATH the wrapper cannot find
              # the session bus daemon once the caller's environment is cleared.
              pkgs.dbus
              (glWrap pkgs pkgs.kitty)
              pkgs.kitty
              pkgs.grim
              pkgs.bats
              # `bats --jobs` shells out to GNU parallel.
              pkgs.parallel
              # The frame comparison ignores antialiased pixels and small color differences.
              pkgs.odiff
              pkgs.zsh
              pkgs.bashInteractive
              pkgs.fish
              pkgs.powershell
              pkgs.git
              pkgs.jq
              pkgs.coreutils
              pkgs.gnused
              pkgs.gnugrep
              pkgs.gawk
            ];
            shellHook = ''
              export LANG=C.UTF-8
              export LC_ALL=C.UTF-8
              export FONTCONFIG_FILE=${visualFontsConf pkgs}
              export P11K_VISUAL_REFERENCE=${./tools/visual/reference.kdl}
              export P11K_VISUAL_KITTY_CONF=${./tools/visual/kitty.conf}
              export P11K_VISUAL_ARCH=${pkgs.stdenv.hostPlatform.system}
              export P11K_VISUAL_RECORD_TUI=${./tools/visual/record-tui.sh}
              export P11K_VISUAL_DBUS_DAEMON=${pkgs.dbus}/bin/dbus-daemon
              export P11K_VISUAL_DBUS_CONF=${pkgs.dbus}/share/dbus-1/session.conf
            '';
          };
        }
      );

      formatter = eachSystem (pkgs: pkgs.nixfmt-rfc-style);

      checks = eachSystem (
        pkgs:
        let
          rustPlatform = rustPlatformFor pkgs;
        in
        {
          default = rustPlatform.buildRustPackage {
            pname = "p11k-tests";
            inherit version;
            src = self;
            cargoLock.lockFile = ./Cargo.lock;
            # The checks serve developers, not release artifacts: build them in the debug profile
            # so they skip the release optimization pass.
            buildType = "debug";
            # Match `just test`: the test-only async segments are compiled in for the test build.
            cargoTestFlags = [
              "--features"
              "p11k-engine/test-segments"
            ];
            nativeBuildInputs = with pkgs; [
              pkg-config
              cmake
              git
            ];
            nativeCheckInputs = (
              with pkgs;
              [
                zsh
                bashInteractive
                fish
                powershell
                tmux
                # ble.sh checks for `ps` in PATH while loading; the test would otherwise fall back
                # to a plain prompt and the transient-prompt case would fail in the Nix sandbox.
                procps
                # The recursion fallback test starts a clean `SHELL=dash` shell explicitly.
                dash
                # The transient-prompt hook has to coexist with plugins that hook the same zle
                # widgets; issue #29 needed zsh-autocomplete plus zsh-syntax-highlighting to
                # reproduce, so the regression case loads the real ones instead of a mock.
                zsh-autocomplete
                zsh-syntax-highlighting
                blesh
                bash-preexec
              ]
            );
            preCheck = ''
              export LANG=${if pkgs.stdenv.hostPlatform.isDarwin then "en_US.UTF-8" else "C.UTF-8"}
              ${pkgs.lib.optionalString pkgs.stdenv.hostPlatform.isLinux "export LOCALE_ARCHIVE=${localesOf pkgs}/lib/locale/locale-archive\n"}
              # p11k reads TERMINFO_DIRS, but .NET's console (PowerShell and PSReadLine) looks
              # terminfo up through TERMINFO and the system directories. The Nix sandbox has no
              # system terminfo, so without TERMINFO pwsh loses cursor positioning and the resize
              # repaint leaves stale rows.
              export TERMINFO=${pkgs.ncurses.out}/share/terminfo
              export TERMINFO_DIRS=${pkgs.ncurses.out}/share/terminfo
              export P11K_TEST_ZSH_AUTOCOMPLETE=${pkgs.zsh-autocomplete}/share/zsh-autocomplete/zsh-autocomplete.plugin.zsh
              export P11K_TEST_ZSH_SYNTAX_HIGHLIGHTING=${pkgs.zsh-syntax-highlighting}/share/zsh-syntax-highlighting/zsh-syntax-highlighting.zsh
              export P11K_TEST_BLESH=${pkgs.blesh}/share/blesh/ble.sh
              export P11K_TEST_BASH_PREEXEC=${pkgs.bash-preexec}/share/bash/bash-preexec.sh
              export HOME=$TMPDIR
              git config --global user.email "ci@example.com"
              git config --global user.name "CI"
            '';
          };
        }
      );

      packages = eachSystem (
        pkgs:
        let
          rustPlatform = rustPlatformFor pkgs;
        in
        {
          default = rustPlatform.buildRustPackage {
            pname = "p11k";
            inherit version;
            src = self;
            cargoLock.lockFile = ./Cargo.lock;
            # Only the engine ships; without this, `cargo build` at the workspace root would
            # install every workspace binary.
            cargoBuildFlags = [
              "-p"
              "p11k-engine"
            ];
            nativeBuildInputs = with pkgs; [
              pkg-config
              cmake
            ];
            doCheck = false;
            meta = {
              description = "powerlevel10k-compatible prompt engine (pty host)";
              homepage = "https://github.com/Qaaxaap/powerlevel11k";
              license = pkgs.lib.licenses.lgpl3Plus;
              platforms = pkgs.lib.platforms.unix;
              mainProgram = "p11k";
            };
          };
        }
        // pkgs.lib.optionalAttrs pkgs.stdenv.hostPlatform.isLinux {
          # Exposed so the devShell can pull it in and so `nix build .#iai-callgrind-runner`
          # works for a manual check.
          iai-callgrind-runner = iaiCallgrindRunner pkgs;
        }
      );
    };
}
