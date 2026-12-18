//! The reviewed espflash invocation (Ailuros 14 Firmware): `espflash save-image --chip <chip>
//! --merge --skip-padding --flash-freq 80mhz --skip-update-check <elf> firmware.bin`.
//!
//! **This is the preferred step that makes a flashable image, and the reason is the boot loader.**
//! A `cargo build` leaves an ELF: a linked program with its sections and symbols, which no ESP32
//! boot ROM can load. Turning that ELF into an application image is only part of the work — a
//! board is written at three places, and two of them are not derived from the ELF at all: the
//! second stage boot loader at offset `0` and the partition table at offset `0x8000`. espflash
//! carries a reviewed copy of both **for each chip, inside its own binary**
//! (`resources/bootloaders/esp32c3-bootloader.bin`, and the default single-application partition
//! table), and `--merge` writes them into the image together with the application at `0x10000`.
//! One run therefore produces the whole flash map, and nothing in this repository has to supply,
//! vendor or reimplement a boot loader.
//!
//! **Why this adapter and not `esptool.elf2image`.** Both are registered and both are real
//! routes. `esptool.elf2image` converts the ELF and nothing else, so the boot loader and the
//! partition table must be supplied from somewhere — `crates/ailuros/src/project/iroh.rs` is
//! where that already works, because an ESP-IDF build writes all three itself. A bare-metal Cargo
//! project has no such build, so `esptool.elf2image` alone cannot complete it. `espflash
//! save-image --merge` can, from espflash's own bundled copies, which is why the C3 project names
//! this capability and keeps the esptool one as the alternative.
//!
//! **It neither opens a port nor writes a device.** `save-image` writes a file and nothing else:
//! the subcommand that writes a chip is `flash`, and it is simply not reachable from here. This
//! adapter has no device handle, no port, no baud rate, no transport and no address, and no
//! argument of it names one; [`crate::launcher`] gives it a network namespace with no interfaces
//! and no readable path outside its own invocation folder. Installation, enrollment and physical
//! activation keep **separate authorization and separate evidence**, through the authorized device
//! adapter in `crates/ailuros` — a produced image is not evidence that anything was installed, and
//! a successful run here says nothing about a board.
//!
//! **Every parameter is a closed set, and there are deliberately few of them.** The chip is the
//! only value a caller selects, as an [`Arg::Choice`] over the chips reviewed here, and the word
//! that travels is this file's own static ([`crate::tool::Invocation::only_fixed_parts`]).
//! `--merge` and `--skip-padding` are fixed words. Of the three optional flash-configuration
//! flags, **one is spelled and two are left at espflash's own defaults**, and the rule is the
//! same for all three: the image header must state what the board profile states, so a flag is
//! passed exactly when the default would disagree with it.
//!
//! - `--flash-size` is **omitted**: it defaults to `FlashSize::_4Mb`, which is exactly the
//!   purchased ESP32-C3-DevKitM-1's in-package flash. With `--skip-padding` it reaches only the
//!   size field of the boot loader header, because nothing is padded to it.
//! - `--flash-mode` is **omitted**: it defaults to `FlashMode::Dio`, the conservative dual-I/O
//!   mode this board is qualified with and the one the ROM loader reads on every C3 module. That
//!   is already what `c3::FLASH_MODE` names.
//! - `--flash-freq 80mhz` **is passed**, because the default is not what the project declares.
//!   `FlashFrequency::_40Mhz` is espflash's `#[default]`, while the board's own qualification in
//!   `crates/ailuros/src/project/c3.rs` names 80 MHz (`FLASH_FREQ`, spelled `80m` there for
//!   `esptool`'s own closed set). Taking the default would ship an image whose header disagrees
//!   with the project that asked for it: the board still boots, because a 40 MHz header reads
//!   correctly on every part, but it reads flash at half the declared clock and nothing in the
//!   artifact says so. A silent disagreement between the declared board and the written image is
//!   the one outcome this trail does not accept, so the word travels.
//!
//! **The spelling is verified, not derived.** `--flash-freq` takes a `clap` `ValueEnum` over
//! `FlashFrequency`, whose variants are written `_40Mhz` and `_80Mhz`; `clap` kebab-cases a
//! variant through `heck`, which drops the leading underscore and puts no word boundary between
//! a digit and the uppercase letter after it, so the accepted word is `80mhz`. That was not
//! inferred from the conversion rule: the enum was rebuilt against `clap` 4.5.24 and the derive
//! itself was asked for its possible values, which answered `80mhz`. All three reviewed espflash
//! releases require `clap` 4.5 — 3.3.0 from 4.5.24, 4.0.1 and 4.1.0 from 4.5.0 — so 4.5.24
//! satisfies every one of them, and all three carry the same `value_enum` over the same enum,
//! with no `#[value(name = ...)]` to spell it differently.
//!
//! **A future rename fails loudly, which is why spelling it is safe.** `clap` answers an
//! unrecognised value with `ErrorKind::InvalidValue`, a non-zero exit and a message naming every
//! value it does accept — `error: invalid value '80MHz' for '--flash-freq <FLASH_FREQ>'
//! [possible values: ..., 80mhz]`. So if a later espflash renames the variant, this adapter stops
//! with espflash's own diagnostic naming the flag, which [`diagnose`] carries back. It cannot
//! quietly write a differently-configured image, and that is the failure direction to prefer over
//! an image that silently understates the board's clock.
//!
//! **What it opens.** espflash is a Rust program linked against the C library and `libudev`
//! (through `serialport`), so [`RUNTIME`] is empty and [`LOADER`](crate::tool::LOADER) is the
//! whole declaration: the dynamic loader, `/lib` and `/usr/lib`. There is no interpreter, no
//! script and no data directory — the boot loaders, the partition table and the flash stubs are
//! compiled into the binary, which is the whole point of using it. The `ailuros-tools` shell's
//! espflash 3.3.0 lives in `/nix/store`, with its loader and libraries in other store paths;
//! nothing here declares those, and [`crate::tool::loaded_readable`] grants exactly the files its
//! own ELF names (the loader, `libc`, `libudev` and what they load), one file each.

