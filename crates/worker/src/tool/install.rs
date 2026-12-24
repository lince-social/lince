//! How a builder obtains one capability's provider on their own system, shown **on demand** in
//! the Tools view and nowhere else.
//!
//! Lince ships none of these programs. Commodity runs on the bundled native evaluators, so a
//! builder who never leaves it is never told to install anything; an absent provider is an
//! **unverified comparison**, never a failure. This module is the answer to one question a
//! builder asks only when they ask it — "what would I install to get the outside opinion?" — and
//! it is data, not an action: nothing here runs a package manager, a shell or the recipe it
//! prints. [`Recipe::command`] is a line for a person to read, select and run themselves.
//!
//! # The honesty rules this module keeps
//!
//! 1. **No recipe makes a capability required.** No [`Install::gains`] or [`Install::without`]
//!    says a tool is needed, mandatory or necessary; a test asserts the words are absent.
//! 2. **Every entry says what still works without it** ([`Install::without`]), so the guidance
//!    reads as an offer and never as a demand.
//! 3. **A capability the bundled code already answers says so.** When
//!    [`profile::native_for`](super::profile::native_for) names a native counterpart, this
//!    entry's `without` names it too: the bundled path answers the question already and the
//!    external tool is only a second opinion. A test asserts that as well.
//! 4. **No invented package name.** Where a distribution has no package — OpenROAD and OpenSTA
//!    on Arch — [`Recipe::packages`] is empty and [`Recipe::note`] says so plainly, pointing at
//!    the AUR or an upstream build instead of a name this repository has not checked.
//!
//! # The one exception, stated plainly
//!
//! Firmware is where the honest answer is not "optional". A board is written with an **image**,
//! and the steps that produce one have no bundled substitute: a real toolchain compiles the
//! program (`cargo.build`, with `cargo.vendor` fetching its locked dependencies once), and then
//! one of two image steps turns the ELF that compilation leaves into something an ESP32 boot ROM
//! loads. `espflash.save-image` is the preferred one, because `--merge` also supplies the second
//! stage boot loader and the partition table from espflash's own bundled per-chip copies;
//! `esptool.elf2image` is the alternative, for a build that already writes those two itself. A
//! builder who wants a flashable image installs the toolchain and one image tool; the download is
//! expected and is named here so it is not a surprise. Everything else in this module stays an
//! offer: Commodity needs nothing installed, and for every other capability an absent provider is
//! an unverified comparison.
//!
//! Licence and redistribution are a separate matter: each tool's terms are reviewed on their own
//! before anything it produces is adopted (`institute/trails/final/ailuros/Openness.lingua`), and the
//! facts live in the adapter's [`Rights`](super::Rights), not here.

/// How a builder obtains one capability's provider on their own system. Lince ships none of
/// these: Commodity runs on the bundled native evaluators, and an absent provider is an
/// unverified comparison, never a failure. This is the answer to "what would I install to get
/// the outside opinion", and nothing here ever runs a package manager.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Install {
    /// The capability id, as [`Adapter::id`](super::Adapter::id) declares it.
    pub capability: &'static str,
    /// The program that serves it, as [`Adapter::program`](super::Adapter::program) expects it.
    pub program: &'static str,
    /// What the builder gains by installing it, in one sentence.
    pub gains: &'static str,
    /// What still works without it.
    pub without: &'static str,
    pub arch: Recipe,
    pub nixos: Recipe,
}

/// One system's answer: the packages, the literal line to copy, and what a builder should know
/// before running it. The line is never executed by Lince.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Recipe {
    /// The package names, empty only where the distribution has none and `note` says so.
    pub packages: &'static [&'static str],
    /// The literal line a builder can copy. Never executed here.
    pub command: &'static str,
    /// What else to know: a separate package, an alternative form, a missing one.
    pub note: &'static str,
}

/// The system the guidance is written for, as [`detect`] read it from `/etc/os-release`.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum System {
    Arch,
    NixOs,
    /// Not one of the two this build writes recipes for. The view then shows both rather than
    /// guessing, and says the system was not recognised.
    Other,
}

impl System {
    /// How a view names the detected system.
    pub fn label(self) -> &'static str {
        match self {
            System::Arch => "Arch Linux",
            System::NixOs => "NixOS",
            System::Other => "a system this build does not recognise",
        }
    }
}

