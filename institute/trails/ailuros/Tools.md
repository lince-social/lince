# Tools

**No external tool is needed for Commodity.** `ailuros_native_bench`,
`ailuros_component_behavior`, `ailuros_simulation_detail` and `ailuros_commodity` run on the
bundled native evaluators, with no CAD, compiler, solver or network access. A builder who never
leaves that path is never asked to install anything.

Everything below is optional, and an absent provider is an **unverified comparison, never a
failure**: the native answer stands and the outside opinion is reported as missing.

One exception is worth naming once: stage 14's firmware image. `lince.firmware.rv32i` answers the
firmware question natively, but a board is written with an **image**, and nothing bundled produces
one. Two steps do, and a firmware builder is expected to install both — the download comes with
them: a real Rust toolchain compiles the program (`cargo.build`, with `cargo.vendor` fetching its
locked dependencies once) and an image step turns the ELF that compilation leaves into something
an ESP32 boot ROM loads. **`espflash.save-image` is the preferred image step**, because a board is
written at three places and only espflash supplies the other two — it carries a second stage boot
loader and a partition table for each chip inside its own binary, and `save-image --merge` writes
all three as one image. `esptool.elf2image` remains as the alternative: it converts the ELF and
nothing else, which finishes a project only where something already supplies the boot loader and
the partition table, as an ESP-IDF build does. Commodity still needs nothing at all, and every
other entry below is a comparison.

The same guidance is in the program: the Tools view shows `Install guidance`, `Show install
command`, `Install command` and `Without it` for a capability that is unavailable here, and shows
none of them for one that is available or that the bundled evaluators serve.
`institute/packaging/linux/install-ailuros-tools.sh` prints the same lines in a terminal and does
nothing until it is given `--install`. Every registered capability has an entry there, including
`espflash.save-image`, and the worker's own test asserts that the script and the registry name the
same set, so neither can drift from the other.

## KiCad — `kicad-cli`

| | |
| --- | --- |
| Capabilities | `kicad.sch.erc`, `kicad.sch.netlist`, `kicad.pcb.drc`, `kicad.pcb.ipc2581` |
| For | KiCad's own ERC, netlist export, DRC with schematic parity, and the IPC-2581C delivery |
| Asked for by | stage 10 (schematics), stage 11 (boards), stage 19 (manufacturing) |
| Without it | `lince.sch.erc`, `lince.sch.netlist` and `lince.pcb.drc` answer natively; only the independent comparison, and the IPC-2581C delivery with its readback, wait |
| Arch | `sudo pacman -S --needed kicad` |
| NixOS | `nix develop .#ailuros-tools` |
| Licence | GPL-3.0-or-later, **not bundled** |

`kicad` alone carries `kicad-cli`. `kicad-library`, and the 3D model package beside it, are
separate and optional: Ailuros ships its own project library (`Ailuros.kicad_sym`,
`Ailuros.pretty`) and does not read the stock one. On NixOS, `nix-shell -p kicad ngspice verilog`
is the ad-hoc form and `environment.systemPackages` the permanent one.

## ngspice — `ngspice`

| | |
| --- | --- |
| Capability | `ngspice.batch` |
| For | an independent SPICE operating point and transient |
| Asked for by | stage 13 (circuits), and the reference comparisons |
| Without it | `lince.circuit.operating-point` solves the same circuit with the bundled solver |
| Arch | `sudo pacman -S --needed ngspice` |
| NixOS | `nix develop .#ailuros-tools` |
| Licence | modified BSD with exceptions, **not bundled** |

The exceptions in ngspice's tree need their own review, and a SPICE model file carries its own
terms separately from the simulator.

## Icarus Verilog — `iverilog`, `vvp`

| | |
| --- | --- |
| Capabilities | `icarus.compile`, `icarus.simulate` |
| For | compiling the SystemVerilog sources and running them: an independent logic simulation |
| Asked for by | stage 22 (logic) |
| Without it | `lince.logic.simulate` answers the logic study natively |
| Arch | `sudo pacman -S --needed iverilog` (one package gives both `iverilog` and `vvp`) |
| NixOS | `nix develop .#ailuros-tools` (`verilog` is the attribute that provides both) |
| Licence | GPL (GPL-2.0-or-later), **not bundled** |

## OpenROAD and OpenSTA — `openroad`, `sta`

| | |
| --- | --- |
| Capabilities | `openroad.flow`, `opensta.timing` |
| For | the implementation flow and its static timing analysis |
| Asked for by | stage 23 (silicon) |
| Without it | nothing else depends on them; the silicon stage simply has no comparison to show |
| Arch | **no official package.** Build from upstream — `https://github.com/The-OpenROAD-Project/OpenROAD`, `https://github.com/parallaxsw/OpenSTA` — or read an AUR recipe yourself first |
| NixOS | not in the `ailuros-tools` shell. `nix search nixpkgs openroad` (or `opensta`) says whether your channel has an attribute; otherwise build from upstream |
| Licence | OpenROAD BSD-3-Clause, OpenSTA GPL-3.0-only, both **not bundled** |

No package name is given for Arch because this repository has verified none. The process kit,
standard cell library, memory blocks, timing data, rule decks and any foundry agreement are each
separate rights items, reviewed on their own.

## The Rust toolchain — `cargo`

| | |
| --- | --- |
| Capability | `cargo.build` |
| For | the firmware image for the selected board profile |
| Asked for by | stage 14 (firmware) |
| Without it | `lince.firmware.rv32i` answers natively and Commodity asks for no build, but the flashable image itself comes only from a real toolchain |
| Arch | `sudo pacman -S --needed rust` (or `rustup` when a board profile pins a toolchain) |
| NixOS | `nix develop .#ailuros-rust` (rustup and the ESP toolchain) |
| Licence | MIT OR Apache-2.0, redistribution permitted |

