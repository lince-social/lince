{
  description = "Lince";

  inputs = {
    nixpkgs.url = "github:NixOS/nixpkgs/nixos-unstable";
    flake-utils.url = "github:numtide/flake-utils";
    rust-overlay = {
      url = "github:oxalica/rust-overlay";
      inputs.nixpkgs.follows = "nixpkgs";
    };
    lince-binary = {
      url = "https://github.com/lince-social/lince/releases/download/rolling-618-1/lince-x86_64-unknown-linux-gnu.tar.gz";
      flake = false;
    };
    esp-dev.url = "github:mirrexagon/nixpkgs-esp-dev/5287d6e1ca9e15ebd5113c41b9590c468e1e001b";
  };

  outputs =
    {
      self,
      nixpkgs,
      flake-utils,
      rust-overlay,
      esp-dev,
      lince-binary,
    }:
    let
      binaryRelease =
        if builtins.pathExists ./binary.json then
          builtins.fromJSON (builtins.readFile ./binary.json)
        else
          null;

      pdfiumPackage = pkgs: pkgs.callPackage ./institute/packaging/pdfium.nix { };

      displayInfoPackage = pkgs: pkgs.libdisplay-info.overrideAttrs {
        version = "0.4.0";
        src = pkgs.fetchurl {
          url = "https://gitlab.freedesktop.org/emersion/libdisplay-info/-/releases/0.4.0/downloads/libdisplay-info-0.4.0.tar.xz";
          hash = "sha256-Q7GAuqFD4gNWVHWdhOKy9e531f6BfEI4OMf+WcDWhFk=";
        };
      };

      linuxBuildInputs =
        pkgs:
        with pkgs;
        lib.optionals stdenv.hostPlatform.isLinux [
          fontconfig
          freetype
          alsa-lib
          speechd
          pipewire
          glib
          dbus
          libpulseaudio
          libGL
          libva
          ffmpeg
          libdrm
          (displayInfoPackage pkgs)
          libgbm
          libinput
          seatd
          udev
          libx11
          libxcb
          libxcomposite
          libxdamage
          libxext
          libxfixes
          libxcursor
          libxi
          libxkbcommon
          libxrandr
          mesa
          vulkan-loader
          wayland
        ];

      linuxRuntimeLibraries =
        pkgs:
        (with pkgs; [
          stdenv.cc.cc.lib
          openssl
          sqlite
          (pdfiumPackage pkgs)
        ])
        ++ linuxBuildInputs pkgs;

      runtimeTools = pkgs:
        [ pkgs.bash pkgs.dbus pkgs.coreutils pkgs.ffmpeg ]
        ++ pkgs.lib.optionals pkgs.stdenv.hostPlatform.isLinux [ pkgs.grim pkgs.slurp pkgs.wl-clipboard ];

      # Xwayland is started by the interface's own compositor (crates/compositor) for X11
      # programs, in Park and when a window opens other programs.
      parkRuntimeTools = pkgs: runtimeTools pkgs ++ [ pkgs.xwayland pkgs.xdg-utils pkgs.glib ];

      # Workspace crates are compiled with -Zhigher-ranked-assumptions (rust-lang/rust#110338), as
      # CI (.github/actions/linux-build) does: without it `engine` does not compile.
      rustcWorkspaceWrapper = pkgs: pkgs.writeShellScript "lince-rustc-wrapper" ''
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

      # The CJK face the interface loads from the installation at run time (crates/interface/src/cjk.rs
      # looks in share/lince/fonts beside bin/), with its licence.
      installInterfaceFonts = ''
        install -Dm644 institute/assets/fonts/NotoSansMonoCJK/NotoSansMonoCJKjp-Regular.otf \
          "$out/share/lince/fonts/NotoSansMonoCJK/NotoSansMonoCJKjp-Regular.otf"
        install -Dm644 institute/assets/fonts/NotoSansMonoCJK/OFL.txt "$out/share/licenses/lince/fonts/NotoSansMonoCJK/OFL.txt"
        install -Dm644 institute/assets/fonts/NotoSansMonoCJK/CREDITS.txt "$out/share/licenses/lince/fonts/NotoSansMonoCJK/CREDITS.txt"
      '';

      graphicsRuntime = pkgs: libraries: {
        schema_version = 1;
        library_paths = pkgs.lib.makeLibraryPath libraries;
        defaults = {
          GBM_BACKENDS_PATH = "${pkgs.mesa}/lib/gbm";
          __EGL_VENDOR_LIBRARY_DIRS = "${pkgs.mesa}/share/glvnd/egl_vendor.d";
        };
      };

      installGraphicsRuntime = pkgs: libraries: ''
        install -Dm644 ${pkgs.writeText "lince-graphics-runtime.json" (builtins.toJSON (graphicsRuntime pkgs libraries))} \
          "$out/share/lince/runtime-environment.json"
      '';

      captureGraphicsEnvironment = pkgs:
        pkgs.lib.concatMapStringsSep "\n" (name: ''
          if [ "${"$" + "{LINCE_HOST_" + name + "+x}"}" != x ]; then
            if [ "${"$" + "{" + name + "+x}"}" = x ]; then
              export LINCE_HOST_${name}="1${"$" + "{" + name + "}"}"
            else
              export LINCE_HOST_${name}=0
            fi
          fi
          case "$LINCE_HOST_${name}" in
            0) unset ${name} ;;
            1*) export ${name}="${"$" + "{LINCE_HOST_" + name + "#1}"}" ;;
            *) printf '%s\n' 'Invalid saved graphics environment for ${name}' >&2; exit 1 ;;
          esac
        '') [ "LD_LIBRARY_PATH" "GBM_BACKENDS_PATH" "__EGL_VENDOR_LIBRARY_DIRS" ];

      graphicsWrapperArgs = pkgs: libraries: let runtime = graphicsRuntime pkgs libraries; in
        [ "--run" (captureGraphicsEnvironment pkgs) ]
        ++ [
          "--set-default" "GBM_BACKENDS_PATH" runtime.defaults.GBM_BACKENDS_PATH
          "--set-default" "__EGL_VENDOR_LIBRARY_DIRS" runtime.defaults.__EGL_VENDOR_LIBRARY_DIRS
          "--prefix" "LD_LIBRARY_PATH" ":" runtime.library_paths
        ];

      parkLauncher = pkgs: pkgs.writeShellScript "lince-park-session" ''
        set -eu
        executable="$(dirname "$(readlink -f "$0")")/lince"
        if [ -n "''${DBUS_SESSION_BUS_ADDRESS:-}" ]; then
          exec "$executable" --park "$@"
        fi
        exec ${pkgs.dbus}/bin/dbus-run-session --config-file=${pkgs.dbus}/share/dbus-1/session.conf -- "$executable" --park "$@"
      '';

      installParkSession = pkgs: ''
        install -Dm755 ${parkLauncher pkgs} "$out/bin/lince-park-session"
        install -Dm644 institute/packaging/linux/wayland-sessions/lince.desktop "$out/share/wayland-sessions/lince.desktop"
        substituteInPlace "$out/share/wayland-sessions/lince.desktop" \
          --replace-fail "Exec=lince-park-session" "Exec=$out/bin/lince-park-session"
      '';

      mkBinaryPackage =
        {
          pkgs,
          src,
          version ? builtins.substring 0 12 (pkgs.lib.trim (builtins.readFile "${src}/revision")),
        }:
        let
          # The published Ubuntu 24.04 camera adapter loads FFmpeg 6 by SONAME.
          # Source builds and the command-line tools use the native FFmpeg.
          libraries = linuxRuntimeLibraries pkgs
            ++ pkgs.lib.optional (pkgs ? ffmpeg_6) (pkgs.lib.getLib pkgs.ffmpeg_6);
        in
        pkgs.stdenvNoCC.mkDerivation {
          pname = "lince";
          inherit src version;
          nativeBuildInputs = with pkgs; [
            autoPatchelfHook
            makeWrapper
            jq
          ];
          buildInputs = libraries;
          dontBuild = true;
          dontStrip = true;
          installPhase = ''
            runHook preInstall
            install -Dm755 bin/lince "$out/bin/lince"
            # The released solid evaluator beside the application (Ailuros 04), in releases
            # packaged since it ships; bin/lince looks for lince-cad-<slug> in its own directory.
            if [ -f bin/lince-cad-brepkit ]; then
              install -Dm755 bin/lince-cad-brepkit "$out/bin/lince-cad-brepkit"
              mkdir -p "$out/share/licenses"
              cp -r share/licenses/brepkit "$out/share/licenses/"
            fi
            install -Dm644 LICENSE "$out/share/licenses/lince/LICENSE"
            install -Dm644 revision "$out/share/lince/revision"
            install -Dm644 build-info.json "$out/share/lince/build-info.json"
            ${installGraphicsRuntime pkgs libraries}
            install -Dm755 ${parkLauncher pkgs} "$out/bin/lince-park-session"
            install -Dm644 share/wayland-sessions/lince.desktop "$out/share/wayland-sessions/lince.desktop"
            substituteInPlace "$out/share/wayland-sessions/lince.desktop" \
              --replace-fail "Exec=lince-park-session" "Exec=$out/bin/lince-park-session"
            cp -r share/licenses/smithay "$out/share/licenses/"
            # The interface's CJK face, in releases packaged since the interface was switched
            # (crates/interface/src/cjk.rs looks in share/lince/fonts beside bin/).
            if [ -d share/lince/fonts ]; then
              mkdir -p "$out/share/lince"
              cp -r share/lince/fonts "$out/share/lince/"
            fi
            if [ -d share/licenses/lince ]; then
              mkdir -p "$out/share/licenses"
              cp -r share/licenses/lince "$out/share/licenses/"
            fi
            install -Dm644 ${./institute/packaging/linux/ufw/lince} "$out/etc/ufw/applications.d/lince"
            install -Dm644 ${./institute/packaging/linux/firewalld/lince.xml} "$out/lib/firewalld/services/lince.xml"
            install -Dm644 ${./institute/packaging/linux/firewalld/lince-test.xml} "$out/lib/firewalld/services/lince-test.xml"
            runHook postInstall
          '';
          postFixup = ''
            wrapProgram "$out/bin/lince" ${pkgs.lib.escapeShellArgs (
              graphicsWrapperArgs pkgs libraries ++ [
                "--prefix" "PATH" ":" (pkgs.lib.makeBinPath (parkRuntimeTools pkgs))
              ]
            )}
            wrapProgram "$out/bin/lince-park-session" --prefix PATH : "${pkgs.lib.makeBinPath (parkRuntimeTools pkgs)}"
          '';
          doInstallCheck = true;
          installCheckPhase = ''
            runHook preInstallCheck
            timeout 10 "$out/bin/lince" --build-info > actual-build-info.json
            ${pkgs.jq}/bin/jq -L ${./institute/packaging/linux} -es \
              --slurpfile expected "$out/share/lince/build-info.json" \
              'include "build-info"; park_release and ($expected | length == 1) and .[0] == $expected[0]' \
              actual-build-info.json >/dev/null
            grep -Fx "Exec=$out/bin/lince-park-session" "$out/share/wayland-sessions/lince.desktop"
            runHook postInstallCheck
          '';
          passthru.providedSessions = [ "lince" ];
          meta = {
            description = "Lince with its native interface and Cell runtime";
            mainProgram = "lince";
            license = pkgs.lib.licenses.gpl3Plus;
            platforms = [ "x86_64-linux" ];
          };
        };

      linceModule =
        {
          config,
          lib,
          pkgs,
          ...
        }:

        let
          cfg = config.services.lince;

          isDesktop = cfg.mode == "desktop";
          isUserScope = cfg.scope == "user";

          package =
            if cfg.package != null then
              cfg.package
            else if isDesktop then
              cfg.uiPackage
            else
              cfg.serverPackage;

          execStart =
            if isDesktop then
              "${package}/bin/lince --peer-port ${toString cfg.peerPort}"
            else
              lib.concatStringsSep " " (
                [
                  "${package}/bin/lince"
                  "--directory"
                  cfg.dataDir
                  "--listen-addr"
                  cfg.listenAddr
                  "--peer-port"
                  (toString cfg.peerPort)
                ]
                ++ lib.optional (cfg.mode == "server" || cfg.mode == "front-door") "--server"
                ++ lib.optionals (cfg.facadeOrigin != null) [ "--facade" "--facade-origin" cfg.facadeOrigin ]
                ++ lib.optionals (cfg.initialAdminPasswordFile != null) [
                  "--initial-admin-password-file"
                  (toString cfg.initialAdminPasswordFile)
                ]
                ++ lib.optionals (cfg.initialAdminPassword != null) [
                  "--initial-admin-password"
                  cfg.initialAdminPassword
                ]
              );

          unit = {
            description = "Lince (${cfg.mode})";
            wantedBy = [
              (
                if isDesktop then
                  "graphical-session.target"
                else if isUserScope then
                  "default.target"
                else
                  "multi-user.target"
              )
            ];
            after = if isDesktop then [ "graphical-session.target" ] else [ "network.target" ];
            partOf = lib.optional isDesktop "graphical-session.target";
            unitConfig = lib.optionalAttrs isDesktop {
              ConditionEnvironment = "!XDG_CURRENT_DESKTOP=Lince";
            };
            path = cfg.extraPath;
            restartIfChanged = true;
            restartTriggers = [ package ];

            serviceConfig = {
              Type = "simple";
              ExecStart = execStart;
              Restart = "always";
              RestartSec = 3;
            }
            // lib.optionalAttrs (!isDesktop) {
              WorkingDirectory = cfg.dataDir;
            }
            // lib.optionalAttrs (!isUserScope) {
              User = cfg.user;
              Group = cfg.group;
              ReadWritePaths = [ cfg.dataDir ];
              NoNewPrivileges = true;
              PrivateTmp = true;
              ProtectSystem = "strict";
              ProtectHome = true;
              ProtectKernelTunables = true;
              ProtectKernelModules = true;
              ProtectControlGroups = true;
              RestrictSUIDSGID = true;
            }
            // lib.optionalAttrs (!isUserScope && cfg.mode == "front-door") {
              MemoryMax = cfg.frontDoor.memoryMax;
              CPUQuota = cfg.frontDoor.cpuQuota;
              TasksMax = 512;
            };
          }
          // {
            environment =
              (lib.optionalAttrs (!isDesktop) { XDG_CONFIG_HOME = "${cfg.dataDir}/.config"; }) // cfg.environment
              // lib.optionalAttrs cfg.social.enable {
                LINCE_SOCIAL_CONFIG = toString (pkgs.writeText "lince-social.json" (builtins.toJSON {
                  inherit (cfg.social) directory townsquare mailbox relay contact policy;
                  gossip = false;
                  cache_entries = cfg.social.cacheEntries;
                  storage_bytes = cfg.social.storageBytes;
                  incoming_bytes_per_minute = cfg.social.incomingBytesPerMinute;
                  outgoing_bytes_per_minute = cfg.social.outgoingBytesPerMinute;
                }));
              };
          };
        in
        {
          options.services.lince = {
            enable = lib.mkEnableOption "the Lince Cell";

            mode = lib.mkOption {
              type = lib.types.enum [
                "server"
                "desktop"
                "front-door"
              ];
              default = "server";
              description = ''
                "server" passes --server: the Cell runs headless, with no window, and
                login is forced on. "desktop" runs the same crate built with its `ui`
                feature — one process holding the Cell and its native window — and
                defaults to scope = "user". "front-door" is a carrier for YOUR OWN Organ:
                same headless binary as server, no admin password, tighter limits. It holds no signing
                material because your Organ's roster gives it no capabilities — enrol
                it, then remove every capability from a device that holds your root key.
              '';
            };

            scope = lib.mkOption {
              type = lib.types.enum [
                "system"
                "user"
              ];
              default = if isDesktop then "user" else "system";
              description = ''
                "system" is a daemon under its own account — what a server wants.
                "user" is a `systemd.user.services` unit inside your session, which is
                the only place a GUI app can live.
              '';
            };

            serverPackage = lib.mkOption {
              type = lib.types.package;
              description = "The headless `lince` package. Used by server and front-door modes.";
            };

            uiPackage = lib.mkOption {
              type = lib.types.package;
              description = "The windowed `lince` package (its `ui` feature). Used by desktop mode.";
            };

            package = lib.mkOption {
              type = lib.types.nullOr lib.types.package;
              default = null;
              description = "Override the package for the chosen mode. Rarely needed.";
            };

            binarySource = lib.mkOption {
              type = lib.types.nullOr lib.types.path;
              default = null;
              description = "Unpacked x86_64-linux release containing bin/lince, LICENSE, and revision. The module patches and wraps it with Lince's runtime dependencies.";
            };

            frontDoor = {
              memoryMax = lib.mkOption {
                type = lib.types.str;
                default = "512M";
                description = ''
                  systemd MemoryMax for a front-door unit. It carries and forwards; it
                  holds no conversations, so this is generous rather than tight.
                '';
              };

              cpuQuota = lib.mkOption {
                type = lib.types.str;
                default = "50%";
                description = ''
                  systemd CPUQuota for a front-door unit. A ceiling so a busy one cannot
                  starve whatever else the operator runs on the box.
                '';
              };
            };

            listenAddr = lib.mkOption {
              type = lib.types.str;
              default = "127.0.0.1:6174";
              description = ''
                host:port this Cell names as its own local base URL. Ignored in desktop
                mode, which resolves its own.
              '';
            };

            facadeOrigin = lib.mkOption {
              type = lib.types.nullOr (lib.types.strMatching "https://[a-zA-Z0-9.-]+(:[0-9]+)?");
              default = null;
              description = "Public HTTPS origin served by a reverse proxy. Enables Facade on the server's loopback address.";
            };

            dataDir = lib.mkOption {
              type = lib.types.path;
              default = "/var/lib/lince";
              description = ''
                Store, keys and lince.toml. Ignored in desktop mode, which resolves its
                own through XDG.
              '';
            };

            user = lib.mkOption {
              type = lib.types.str;
              default = "lince";
              description = "System scope only.";
            };

            group = lib.mkOption {
              type = lib.types.str;
              default = "lince";
              description = "System scope only.";
            };

            extraPath = lib.mkOption {
              type = lib.types.listOf lib.types.package;
              default = [ ];
              description = "Extra executable packages made available to the service.";
            };

            environment = lib.mkOption {
              type = lib.types.attrsOf lib.types.str;
              default = { };
              example = {
                HOME = "/home/user";
                XDG_DATA_HOME = "/home/user/.local/share";
              };
              description = ''
                Extra environment for the unit. Mainly for desktop mode, where the app
                finds its store through XDG and a thin session may not have set it.
                Wins over anything this module sets by default.
              '';
            };

            initialAdminPasswordFile = lib.mkOption {
              type = lib.types.nullOr lib.types.path;
              default = null;
              description = ''
                Path to a file holding the first admin's password, read on FIRST BOOT
                only (once an admin exists it is ignored). The file is read by the
                service, so it must be reachable BY THE UNIT: a system-scope unit runs
                as `user` with ProtectHome = true, so anything under /home is invisible
                to it regardless of permissions. Somewhere under `dataDir` works.

                Required in server mode unless `initialAdminPassword` is set: with no
                admin and no terminal to prompt on, `lince --server` refuses to start
                rather than come up as a login wall with no accounts.
              '';
            };

            initialAdminPassword = lib.mkOption {
              type = lib.types.nullOr lib.types.str;
              default = null;
              description = ''
                The first admin's password inline. Simpler than a file and fine for a
                box you alone administer, with the tradeoff stated plainly: a Nix
                string is world-readable in /nix/store, and it reaches the process as
                argv, so it is visible in `ps` and `systemctl cat lince` to any local
                user. Read on FIRST BOOT only, and ignored once an admin exists —
                so changing it later does nothing, and neither does removing it.

                Use `initialAdminPasswordFile` instead when anyone else can log into
                the machine.
              '';
            };

            openFirewall = lib.mkOption {
              type = lib.types.bool;
              default = false;
              description = "Open listenAddr's port. Leave off when a reverse proxy fronts it.";
            };
            peerPort = lib.mkOption {
              type = lib.types.port;
              default = 6175;
              description = "UDP port for this Cell. Use 6176 for a second test instance.";
            };
            openPeerFirewall = lib.mkOption {
              type = lib.types.bool;
              default = false;
              description = "Allow the peer UDP port and local discovery on UDP 5353.";
            };
            extraPeerPorts = lib.mkOption {
              type = lib.types.listOf lib.types.port;
              default = [ ];
              description = "Additional Lince instance UDP ports to allow when openPeerFirewall is enabled.";
            };
            social = {
              enable = lib.mkEnableOption "deployment-managed social hosting; native choices apply when disabled";
              directory = lib.mkEnableOption "hosting selected public posts and profiles";
              townsquare = lib.mkEnableOption "public browsing and searching";
              mailbox = lib.mkEnableOption "admitted encrypted offline mail storage";
              relay = lib.mkEnableOption "application onward carrying, unavailable until qualified";
              cacheEntries = lib.mkOption {
                type = lib.types.ints.between 1 100000;
                default = 10000;
                description = "Maximum retained public documents.";
              };
              storageBytes = lib.mkOption {
                type = lib.types.ints.between 1048576 17179869184;
                default = 1073741824;
                description = "Application payload budget; disk and WAL overhead require additional headroom.";
              };
              incomingBytesPerMinute = lib.mkOption {
                type = lib.types.ints.between 1048576 1073741824;
                default = 4194304;
                description = "Global incoming social frame budget per minute.";
              };
              outgoingBytesPerMinute = lib.mkOption {
                type = lib.types.ints.between 1048576 1073741824;
                default = 4194304;
                description = "Global outgoing social frame budget per minute.";
              };
              contact = lib.mkOption {
                type = lib.types.str;
                default = "";
                description = "Public operator contact, at most 160 characters.";
              };
              policy = lib.mkOption {
                type = lib.types.str;
                default = "";
                description = "Public operator policy, at most 1000 characters.";
              };
            };
          };

          config = lib.mkIf cfg.enable {
            assertions = [
              {
                assertion = !cfg.social.enable || !cfg.social.relay;
                message = "services.lince.social.relay is unavailable; use the separate Iroh relay module for live connectivity and social.mailbox for offline mail.";
              }
              {
                assertion = !cfg.social.enable || !cfg.social.mailbox || (cfg.social.cacheEntries >= 32 && cfg.social.storageBytes >= 4194304);
                message = "services.lince.social.mailbox needs at least 32 entries and 4 MiB of payload capacity.";
              }
              {
                assertion = cfg.facadeOrigin == null || cfg.mode == "server";
                message = "services.lince.facadeOrigin requires services.lince.mode = \"server\".";
              }
              {
                assertion =
                  cfg.mode != "server" || cfg.initialAdminPasswordFile != null || cfg.initialAdminPassword != null;
                message = ''
                  services.lince.mode = "server" forces login on, so the first boot needs
                  either services.lince.initialAdminPassword (inline; world-readable in
                  /nix/store and visible in `ps`) or services.lince.initialAdminPasswordFile
                  (out of band). Without one the unit starts, finds no admin and no TTY,
                  and exits — by design, so you get a failed unit instead of a running
                  login wall nobody can get into.
                '';
              }
              {
                assertion =
                  cfg.mode != "front-door"
                  || (cfg.initialAdminPasswordFile == null && cfg.initialAdminPassword == null);
                message = ''
                  services.lince.mode = "front-door" must NOT be given an admin password.
                  A front door has nothing to log into and no authority to exercise — it
                  carries traffic and authors nothing — so a password on it is either a
                  misunderstanding of what a front door is, or a login wall on a machine
                  that should not have one. Use mode = "server" if you meant a Cell
                  someone logs into.
                '';
              }
              {
                assertion = cfg.initialAdminPasswordFile == null || cfg.initialAdminPassword == null;
                message = ''
                  Set services.lince.initialAdminPassword OR
                  services.lince.initialAdminPasswordFile, not both. The binary prefers
                  the file and silently ignores the other, which is exactly the kind of
                  thing you would rather learn now than while wondering why a password
                  does not work.
                '';
              }
              {
                assertion = !isDesktop || isUserScope;
                message = ''
                  services.lince.mode = "desktop" runs a GUI application, which needs a
                  session — set services.lince.scope = "user". A system unit has no
                  display, and the hardening a system unit gets (ProtectHome) would stop
                  it reaching your own store anyway.
                '';
              }
              {
                assertion = cfg.binarySource == null || pkgs.stdenv.hostPlatform.system == "x86_64-linux";
                message = "services.lince.binarySource requires an x86_64-linux host.";
              }
            ];

            users.users.${cfg.user} = lib.mkIf (!isUserScope && cfg.user == "lince") {
              isSystemUser = true;
              group = cfg.group;
              home = cfg.dataDir;
              createHome = true;
            };
            users.groups.${cfg.group} = lib.mkIf (!isUserScope && cfg.group == "lince") { };

            networking.firewall.allowedTCPPorts = lib.mkIf cfg.openFirewall [
              (lib.toInt (lib.last (lib.splitString ":" cfg.listenAddr)))
            ];
            networking.firewall.allowedUDPPorts = lib.mkIf cfg.openPeerFirewall (
              lib.unique ([ cfg.peerPort 5353 ] ++ cfg.extraPeerPorts)
            );

            environment.systemPackages = [ package ];
            systemd.services.lince = lib.mkIf (!isUserScope) unit;
            systemd.user.services.lince = lib.mkIf isUserScope unit;
            services.gnome.at-spi2-core.enable = lib.mkIf isDesktop (lib.mkDefault true);
            services.speechd.enable = lib.mkIf isDesktop (lib.mkDefault true);
          };
        };

      lincePackageDefaults =
        {
          config,
          lib,
          pkgs,
          ...
        }:
        let
          binaryPackage =
            if config.services.lince.binarySource == null then
              null
            else
              mkBinaryPackage {
                inherit pkgs;
                src = config.services.lince.binarySource;
              };
        in
        {
          services.lince.serverPackage = lib.mkDefault (
            if binaryPackage != null then
              binaryPackage
            else if config.services.lince.facadeOrigin != null && binaryRelease == null then
              self.packages.${pkgs.stdenv.hostPlatform.system}.lince-source
            else
              self.packages.${pkgs.stdenv.hostPlatform.system}.lince
          );
          services.lince.uiPackage = lib.mkDefault (
            if binaryPackage != null then
              binaryPackage
            else
              self.packages.${pkgs.stdenv.hostPlatform.system}.lince-ui
          );
        };

      irohRelayModule =
        {
          config,
          lib,
          pkgs,
          ...
        }:

        let
          cfg = config.services.iroh-relay;

          configFile = pkgs.writeText "iroh-relay.toml" ''
            enable_relay = true
            http_bind_addr = "${cfg.httpBindAddr}"
            ${lib.optionalString (cfg.hostname != null) ''
              [tls]
              hostname = "${cfg.hostname}"
              cert_mode = "${cfg.certMode}"
              ${lib.optionalString (cfg.certsDir != null) ''cert_dir = "${cfg.certsDir}"''}
              https_bind_addr = "${cfg.httpsBindAddr}"
            ''}
            ${lib.optionalString cfg.enableStun ''
              [stun]
              enabled = true
              bind_addr = "${cfg.stunBindAddr}"
            ''}
            ${cfg.extraConfig}
          '';
        in
        {
          options.services.iroh-relay = {
            enable = lib.mkEnableOption "an iroh relay, for Lince and any other iroh application";

            package = lib.mkOption {
              type = lib.types.package;
              description = ''
                The package providing `bin/iroh-relay`. Not defaulted: this module does
                not vendor a relay, and picking one silently is how you end up running
                a version nobody chose.
              '';
            };

            hostname = lib.mkOption {
              type = lib.types.nullOr lib.types.str;
              default = null;
              example = "relay.example.org";
              description = ''
                The public DNS name clients reach this relay at. A relay speaks
                HTTPS/WebSocket, so without a name and a certificate it can serve only
                plain HTTP — fine on a private network, wrong on the internet.
              '';
            };

            certMode = lib.mkOption {
              type = lib.types.enum [
                "letsencrypt"
                "manual"
              ];
              default = "letsencrypt";
              description = ''
                "letsencrypt" has the relay obtain its own certificate, which needs
                port 80 reachable. "manual" reads them from certsDir, which is what to
                use when something else already terminates or renews TLS.
              '';
            };

            certsDir = lib.mkOption {
              type = lib.types.nullOr lib.types.path;
              default = null;
              description = "Where certificates live, for certMode = \"manual\".";
            };

            httpBindAddr = lib.mkOption {
              type = lib.types.str;
              default = "0.0.0.0:80";
              description = ''
                A relay is only useful if it is publicly reachable, so unlike a Lince
                board this binds wide by default — that is the job.
              '';
            };

            httpsBindAddr = lib.mkOption {
              type = lib.types.str;
              default = "0.0.0.0:443";
              description = "Where TLS is served, when a hostname is configured.";
            };

            enableStun = lib.mkOption {
              type = lib.types.bool;
              default = true;
              description = ''
                STUN is what lets two peers learn their own public addresses, which is
                what makes the upgrade to a direct path possible at all. Turning it off
                leaves every connection relayed for its whole life.
              '';
            };

            stunBindAddr = lib.mkOption {
              type = lib.types.str;
              default = "0.0.0.0:3478";
              description = "UDP address for STUN.";
            };

            openFirewall = lib.mkOption {
              type = lib.types.bool;
              default = false;
              description = ''
                Open the ports above. Default false, like everything else that exposes
                a service: opening a port should be a sentence someone wrote, not a
                side effect of enabling a module.
              '';
            };

            user = lib.mkOption {
              type = lib.types.str;
              default = "iroh-relay";
              description = ''
                Its OWN account, never the Lince one. A relay must not be able to read
                a Cell's store, and the cheapest way to guarantee that is for it to
                have no permission to.
              '';
            };

            group = lib.mkOption {
              type = lib.types.str;
              default = "iroh-relay";
              description = "The relay's own group.";
            };

            extraConfig = lib.mkOption {
              type = lib.types.lines;
              default = "";
              description = "Appended to the generated TOML verbatim.";
            };
          };

          config = lib.mkIf cfg.enable {
            assertions = [
              {
                assertion = cfg.certMode != "manual" || cfg.certsDir != null;
                message = ''
                  services.iroh-relay.certMode = "manual" needs
                  services.iroh-relay.certsDir. Without it the relay has nowhere to read
                  certificates from and will serve plain HTTP instead — which looks like
                  it is working right up until a client refuses to connect.
                '';
              }
              {
                assertion = cfg.hostname != null || cfg.httpsBindAddr == "0.0.0.0:443";
                message = ''
                  services.iroh-relay.httpsBindAddr was set without a hostname, so no
                  TLS will be configured and nothing will listen there. Set
                  services.iroh-relay.hostname.
                '';
              }
            ];

            users.users.${cfg.user} = {
              isSystemUser = true;
              group = cfg.group;
              description = "iroh relay";
            };
            users.groups.${cfg.group} = { };

            networking.firewall = lib.mkIf cfg.openFirewall {
              allowedTCPPorts = [ 80 ] ++ lib.optional (cfg.hostname != null) 443;
              allowedUDPPorts = lib.optional cfg.enableStun 3478;
            };

            systemd.services.iroh-relay = {
              description = "iroh relay";
              wantedBy = [ "multi-user.target" ];
              after = [ "network.target" ];

              serviceConfig = {
                Type = "simple";
                ExecStart = "${cfg.package}/bin/iroh-relay --config-path ${configFile}";
                Restart = "always";
                RestartSec = 3;
                User = cfg.user;
                Group = cfg.group;
                StateDirectory = "iroh-relay";
                AmbientCapabilities = [ "CAP_NET_BIND_SERVICE" ];
                CapabilityBoundingSet = [ "CAP_NET_BIND_SERVICE" ];
                NoNewPrivileges = true;
                PrivateTmp = true;
                ProtectSystem = "strict";
                ProtectHome = true;
                ProtectKernelTunables = true;
                ProtectKernelModules = true;
                ProtectControlGroups = true;
                RestrictSUIDSGID = true;
                MemoryMax = "1G";
                TasksMax = 4096;
              };
            };
          };
        };

      vpsModule =
        {
          config,
          lib,
          ...
        }:

        let
          lince = config.services.lince;
          relay = config.services.iroh-relay;
          both = lince.enable && relay.enable;

          portOf = address: lib.last (lib.splitString ":" address);
          lincePort = portOf lince.listenAddr;
          relayPorts = [
            (portOf relay.httpBindAddr)
          ]
          ++ lib.optional (relay.hostname != null) (portOf relay.httpsBindAddr);
        in
        {
          imports = [
            linceModule
            irohRelayModule
          ];

          config.assertions = lib.mkIf both [
            {
              assertion = relay.user != lince.user;
              message = ''
                services.iroh-relay.user and services.lince.user are both
                "${relay.user}". An iroh relay is not Lince — it is a dependency Lince
                can use — and sharing a user account undoes the separation the two
                modules are built around: the relay could then read the Cell's store,
                which is plaintext at rest by design.

                Leave both at their defaults ("iroh-relay" and "lince") unless you have
                a reason, and then give them different names.
              '';
            }
            {
              assertion = relay.group != lince.group;
              message = ''
                services.iroh-relay.group and services.lince.group are both
                "${relay.group}". A shared group is a shared read permission on the
                Cell's data directory, which is the thing the separate users exist to
                prevent.
              '';
            }
            {
              assertion = !(lib.elem lincePort relayPorts);
              message = ''
                services.lince.listenAddr (${lince.listenAddr}) and an
                services.iroh-relay bind address are both on port ${lincePort}. One of
                the two units will fail to start, and which one is a race.

                These are separate processes on one machine by design. Give the Cell
                its own port and reverse-proxy to it if it needs to be on 443.
              '';
            }
            {
              assertion = !(lib.hasPrefix "/var/lib/iroh-relay" lince.dataDir);
              message = ''
                services.lince.dataDir (${lince.dataDir}) is inside the iroh relay's
                state directory. The Cell's store is plaintext at rest, and the relay
                must not be able to reach it.

                The choice is readable-and-yours, or unreadable-and-anyone's. There is
                no middle option, and a shared directory is an attempt at one.
              '';
            }
          ];
        };

      supportedSystems =
        if binaryRelease != null then
          [ "x86_64-linux" ]
        else
          [
            "x86_64-linux"
            "aarch64-linux"
            "x86_64-darwin"
            "aarch64-darwin"
          ];

      eachSystem = flake-utils.lib.eachSystem supportedSystems (
        system:
        let
          pkgs = import nixpkgs {
            inherit system;
            overlays = [ rust-overlay.overlays.default ];
          };
          lib = pkgs.lib;
          rustChannel = (builtins.fromTOML (builtins.readFile ./rust-toolchain.toml)).toolchain.channel;
          rustToolchain = pkgs.rust-bin.fromRustupToolchainFile ./rust-toolchain.toml;
          rustPlatform = pkgs.makeRustPlatform {
            cargo = rustToolchain;
            rustc = rustToolchain;
          };
          cargoToml = builtins.fromTOML (builtins.readFile ./Cargo.toml);
          version = cargoToml.workspace.package.version;
          localBuildHook = ''
            read -r -d "" PATH < <(${pkgs.python3}/bin/python3 -c 'import os, sys; sys.stdout.buffer.write(b":".join(dict.fromkeys(os.environb[b"PATH"].split(b":"))) + b"\0")')
            export PATH
            export LINCE_BUILD_ENVIRONMENT=1
            export RUSTUP_TOOLCHAIN="${rustChannel}"
            # Match the lifetime solver used by the packaged build and CI.
            # Engine futures need it in the development shells as well.
            export RUSTC_WORKSPACE_WRAPPER="''${RUSTC_WORKSPACE_WRAPPER-${rustcWorkspaceWrapper pkgs}}"
            export RUSTC_WRAPPER="''${RUSTC_WRAPPER-${pkgs.sccache}/bin/sccache}"
            export SCCACHE_CACHE_SIZE="''${SCCACHE_CACHE_SIZE:-100G}"
            export SCCACHE_IDLE_TIMEOUT="''${SCCACHE_IDLE_TIMEOUT:-0}"
            lince_build_root="$(git rev-parse --show-toplevel 2>/dev/null || pwd)"
            export SCCACHE_DIR="''${SCCACHE_DIR:-$lince_build_root/target/sccache}"
            mkdir -p "$SCCACHE_DIR"
            export SCCACHE_ERROR_LOG="''${SCCACHE_ERROR_LOG:-$SCCACHE_DIR/server.log}"
            export LINCE_SHA256SUM="''${LINCE_SHA256SUM-${pkgs.coreutils-full}/bin/sha256sum}"
          '' + lib.optionalString (system == "x86_64-linux") ''
            if [ -z "''${RUSTFLAGS+x}" ] && [ -z "''${CARGO_ENCODED_RUSTFLAGS+x}" ]; then
              export CARGO_TARGET_X86_64_UNKNOWN_LINUX_GNU_LINKER="''${CARGO_TARGET_X86_64_UNKNOWN_LINUX_GNU_LINKER-${pkgs.clang}/bin/clang}"
              export CARGO_TARGET_X86_64_UNKNOWN_LINUX_GNU_RUSTFLAGS="''${CARGO_TARGET_X86_64_UNKNOWN_LINUX_GNU_RUSTFLAGS--C link-arg=-fuse-ld=${pkgs.wild-unwrapped}/bin/wild -C target-cpu=native}"
            fi
          '';
          linguaExamples = "institute/trails/ergon/hephaestus/computer-science/programming-languages-and-implementation/lingua";
          cleanSrc = lib.cleanSourceWith {
            src = ./.;
            filter =
              path: type:
              let
                name = baseNameOf path;
                rel = lib.removePrefix (toString ./. + "/") (toString path);
              in
              !(builtins.elem name [ ".git" "target" ".direnv" ".devenv" ])
              && (
                builtins.elem rel [
                  "Cargo.toml"
                  "Cargo.lock"
                  "rust-toolchain.toml"
                  "LICENSE"
                  "institute/trails/Lince.lingua"
                ]
                || lib.hasPrefix (rel + "/") linguaExamples
                || builtins.any (root: rel == root || lib.hasPrefix (root + "/") rel)
                  [ ".cargo" "crates" "institute/assets" "institute/packaging" linguaExamples ]
              );
          };
          interfaceLinuxNativeBuildInputs =
            with pkgs;
            lib.optionals stdenv.hostPlatform.isLinux [
              makeWrapper
              pkg-config
              rustPlatform.bindgenHook
            ];
          interfaceLinuxBuildInputs = linuxBuildInputs pkgs;
          interfaceLinuxRuntimeLibraries = linuxRuntimeLibraries pkgs;
          interfaceLinuxRuntimeTools = parkRuntimeTools pkgs;

          mkLince =
            { pname, ui }:
            let
              withPark = ui && pkgs.stdenv.hostPlatform.isLinux;
              features = [ "instinct" "facade" ] ++ lib.optional withPark "park";
              cargoFlags = [ "--package" "lince" "--features" (lib.concatStringsSep "," features) ]
                ++ lib.optional (!ui) "--no-default-features";
            in rustPlatform.buildRustPackage {
              inherit pname version;
              src = cleanSrc;

              cargoLock = {
                lockFile = ./Cargo.lock;
                outputHashes = {
                  "best-tts-0.1.0" = "sha256-7EQfXCyF+v+i3DvIXDN/2rSG56N9HBI2DpZRUss8H/k=";
                  "flexaudio-0.3.0" = "sha256-Cku6qBC22XC3xmtJ2u1oG3oUUEpX+XkP8UpSYk4qUWQ=";
                  "galileo-0.2.1" = "sha256-ovyXp0yPxLZtkSSGhzOxdFVVyZthP5KG1VjuN7z4pio=";
                };
              };

              LINCE_REVISION = self.rev or self.dirtyRev or "unknown";

              RUSTC_WORKSPACE_WRAPPER = rustcWorkspaceWrapper pkgs;

              RUSTFLAGS = "-D warnings" + lib.optionalString (system == "x86_64-linux")
                " -C linker=${pkgs.clang}/bin/clang -C link-arg=-fuse-ld=${pkgs.wild-unwrapped}/bin/wild";
              LIBCLANG_PATH = "${pkgs.libclang.lib}/lib";

              dontUseNinjaBuild = ui;
              dontUseNinjaCheck = ui;
              dontUseNinjaInstall = ui;

              cargoBuildFlags = cargoFlags;
              cargoTestFlags = cargoFlags;

              nativeBuildInputs =
                (with pkgs; [
                  pkg-config
                  makeWrapper
                ])
                ++ lib.optionals ui (
                  [
                    pkgs.clang
                    pkgs.libclang
                    pkgs.jq
                    pkgs.python3
                  ]
                  ++ lib.remove pkgs.pkg-config interfaceLinuxNativeBuildInputs
                );

              buildInputs =
                (with pkgs; [
                  openssl
                  sqlite
                ])
                ++ lib.optionals ui interfaceLinuxBuildInputs;

              postInstall = lib.optionalString pkgs.stdenv.hostPlatform.isLinux ''
                install -Dm644 institute/packaging/linux/ufw/lince "$out/etc/ufw/applications.d/lince"
                install -Dm644 institute/packaging/linux/firewalld/lince.xml "$out/lib/firewalld/services/lince.xml"
                install -Dm644 institute/packaging/linux/firewalld/lince-test.xml "$out/lib/firewalld/services/lince-test.xml"
              '' + lib.optionalString (pkgs.stdenv.hostPlatform.isLinux && ui) (installGraphicsRuntime pkgs interfaceLinuxRuntimeLibraries + installInterfaceFonts)
              + lib.optionalString withPark (''
                install -Dm644 crates/vendor/smithay/LICENSE.txt "$out/share/licenses/smithay/LICENSE.txt"
              '' + installParkSession pkgs);

              # Built from this source, `lince --park` clears the capability the session's wrapper
              # hands it before it starts a thread or a program (lince_interface::product::start_of_process),
              # so the Park module's `gpu.priority` leaves the capability with it. The binary
              # package (mkBinaryPackage) does not declare this: it may be a release from before
              # the interface was switched.
              passthru = lib.optionalAttrs withPark {
                providedSessions = [ "lince" ];
                lincePark.clearsInheritedCapabilities = true;
              };

              postFixup = lib.optionalString (pkgs.stdenv.hostPlatform.isLinux && (ui || system == "x86_64-linux")) ''
                wrapProgram "$out/bin/lince" ${
                  lib.escapeShellArgs (
                    lib.optionals ui (graphicsWrapperArgs pkgs interfaceLinuxRuntimeLibraries)
                    ++ [
                      "--prefix"
                      "PATH"
                      ":"
                      (lib.makeBinPath (if ui then interfaceLinuxRuntimeTools else [ pkgs.bash ]))
                    ]
                  )
                }
              '' + lib.optionalString withPark ''
                wrapProgram "$out/bin/lince-park-session" --prefix PATH : "${lib.makeBinPath interfaceLinuxRuntimeTools}"
              '';

              postInstallCheck = lib.optionalString withPark ''
                timeout 10 "$out/bin/lince" --build-info > build-info.json
                ${pkgs.jq}/bin/jq -L ${./institute/packaging/linux} -es 'include "build-info"; institute_release' build-info.json >/dev/null
                install -Dm644 ${./LICENSE} "$out/share/licenses/lince/LICENSE"
                install -Dm644 build-info.json "$out/share/lince/build-info.json"
                ${pkgs.jq}/bin/jq -r .revision build-info.json > "$out/share/lince/revision"
              '';
              doInstallCheck = withPark;

              meta = {
                description =
                  if ui then
                    "Lince: the Cell runtime and its interface (the window and Park), one process"
                  else
                    "Lince, headless: the Cell runtime with no window";
                mainProgram = "lince";
                license = lib.licenses.gpl3Plus;
                platforms = supportedSystems;
              };
            };

          contentPackage = pkgs.runCommand "lince-content-${version}" { } ''
            mkdir -p "$out/content"
            cp -r ${./institute/trails}/. "$out/content/"
            cp ${./LICENSE} "$out/LICENSE"
          '';

          binaryPackage = assert binaryRelease == null || (
            binaryRelease.features == { ui = true; instinct = true; park = true; facade = true; }
            && binaryRelease.target == "x86_64-unknown-linux-gnu"
          ); mkBinaryPackage ({
            inherit pkgs;
            src =
              if binaryRelease != null then
                pkgs.fetchurl { inherit (binaryRelease) url hash; }
              else
                lince-binary;
          } // lib.optionalAttrs (binaryRelease != null) {
            version = "${binaryRelease.version}-${builtins.substring 0 12 binaryRelease.revision}";
          });

          lince =
            if pkgs.stdenv.hostPlatform.isLinux then
              lince-ui
            else
              mkLince {
                pname = "lince";
                ui = false;
              };

          lince-ui =
            if system == "x86_64-linux" then
              binaryPackage
            else
              mkLince {
                pname = "lince-ui";
                ui = true;
              };
        in
        {
          packages = {
            rust-toolchain = rustToolchain;
            lince-content = contentPackage;
            default = lince-ui;
            inherit lince lince-ui;
            lince-source = mkLince { pname = "lince"; ui = false; };
            lince-ui-source = mkLince { pname = "lince-ui"; ui = true; };
          } // lib.optionalAttrs (system == "x86_64-linux") {
            ailuros-silicon = import ./institute/packaging/linux/ailuros-silicon.nix { inherit pkgs; };
          } // lib.optionalAttrs pkgs.stdenv.hostPlatform.isLinux {
            # The Park session: its launcher starts `lince --park`, the one interface on the
            # displays themselves (institute/packaging/linux/park.md).
            lince-park = lince-ui;
          };

          apps = {
            default =
              (flake-utils.lib.mkApp {
                drv = lince-ui;
              })
              // {
                meta.description = "Lince desktop";
              };

            lince =
              (flake-utils.lib.mkApp {
                drv = lince-ui;
              })
              // {
                meta.description = "Lince desktop";
              };

            lince-headless =
              (flake-utils.lib.mkApp {
                drv = self.packages.${system}.lince-source;
              })
              // {
                meta.description = "Lince headless";
              };
          } // lib.optionalAttrs pkgs.stdenv.hostPlatform.isLinux {
            park = { type = "app"; program = "${lince-ui}/bin/lince-park-session"; };
          };

          formatter = pkgs.nixfmt;

          # Both relay jobs on one VPS, checked by EVALUATING the modules
          # rather than by reading them (Ontology C4). Linux only: a NixOS
          # configuration does not evaluate on darwin, and skipping is honest
          # where a stub would be a check that proves nothing.
          checks =
            lib.optionalAttrs (lib.hasSuffix "-linux" system) (
              let
                # Evaluate a host running BOTH jobs and hand back its config.
                # Only `assertions` and `systemd.services` are ever forced, so
                # this needs no bootloader, no filesystems and no real package —
                # it is an evaluation, not a machine.
                host =
                  overrides:
                  (nixpkgs.lib.nixosSystem {
                    inherit system;
                    modules = [
                      vpsModule
                      {
                        services.lince = {
                          enable = true;
                          mode = "front-door";
                          serverPackage = pkgs.hello;
                        };
                        services.iroh-relay = {
                          enable = true;
                          package = pkgs.hello;
                        };
                        # Silences a warning only; nothing here depends on it,
                        # because this evaluation never becomes a system.
                        system.stateVersion = "24.05";
                      }
                      overrides
                    ];
                  }).config;

                # OUR assertions only. A configuration that is not a real machine
                # trips NixOS's own base ones — no root filesystem, no bootloader
                # — and those say nothing about whether the two jobs coexist.
                # Evaluating a whole bootable host to find that out would be a
                # much slower check answering a different question.
                ours =
                  entry:
                  lib.hasInfix "services.lince" entry.message || lib.hasInfix "services.iroh-relay" entry.message;
                failures = config: builtins.filter (entry: !entry.assertion && ours entry) config.assertions;
                # A false assertion IS a build failure — the module system
                # guarantees that — so asserting on the entry is exact and does
                # not depend on catching an evaluation error.
                refuses =
                  name: overrides: fragment:
                  let
                    found = failures (host overrides);
                  in
                  if found == [ ] then
                    throw "${name}: a blurred configuration evaluated cleanly; the assertion is not doing anything"
                  else if !(lib.any (entry: lib.hasInfix fragment entry.message) found) then
                    throw "${name}: refused, but for the wrong reason: ${
                      lib.concatMapStringsSep " | " (entry: entry.message) found
                    }"
                  else
                    true;

                # The other shape a refusal takes: an option conflict, which the
                # module system raises as an evaluation error rather than as an
                # assertion. Still a deployment that cannot happen, which is what
                # the box asks for — the message is nixpkgs' rather than ours.
                refusesToEvaluate =
                  name: overrides:
                  if (builtins.tryEval (builtins.deepSeq (host overrides).users.users true)).success then
                    throw "${name}: a blurred configuration evaluated cleanly"
                  else
                    true;

                healthy = host { };
                lince-unit = healthy.systemd.services.lince.serviceConfig;
                relay-unit = healthy.systemd.services.iroh-relay.serviceConfig;
                social-host = host {
                  services.lince.social = {
                    enable = true;
                    directory = true;
                    mailbox = true;
                  };
                };
                moduleHost =
                  overrides:
                  (nixpkgs.lib.nixosSystem {
                    inherit system;
                    modules = [
                      self.nixosModules.default
                      {
                        services.lince.serverPackage = pkgs.hello;
                        services.lince.uiPackage = pkgs.hello;
                        system.stateVersion = "24.05";
                      }
                      overrides
                    ];
                  }).config;
                desktop = moduleHost {
                  services.lince = {
                    enable = true;
                    mode = "desktop";
                    extraPeerPorts = [ 6176 ];
                  };
                };
                desktopNetwork = moduleHost {
                  services.lince = {
                    enable = true;
                    mode = "desktop";
                    scope = "user";
                    openFirewall = true;
                    openPeerFirewall = true;
                    extraPeerPorts = [ 6176 6175 ];
                  };
                };
                userService = moduleHost {
                  services.lince = {
                    enable = true;
                    mode = "front-door";
                    scope = "user";
                  };
                };
                disabled = moduleHost { };
                desktopUnit = desktop.systemd.user.services.lince;
                hasPackage =
                  config:
                  lib.any (package: toString package == toString pkgs.hello) config.environment.systemPackages;
              in
              {
                park-launch = import ./institute/packaging/linux/launch-checks.nix { inherit pkgs graphicsWrapperArgs installGraphicsRuntime parkLauncher; };
                park-session = import ./institute/packaging/linux/park-checks.nix { inherit self nixpkgs pkgs system; };
                park-source-install = pkgs.runCommand "park-source-install-contract" { nativeBuildInputs = [ pkgs.jq ]; } ''
                  mkdir -p "$out/bin"
                  cat > "$out/bin/lince" <<'EXECUTABLE'
                  #!${pkgs.runtimeShell}
                  printf '%s\n' '{"version":"0.8.0","revision":"fixture","target":"x86_64-unknown-linux-gnu","optimized":true,"instrumented":false,"profile":"release","opt_level":"3","features":{"ui":true,"instinct":true,"park":true,"facade":true}}'
                  EXECUTABLE
                  chmod +x "$out/bin/lince"
                  ${self.packages.${system}.lince-ui-source.postInstallCheck}
                  cmp ${./LICENSE} "$out/share/licenses/lince/LICENSE"
                  cmp build-info.json "$out/share/lince/build-info.json"
                  grep -Fx fixture "$out/share/lince/revision"
                '';
                desktop-runtime = pkgs.runCommand "lince-desktop-runtime" { } (
                  assert failures desktop == [ ];
                  assert desktopUnit.wantedBy == [ "graphical-session.target" ];
                  assert desktopUnit.after == [ "graphical-session.target" ];
                  assert desktopUnit.partOf == [ "graphical-session.target" ];
                  assert desktopUnit.restartIfChanged;
                  assert desktop.services.lince.scope == "user";
                  assert desktopUnit.restartTriggers == [ pkgs.hello ];
                  assert desktopUnit.serviceConfig.ExecStart == "${pkgs.hello}/bin/lince --peer-port 6175";
                  assert !(desktop.systemd.services ? lince);
                  assert desktop.services.gnome.at-spi2-core.enable;
                  assert desktop.services.speechd.enable;
                  assert lib.elem "sockets.target" desktop.systemd.user.sockets.speech-dispatcher.wantedBy;
                  assert hasPackage desktop;
                  assert !hasPackage disabled;
                  assert !(disabled.systemd.user.services ? lince);
                  assert desktop.networking.firewall.allowedUDPPorts == [ ];
                  assert desktop.networking.firewall.allowedTCPPorts == [ ];
                  assert lib.sort builtins.lessThan desktopNetwork.networking.firewall.allowedUDPPorts == [ 5353 6175 6176 ];
                  assert desktopNetwork.networking.firewall.allowedTCPPorts == [ 6174 ];
                  assert userService.systemd.user.services.lince.wantedBy == [ "default.target" ];
                  assert userService.systemd.user.services.lince.partOf == [ ];
                  assert !userService.services.gnome.at-spi2-core.enable;
                  assert !userService.services.speechd.enable;
                  assert healthy.services.lince.scope == "system";
                  assert refuses "desktop system service" {
                    services.lince.mode = lib.mkForce "desktop";
                    services.lince.scope = "system";
                    services.lince.uiPackage = pkgs.hello;
                  } "scope";
                  "touch $out"
                );
                social-hosting-config = pkgs.runCommand "social-hosting-config" { } (
                  assert !(healthy.services.lince.social.directory || healthy.services.lince.social.mailbox || healthy.services.lince.social.townsquare || healthy.services.lince.social.relay);
                  assert !(healthy.systemd.services.lince.environment ? LINCE_SOCIAL_CONFIG);
                  assert failures social-host == [ ];
                  assert social-host.systemd.services.lince.environment ? LINCE_SOCIAL_CONFIG;
                  assert social-host.systemd.services.lince.serviceConfig.Restart == "always";
                  assert refuses "unsupported application relay" {
                    services.lince.social = { enable = true; relay = true; };
                  } "social.relay";
                  assert refuses "undersized mailbox" {
                    services.lince.social = { enable = true; mailbox = true; storageBytes = 1048576; };
                  } "social.mailbox";
                  "touch $out"
                );
                vps-coexistence = pkgs.runCommand "vps-coexistence" { } (
                  assert failures healthy == [ ];
                  # Separate everything, asserted against the units that would
                  # actually be installed rather than against the options.
                  assert lince-unit.User != relay-unit.User;
                  assert lince-unit.Group != relay-unit.Group;
                  assert relay-unit.StateDirectory != (lince-unit.StateDirectory or null);
                  # The structural half: a relay cannot see a home directory, and
                  # a personal Cell's store lives in one.
                  assert relay-unit.ProtectHome;
                  assert relay-unit.ProtectSystem == "strict";
                  # And each blurring the module exists to refuse.
                  # Two different refusals for one mistake, and both are needed.
                  # `lince-module` only declares `users.users.lince` when the
                  # user is left at its default, so pointing the relay at
                  # "lince" collides in the module system BEFORE any assertion
                  # is read, while pointing both at a custom shared name reaches
                  # ours. Testing only the first would have left the second
                  # silently unguarded.
                  assert refusesToEvaluate "shared default user" {
                    services.iroh-relay.user = "lince";
                  };
                  assert refuses "shared custom user" {
                    services.iroh-relay.user = "carrier";
                    services.lince.user = "carrier";
                  } "user account";
                  assert refuses "shared group" { services.iroh-relay.group = "lince"; } "shared group";
                  assert refuses "port collision" {
                    services.lince.listenAddr = "0.0.0.0:80";
                  } "will fail to start";
                  assert refuses "store inside the relay's state" {
                    services.lince.dataDir = "/var/lib/iroh-relay/cell";
                  } "plaintext at rest";
                  "touch $out"
                );
              }
            )
            // lib.optionalAttrs (system == "x86_64-linux") {
              binary = lince;
              institute-host =
                let
                  config = self.nixosConfigurations.institute-organ.config;
                  command = config.systemd.services.lince.serviceConfig.ExecStart;
                  proxy = config.services.caddy.virtualHosts."institute.lince.social".extraConfig;
                in
                assert lib.hasInfix "--server --facade --facade-origin https://institute.lince.social" command;
                assert lib.hasInfix "--initial-admin-password-file /var/lib/lince/initial-admin-password" command;
                assert lib.hasInfix "--listen-addr 127.0.0.1:6174" command;
                assert config.services.caddy.enable && lib.hasInfix "reverse_proxy 127.0.0.1:6174" proxy;
                assert !(lib.elem 6174 config.networking.firewall.allowedTCPPorts);
                pkgs.runCommand "institute-host" { } "touch $out";
            };

          devShells.ailuros = pkgs.mkShell {
            packages = [ esp-dev.packages.${system}.esp-idf-xtensa ];
            IDF_TARGET = "esp32s3";
          };

          # The independent checks of the Ailuros trail. None of these is needed to use Lince:
          # Commodity runs on the bundled native evaluators alone, and an absent provider is
          # reported as an unverified comparison, never as a failure (Ailuros Openness, and
          # Authoring's "report that job unavailable"). This shell is for a builder who wants the
          # outside opinion: KiCad's own ERC, netlist, DRC and IPC-2581C export; ngspice's
          # operating point; Icarus for the logic study. Each is reviewed separately in the
          # dependency inventory before anything it produces is adopted.
          devShells.ailuros-tools =
            let
              # espflash 3.3.0, the release the C3 project pins (`=3.3.0` in
              # crates/ailuros/src/project/c3.rs). nixpkgs carries a 4.x, and every 4.x refuses an
              # esp-hal program that has no ESP-IDF app descriptor, which the C3 project has none
              # of. Only the `espflash` binary is built: `cargo-espflash` is not used here.
              espflash = pkgs.espflash.overrideAttrs (
                finalAttrs: _: {
                  version = "3.3.0";
                  src = pkgs.fetchFromGitHub {
                    owner = "esp-rs";
                    repo = "espflash";
                    tag = "v${finalAttrs.version}";
                    hash = "sha256-8qFq+OyidW8Bwla6alk/9pXLe3zayHkz5LsqI3jwgY0=";
                  };
                  cargoDeps = pkgs.rustPlatform.fetchCargoVendor {
                    inherit (finalAttrs) pname version src;
                    hash = "sha256-WEPSXgHR7wA2zWbc8ogVxDRtXcmR20R14Qwo2VqPLrQ=";
                  };
                  # serialport links libudev; 3.3.0 needs no OpenSSL.
                  buildInputs = [ pkgs.udev ];
                  cargoBuildFlags = [ "--package=espflash" ];
                  # Unit and integration tests only. 3.3.0's one doctest (the external processor
                  # example in cli/monitor/external_processors.rs) is fenced `rust,no-run`, a typo
                  # for `no_run`, so it runs, reads a missing argv[1] and panics.
                  cargoTestFlags = [
                    "--package=espflash"
                    "--lib"
                    "--bins"
                    "--tests"
                  ];
                }
              );
            in
            pkgs.mkShell {
              packages = with pkgs; [
                kicad # kicad-cli: sch erc, sch export netlist, pcb drc, pcb export ipc2581
                ngspice # the reference operating point and transient
                iverilog # iverilog and vvp, the logic comparison of stage 22
                esptool # elf2image: the ELF a stage 14 build leaves becomes a flashable image
                espflash # save-image --merge: the same ELF plus the bundled boot loader and partition table, as one image
                libxml2.bin # xmllint: the IPC-2581C delivery validated against the published schema
              ];
              # The confined adapter verifies an ELF and loads only that
              # program's dependencies. The desktop wrapper is a shell script.
              LINCE_KICAD_CLI = "${pkgs.kicad.src}/bin/kicad-cli";
              # IPC's published IPC-2581C schema as KiCad keeps it for its tests, fetched pinned
              # instead of kept in this repository.
              LINCE_IPC2581_XSD = pkgs.fetchurl {
                url = "https://raw.githubusercontent.com/KiCad/kicad-source-mirror/2aff0f087af718e3843911acda973a94100dce6e/qa/data/pcbnew/ipc2581/IPC-2581C.xsd";
                hash = "sha256-F92ISJditzOiL9I1zLAYMSYyTBVpAwVtcl0R+0yZZgI=";
              };
            };

          # Keep the optional FPGA tools independent from the KiCad and
          # circuit comparisons. The adapter checks the exact tool versions.
          devShells.ailuros-fpga = pkgs.mkShell {
            packages = with pkgs; [
              # Yosys also embeds Tcl. Keep the pinned executable and its
              # data files together when selecting the same offline runtime.
              (pkgs.replaceDirectDependencies {
                drv = pkgs.yosys;
                replacements = [
                  {
                    oldDependency = pkgs.tcl;
                    newDependency = import ./institute/packaging/linux/ailuros-tcl.nix { inherit pkgs; };
                  }
                ];
              })
              nextpnr
              icestorm
            ];
          };

          devShells.ailuros-rust = pkgs.mkShell {
            packages = [
              esp-dev.packages.${system}.esp-idf-xtensa
              pkgs.espup
              pkgs.ldproxy
              pkgs.patchelf
              pkgs.rustup
            ];
            IDF_TARGET = "esp32s3";
            ESP_IDF_TOOLS_INSTALL_DIR = "fromenv";
            AILUROS_LIBCLANG_RPATH = lib.makeLibraryPath [
              esp-dev.inputs.nixpkgs.legacyPackages.${system}.stdenv.cc.cc.lib
              esp-dev.inputs.nixpkgs.legacyPackages.${system}.zlib
            ];
          };

          devShells.default = pkgs.mkShell {
            LIBCLANG_PATH = "${pkgs.libclang.lib}/lib";
            packages =
              (with pkgs; [
                openssl
                pkg-config
                sqlite
                clang
                libclang
                python3
                sccache
                rustup
              ])
              ++ lib.optionals pkgs.stdenv.hostPlatform.isLinux [ pkgs.mold ]
              ++ interfaceLinuxNativeBuildInputs
              ++ interfaceLinuxBuildInputs;

            shellHook = localBuildHook + captureGraphicsEnvironment pkgs + ''
              export LINCE_MIGRATION_PREFLIGHT=1
              export LINCE_CONTENT="''${LINCE_CONTENT-$lince_build_root/institute/trails}"
            ''
            + lib.optionalString pkgs.stdenv.hostPlatform.isLinux ''
              export LD_LIBRARY_PATH="${
                lib.makeLibraryPath (
                  interfaceLinuxBuildInputs
                  ++ (with pkgs; [
                    openssl
                    sqlite
                  ])
                )
              }:''${LD_LIBRARY_PATH:-}"
            '';
          };

          devShells.media = pkgs.mkShell {
            inputsFrom = [ self.devShells.${system}.interface ];
            packages =
              with pkgs;
              [
                clang
                libclang
              ]
              ++ lib.optionals stdenv.hostPlatform.isLinux [
                pipewire
                glib
                dbus
                libpulseaudio
              ];
            LIBCLANG_PATH = "${pkgs.libclang.lib}/lib";
          };

          devShells.interface = pkgs.mkShell {
            LINCE_PDFIUM_LIBRARY = "${pdfiumPackage pkgs}/lib/${if pkgs.stdenv.hostPlatform.isDarwin then "libpdfium.dylib" else "libpdfium.so"}";
            LIBCLANG_PATH = "${pkgs.libclang.lib}/lib";
            packages =
              (
                with pkgs;
                [
                  openssl
                  pkg-config
                  jq
                  sqlite
                  clang
                  libclang
                  python3
                  sccache
                  rustup
                  ffmpeg
                  (pdfiumPackage pkgs)
                ]
                ++ lib.optionals stdenv.hostPlatform.isLinux [
                  at-spi2-core
                  jq
                  orca
                  mold
                  # The interface's compositor starts Xwayland itself (crates/compositor, X-06).
                  xwayland
                ]
              )
              ++ interfaceLinuxNativeBuildInputs
              ++ interfaceLinuxBuildInputs;

            shellHook = localBuildHook + captureGraphicsEnvironment pkgs + ''
              export LINCE_MIGRATION_PREFLIGHT=1
              export LINCE_CONTENT="''${LINCE_CONTENT-$lince_build_root/institute/trails}"
            ''
            + lib.optionalString pkgs.stdenv.hostPlatform.isLinux ''
              export __EGL_VENDOR_LIBRARY_DIRS="''${__EGL_VENDOR_LIBRARY_DIRS:-${pkgs.mesa}/share/glvnd/egl_vendor.d}"
              export GBM_BACKENDS_PATH="''${GBM_BACKENDS_PATH:-${pkgs.mesa}/lib/gbm}"
              export LD_LIBRARY_PATH="${
                lib.makeLibraryPath (
                  interfaceLinuxBuildInputs
                  ++ (with pkgs; [
                    openssl
                    sqlite
                    (pdfiumPackage pkgs)
                  ])
                )
              }:''${LD_LIBRARY_PATH:-}"
            '';
          };
        }
      );
    in
    eachSystem
    // {
      # One module for every posture. `services.lince.mode` picks between
      # `--server` (headless, login forced) and the windowed application, which
      # is the same binary built with its `ui` feature.
      nixosModules.default = {
        imports = [ linceModule lincePackageDefaults ];
      };
      nixosModules.lince = self.nixosModules.default;

      nixosModules.park = import ./institute/packaging/linux/park-module.nix { inherit self; };

      # `iroh-relay` is a DEPENDENCY Lince can use, not part of it, which is
      # why it keeps its own `services.iroh-relay` namespace and its own system
      # user. Exported all the same: the module existed on disk and could not
      # be imported by flake reference, so the deployment the docs describe was
      # not actually reachable by anyone following them.
      # `package` is deliberately not defaulted here either — silently picking
      # a relay version is how you end up running one nobody chose.
      nixosModules.iroh-relay = irohRelayModule;

      # Both relay jobs on ONE VPS, kept apart. Imports the two modules above
      # and adds the assertions that make a blurred configuration fail to
      # evaluate rather than merely be unwise. See `vps-module.nix`.
      nixosModules.vps = {
        imports = [ vpsModule lincePackageDefaults ];
      };

      nixosConfigurations.institute-organ = nixpkgs.lib.nixosSystem {
        system = "x86_64-linux";
        specialArgs = { inherit self; };
        modules = [
          ./institute/packaging/nixos/configuration.nix
        ];
      };
    };
}