use crate::limits::{Limits, MIB, Requirement};
use crate::tool::{Adapter, Arg, Redistribute, Rights, STDERR, STDOUT, supported};

/// The input handle: the linked program a Cargo build left at
/// `target/<triple>/release/<binary>`. It is staged read-only in this invocation's own input
/// folder, like every other input, and its path is the first positional word of `argv`.
pub const ELF: &str = "elf";

/// The one image this invocation writes: the **whole flash map**, from offset `0`, with the boot
/// loader, the partition table and the application in it. `espflash save-image --merge` is what
/// makes it one file, from espflash's own bundled per-chip copies of the first two.
pub const MERGED: &str = "firmware.bin";

/// The chips this adapter was reviewed for: the C3 head, and the retained S3.
pub const CHIPS: &[&str] = &["esp32c3", "esp32s3"];

/// The first byte of an ESP image: the boot ROM's own magic (`ESP_IMAGE_HEADER_MAGIC`). A merged
/// image begins with the boot loader, so it begins with this byte; a file that does not is not an
/// image the ROM loader would accept, whatever its name says.
pub const IMAGE_MAGIC: u8 = 0xE9;

/// The largest flash any reviewed board carries, and therefore the largest image this adapter
/// will read back at all. The **board's own** capacity is the real bound and is checked per image
/// by [`image`], from the board profile; this is the fixed ceiling an adapter must declare.
pub const MAX_FLASH_BYTES: u64 = 32 * MIB;

/// What espflash opens besides its inputs: nothing. It is a Rust binary whose boot loaders,
/// partition table and flash stubs are compiled in, so the dynamic loader and the shared-library
/// directories [`LOADER`](crate::tool::LOADER) already names are the whole declaration, and a
/// build whose loader lives elsewhere gets the files its own ELF names
/// ([`crate::tool::loaded_readable`]). There is no interpreter here and no Python.
pub const RUNTIME: &[&str] = &[];

/// The one variable the image step is given, as a folder inside its own staging tree: `HOME`.
///
/// espflash looks for its configuration file under the user's configuration folder before it does
/// anything else. A confined tool has no `$HOME` and cannot read `/etc/passwd`, so no home folder
/// can be found at all, and 3.3.0 panics on that (`cli/config.rs`, an `unwrap` of
/// `ProjectDirs::from`). An empty home made fresh for the job answers the lookup with "no
/// configuration", which is espflash's own defaults, and a person's own `~/.config/espflash` stays
/// out of reach: nothing in it can change the image.
pub const STAGING_ENVIRONMENT: &[(&str, &str)] = &[("HOME", "home")];

