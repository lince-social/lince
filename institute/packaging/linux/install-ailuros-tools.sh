#!/usr/bin/env bash
# None of these tools is needed for Commodity: Ailuros's native bench, component behavior,
# simulation detail and commodity stages run on the bundled evaluators, with no CAD, compiler,
# solver or network. An absent tool is an unverified comparison, never a failure, so this script
# only ever prints what a builder could install; it acts only when asked with --install.
# One exception, named once: stage 14's flashable image needs a real Rust toolchain
# (cargo.build with cargo.vendor; cargo.test runs the controller's own tests) and esptool, because nothing bundled produces an image;
# everything else here stays an optional comparison.
set -euo pipefail

fail() {
    printf '%s\n' "$*" >&2
    exit 1
}

self=${0##*/}

usage() {
    cat <<USAGE
$self — what to install for one of Ailuros's optional external tools, on this system.

    $self [--install] <capability>...
    $self [--install] --all
    $self --list

Capabilities:
    kicad.sch.erc        KiCad's own electrical rules check
    kicad.sch.netlist    KiCad's own netlist export
    kicad.pcb.drc        KiCad's own design rules check
    kicad.pcb.ipc2581    KiCad's IPC-2581C fabrication export
    ngspice.batch        an independent SPICE operating point and transient
    icarus.elaborate    Design-only elaboration
    icarus.compile       Icarus Verilog compiles the SystemVerilog sources
    icarus.simulate      Icarus Verilog runs the compiled program
    yosys.synthesize     Yosys synthesis for iCE40
    nextpnr.ice40        HX8K placement, routing and timing
    icepack.bitstream    IceStorm file conversion
    openroad.flow        OpenROAD's implementation flow (stage 23)
    opensta.timing       OpenSTA's static timing analysis (stage 23)

    On x86_64 Linux, prepare the offline pair from the repository with
    nix run .#ailuros-silicon -- /path/to/new-folder
    Select the resulting openroad and sta programs in Tools.

    Other providers
    cargo.build          the Rust toolchain for a firmware image (stage 14)
    cargo.vendor         the dependency fetch an offline firmware build resolves from (stage 14)
    cargo.metadata       the offline dependency graph and enabled firmware features
    cargo.test           the controller's own tests, run on this computer (stage 14)
    esptool.elf2image    the ELF a build leaves turned into an application image (stage 14)
    espflash.save-image  the preferred image step: it carries the second stage boot loader
                         and the partition table nothing else here produces (stage 14)

Without --install nothing is run: the plan is printed and you decide. The command lines printed
are the ones this repository's Tools view shows, and Lince never runs them for you.
USAGE
}

capabilities() {
    printf '%s\n' kicad.sch.erc kicad.sch.netlist kicad.pcb.drc kicad.pcb.ipc2581 \
        ngspice.batch icarus.elaborate icarus.compile icarus.simulate yosys.synthesize nextpnr.ice40 icepack.bitstream openroad.flow opensta.timing cargo.build \
        cargo.vendor cargo.test cargo.metadata esptool.elf2image espflash.save-image
}

# The system, from the distribution's own description. An unknown one is said to be unknown; it is
# never guessed into one of the two this script writes recipes for.
detect_system() {
    local release=/etc/os-release line key value word id= like=
    if [[ ! -r $release ]]; then
        return 0
    fi
    # Read, never source: this file is a description of the distribution, not a script to run.
    while IFS= read -r line; do
        if [[ $line == '#'* || $line != *=* ]]; then
            continue
        fi
        key=${line%%=*}
        value=${line#*=}
        value=${value%\"}
        value=${value#\"}
        value=${value%\'}
        value=${value#\'}
        case $key in
            ID) id=$value ;;
            ID_LIKE) like=$value ;;
        esac
    done < "$release"
    for word in $id $like; do
        case $word in
            nixos) printf 'nixos\n'; return 0 ;;
            arch) printf 'arch\n'; return 0 ;;
        esac
    done
}

program_of() {
    case $1 in
        kicad.sch.erc|kicad.sch.netlist|kicad.pcb.drc|kicad.pcb.ipc2581) printf 'kicad-cli\n' ;;
        ngspice.batch) printf 'ngspice\n' ;;
        nextpnr.ice40) printf 'nextpnr-ice40\n' ;;
        icepack.bitstream) printf 'icepack\n' ;;
        icarus.elaborate|icarus.compile) printf 'iverilog\n' ;;
        icarus.simulate) printf 'vvp\n' ;;
        yosys.synthesize) printf 'yosys\n' ;;
        openroad.flow) printf 'openroad\n' ;;
        opensta.timing) printf 'sta\n' ;;
        cargo.build|cargo.vendor|cargo.test|cargo.metadata) printf 'cargo\n' ;;
        esptool.elf2image) printf 'esptool\n' ;;
        espflash.save-image) printf 'espflash\n' ;;
        *) fail "$1 is not a capability this build has an adapter for. Try --list." ;;
    esac
}