impl Install {
    /// The recipe for `system`, or `None` when the system was not recognised: a view then shows
    /// both recipes rather than guessing one.
    pub fn recipe(&self, system: System) -> Option<&Recipe> {
        match system {
            System::Arch => Some(&self.arch),
            System::NixOs => Some(&self.nixos),
            System::Other => None,
        }
    }
}

/// Reads `ID` and `ID_LIKE` out of an `/etc/os-release` text. Takes the text, not a path, so the
/// decision is testable without a filesystem and a view can read the file once.
///
/// `ID=nixos` is NixOS; `ID=arch`, or an `ID_LIKE` word of `arch` (the Arch derivatives), is
/// Arch. Anything else is [`System::Other`]: an unknown system is said to be unknown, never
/// guessed into one of the two.
pub fn detect(os_release: &str) -> System {
    let mut id = None;
    let mut like = None;
    for line in os_release.lines() {
        let line = line.trim();
        if line.starts_with('#') {
            continue;
        }
        let Some((key, value)) = line.split_once('=') else {
            continue;
        };
        let value = value.trim().trim_matches('"').trim_matches('\'');
        match key.trim() {
            "ID" => id = Some(value),
            "ID_LIKE" => like = Some(value),
            _ => {}
        }
    }
    for word in id.into_iter().chain(like).flat_map(str::split_whitespace) {
        match word {
            "nixos" => return System::NixOs,
            "arch" => return System::Arch,
            _ => {}
        }
    }
    System::Other
}

/// The guidance for every capability an adapter declares. One entry per registered capability; a
/// test asserts the two lists agree, so a new adapter cannot arrive without its answer.
pub fn installs() -> &'static [Install] {
    &INSTALLS
}

/// The guidance for one capability, or `None` when there is no adapter for it.
pub fn install(capability: &str) -> Option<&'static Install> {
    INSTALLS.iter().find(|entry| entry.capability == capability)
}

/// Arch's KiCad, shared by the four `kicad-cli` capabilities.
const KICAD_ARCH: Recipe = Recipe {
    packages: &["kicad"],
    command: "sudo pacman -S --needed kicad",
    note: "the one `kicad` package carries `kicad-cli`, which is the whole answer here. \
           `kicad-library`, and the 3D model package beside it, are separate and optional: they \
           hold the stock symbol, footprint and 3D libraries, and Ailuros ships its own project \
           library (`Ailuros.kicad_sym`, `Ailuros.pretty`) instead of reading them",
};

/// NixOS's KiCad: the shell this repository already provides is the first answer.
const KICAD_NIXOS: Recipe = Recipe {
    packages: &["kicad"],
    command: "nix develop .#ailuros-tools",
    note: "that shell provides kicad, ngspice and verilog together, and leaves the system \
           untouched. Ad hoc instead: `nix-shell -p kicad ngspice verilog`. Permanently, in \
           configuration.nix: `environment.systemPackages = with pkgs; [ kicad ];` then \
           `sudo nixos-rebuild switch`",
};