/// `espflash save-image --chip <chip> --merge --skip-padding <elf> firmware.bin`.
pub const SAVE_IMAGE: Adapter = Adapter {
    id: "espflash.save-image",
    program: "espflash",
    // The versions whose `save-image` argument definitions were read in full. `--chip`, `--merge`,
    // `--skip-padding` and `--flash-freq` are spelled identically in all three and the two
    // positionals keep their order (the ELF, then the output), even though 4.1.0 reshuffles which
    // struct declares them; all three carry the per-chip boot loaders this step depends on, and
    // all three resolve the same `clap` 4.5 whose derive accepts `80mhz`.
    reviewed: &["3.3.0", "4.0.1", "4.1.0"],
    arguments: &[
        // The one subcommand this adapter runs. `flash`, `write-bin`, `erase-flash`, `monitor`
        // and every other espflash subcommand — above all every one that reaches a chip — is
        // simply not reachable from here.
        Arg::Word("save-image"),
        Arg::Word("--chip"),
        Arg::Choice {
            name: "chip",
            allowed: CHIPS,
        },
        // The whole reason this capability exists: one file holding the boot loader, the
        // partition table and the application, from espflash's own bundled per-chip copies.
        Arg::Word("--merge"),
        // Without it a merged image is padded with 0xff up to the declared flash capacity, so a
        // 4 MiB board would produce a 4 MiB artifact that is almost all erase pattern. The
        // segments still sit at their real flash offsets; only the tail is left off.
        Arg::Word("--skip-padding"),
        // The one flash-configuration flag that travels, because espflash's default (40 MHz)
        // disagrees with the board profile's declared clock. `--flash-size` and `--flash-mode`
        // are omitted: their defaults already match. See this module's contract.
        Arg::Word("--flash-freq"),
        Arg::Word("80mhz"),
        // espflash otherwise asks crates.io for a newer release on every run (`interval` zero in
        // 3.3.0), and that request is a `socket` call, which the system-call filter answers by
        // ending the process: this job has no network and needs none. Spelled identically in
        // every reviewed release, where it is a global flag.
        Arg::Word("--skip-update-check"),
        // The linked program, staged read-only in this invocation's own input folder. espflash
        // takes the ELF first and the output file second, as positionals.
        Arg::Input(ELF),
        // Relative to the working directory the launcher gives the tool, which is the one folder
        // it may write and the one the launcher adopts from.
        Arg::Output(MERGED),
    ],
    inputs: &[ELF],
    needs: &[
        "espflash itself, which is the step that makes a flashable image: a build leaves an ELF, \
         and only this turns it into an image an ESP32 boot ROM loads. It is also the only step \
         in this chain that carries a second stage boot loader and a partition table, one \
         reviewed copy per chip, compiled into its own binary. Anyone building firmware is \
         expected to install it, and the download is expected with it",
        "the linked program a Cargo build left at target/<triple>/release/<binary>, staged \
         read-only as this invocation's one input",
        "nothing else at run time: no interpreter, no script, no data directory. The boot \
         loaders, the default partition table and the flash stubs are inside the program",
        "an empty home folder inside its own staging tree, where it finds no configuration file: \
         it will not start without one, and a person's own is never read",
    ],
    runtime: RUNTIME,
    stdout: STDOUT,
    stderr: STDERR,
    from_stdout: None,
    unsupported: supported,
    outputs: &[MERGED],
    max_output_bytes: MAX_FLASH_BYTES,
    validate,
    diagnose,
    exit_code_violations: false,
    limits: Limits::LABORATORY,
    requirement: Requirement::Confined,
    rights: Rights {
        licence: "MIT OR Apache-2.0",
        redistribute: Redistribute::NotBundled,
        notes: "espflash is dual-licensed MIT or Apache-2.0 and redistribution is permitted; \
                Lince still ships no copy and the builder selects a local installation. The boot \
                loader and partition table it carries are Espressif's own build products, \
                reviewed as part of espflash and not rebuilt here, and the image format it \
                writes is the boot ROM's — that ROM is a purchased device's own part with its \
                own update authority",
    },
    note: "it writes a file and nothing else: no port, no baud rate, no transport and no device \
           handle, and the subcommand that writes a chip is not reachable from here. The image \
           it writes is the whole flash map, including the boot loader and partition table it \
           carries itself; writing it to a board stays with the authorized device adapter, which \
           has its own authorization and its own evidence",
};

/// The adapter's own shape check, against the largest flash any reviewed board carries. A board's
/// real capacity is narrower, and [`image`] takes it: the firmware trail checks the image against
/// the selected profile before it records an artifact.
pub fn validate(name: &str, bytes: &[u8]) -> Result<(), String> {
    image(name, bytes, MAX_FLASH_BYTES)
}

/// The merged image, checked before anything is adopted: the name this adapter writes, bytes that
/// are there, a size the board's flash can hold, and the magic the boot ROM reads first.
///
/// `flash_bytes` is the board profile's own capacity. An image larger than the flash it would be
/// written to is refused here rather than at the chip, which is the whole point of checking it
/// before adoption. A merged image may be exactly the size of the flash — `--skip-padding` is why
/// it usually is not — so the bound is inclusive.
pub fn image(name: &str, bytes: &[u8], flash_bytes: u64) -> Result<(), String> {
    if name != MERGED {
        return Err(format!(
            "{name} is not the image this step produces ({MERGED})"
        ));
    }
    if bytes.is_empty() {
        return Err(format!("{name} is empty"));
    }
    if bytes.len() as u64 > flash_bytes {
        return Err(format!(
            "{name} is {} bytes, past the {flash_bytes} bytes of flash this board declares",
            bytes.len()
        ));
    }
    // A merged image starts with the second stage boot loader, and the boot ROM reads its magic
    // byte first. A file without it is not an image, whatever produced it.
    if bytes[0] != IMAGE_MAGIC {
        return Err(format!(
            "{name} begins with 0x{:02x}, not the ESP image magic 0x{IMAGE_MAGIC:02x}",
            bytes[0]
        ));
    }
    Ok(())
}