without_of() {
    case $1 in
        kicad.sch.erc) printf 'lince.sch.erc checks the schematic natively.\n' ;;
        kicad.sch.netlist) printf 'lince.sch.netlist derives the netlist natively.\n' ;;
        kicad.pcb.drc) printf 'lince.pcb.drc checks the board natively.\n' ;;
        kicad.pcb.ipc2581)
            printf 'every native check stands; only the delivery and its readback wait.\n' ;;
        ngspice.batch)
            printf 'lince.circuit.operating-point solves the circuit natively.\n' ;;
        nextpnr.ice40) printf 'Simulation and synthesis remain readable. Routing remains open.\n' ;;
        icepack.bitstream) printf 'Routing remains readable. Bitstream conversion remains open.\n' ;;
        icarus.elaborate|icarus.compile|icarus.simulate)
            printf 'lince.logic.simulate answers the logic study natively.\n' ;;
        yosys.synthesize) printf 'Simulation evidence remains readable. Synthesis remains open.\n' ;;
        openroad.flow|opensta.timing)
            printf 'no other stage depends on it; the silicon comparison is simply absent.\n' ;;
        cargo.build)
            printf 'lince.firmware.rv32i answers natively, but only a real toolchain produces the image stage 14 flashes.\n' ;;
        cargo.vendor)
            printf 'every native check and the whole Commodity path stand; a firmware build then has no vendored directory to resolve from and says so, naming this step.\n' ;;
        cargo.metadata)
            printf 'saved graphs and manual reviews remain available, a fresh resolution waits.\n' ;;
        cargo.test)
            printf 'every native check and the whole Commodity path stand, and the emulation and the target build still run; only the host-test result waits, and says so.\n' ;;
        esptool.elf2image)
            printf 'every native check stands and lince.firmware.rv32i still answers natively; what waits is the flashable image itself, because an ELF is not one.\n' ;;
        espflash.save-image)
            printf 'every native check stands and lince.firmware.rv32i still answers natively; what waits is the image a board is written with, which no other step here produces whole.\n' ;;
    esac
}

# The Arch packages for one capability. Empty output means Arch's official repositories have none,
# and no name is invented to fill the gap.
arch_packages() {
    case $1 in
        kicad.sch.erc|kicad.sch.netlist|kicad.pcb.drc|kicad.pcb.ipc2581) printf 'kicad\n' ;;
        ngspice.batch) printf 'ngspice\n' ;;
        yosys.synthesize) printf 'yosys\n' ;;
        icarus.elaborate|icarus.compile|icarus.simulate) printf 'iverilog\n' ;;
        cargo.build|cargo.vendor|cargo.test|cargo.metadata) printf 'rust\n' ;;
        esptool.elf2image) printf 'esptool\n' ;;
        espflash.save-image) printf 'espflash\n' ;;
        nextpnr.ice40|icepack.bitstream|openroad.flow|opensta.timing) : ;;
    esac
}