static INSTALLS: [Install; 19] = [
    Install {
        capability: "kicad.sch.erc",
        program: "kicad-cli",
        gains: "KiCad's own electrical rules check over the same schematic, as a second opinion",
        without: "lince.sch.erc checks the schematic with the bundled native evaluator; that \
                  check still runs, and the KiCad comparison is reported as unverified rather \
                  than as a failure",
        arch: KICAD_ARCH,
        nixos: KICAD_NIXOS,
    },
    Install {
        capability: "kicad.sch.netlist",
        program: "kicad-cli",
        gains: "KiCad's own netlist export, to compare with the netlist Lince derives",
        without: "lince.sch.netlist derives the netlist natively; the KiCad export is only the \
                  independent comparison, and its absence is an unverified comparison",
        arch: KICAD_ARCH,
        nixos: KICAD_NIXOS,
    },
    Install {
        capability: "kicad.pcb.drc",
        program: "kicad-cli",
        gains: "KiCad's own design rules check over the board, with schematic parity",
        without: "lince.pcb.drc checks the board natively; that stays true, and only the \
                  independent comparison is missing",
        arch: KICAD_ARCH,
        nixos: KICAD_NIXOS,
    },
    Install {
        capability: "kicad.pcb.ipc2581",
        program: "kicad-cli",
        gains: "KiCad's IPC-2581C export of the board, which the independent readback then reads \
                back field by field",
        without: "every native check, the whole Commodity path and the design itself are \
                  untouched; only this manufacturing delivery and its readback wait",
        arch: KICAD_ARCH,
        nixos: KICAD_NIXOS,
    },
    Install {
        capability: "ngspice.batch",
        program: "ngspice",
        gains: "an independent SPICE operating point and transient, from a solver Lince did not \
                write",
        without: "lince.circuit.operating-point solves the same circuit with the bundled native \
                  solver; an absent ngspice leaves its comparison unverified, not failed",
        arch: Recipe {
            packages: &["ngspice"],
            command: "sudo pacman -S --needed ngspice",
            note: "the package carries the `ngspice` program the adapter runs; the adapter keeps \
                   its share tree unreadable, so no `spinit` of yours is read",
        },
        nixos: Recipe {
            packages: &["ngspice"],
            command: "nix develop .#ailuros-tools",
            note: "that shell provides kicad, ngspice and verilog together. Ad hoc instead: \
                   `nix-shell -p kicad ngspice verilog`. Permanently, in configuration.nix: \
                   `environment.systemPackages = with pkgs; [ ngspice ];` then \
                   `sudo nixos-rebuild switch`",
        },
    },
    Install {
        capability: "icarus.elaborate",
        program: "iverilog",
        gains: "Elaborate the connected design separately from its testbench.",
        without: "Native hierarchy inspection stays available. External elaboration remains open.",
        arch: Recipe { packages: &["iverilog"], command: "sudo pacman -S --needed iverilog",
            note: "Choose one reviewed installation for elaboration and simulation." },
        nixos: Recipe { packages: &["verilog"], command: "nix develop .#ailuros-tools",
            note: "Select iverilog from the same installation as vvp." },
    },
    Install {
        capability: "icarus.compile",
        program: "iverilog",
        gains: "Icarus Verilog compiles the SystemVerilog sources into a vvp program and, with \
                `vvp` from the same package, runs them: an independent logic simulation",
        without: "the logic study runs on the bundled lince.logic.simulate; an absent iverilog \
                  leaves the Icarus comparison unverified",
        arch: Recipe {
            packages: &["iverilog"],
            command: "sudo pacman -S --needed iverilog",
            note: "one package provides both `iverilog` and `vvp`, so the compile and the \
                   simulate capability arrive together",
        },
        nixos: Recipe {
            packages: &["verilog"],
            command: "nix develop .#ailuros-tools",
            note: "`verilog` is the nixpkgs attribute that provides `iverilog` and `vvp`. Ad hoc \
                   instead: `nix-shell -p kicad ngspice verilog`. Permanently, in \
                   configuration.nix: `environment.systemPackages = with pkgs; [ verilog ];` then \
                   `sudo nixos-rebuild switch`",
        },
    },
    Install {
        capability: "icarus.simulate",
        program: "vvp",
        gains: "Icarus Verilog runs the compiled program, so another simulator's waveform can be \
                compared with the bundled one",
        without: "lince.logic.simulate answers the same question with the bundled native \
                  evaluator; that answer stands, and the Icarus comparison is reported \
                  unverified",
        arch: Recipe {
            packages: &["iverilog"],
            command: "sudo pacman -S --needed iverilog",
            note: "`vvp` comes from the same `iverilog` package as the compiler; there is no \
                   separate one to take",
        },
        nixos: Recipe {
            packages: &["verilog"],
            command: "nix develop .#ailuros-tools",
            note: "`verilog` is the nixpkgs attribute that provides `vvp` alongside `iverilog`. \
                   Ad hoc instead: `nix-shell -p kicad ngspice verilog`. Permanently, in \
                   configuration.nix: `environment.systemPackages = with pkgs; [ verilog ];` \
                   then \
                   `sudo nixos-rebuild switch`",
        },
    },
    Install {
        capability: "yosys.synthesize",
        program: "yosys",
        gains: "Map the selected SystemVerilog design to an iCE40 netlist and count its cells.",
        without: "Simulation traces stay readable. Device resources and hardware viability stay open.",
        arch: Recipe {
            packages: &["yosys"],
            command: "sudo pacman -S --needed yosys",
            note: "Select a reviewed version with its iCE40 cell library.",
        },
        nixos: Recipe {
            packages: &["yosys"],
            command: "nix develop .#ailuros-fpga",
            note: "Select the binary from the reviewed Yosys derivation with its technology library.",
        },
    },
    Install {
        capability: "nextpnr.ice40",
        program: "nextpnr-ice40",
        gains: "Place and route the HX8K from its Yosys netlist and assigned package pins.",
        without: "Inspect the netlist and simulation. Timing and implementation remain open.",
        arch: Recipe {
            packages: &[],
            command: "git clone --branch nextpnr-0.8 https://github.com/YosysHQ/nextpnr.git",
            note: "There is no package name to give for this reviewed build. Follow upstream iCE40 instructions and include its chip database.",
        },
        nixos: Recipe {
            packages: &["nextpnr"],
            command: "nix develop .#ailuros-fpga",
            note: "Select a revision supplying the reviewed nextpnr-ice40 version and embedded database.",
        },
    },
    Install {
        capability: "icepack.bitstream",
        program: "icepack",
        gains: "Create a local HX8K configuration image from a placed and routed design.",
        without: "Routing and timing remain inspectable. Bitstream conversion remains open.",
        arch: Recipe {
            packages: &[],
            command: "git clone https://github.com/YosysHQ/icestorm.git",
            note: "There is no package name to give for the pinned IceStorm build. Use the reviewed source revision for icepack.",
        },
        nixos: Recipe {
            packages: &["icestorm"],
            command: "nix develop .#ailuros-fpga",
            note: "Use the reviewed source revision of IceStorm and select icepack.",
        },
    },
    Install {
        capability: "openroad.flow",
        program: "openroad",
        gains: "OpenROAD's own implementation flow over the netlist, for the silicon trail's \
                physical study",
        without: "nothing in Commodity, on the board or in the firmware depends on it; the \
                  silicon stage simply has no OpenROAD comparison to show",
        arch: Recipe {
            packages: &[],
            command: "git clone --recursive https://github.com/The-OpenROAD-Project/OpenROAD.git",
            note: "OpenROAD is not in Arch's official repositories, so there is no package name \
                   to give: build it from the upstream repository, following its own build \
                   instructions, or read an AUR recipe yourself before trusting it. This \
                   repository names no AUR package it has not checked",
        },
        nixos: Recipe {
            packages: &[],
            command: "nix search nixpkgs openroad",
            note: "the ailuros-tools shell does not carry OpenROAD. The search says whether your \
                   channel has an attribute for it; if it does, `nix-shell -p <attribute>` runs \
                   it, and if it does not, build from upstream. This repository pins no \
                   attribute it has not checked on a channel",
        },
    },
    Install {
        capability: "opensta.timing",
        program: "sta",
        gains: "OpenSTA's static timing analysis over the implemented netlist and its libraries",
        without: "every other stage is unaffected; the timing comparison stays unverified until \
                  a builder chooses to install `sta` themselves",
        arch: Recipe {
            packages: &[],
            command: "git clone --recursive https://github.com/parallaxsw/OpenSTA.git",
            note: "OpenSTA is not in Arch's official repositories either, so there is no package \
                   name to give: build it from upstream or read an AUR recipe yourself first. \
                   The program the adapter runs is named `sta`",
        },
        nixos: Recipe {
            packages: &[],
            command: "nix search nixpkgs opensta",
            note: "the ailuros-tools shell does not carry OpenSTA. The search says whether your \
                   channel has an attribute for it; if it does, `nix-shell -p <attribute>` runs \
                   it, and if it does not, build from upstream. This repository pins no \
                   attribute it has not checked on a channel",
        },
    },
    Install {
        capability: "cargo.build",
        program: "cargo",
        gains: "a firmware image built with the pinned Rust toolchain for the selected board \
                profile",
        without: "lince.firmware.rv32i answers the firmware question with the bundled native \
                  path, and no part of Commodity asks for a build; an absent cargo leaves the \
                  build unverified rather than failed. Stage 14 is the one place with no bundled \
                  substitute: only a real toolchain produces the image a board is flashed with",
        arch: Recipe {
            packages: &["rust"],
            command: "sudo pacman -S --needed rust",
            note: "`rust` and `rustup` are both in Arch's extra repository. Take `rustup` when a \
                   board profile pins a toolchain version: `sudo pacman -S --needed rustup`. \
                   Either way stage 14 wants the bare-metal target as well: \
                   `rustup target add riscv32imc-unknown-none-elf`",
        },
        nixos: Recipe {
            packages: &["rustup"],
            command: "nix develop .#ailuros-rust",
            note: "that shell carries rustup and the ESP toolchain, and leaves the system \
                   untouched. Ad hoc instead: `nix-shell -p rustup`. Permanently, in \
                   configuration.nix: `environment.systemPackages = with pkgs; [ rustup ];` \
                   then `sudo nixos-rebuild switch`. Stage 14 wants the bare-metal target too: \
                   `rustup target add riscv32imc-unknown-none-elf`",
        },
    },
    Install {
        capability: "cargo.test",
        program: "cargo",
        gains: "the firmware controller's own tests, compiled for this computer and run as their \
                own confined, offline job when you ask: each test by name, passed or failed",
        without: "every native check and the whole Commodity path stand, and the emulation and the \
                  target build still run; only the host-test result waits, and says so",
        arch: Recipe {
            packages: &["rust"],
            command: "sudo pacman -S --needed rust",
            note: "no package of its own: `cargo test` is part of the same Cargo that \
                   `cargo.build` uses, so whichever of `rust` or `rustup` is already installed \
                   serves both. Nothing else is taken for this step",
        },
        nixos: Recipe {
            packages: &["rustup"],
            command: "nix develop .#ailuros-rust",
            note: "no attribute of its own either: the same Cargo serves both steps, so that \
                   shell already carries it. Ad hoc instead: `nix-shell -p rustup`",
        },
    },
    Install {
        capability: "cargo.metadata",
        program: "cargo",
        gains: "the locked dependency graph and enabled features for a selected firmware target",
        without: "saved graphs and manual reviews remain available, a fresh resolution waits",
        arch: Recipe {
            packages: &["rust"],
            command: "sudo pacman -S --needed rust",
            note: "The Rust toolchain includes Cargo metadata. A resolution uses a local vendor directory.",
        },
        nixos: Recipe {
            packages: &["rustup"],
            command: "nix develop .#ailuros-rust",
            note: "That shell includes Cargo metadata. A resolution uses a local vendor directory.",
        },
    },
    Install {
        capability: "cargo.vendor",
        program: "cargo",
        gains: "the vendored dependency set an offline firmware build resolves from, made by \
                Cargo's own `cargo vendor` as its own isolated job — the one job Lince grants a \
                network",
        without: "every native check and the whole Commodity path are untouched; a firmware build \
                  then has no vendored directory to resolve from and says so, naming this step",
        arch: Recipe {
            packages: &["rust"],
            command: "sudo pacman -S --needed rust",
            note: "no package of its own: `cargo vendor` is part of the same Cargo that \
                   `cargo.build` uses, so whichever of `rust` or `rustup` is already installed \
                   serves both. Nothing else is taken for this step",
        },
        nixos: Recipe {
            packages: &["rustup"],
            command: "nix develop .#ailuros-rust",
            note: "no attribute of its own either: the same Cargo serves both steps, so that \
                   shell already carries it. Ad hoc instead: `nix-shell -p rustup`",
        },
    },
    Install {
        capability: "espflash.save-image",
        program: "espflash",
        gains: "the preferred step that turns the ELF a build leaves into a flashable image, and \
                the only one that also supplies the second stage boot loader and the partition \
                table: espflash carries a reviewed copy of each, per chip, inside its own binary, \
                and `--merge` writes the whole flash map as one file",
        without: "every native check and the whole Commodity path are untouched, and \
                  `lince.firmware.rv32i` still answers the firmware question natively; what waits \
                  is the flashable image itself, because an ELF is not one, and `esptool` alone \
                  cannot finish a bare-metal project — it converts the program and leaves the \
                  boot loader and partition table to be supplied from somewhere else",
        arch: Recipe {
            packages: &["espflash"],
            command: "sudo pacman -S --needed espflash",
            note: "`espflash` is in Arch's extra repository. Installing it is not permission to \
                   write a board: this capability runs only `save-image`, which writes a file, \
                   and installing an image goes through the authorized device adapter with its \
                   own authorization and its own evidence",
        },
        nixos: Recipe {
            packages: &["espflash"],
            command: "nix develop .#ailuros-tools",
            note: "that shell carries espflash beside kicad, ngspice, verilog and esptool, and \
                   leaves the system untouched. Ad hoc instead: `nix-shell -p espflash`. \
                   Permanently, in configuration.nix: `environment.systemPackages = with pkgs; [ \
                   espflash ];` then `sudo nixos-rebuild switch`. `cargo-espflash` resolves in \
                   nixpkgs under that name too and is the Cargo subcommand form, which this \
                   adapter does not use",
        },
    },
    Install {
        capability: "esptool.elf2image",
        program: "esptool",
        gains: "the step that turns the ELF a build leaves into the flashable image an ESP32 boot \
                ROM loads, with the flash mode, frequency and size of the selected board written \
                into its header",
        without: "every native check and the whole Commodity path are untouched, and \
                  `lince.firmware.rv32i` still answers the firmware question natively; what waits \
                  is the flashable image itself, because an ELF is not one",
        arch: Recipe {
            packages: &["esptool"],
            command: "sudo pacman -S --needed esptool",
            note: "`esptool` is in Arch's extra repository and carries the `esptool` program this \
                   adapter runs, as the packaged Python application. `espflash` is in extra too, \
                   and is a separate matter: installing an image on a board goes through the \
                   authorized device adapter, never through a build or an image job",
        },
        nixos: Recipe {
            packages: &["esptool"],
            command: "nix develop .#ailuros-tools",
            note: "that shell carries esptool beside kicad, ngspice and verilog, and leaves the \
                   system untouched. Ad hoc instead: `nix-shell -p esptool`. Permanently, in \
                   configuration.nix: `environment.systemPackages = with pkgs; [ esptool ];` \
                   then `sudo nixos-rebuild switch`. `espflash` and `cargo-espflash` resolve in \
                   nixpkgs under those names and belong to the installation step, which is \
                   authorized separately",
        },
    },
];