Stage 14 also wants the bare-metal target: `rustup target add riscv32imc-unknown-none-elf`.
Permission to distribute a binary is not the same as supplying its buildable source, and a
device's boot ROM and vendor firmware are separate items with their own update authority.

## The dependency fetch — `cargo vendor`

| | |
| --- | --- |
| Capability | `cargo.vendor` |
| For | the vendored dependency set an offline build resolves from, made by `cargo vendor --locked --versioned-dirs` as its own isolated job |
| Asked for by | stage 14 (firmware), once per locked graph |
| Without it | a firmware build has no vendored directory to resolve from and says so, naming this step; nothing else is affected |
| Arch | `sudo pacman -S --needed rust` (no package of its own: the same Cargo serves both steps) |
| NixOS | `nix develop .#ailuros-rust` (no attribute of its own either) |
| Licence | MIT OR Apache-2.0, redistribution permitted — the packages it fetches carry their own |

**This is the one job Lince grants a network**, and the only one. The grant has two halves, both
declared by this one capability, because either alone would leave the job unable to fetch rather
than confined: it keeps this program's network namespace instead of an empty one, and its
system-call filter admits exactly `socket`, `connect` and `bind`. `listen`, `accept` and `accept4`
stay refused — a dependency fetch never accepts an inbound connection. Everything else about it is
a confined job exactly like the others — the same ceilings, a staging tree it alone writes and that goes with the job, declared
read-only paths and nothing outside them, no `$HOME`, and a `CARGO_HOME` inside staging, so no
registry token can be read and none can be written. The grant is visible without reading code:
`bounded-tool --network` in `ps`, `interfaces: reachable, as cargo.vendor declares` in the job's
enforcement lines, and "confined, with the network reachable" as its trust.

## The image step — `espflash`

| | |
| --- | --- |
| Capability | `espflash.save-image` |
| For | turning the ELF a build leaves into the whole flashable image: the application, **and** the second stage boot loader and the partition table espflash carries for each chip inside its own binary |
| Asked for by | stage 14 (firmware) |
| Without it | every native check and the whole Commodity path are untouched, and `lince.firmware.rv32i` still answers the firmware question natively; what waits is the flashable image itself, because an ELF is not one and `esptool` alone leaves the boot loader and partition table to be found elsewhere |
| Arch | `sudo pacman -S --needed espflash` (in `extra`) |
| NixOS | `nix develop .#ailuros-tools` (`espflash` is in that shell; `cargo-espflash` resolves in nixpkgs too) |
| Licence | MIT OR Apache-2.0, **not bundled** |

**This is the preferred image route, and `esptool.elf2image` remains as the alternative.** The
reason is the boot loader: `elf2image` produces the application image and nothing else, so the two
other files a board is written with have to be supplied from somewhere, and for a bare-metal Cargo
project nothing supplies them. `espflash save-image --merge` writes the whole flash map in one
run. Use `esptool` where a build already writes all three itself — the ESP-IDF camera project
does — and `espflash` where nothing does.

The command Lince runs is exactly `espflash save-image --chip <chip> --merge --skip-padding
--flash-freq 80mhz <elf> firmware.bin`. Of the three optional flash-configuration flags, two are
not passed because espflash's own defaults already say what the board says — 4 MB, which is this
board's flash, and dual-I/O mode, which is what the board is qualified with. The third is passed,
because the default disagrees: espflash would write 40 MHz, and the board is qualified at 80 MHz.
A 40 MHz header still boots, so this is not a safety fix; it is a truthfulness one. An image whose
header quietly understates the clock of the board that asked for it is a disagreement between the
project and its own artifact, and that is the thing this trail does not accept. The image this
writes is a file; it touches no device. `save-image` has no port, no baud rate and no transport, and the
subcommand that writes a chip is not reachable from it. Installing an image on a board is a
separate matter with separate authorization and separate evidence — the authorized device adapter
— and a produced image is not evidence that anything was installed.

## The alternative image step — `esptool`

| | |
| --- | --- |
| Capability | `esptool.elf2image` |
| For | turning the ELF a build leaves into the **application** image, with the selected board's flash mode, frequency and size in its header. It produces that one image and no boot loader and no partition table |
| Asked for by | stage 14 (firmware), where a build already supplies the other two images |
| Without it | nothing waits: `espflash.save-image` is the preferred route and produces all three images itself. This entry is the alternative, for a build that writes the boot loader and the partition table on its own |
| Arch | `sudo pacman -S --needed esptool` (in `extra`) |
| NixOS | `nix develop .#ailuros-tools` (`esptool` is in that shell, beside `espflash`) |
| Licence | GPL-2.0-or-later, **not bundled** |

This step writes a file and touches no device: no port, no baud rate, no transport, no device
handle. The flash mode, frequency and size are fields of the image header. Writing an image to a
board is a separate matter with separate authorization and separate evidence — the authorized
device adapter, with `espflash` — and a produced image is not evidence that anything was
installed.

## Before anything a tool produces is adopted

Installing a tool is not approving it. `Openness.lingua` asks for each dependency to be reviewed
on its own — its licence, its redistribution status, the libraries and data it reads, and what
its output may be used for — and the Tools view holds the local selection, its verification
against a reference digest and its self-test. Nothing is discovered by a `PATH` scan, and nothing
a tool wrote is published without that review.