arch_note() {
    case $1 in
        nextpnr.ice40) printf '%s\n' 'Use the nextpnr-0.8 tag at https://github.com/YosysHQ/nextpnr for iCE40.' ;;
        icepack.bitstream) printf '%s\n' 'Use IceStorm f31c39cc2eadd0ab7f29f34becba1348ae9f8721 at https://github.com/YosysHQ/icestorm.' ;;
        kicad.*)
            printf '%s\n' 'kicad alone carries kicad-cli. kicad-library, and the 3D model package beside it, are separate and optional: Ailuros ships its own project library.' ;;
        ngspice.batch)
            printf '%s\n' 'the ngspice package carries the program the adapter runs.' ;;
        yosys.synthesize) printf '%s\n' 'Choose a reviewed Yosys version with the iCE40 library.' ;;
        icarus.*)
            printf '%s\n' 'one iverilog package provides both iverilog and vvp.' ;;
        cargo.build)
            printf '%s\n' 'rust and rustup are both in extra; take rustup when a board profile pins a toolchain. Stage 14 also wants: rustup target add riscv32imc-unknown-none-elf' ;;
        cargo.vendor)
            printf '%s\n' 'no package of its own: cargo vendor is part of the same Cargo cargo.build uses, so whichever of rust or rustup is already installed serves both steps.' ;;
        cargo.metadata)
            printf '%s\n' 'The Rust toolchain includes Cargo metadata. A resolution uses a local vendor directory.' ;;
        cargo.test)
            printf '%s\n' 'no package of its own: cargo test is part of the same Cargo cargo.build uses, so whichever of rust or rustup is already installed serves it too.' ;;
        esptool.elf2image)
            printf '%s\n' 'esptool is in extra and carries the esptool program this adapter runs. espflash is in extra too and is a separate matter: writing an image to a board goes through the authorized device adapter, never through a build or an image job.' ;;
        espflash.save-image)
            printf '%s\n' 'espflash is in extra. It is the preferred image step because save-image --merge carries the second stage boot loader and the partition table from its own bundled copies, which nothing else in this chain produces. The same program can write a board, which is a separate matter: that goes through the authorized device adapter, never through an image job.' ;;
        openroad.flow)
            printf '%s\n' 'OpenROAD is not in the official repositories, so there is no package name to give: build it from https://github.com/The-OpenROAD-Project/OpenROAD following its own instructions, or read an AUR recipe yourself first.' ;;
        opensta.timing)
            printf '%s\n' 'OpenSTA is not in the official repositories either: build it from https://github.com/parallaxsw/OpenSTA, or read an AUR recipe yourself first. The program the adapter runs is named sta.' ;;
        *) : ;;
    esac
}

nixos_note() {
    case $1 in
        nextpnr.ice40) printf '%s\n' 'nix shell nixpkgs#nextpnr with a revision providing nextpnr-ice40 0.8.' ;;
        icepack.bitstream) printf '%s\n' 'nix shell nixpkgs#icestorm with the reviewed IceStorm revision.' ;;
        yosys.synthesize) printf '%s\n' 'nix shell nixpkgs#yosys' ;;
        kicad.*|ngspice.batch|icarus.*)
            printf '%s\n' 'nix develop .#ailuros-tools from this repository provides kicad, ngspice, verilog and esptool, and changes nothing on your system. Ad hoc: nix-shell -p kicad ngspice verilog. Permanently: environment.systemPackages = with pkgs; [ kicad ngspice verilog ]; then sudo nixos-rebuild switch. verilog is the attribute that provides iverilog and vvp.' ;;
        cargo.build)
            printf '%s\n' 'nix develop .#ailuros-rust carries rustup and the ESP toolchain. Ad hoc: nix-shell -p rustup. Permanently: environment.systemPackages = with pkgs; [ rustup ]; then sudo nixos-rebuild switch. Stage 14 also wants: rustup target add riscv32imc-unknown-none-elf' ;;
        cargo.vendor)
            printf '%s\n' 'nix develop .#ailuros-rust carries the same Cargo cargo.build uses, so no attribute of its own is taken. Ad hoc: nix-shell -p rustup.' ;;
        cargo.metadata)
            printf '%s\n' 'nix develop .#ailuros-rust includes Cargo metadata. A resolution uses a local vendor directory.' ;;
        cargo.test)
            printf '%s\n' 'nix develop .#ailuros-rust carries the same Cargo cargo.build uses, so no attribute of its own is taken. Ad hoc: nix-shell -p rustup.' ;;
        espflash.save-image)
            printf '%s\n' 'nix develop .#ailuros-tools carries espflash beside esptool, kicad, ngspice and verilog, and changes nothing on your system. Ad hoc: nix-shell -p espflash. Permanently: environment.systemPackages = with pkgs; [ espflash ]; then sudo nixos-rebuild switch. cargo-espflash resolves too and belongs to the installation step, which is authorized separately.' ;;
        esptool.elf2image)
            printf '%s\n' 'nix develop .#ailuros-tools carries esptool beside kicad, ngspice and verilog, and changes nothing on your system. Ad hoc: nix-shell -p esptool. Permanently: environment.systemPackages = with pkgs; [ esptool ]; then sudo nixos-rebuild switch. espflash and cargo-espflash resolve under those names and belong to the installation step, which is authorized separately.' ;;
        openroad.flow|opensta.timing)
            printf '%s\n' 'the ailuros-tools shell does not carry it. nix search nixpkgs openroad (or opensta) says whether your channel has an attribute; if it does not, build from upstream. This repository pins no attribute it has not checked.' ;;
    esac
}

