# nix run .#ailuros-silicon -- /path/to/new-folder
# The optional tools are private to the installation. No technology files,
# licences or user accounts are part of the application package.
{ pkgs }:
let
  # Tcl on Unix fills tcl_platform(user) with getpwuid at startup. Even an
  # empty HOME cannot prevent that lookup from contacting nscd. This build
  # uses Tcl's own anonymous path. No worker receives a socket or an account.
  tcl = pkgs.tcl.overrideAttrs (old: {
    postPatch = (old.postPatch or "") + ''
      substituteInPlace unix/tclUnixInit.c \
        --replace-fail 'struct passwd *pwEnt = TclpGetPwUid(getuid());' \
                       'struct passwd *pwEnt = NULL;'
    '';
  });
in
pkgs.writeShellApplication {
  name = "ailuros-silicon";
  runtimeInputs = [ pkgs.coreutils pkgs.patchelf pkgs.gnugrep ];
  text = ''
    if [[ $# != 1 || -z $1 || -e $1 ]]; then
      echo 'Specify a new folder for OpenROAD 26Q3 and OpenSTA 3.1.0.' >&2
      exit 2
    fi
    sourceDir=/nix/store/6qbn5zjnnnyna6md4rsmiqw4y26y8556-openroad-26Q3
    nix copy --from https://cache.nixos.org "$sourceDir"
    hash=$(nix-store --query --hash "$sourceDir")
    echo "$sourceDir $hash"
    [[ $hash == sha256:14vl9m21fdhc8q16d9z84f315xd2jj5z2qigs1sh8zr8cxrfjwql ]]

    # Use the actual ELF executables, without the desktop shell wrappers.
    # Keep the other linked libraries and the reviewed tool versions intact.
    runtime=${tcl}/lib
    test -e "$runtime/libtcl8.6.so"
    test -f "$runtime/tcl8.6/init.tcl"
    sha256sum "$runtime/libtcl8.6.so"
    work=$(mktemp -d -- "$1.tmp.XXXXXXXX")
    trap 'rm -rf -- "$work"' EXIT
    for tool in openroad sta; do
      program=$work/$tool
      install -m 0700 "$sourceDir/bin/.$tool-wrapped" "$program"
      # Both upstream executables name the unversioned Tcl symlink.
      # Bind that exact dependency to the reviewed 8.6 runtime.
      patchelf --print-needed "$program" | grep -Fx 'libtcl.so'
      patchelf --replace-needed libtcl.so libtcl8.6.so "$program"
      patchelf --print-needed "$program" | grep -Fx 'libtcl8.6.so'
      prior=$(patchelf --print-rpath "$program")
      [[ -n $prior ]]
      patchelf --set-rpath "$runtime:$prior" "$program"
      [[ $(patchelf --print-rpath "$program") == "$runtime:$prior" ]]
      chmod 0555 "$program"
      sha256sum "$program"
    done
    mv -T -n -- "$work" "$1"
    test ! -d "$work"
    echo "Select the programs in $1 through Tools and verify both before use."
  '';
}
