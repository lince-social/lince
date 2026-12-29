{ pkgs, graphicsWrapperArgs, installGraphicsRuntime, parkLauncher, devRunner, libraries }:
let
  launcher = pkgs.runCommand "park-launch-fixture" {
    nativeBuildInputs = [ pkgs.makeWrapper ];
  } ''
    mkdir -p "$out/bin"
    cat > "$out/bin/lince" <<'PROGRAM'
    #!${pkgs.runtimeShell}
    if [ "''${1-}" = --graphics ]; then
      printf '%s\n' "$LD_LIBRARY_PATH" "$GBM_BACKENDS_PATH" "$__EGL_VENDOR_LIBRARY_DIRS"
      exit 0
    fi
    printf '%s\n' "$LINCE_HOST_LD_LIBRARY_PATH" "$LINCE_HOST_GBM_BACKENDS_PATH" "$LINCE_HOST___EGL_VENDOR_LIBRARY_DIRS"
    printf '%s\n' "$@"
    test -n "$DBUS_SESSION_BUS_ADDRESS"
    PROGRAM
    chmod +x "$out/bin/lince"
    wrapProgram "$out/bin/lince" ${pkgs.lib.escapeShellArgs (graphicsWrapperArgs pkgs [ pkgs.stdenv.cc.cc.lib ])}
    ${installGraphicsRuntime pkgs [ pkgs.stdenv.cc.cc.lib ]}
    install -Dm755 ${parkLauncher pkgs} "$out/bin/lince-park-session"
  '';
in pkgs.runCommand "park-launch-contracts" {
  nativeBuildInputs = [ pkgs.dbus pkgs.coreutils pkgs.python3 ];
} ''
  env -u LD_LIBRARY_PATH -u GBM_BACKENDS_PATH -u __EGL_VENDOR_LIBRARY_DIRS \
    DBUS_SESSION_BUS_ADDRESS=existing-bus ${launcher}/bin/lince-park-session 'literal $(touch unexpected)' > unset
  printf '%s\n' 0 0 0 --park 'literal $(touch unexpected)' > expected
  cmp unset expected
  env -u DBUS_SESSION_BUS_ADDRESS LD_LIBRARY_PATH= GBM_BACKENDS_PATH='host $value' __EGL_VENDOR_LIBRARY_DIRS='a:b c' \
    ${launcher}/bin/lince-park-session --directory 'a b' > overridden
  printf '%s\n' 1 '1host $value' '1a:b c' --park --directory 'a b' > expected
  cmp overridden expected
  env LD_LIBRARY_PATH=/outer/private GBM_BACKENDS_PATH=/outer/gbm __EGL_VENDOR_LIBRARY_DIRS=/outer/egl \
    LINCE_HOST_LD_LIBRARY_PATH=0 LINCE_HOST_GBM_BACKENDS_PATH=0 LINCE_HOST___EGL_VENDOR_LIBRARY_DIRS=0 \
    ${launcher}/bin/lince --graphics > normalized-unset
  printf '%s\n' '${pkgs.lib.makeLibraryPath [ pkgs.stdenv.cc.cc.lib ]}' '${pkgs.mesa}/lib/gbm' '${pkgs.mesa}/share/glvnd/egl_vendor.d' > expected
  cmp normalized-unset expected
  python3 - '${launcher}/share/lince/runtime-environment.json' normalized-unset <<'PY'
  import json, pathlib, sys
  metadata = json.loads(pathlib.Path(sys.argv[1]).read_text())
  actual = pathlib.Path(sys.argv[2]).read_text().splitlines()
  assert metadata['schema_version'] == 1
  assert metadata['library_paths'] == actual[0]
  assert metadata['defaults']['GBM_BACKENDS_PATH'] == actual[1]
  assert metadata['defaults']['__EGL_VENDOR_LIBRARY_DIRS'] == actual[2]
  PY
  env LD_LIBRARY_PATH=/outer/private GBM_BACKENDS_PATH=/outer/gbm __EGL_VENDOR_LIBRARY_DIRS=/outer/egl \
    LINCE_HOST_LD_LIBRARY_PATH=1host-original LINCE_HOST_GBM_BACKENDS_PATH=1 LINCE_HOST___EGL_VENDOR_LIBRARY_DIRS='1host egl' \
    ${launcher}/bin/lince --graphics > normalized-overrides
  printf '%s\n' '${pkgs.lib.makeLibraryPath [ pkgs.stdenv.cc.cc.lib ]}:host-original' "" 'host egl' > expected
  cmp normalized-overrides expected
  cat > 'test desktop' <<'PROGRAM'
  #!${pkgs.runtimeShell}
  printf '%s\n' "$LINCE_HOST_LD_LIBRARY_PATH" "$LINCE_HOST_GBM_BACKENDS_PATH" "$LINCE_HOST___EGL_VENDOR_LIBRARY_DIRS"
  printf '%s\n' "$LD_LIBRARY_PATH" "$GBM_BACKENDS_PATH" "$__EGL_VENDOR_LIBRARY_DIRS" "$@"
  command -v Xwayland >/dev/null
  PROGRAM
  chmod +x 'test desktop'
  env -u LD_LIBRARY_PATH -u GBM_BACKENDS_PATH -u __EGL_VENDOR_LIBRARY_DIRS \
    ${pkgs.lib.getExe devRunner} "$PWD/test desktop" --build-info > dev
  printf '%s\n' 0 0 0 '${pkgs.lib.makeLibraryPath libraries}' '${pkgs.mesa}/lib/gbm' \
    '${pkgs.mesa}/share/glvnd/egl_vendor.d' --build-info > expected
  cmp dev expected
  env LD_LIBRARY_PATH=/host GBM_BACKENDS_PATH= __EGL_VENDOR_LIBRARY_DIRS='host egl' \
    ${pkgs.lib.getExe devRunner} ${pkgs.lib.getExe devRunner} "$PWD/test desktop" 'literal $(touch unexpected)' > nested
  printf '%s\n' 1/host 1 '1host egl' '${pkgs.lib.makeLibraryPath libraries}:/host' "" 'host egl' \
    'literal $(touch unexpected)' > expected
  cmp nested expected
  status=0
  ${pkgs.lib.getExe devRunner} ${pkgs.runtimeShell} -c 'exit 17' || status=$?
  test "$status" = 17
  test ! -e unexpected
  mkdir -p "$out"
  cp unset overridden normalized-unset normalized-overrides dev nested "$out/"
''