describe() {
    local capability=$1 packages
    printf '\n%s (%s)\n' "$capability" "$(program_of "$capability")"
    printf '  without it: %s\n' "$(without_of "$capability")"
    case $system in
        arch)
            packages=$(arch_packages "$capability")
            if [[ -n $packages ]]; then
                printf '  would run:  sudo pacman -S --needed %s\n' "$packages"
            else
                printf '  would run:  nothing — Arch has no official package for it.\n'
            fi
            printf '  note:       %s\n' "$(arch_note "$capability")"
            ;;
        nixos)
            printf '  would run:  nothing — on NixOS a shell is the answer, not a mutation.\n'
            printf '  note:       %s\n' "$(nixos_note "$capability")"
            ;;
    esac
}

system=$(detect_system)
install=0
all=0
wanted=()

while (( $# )); do
    case $1 in
        --install) install=1 ;;
        --all) all=1 ;;
        --list) usage; exit 0 ;;
        -h|--help) usage; exit 0 ;;
        -*) fail "Unknown option $1. Try --help." ;;
        *) wanted+=("$1") ;;
    esac
    shift
done

if (( ! all )) && (( ${#wanted[@]} == 0 )); then
    usage
    exit 0
fi

if (( all )); then
    mapfile -t wanted < <(capabilities)
fi

for capability in "${wanted[@]}"; do
    program_of "$capability" >/dev/null
done

case $system in
    arch)
        printf '%s\n' 'Arch Linux. None of this is needed for Commodity.'
        ;;
    nixos)
        printf '%s\n' 'NixOS. None of this is needed for Commodity.'
        ;;
    *)
        fail "This script writes recipes for Arch Linux and NixOS only, and your /etc/os-release
says neither. Nothing is missing on your system: Commodity needs no external tool, and an absent
tool is an unverified comparison. Your distribution's own packages for kicad, ngspice, iverilog,
esptool and a Rust toolchain are what the Tools view's guidance would name."
        ;;
esac

for capability in "${wanted[@]}"; do
    describe "$capability"
done

if (( ! install )); then
    printf '\n%s\n' 'Printed only. Add --install to act on it.'
    exit 0
fi

if [[ $system == nixos ]]; then
    printf '\n%s\n' 'Nothing was installed. On NixOS the answer is a shell, not a changed system:

    nix develop .#ailuros-tools

from this repository gives kicad, ngspice, verilog and esptool for as long as the shell is open.
For the firmware toolchain of stage 14, nix develop .#ailuros-rust. Put the packages in
environment.systemPackages yourself if you want them permanently.'
    exit 0
fi

command -v pacman >/dev/null || fail 'Arch package management was not found.'

packages=()
for capability in "${wanted[@]}"; do
    mapfile -t -O "${#packages[@]}" packages < <(arch_packages "$capability")
done
if (( ${#packages[@]} == 0 )); then
    fail 'None of the capabilities you named has an official Arch package. Nothing was run.'
fi

mapfile -t packages < <(printf '%s\n' "${packages[@]}" | sort -u)
printf '\n%s\n' "Installing: ${packages[*]}"
if (( EUID == 0 )); then
    pacman -S --needed "${packages[@]}"
else
    sudo -- pacman -S --needed "${packages[@]}"
fi
printf '%s\n' 'Installed. Select each installation by hand in the Tools view, verify it against a
reference digest and run its self-test before it may run anything; a tool is never discovered by
a PATH scan.'
