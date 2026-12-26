{ self }:
{ config, lib, pkgs, ... }:
let
  cfg = config.programs.lince-park;
  gpu = cfg.gpu;
  validDirectory = value: let
    parts = lib.filter (part: part != "") (lib.splitString "/" value);
  in
    lib.hasPrefix "/" value
    && lib.take 2 parts != [ "nix" "store" ]
    && !(lib.elem ".." parts);
  # withUWSM: LINCE_PARK_UWSM names uwsm's executable for `lince --park`. uwsm's unit waits for the
  # compositor: once its socket listens and the scene shows, Lince runs `$LINCE_PARK_UWSM finalize
  # XDG_CURRENT_DESKTOP` (with WAYLAND_DISPLAY, and DISPLAY when Xwayland runs), which exports the
  # session's environment to systemd and completes the login. Programs Lince starts never inherit it.
  session = if !cfg.withUWSM && cfg.directory == null && cfg.sessionWrapper == [] then cfg.package else pkgs.runCommand "lince-park-session" {
    passthru.providedSessions = [ "lince" ];
  } ''
    mkdir -p "$out/bin" "$out/share/wayland-sessions"
    cat > "$out/bin/lince-park-session" <<'LAUNCHER'
    #!${pkgs.runtimeShell}
    ${lib.optionalString cfg.withUWSM "export LINCE_PARK_UWSM=${lib.escapeShellArg (lib.getExe config.programs.uwsm.package)}"}
    exec ${lib.escapeShellArgs (cfg.sessionWrapper ++ [ "${cfg.package}/bin/lince-park-session" ]
      ++ lib.optionals (cfg.directory != null) [ "--directory" cfg.directory ])} "$@"
    LAUNCHER
    chmod +x "$out/bin/lince-park-session"
    cp ${./wayland-sessions/lince.desktop} "$out/share/wayland-sessions/lince.desktop"
    substituteInPlace "$out/share/wayland-sessions/lince.desktop" \
      --replace-fail "Exec=dbus-run-session -- lince --park" "Exec=$out/bin/lince-park-session"
  '';

  # gpu.priority: the session starts through a capability wrapper, which raises CAP_SYS_NICE into
  # the ambient set before it runs this launcher, so the program that follows holds it. A program
  # that does not clear inherited capabilities itself would pass that ambient set on to every
  # program it launches: for such a package (one that does not declare
  # `lincePark.clearsInheritedCapabilities`), and whenever the package's launcher would start a
  # D-Bus daemon of its own (no session bus), the launcher drops the capability before the program
  # starts. `lince --park` built from this source clears them at start, keeps the capability for
  # its own queue and thread priorities, and launches nothing with it.
  clearsCapabilities = cfg.package.lincePark.clearsInheritedCapabilities or false;
  setpriv = "${pkgs.util-linux}/bin/setpriv --inh-caps=-all --ambient-caps=-all --";
  priorityLauncher = pkgs.writeShellScript "lince-park-session-priority" (''
    # Started by the capability wrapper (programs.lince-park.gpu.priority).
  '' + (if clearsCapabilities then ''
    if [ -z "''${DBUS_SESSION_BUS_ADDRESS:-}" ]; then
      exec ${setpriv} ${session}/bin/lince-park-session "$@"
    fi
    exec ${session}/bin/lince-park-session "$@"
  '' else ''
    exec ${setpriv} ${session}/bin/lince-park-session "$@"
  ''));
  wrapped = "${config.security.wrapperDir}/lince-park-session";
  # Without uwsm the display manager starts the session from its desktop entry: one that runs the
  # wrapper.
  prioritySession = pkgs.runCommand "lince-park-session-priority" {
    passthru.providedSessions = [ "lince" ];
  } ''
    mkdir -p "$out/share/wayland-sessions"
    cp ${./wayland-sessions/lince.desktop} "$out/share/wayland-sessions/lince.desktop"
    substituteInPlace "$out/share/wayland-sessions/lince.desktop" \
      --replace-fail "Exec=dbus-run-session -- lince --park" "Exec=${wrapped}"
  '';
  sessionCommand = if gpu.priority then wrapped else "${session}/bin/lince-park-session";

  # gpu.efficientFloor: while the session's unit runs, the GPU's lowest clock is raised to the
  # GPU's own efficient one, and put back when it stops (also when the program crashes: bindsTo).
  # uwsm names the session's unit after the launcher's file name.
  floorUnit = "wayland-wm@lince\\x2dpark\\x2dsession.service";
  floorFiles = ''
    driver=$(basename "$(readlink -f "$card/device/driver")")
    case "$driver" in
      i915) min="$card/gt_min_freq_mhz"; efficient="$card/gt_RP1_freq_mhz"; max="$card/gt_max_freq_mhz" ;;
      xe) gt="$card/device/tile0/gt0/freq0"; min="$gt/min_freq"; efficient="$gt/rpe_freq"; max="$gt/max_freq" ;;
      *) continue ;;
    esac
  '';
  floorApply = pkgs.writeShellScript "lince-park-gpu-floor-apply" ''
    set -u
    saved="''${RUNTIME_DIRECTORY:?}"
    for card in /sys/class/drm/card[0-9]*; do
      [ -e "$card/device/driver" ] || continue
      ${floorFiles}
      [ -r "$efficient" ] && [ -r "$max" ] && [ -w "$min" ] || continue
      read -r rp1 < "$efficient"; read -r now < "$min"; read -r top < "$max"
      name=$(basename "$card")
      # Raised only from below, and never past the highest clock: a floor already raised (by
      # another session or by hand) is left alone, and nothing is put back for it.
      if [ "$rp1" -gt "$now" ] && [ "$rp1" -le "$top" ]; then
        echo "$now $rp1" > "$saved/$name"
        if echo "$rp1" > "$min"; then
          echo "$name ($driver): lowest clock $now -> $rp1 MHz"
        else
          rm -f "$saved/$name"
        fi
      else
        echo "$name ($driver): lowest clock left at $now MHz (efficient $rp1, highest $top)"
      fi
    done
  '';
  floorRestore = pkgs.writeShellScript "lince-park-gpu-floor-restore" ''
    set -u
    saved="''${RUNTIME_DIRECTORY:?}"
    for file in "$saved"/card*; do
      [ -f "$file" ] || continue
      name=$(basename "$file")
      read -r original written < "$file"
      card="/sys/class/drm/$name"
      ${floorFiles}
      read -r now < "$min" || continue
      # Put back only what this session wrote: a floor changed meanwhile is someone else's.
      if [ "$now" = "$written" ]; then
        echo "$original" > "$min" && echo "$name: lowest clock restored to $original MHz"
      else
        echo "$name: lowest clock left at $now MHz (it was changed from $written during the session)"
      fi
      rm -f "$file"
    done
  '';
  # The udev rule's helper: the lowest clock's file writable by the floor's group. i915 adds its
  # clock files just after the card appears, so a missing file is waited for a moment.
  floorPermission = pkgs.writeShellScript "lince-park-gpu-floor-permission" ''
    set -u
    PATH=${lib.makeBinPath [ pkgs.coreutils ]}
    card="$1"
    case "$(basename "$(readlink -f "$card/device/driver")")" in
      i915) file="$card/gt_min_freq_mhz" ;;
      xe) file="$card/device/tile0/gt0/freq0/min_freq" ;;
      *) exit 0 ;;
    esac
    tries=0
    while [ ! -e "$file" ] && [ "$tries" -lt 20 ]; do
      sleep 0.1
      tries=$((tries + 1))
    done
    [ -e "$file" ] || exit 0
    chgrp ${lib.escapeShellArg gpu.floorGroup} "$file" && chmod g+w "$file"
  '';