#[cfg(test)]
mod tests {
    use super::*;
    use crate::tool::adapters;
    use crate::tool::profile::native_for;

    /// Words that would turn guidance into a demand. Commodity needs no external tool, so no
    /// entry may read as though one were owed.
    const DEMANDING: [&str; 6] = [
        "requir",
        "mandator",
        "necessar",
        "must install",
        "you need to install",
        "has to be installed",
    ];

    #[test]
    fn every_adapter_capability_has_guidance() {
        for adapter in adapters() {
            let entry = install(adapter.id)
                .unwrap_or_else(|| panic!("{} has no install guidance", adapter.id));
            assert_eq!(
                entry.program, adapter.program,
                "{} names a program its adapter does not run",
                adapter.id
            );
        }
    }

    #[test]
    fn every_entry_names_a_registered_capability() {
        for entry in installs() {
            assert!(
                adapters().iter().any(|a| a.id == entry.capability),
                "{} is not a registered capability",
                entry.capability
            );
        }
    }

    #[test]
    fn one_entry_per_capability() {
        for entry in installs() {
            let count = installs()
                .iter()
                .filter(|other| other.capability == entry.capability)
                .count();
            assert_eq!(count, 1, "{} has more than one entry", entry.capability);
        }
    }

    #[test]
    fn every_recipe_has_a_line_to_copy() {
        for entry in installs() {
            for (system, recipe) in [("Arch", &entry.arch), ("NixOS", &entry.nixos)] {
                assert!(
                    !recipe.command.trim().is_empty(),
                    "{} has no {system} command",
                    entry.capability
                );
            }
        }
    }

