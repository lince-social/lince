{ pkgs }:
# Tcl on Unix fills tcl_platform(user) with getpwuid at startup. Even an
# empty HOME cannot prevent that lookup from contacting nscd. This build
# uses Tcl's own anonymous path. No worker receives a socket or an account.
pkgs.tcl.overrideAttrs (old: {
  postPatch = (old.postPatch or "") + ''
    substituteInPlace unix/tclUnixInit.c \
      --replace-fail 'struct passwd *pwEnt = TclpGetPwUid(getuid());' \
                     'struct passwd *pwEnt = NULL;'
  '';
})
