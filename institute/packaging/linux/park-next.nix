# The new interface core (lince-next) as the Park session's program: a package the Park module
# (park-module.nix) takes in place of today's `lince-park`. Prepared for a trial, not switched to:
# nothing selects it unless a system's configuration says
#
#   programs.lince-park.package = <lince>.packages.x86_64-linux.lince-next-park;
#
# It declares `lincePark.clearsInheritedCapabilities = true`: lince-next clears the capability the
# session's wrapper hands it before it starts a thread or a program, and keeps it for its own GPU
# queue and thread priorities (crates/next/DECISIONS.md, P-66 and P-67), so
# `programs.lince-park.gpu.priority` takes effect with this package.
#
# What the session runs: `lince-next window --session` on the displays themselves (the Seat's
# KMS host), with other programs' windows and Xwayland, until "Log out of Park" (Mod+Shift+E, or
# /session/logout in the palette).
#
# Its data is its own, apart from today's Lince: `$XDG_DATA_HOME/lince-next/park` (or
# `$LINCE_NEXT_DATA`), a Cell that stays off relays and LAN discovery. lince-next refuses a data
# directory that is the owner's Lince directory or inside it. The first start fills it (the
# Records and the saved scene the new core opens on), which takes a few minutes.
{ lib
, pkgs
, rustPlatform
, src
, version
, revision
  # The workspace's vendored dependencies, as the flake's own packages are built from.
, cargoDeps
, nativeBuildInputs
, buildInputs
, runtimeLibraries
, runtimeTools
, graphicsWrapperArgs
, content
  # The workspace's optimised profile without link-time optimisation: the one the new core's
  # figures were measured with. "release" is the workspace's fat-LTO profile.
, profile ? "fast"
}:
let
  # Workspace crates are compiled with -Zhigher-ranked-assumptions (rust-lang/rust#110338), as CI
  # (.github/actions/linux-build) and the workstreams' builds do: without it `engine` does not
  # compile.
  rustcWrapper = pkgs.writeShellScript "lince-rustc-wrapper" ''
    set -euo pipefail
    compiler=$1
    shift
    previous=
    for argument; do
      if [[ "$previous" == --crate-name ]]; then
        RUSTC_BOOTSTRAP="$argument" exec "$compiler" "$@" -Zhigher-ranked-assumptions=yes
      fi
      previous=$argument
    done
    exec "$compiler" "$@"
  '';
  launcher = pkgs.writeShellScript "lince-park-session" ''
    set -eu
    here="$(dirname "$(readlink -f "$0")")"
    : "''${LINCE_NEXT_DATA:=''${XDG_DATA_HOME:-$HOME/.local/share}/lince-next/park}"
    export LINCE_NEXT_DATA
    # The handbook the lessons read, unless one is named.
    export LINCE_CONTENT="''${LINCE_CONTENT-${content}/content}"
    # The Park module's `directory` names today's Lince's Cell: the new core keeps its own data
    # and never opens that one.
    passed=0
    for argument in "$@"; do
      if [ "$passed" = skip ]; then
        passed=0
        shift
        continue
      fi
      shift
      case "$argument" in
        --directory) passed=skip; echo "lince-park-session: --directory is today's Lince's; the new core keeps its data in $LINCE_NEXT_DATA" >&2 ;;
        *) set -- "$@" "$argument" ;;
      esac
    done
    # The first start: the Records and the saved scene the new core opens on.
    if [ ! -d "$LINCE_NEXT_DATA/scene" ]; then
      mkdir -p "$LINCE_NEXT_DATA"
      "$here/lince-next" fixtures > "$LINCE_NEXT_DATA/first-start.log" 2>&1
    fi
    # The programs that start with the session (a terminal first is the practical choice): one
    # command a line in `session-programs`, blank lines and lines starting with # left out.
    if [ -r "$LINCE_NEXT_DATA/session-programs" ]; then
      while IFS= read -r line || [ -n "$line" ]; do
        case "$line" in ""|"#"*) continue ;; esac
        set -- "$@" --program "$line"
      done < "$LINCE_NEXT_DATA/session-programs"
    fi
    exec "$here/lince-next" window --session "$@"
  '';
in
rustPlatform.buildRustPackage {
  pname = "lince-next-park";
  inherit version src cargoDeps;

  RUSTC_WORKSPACE_WRAPPER = rustcWrapper;
  LIBCLANG_PATH = "${pkgs.libclang.lib}/lib";

  buildType = profile;
  cargoBuildFlags = [ "--package" "lince-next" ];
  # The suite runs in the repository (the Stage's null host, a real Wayland client, a user
  # namespace): not in the build sandbox.
  doCheck = false;

  dontUseNinjaBuild = true;
  dontUseNinjaCheck = true;
  dontUseNinjaInstall = true;

  nativeBuildInputs = [ pkgs.pkg-config pkgs.makeWrapper pkgs.clang pkgs.libclang pkgs.python3 ]
    ++ lib.remove pkgs.pkg-config nativeBuildInputs;
  buildInputs = [ pkgs.openssl pkgs.sqlite ] ++ buildInputs;

  postInstall = ''
    install -Dm755 ${launcher} "$out/bin/lince-park-session"
    install -Dm644 institute/packaging/linux/wayland-sessions/lince.desktop "$out/share/wayland-sessions/lince.desktop"
    substituteInPlace "$out/share/wayland-sessions/lince.desktop" \
      --replace-fail "Exec=lince-park-session" "Exec=$out/bin/lince-park-session"
    install -Dm644 LICENSE "$out/share/licenses/lince/LICENSE"
    install -Dm644 crates/vendor/smithay/LICENSE.txt "$out/share/licenses/smithay/LICENSE.txt"
    printf '%s\n' ${lib.escapeShellArg revision} > "$out/share/lince-next-revision"
  '';

  # The Vulkan loader, Wayland and the seat's libraries are found at run time; Xwayland is started
  # by the new core's compositor itself (crates/compositor, X-06).
  postFixup = ''
    wrapProgram "$out/bin/lince-next" ${
      lib.escapeShellArgs (
        graphicsWrapperArgs pkgs runtimeLibraries
        ++ [ "--prefix" "PATH" ":" (lib.makeBinPath (runtimeTools ++ [ pkgs.xwayland ])) ]
      )
    }
  '';

  doInstallCheck = true;
  installCheckPhase = ''
    runHook preInstallCheck
    "$out/bin/lince-next" help | grep -F -- "--session" >/dev/null
    grep -Fx "Exec=$out/bin/lince-park-session" "$out/share/wayland-sessions/lince.desktop"
    runHook postInstallCheck
  '';

  passthru = {
    providedSessions = [ "lince" ];
    lincePark.clearsInheritedCapabilities = true;
  };

  meta = {
    description = "Lince's new interface core as the Park session (a trial package; today's lince-park stays the default)";
    mainProgram = "lince-next";
    license = lib.licenses.gpl3Plus;
    platforms = [ "x86_64-linux" "aarch64-linux" ];
  };
}