    /// An empty package list is allowed only where the distribution has none, and the note must
    /// then say so rather than leaving the builder with a blank.
    #[test]
    fn an_empty_package_list_is_explained() {
        for entry in installs() {
            for (system, recipe) in [("Arch", &entry.arch), ("NixOS", &entry.nixos)] {
                if !recipe.packages.is_empty() {
                    continue;
                }
                assert!(
                    matches!(entry.capability, "openroad.flow" | "opensta.timing" | "nextpnr.ice40" | "icepack.bitstream"),
                    "{} lacks an explained {system} package exception",
                    entry.capability
                );
                assert!(
                    recipe.note.contains("no package name to give")
                        || recipe.note.contains("does not carry"),
                    "{}'s {system} note does not explain the missing package",
                    entry.capability
                );
            }
        }
    }

    #[test]
    fn nothing_claims_a_capability_is_required() {
        for entry in installs() {
            for text in [entry.gains, entry.without] {
                let lowered = text.to_ascii_lowercase();
                for word in DEMANDING {
                    assert!(
                        !lowered.contains(word),
                        "{} reads as a demand: {text:?}",
                        entry.capability
                    );
                }
            }
        }
    }

    #[test]
    fn every_entry_says_what_still_works() {
        for entry in installs() {
            assert!(
                entry.without.len() > 20,
                "{} does not say what still works without it",
                entry.capability
            );
        }
    }

