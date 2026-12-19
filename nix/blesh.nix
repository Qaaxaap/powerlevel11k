# ble.sh pinned to the revision used by the developer shell and CI. nixpkgs-25.11 and
# nixpkgs-26.05-darwin both ship the older 0.4.0-devel3 release, whose transient-prompt
# behaviour differs from the unstable revision the p11k OSC tests exercise. Keeping one
# revision on Linux and macOS avoids platform-specific test drift.
{
  lib,
  stdenvNoCC,
  fetchFromGitHub,
  bashInteractive,
  less,
  procps,
  gawk,
  glibcLocalesUtf8 ? null,
  runtimeShell,
}:

stdenvNoCC.mkDerivation (finalAttrs: {
  pname = "blesh";
  version = "0.4.0-devel3-unstable-2026-10-31";

  src = fetchFromGitHub {
    owner = "akinomyoga";
    repo = "ble.sh";
    rev = "152942758f567e51fd17bdc7b3783d27b3c476aa";
    fetchSubmodules = true;
    hash = "sha256-JYtwux5VQwujL6e0gOXUhIAwmkhPwxOV5/Snje9+7Jo=";
  };

  nativeBuildInputs = [ gawk ];

  patches = [ ./blesh-fix-cache-invalidation.patch ];

  # ble.sh embeds the commit id, normally read from .git, which fetchFromGitHub omits.
  makeFlags = [
    "PREFIX=$(out)"
    "BLE_GIT_COMMIT_ID=${builtins.substring 0 7 finalAttrs.src.rev}"
    "BLE_GIT_BRANCH=master"
  ];

  postPatch = ''
    patchShebangs --build make_command.sh make
  '';

  doCheck = true;
  checkTarget = "check";
  nativeCheckInputs =
    [
      bashInteractive
      less
      procps
    ]
    ++ lib.optionals (stdenvNoCC.hostPlatform.isLinux && glibcLocalesUtf8 != null) [
      glibcLocalesUtf8
    ];

  preCheck = ''
    export HOME=$TMPDIR
    export LANG=en_US.UTF-8
    export LC_ALL=en_US.UTF-8
    # Upstream skips its flaky sleep-timing tests under GitHub CI.
    export CI=true GITHUB_ACTION=nix
  '';

  postInstall = ''
    cat <<EOF >"$out/share/blesh/lib/_package.sh"
    _ble_base_package_type=nix

    function ble/base/package:nix/update {
      echo "Ble.sh is installed by Nix. You can update it there." >&2
      return 1
    }
    EOF

    mkdir -p "$out/bin"
    cat <<EOF >"$out/bin/blesh-share"
    #!${runtimeShell}
    # Run this script to find the ble.sh shared folder
    # where all the shell scripts are living.
    echo "$out/share/blesh"
    EOF
    chmod +x "$out/bin/blesh-share"

    rm -rf "$out/share/blesh/cache.d" "$out/share/blesh/run"
  '';

  meta = {
    homepage = "https://github.com/akinomyoga/ble.sh";
    description = "Bash Line Editor -- a full-featured line editor written in pure Bash";
    mainProgram = "blesh-share";
    license = lib.licenses.bsd3;
    platforms = lib.platforms.unix;
  };
})