in {
  options.programs.lince-park = {
    enable = lib.mkEnableOption "the Lince Wayland session";
    withUWSM = lib.mkOption {
      type = lib.types.bool;
      default = true;
      description = "Use the external UWSM session manager for Park startup and cleanup.";
    };
    package = lib.mkOption {
      type = lib.types.package;
      default = self.packages.${pkgs.stdenv.hostPlatform.system}.lince-park;
      description = "Lince executable with Sandbox and Park support.";
    };
    directory = lib.mkOption {
      type = lib.types.nullOr (lib.types.addCheck lib.types.str validDirectory);
      default = null;
      description = "Explicit single-user Cell directory; null keeps each login user's normal directory.";
    };
    sessionWrapper = lib.mkOption {
      type = lib.types.addCheck (lib.types.listOf lib.types.str)
        (arguments: arguments == [] || lib.hasPrefix "/" (builtins.head arguments));
      default = [];
      description = "Optional external session-manager executable and literal arguments prepended to the Park session command.";
    };
    gpu = {
      priority = lib.mkOption {
        type = lib.types.bool;
        default = false;
        description = ''
          Let the Park session's interface go first on the GPU and the processor. The session
          starts through a `security.wrappers` entry that gives it `cap_sys_nice+ep`, the grant
          the GNOME and KDE compositors are given. The interface uses it once at start: its GPU
          queue at the highest priority the driver allows, so its frames are not queued behind
          another program's GPU work, and modest thread priorities (the frame thread at nice -10,
          the content thread at -5; no real-time scheduling, which could starve the desktop).
          Without it, the interface falls back to normal priority.

          Almost free in GPU wear: priority only reorders work that runs anyway. Clocks,
          voltages, temperatures and the amount of GPU work are unchanged.

          Programs launched from the session never inherit the capability. The interface clears
          it at start, before it starts anything. A package that does not declare it does so
          (`lincePark.clearsInheritedCapabilities`), such as a binary release from before this
          was declared, runs with the capability dropped, so the option is harmless there. The
          capability is also dropped when no session bus exists, since the launcher would then
          start a D-Bus daemon of its own.
        '';
      };
      efficientFloor = lib.mkOption {
        type = lib.types.bool;
        default = false;
        description = ''
          While the Park session runs, raise the lowest clock of each Intel GPU (i915 or xe) to
          the GPU's own efficient clock (`gt_RP1_freq_mhz` on i915, `rpe_freq` on xe), and put
          it back when the session stops. A user service bound to the session's unit does it,
          also after a crash, so a session of another desktop never changes the clock.

          Why: the driver drops the GPU to its lowest clock (100 MHz on an Iris Xe) while it is
          still busy, and a frame that starts there takes about twice as long and misses its
          refresh. Measured on the reference laptop, every late frame of the interface
          started at 100–233 MHz.

          Almost free in GPU wear: the idle GPU still power-gates completely (RC6), and the
          highest clock and voltage are untouched. Only short busy moments run at the efficient
          clock instead of the lowest one, and finish sooner. It works for whichever program the
          session runs. The floor is raised only from below and never past the highest clock.
          At stop, the old value is written back only if the floor still holds what the session
          wrote.

          A udev rule makes the lowest clock's file writable by `gpu.floorGroup`, whose members
          are the users who run the session. It takes effect for a GPU when it appears (at boot),
          or after `udevadm trigger --subsystem-match=drm --action=change`. Needs
          `withUWSM`: uwsm makes the session's unit the service is bound to.
        '';
      };
      floorGroup = lib.mkOption {
        type = lib.types.str;
        default = "video";
        description = "The group allowed to set the GPU's lowest clock for `gpu.efficientFloor`. The users who run the Park session must be members.";
      };
    };
  };
  config = lib.mkIf cfg.enable {
    assertions = [{
      assertion = pkgs.stdenv.hostPlatform.isLinux;
      message = "Lince Park requires Linux.";
    } {
      assertion = !gpu.efficientFloor || cfg.withUWSM;
      message = "programs.lince-park.gpu.efficientFloor binds the floor to the session's systemd unit, which uwsm makes: keep programs.lince-park.withUWSM = true.";
    }];
    environment.systemPackages = [ cfg.package ];
    services.displayManager.sessionPackages = lib.optionals (!cfg.withUWSM) [ (if gpu.priority then prioritySession else session) ];
    programs.uwsm = lib.mkIf cfg.withUWSM {
      enable = true;
      waylandCompositors.lince = {
        prettyName = "Lince (Park)";
        comment = "Lince Wayland desktop";
        binPath = sessionCommand;
      };
    };
    hardware.graphics.enable = true;

    security.wrappers = lib.mkIf gpu.priority {
      lince-park-session = {
        source = "${priorityLauncher}";
        capabilities = "cap_sys_nice+ep";
        owner = "root";
        group = "root";
      };
    };

    services.udev.extraRules = lib.mkIf gpu.efficientFloor ''
      ACTION=="add|change", SUBSYSTEM=="drm", KERNEL=="card[0-9]*", ENV{DEVTYPE}=="drm_minor", DRIVERS=="i915|xe", RUN+="${floorPermission} /sys%p"
    '';
    systemd.user.services.lince-park-gpu-floor = lib.mkIf gpu.efficientFloor {
      description = "The GPU's efficient clock floor while the Lince Park session runs";
      wantedBy = [ floorUnit ];
      partOf = [ floorUnit ];
      bindsTo = [ floorUnit ];
      path = [ pkgs.coreutils ];
      serviceConfig = {
        Type = "oneshot";
        RemainAfterExit = true;
        RuntimeDirectory = "lince-park-gpu-floor";
        ExecStart = "${floorApply}";
        ExecStop = "${floorRestore}";
      };
    };
  };
}