    /// Honesty rule 3: a capability the bundled native code already answers names that
    /// counterpart, so the view can never read as though the question were unanswerable.
    #[test]
    fn a_natively_answered_capability_names_its_bundled_path() {
        for entry in installs() {
            let Some(native) = native_for(entry.capability) else {
                continue;
            };
            assert!(
                entry.without.contains(native),
                "{} does not name {native}, which answers it natively",
                entry.capability
            );
        }
    }

    #[test]
    fn nixos_prefers_the_shell_this_repository_provides() {
        for entry in installs() {
            if entry.nixos.packages.is_empty() {
                continue;
            }
            assert!(
                entry.nixos.command.starts_with("nix develop ."),
                "{}'s NixOS answer is not the repository's own shell",
                entry.capability
            );
        }
    }

    #[test]
    fn detects_nixos() {
        let os_release = "BUG_REPORT_URL=\"https://github.com/NixOS/nixpkgs/issues\"\n\
                          BUILD_ID=\"25.05.20250612.3e3afe5\"\n\
                          HOME_URL=\"https://nixos.org/\"\n\
                          ID=nixos\n\
                          LOGO=\"nix-snowflake\"\n\
                          NAME=NixOS\n\
                          PRETTY_NAME=\"NixOS 25.05 (Warbler)\"\n\
                          VERSION=\"25.05 (Warbler)\"\n\
                          VERSION_ID=\"25.05\"\n";
        assert_eq!(detect(os_release), System::NixOs);
    }