/// What a Tools view is shown of one validated image: its size and the magic it carried.
/// Read-only and after validation, never a reason to adopt.
pub fn diagnose(name: &str, bytes: &[u8]) -> Vec<String> {
    let first = bytes.first().copied().unwrap_or_default();
    vec![format!(
        "{name}: {} bytes of merged flash image, first byte 0x{first:02x}",
        bytes.len()
    )]
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_merged_image_step_names_no_device_and_its_one_parameter_is_a_closed_set() {
        assert_eq!(SAVE_IMAGE.program, "espflash");
        // Nothing here is a device operation: no port, no baud rate, no write, no erase, and the
        // one subcommand is the one that writes a file.
        for arg in SAVE_IMAGE.arguments {
            if let Arg::Word(word) = arg {
                assert!(
                    !word.contains("port")
                        && !word.contains("baud")
                        && !word.contains("write")
                        && !word.contains("erase")
                        && !word.contains("monitor"),
                    "{word}"
                );
            }
        }
        assert!(SAVE_IMAGE.arguments.contains(&Arg::Word("save-image")));
        // The one word that closes the boot loader and partition table hole.
        assert!(SAVE_IMAGE.arguments.contains(&Arg::Word("--merge")));
        assert!(SAVE_IMAGE.arguments.contains(&Arg::Word("--skip-padding")));
        assert!(SAVE_IMAGE.arguments.contains(&Arg::Output(MERGED)));
        assert!(SAVE_IMAGE.arguments.contains(&Arg::Input(ELF)));
        // Exactly one flash-configuration flag travels, and it is the clock: espflash's default
        // mode and size already match the board, and its default clock does not. The value is the
        // verified `clap` spelling of `FlashFrequency::_80Mhz`. See the module header.
        assert!(SAVE_IMAGE.arguments.contains(&Arg::Word("--flash-freq")));
        assert!(SAVE_IMAGE.arguments.contains(&Arg::Word("80mhz")));
        let configured: Vec<&str> = SAVE_IMAGE
            .arguments
            .iter()
            .filter_map(|arg| match arg {
                Arg::Word(word) if word.contains("flash") => Some(*word),
                _ => None,
            })
            .collect();
        assert_eq!(configured, ["--flash-freq"]);
        // One closed set, and nothing else a caller could put a word into.
        let choices: Vec<(&str, &[&str])> = SAVE_IMAGE
            .arguments
            .iter()
            .filter_map(|arg| match arg {
                Arg::Choice { name, allowed } => Some((*name, *allowed)),
                _ => None,
            })
            .collect();
        assert_eq!(choices, [("chip", CHIPS)]);
        assert!(!SAVE_IMAGE.needs_network());
        assert!(!SAVE_IMAGE.runs_what_it_writes());
        assert!(!SAVE_IMAGE.stages_a_tree());
    }

    #[test]
    fn the_merged_image_is_validated_by_name_size_and_magic_before_anything_is_adopted() {
        let merged = [&[IMAGE_MAGIC][..], &[0xffu8; 1023]].concat();
        assert!(image(MERGED, &merged, 4 * MIB).is_ok());
        // Exactly the flash it would be written to is admitted; one byte more is not.
        assert!(image(MERGED, &merged, 1024).is_ok());
        assert!(
            image(MERGED, &merged, 1023)
                .expect_err("past the flash")
                .contains("past the 1023 bytes of flash")
        );
        // The magic the boot ROM reads first.
        assert!(
            image(MERGED, &[0x11; 64], 4 * MIB)
                .expect_err("no magic")
                .contains("ESP image magic")
        );
        assert!(
            image(MERGED, &[], 4 * MIB)
                .expect_err("empty")
                .contains("is empty")
        );
        // A name this step does not produce is refused by name, not validated loosely.
        assert!(
            image("head.bin", &merged, 4 * MIB)
                .expect_err("an unknown name")
                .contains("is not the image this step produces")
        );
        // The adapter's own check is the same one, against the largest reviewed flash.
        assert!(validate(MERGED, &merged).is_ok());
        assert!(validate(MERGED, &[0x00; 8]).is_err());
        assert_eq!(diagnose(MERGED, &merged).len(), 1);
    }
}