    #[test]
    fn detects_arch() {
        let os_release = "NAME=\"Arch Linux\"\n\
                          PRETTY_NAME=\"Arch Linux\"\n\
                          ID=arch\n\
                          BUILD_ID=rolling\n\
                          ANSI_COLOR=\"38;2;23;147;209\"\n\
                          HOME_URL=\"https://archlinux.org/\"\n\
                          LOGO=archlinux-logo\n";
        assert_eq!(detect(os_release), System::Arch);
    }

    #[test]
    fn detects_an_arch_derivative() {
        let os_release = "NAME=\"EndeavourOS\"\n\
                          PRETTY_NAME=\"EndeavourOS\"\n\
                          ID=\"endeavouros\"\n\
                          ID_LIKE=\"arch\"\n\
                          BUILD_ID=rolling\n";
        assert_eq!(detect(os_release), System::Arch);
    }

    #[test]
    fn an_unknown_system_stays_unknown() {
        let os_release = "NAME=\"Debian GNU/Linux\"\n\
                          ID=debian\n\
                          VERSION_ID=\"13\"\n";
        assert_eq!(detect(os_release), System::Other);
        assert_eq!(detect(""), System::Other);
        assert!(install("kicad.sch.erc").is_some());
        assert!(
            install("kicad.sch.erc")
                .expect("the KiCad entry")
                .recipe(System::Other)
                .is_none(),
            "an unrecognised system gets both recipes, not a guessed one"
        );
    }

    #[test]
    fn an_unknown_capability_has_no_entry() {
        assert!(install("fmi.cosimulate").is_none());
        assert!(install("").is_none());
    }
}
