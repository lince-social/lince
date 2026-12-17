//! The reviewed esptool invocation (Ailuros 14 Firmware): `esptool --chip <chip> elf2image
//! --flash_mode <mode> --flash_freq <freq> --flash_size <size> --output <image> <elf>`.
//!
//! **This is one of the two steps that make a flashable image, and it is the alternative.**
//! `cargo build` produces an ELF: a linked program with its sections and symbols, which no ESP32
//! boot ROM can load. `elf2image` turns that ELF into the image format the ROM loader reads — the
//! header with the chip, the flash mode, the flash frequency and the flash size, the segment
//! table, and the checksum over it. It is Espressif's own tool, run as itself: nothing here
//! reimplements an image format.
//!
//! **Which route to prefer, and why.** [`crate::tool::espflash`] is preferred, and the reason is
//! the boot loader. A board is written at three places, and `elf2image` produces exactly one of
//! them — the application image. The second stage boot loader at offset `0` and the partition
//! table at offset `0x8000` are not derived from the ELF at all, and no `elf2image` run can make
//! them: they have to be **supplied**. `espflash save-image --merge` carries a reviewed copy of
//! both, per chip, inside its own binary, and writes the whole flash map in one run, so a
//! bare-metal Cargo project needs nothing else. This adapter stays registered because it is
//! already proven where the two extra files really are supplied: an ESP-IDF build writes all
//! three itself, which is what `crates/ailuros/src/project/iroh.rs` adopts. Use it when something
//! else produces the boot loader and the partition table; use `espflash.save-image` when nothing
//! does, which is the C3 project's case.
//!
//! **It neither flashes nor touches a device.** This adapter writes a file and nothing else. It
//! has no device handle, no port, no baud rate, no transport and no address to write to, and no
//! argument of it names one; [`crate::launcher`] gives it a network namespace with no interfaces
//! and no readable path outside its own invocation folder. Installation, enrollment and physical
//! activation keep **separate authorization and separate evidence**, through the authorized device
//! adapter in `crates/ailuros` — a produced image is not evidence that anything was installed, and
//! a successful run here says nothing about a board. The `--flash_mode`, `--flash_freq` and
//! `--flash_size` words are fields of the image header, written into the file; they are not a
//! device operation, and the one tool that would write them to a chip (`espflash`) stays with that
//! adapter, as `crates/ailuros/src/project/c3.rs` already records.
//!
//! **Every parameter is a closed set.** The chip, the mode, the frequency and the size each reach
//! `argv`, so each is an [`Arg::Choice`] over the values reviewed here and the word that travels
//! is this file's own static ([`crate::tool::Invocation::only_fixed_parts`]). A caller selects;
//! it never writes.
//!
//! **What it opens.** As packaged, esptool is a Python application on both systems this build
//! writes guidance for — Arch's `esptool` in `extra`, and nixpkgs' `esptool` — so the installed
//! entry point is a console script whose first line names an interpreter, and the kernel opens
//! that interpreter for execution before esptool's own first instruction. [`RUNTIME`] names
//! the interpreter; the standard library and the installed `esptool` module sit under `/usr/lib`,
//! which [`LOADER`](crate::tool::LOADER) already covers. A standalone build of esptool needs
//! nothing beyond the loader, and the extra entries are simply absent then
//! ([`readable_here`](crate::tool::readable_here) drops a path this host does not have). An
//! under-declared path here shows up as the tool failing to start, which is the safe direction: a
//! NixOS installation under `/nix/store` is not declared, exactly as for every other adapter in
//! this directory, and a builder on that system runs it from the `ailuros-tools` shell.

use crate::limits::{Limits, MIB, Requirement};
use crate::tool::{Adapter, Arg, Redistribute, Rights, STDERR, STDOUT, supported};

/// The input handle: the linked program a Cargo build left at
/// `target/<triple>/release/<binary>`. It is staged read-only in this invocation's own input
/// folder, like every other input, and its path is the last word of `argv`.
pub const ELF: &str = "elf";

/// The application image this invocation writes, by the name the firmware trail records and
/// installs at offset `0x10000` (`crates/ailuros/src/project/c3.rs`, `APPLICATION`).
pub const APPLICATION: &str = "head.bin";
/// The second stage boot loader, installed at offset `0`.
pub const BOOTLOADER: &str = "bootloader.bin";
/// The partition table, installed at offset `0x8000`.
pub const PARTITION_TABLE: &str = "partition-table.bin";

/// The three images a C3 installation is made of, in installation order, and the only names
/// [`image`] accepts: anything else is refused by name rather than validated loosely.
///
/// **One `elf2image` run writes one of them** — the application image, which is what the ELF a
/// build produced becomes. The boot loader and the partition table are not derived from that ELF
/// and no `elf2image` run can produce them: they have to be supplied, either by a build that
/// writes all three itself (the ESP-IDF path in `crates/ailuros/src/project/iroh.rs`) or by
/// `espflash save-image --merge`, which carries a reviewed copy of each per chip
/// ([`crate::tool::espflash`], the preferred route). Validating all three here keeps one reviewed
/// check for every image a board is written with, whichever step produced it.
pub const IMAGES: [&str; 3] = [BOOTLOADER, PARTITION_TABLE, APPLICATION];

/// The chips this adapter was reviewed for: the C3 head, and the retained S3.
pub const CHIPS: &[&str] = &["esp32c3", "esp32s3"];
/// The flash read modes an image header may declare.
pub const MODES: &[&str] = &["dio", "qio", "dout", "qout"];
/// The flash clock frequencies an image header may declare.
pub const FREQUENCIES: &[&str] = &["40m", "80m"];
/// The flash capacities an image header may declare. A board profile's own
/// `minimum_flash_bytes` is what selects one, never a free value.
pub const SIZES: &[&str] = &["4MB", "8MB", "16MB", "32MB"];

/// The first byte of an ESP image: the boot ROM's own magic
/// (`ESP_IMAGE_HEADER_MAGIC`). A file that does not begin with it is not an image the ROM loader
/// would accept, whatever its name says.
pub const IMAGE_MAGIC: u8 = 0xE9;

/// The first two bytes of a partition table entry (`0xAA50`, little-endian), and the size of one
/// entry. A partition table is a sequence of these, not an ESP image, so it carries neither
/// [`IMAGE_MAGIC`] nor an image header.
pub const PARTITION_MAGIC: [u8; 2] = [0xAA, 0x50];
pub const PARTITION_ENTRY_BYTES: usize = 32;

/// The largest flash any reviewed board carries, and therefore the largest image this adapter
/// will read back at all. The **board's own** capacity is the real bound and is checked per
/// image by [`image`], from the board profile; this is the fixed ceiling an adapter must declare.
pub const MAX_FLASH_BYTES: u64 = 32 * MIB;

/// What esptool opens besides its inputs. See the module header: the packaged entry point is a
/// Python console script, so the interpreter is named here; the standard library and the
/// installed module sit under `/usr/lib`, which the loader set already covers.
pub const RUNTIME: &[&str] = &[
    "/usr/bin/python3",
    "/usr/bin/python",
    "/usr/local/bin/python3",
];

/// `esptool --chip <chip> elf2image --flash_mode <mode> --flash_freq <freq> --flash_size <size>
/// --output head.bin <elf>`.
pub const ELF2IMAGE: Adapter = Adapter {
    id: "esptool.elf2image",
    program: "esptool",
    reviewed: &["4.7.0", "4.8.1", "5.0.0"],
    arguments: &[
        Arg::Word("--chip"),
        Arg::Choice {
            name: "chip",
            allowed: CHIPS,
        },
        // The one subcommand this adapter runs. Every other esptool subcommand — and every one
        // that writes to a chip above all — is simply not reachable from here.
        Arg::Word("elf2image"),
        Arg::Word("--flash_mode"),
        Arg::Choice {
            name: "flash_mode",
            allowed: MODES,
        },
        Arg::Word("--flash_freq"),
        Arg::Choice {
            name: "flash_freq",
            allowed: FREQUENCIES,
        },
        Arg::Word("--flash_size"),
        Arg::Choice {
            name: "flash_size",
            allowed: SIZES,
        },
        Arg::Word("--output"),
        // Relative to the working directory the launcher gives the tool, which is the one folder
        // it may write and the one the launcher adopts from.
        Arg::Output(APPLICATION),
        // The linked program, staged read-only in this invocation's own input folder.
        Arg::Input(ELF),
    ],
    inputs: &[ELF],
    needs: &[
        "esptool itself, which is the step that makes a flashable image: a build leaves an ELF, \
         and only this turns it into the image an ESP32 boot ROM loads. Anyone building firmware \
         is expected to install it, and the download is expected with it",
        "the linked program a Cargo build left at target/<triple>/release/<binary>, staged \
         read-only as this invocation's one input",
        "a Python interpreter, when the installation is the packaged Python application that \
         Arch and nixpkgs both ship; a standalone build needs nothing beyond the loader",
        "the board profile's own flash capacity, which selects the --flash_size word: the \
         capacity is read from the profile and matched against a closed set, never written by a \
         caller",
    ],
    runtime: RUNTIME,
    stdout: STDOUT,
    stderr: STDERR,
    from_stdout: None,
    unsupported: supported,
    outputs: &[APPLICATION],
    max_output_bytes: MAX_FLASH_BYTES,
    validate,
    diagnose,
    exit_code_violations: false,
    limits: Limits::LABORATORY,
    requirement: Requirement::Confined,
    rights: Rights {
        licence: "GPL-2.0-or-later",
        redistribute: Redistribute::NotBundled,
        notes: "esptool is distributed under the GNU GPL; Lince ships no copy and the builder \
                selects a local installation. Running it imposes no licence on the firmware it \
                reads, while redistributing the tool or incorporating its code are separate \
                decisions. The image format it writes is the boot ROM's, and that ROM is a \
                purchased device's own part with its own update authority",
    },
    note: "it writes a file and nothing else: no port, no baud rate, no transport and no device \
           handle. The flash mode, frequency and size are fields of the image header, not a \
           device operation; writing an image to a board stays with the authorized device \
           adapter, which has its own authorization and its own evidence",
};

/// The adapter's own shape check, against the largest flash any reviewed board carries. A board's
/// real capacity is narrower, and [`image`] takes it: the firmware trail checks each image against
/// the selected profile before it records an artifact.
pub fn validate(name: &str, bytes: &[u8]) -> Result<(), String> {
    image(name, bytes, MAX_FLASH_BYTES)
}

/// One image, checked before anything is adopted: a name this adapter knows, bytes that are
/// there, a size the board's flash can hold, and the magic its kind carries.
///
/// `flash_bytes` is the board profile's own capacity. An image larger than the flash it would be
/// written to is refused here rather than at the chip, which is the whole point of checking it
/// before adoption.
pub fn image(name: &str, bytes: &[u8], flash_bytes: u64) -> Result<(), String> {
    if !IMAGES.contains(&name) {
        return Err(format!(
            "{name} is not one of the images this step produces ({})",
            IMAGES.join(", ")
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
    if name == PARTITION_TABLE {
        // Not an ESP image: a sequence of 32-byte entries, the first carrying the entry magic.
        if bytes[..PARTITION_MAGIC.len().min(bytes.len())] != PARTITION_MAGIC {
            return Err(format!(
                "{name} does not begin with the partition entry magic 0x{:02x}{:02x}",
                PARTITION_MAGIC[1], PARTITION_MAGIC[0]
            ));
        }
        if bytes.len() % PARTITION_ENTRY_BYTES != 0 {
            return Err(format!(
                "{name} is {} bytes, which is not whole {PARTITION_ENTRY_BYTES}-byte entries",
                bytes.len()
            ));
        }
        return Ok(());
    }
    // The boot loader and the application image are both ESP images, and the boot ROM reads the
    // magic byte first. A file without it is not an image, whatever produced it.
    if bytes[0] != IMAGE_MAGIC {
        return Err(format!(
            "{name} begins with 0x{:02x}, not the ESP image magic 0x{IMAGE_MAGIC:02x}",
            bytes[0]
        ));
    }
    Ok(())
}

/// What a Tools view is shown of one validated image: its size and the magic it carried. Read-only
/// and after validation, never a reason to adopt.
pub fn diagnose(name: &str, bytes: &[u8]) -> Vec<String> {
    let first = bytes.first().copied().unwrap_or_default();
    vec![format!(
        "{name}: {} bytes, first byte 0x{first:02x}",
        bytes.len()
    )]
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_image_step_names_no_device_and_every_parameter_is_a_closed_set() {
        assert_eq!(ELF2IMAGE.program, "esptool");
        // Nothing here is a device operation: no port, no baud rate, no write, no erase, and the
        // one subcommand is the one that writes a file.
        for arg in ELF2IMAGE.arguments {
            if let Arg::Word(word) = arg {
                assert!(
                    !word.contains("port")
                        && !word.contains("baud")
                        && !word.contains("write")
                        && !word.contains("erase"),
                    "{word}"
                );
            }
        }
        assert!(ELF2IMAGE.arguments.contains(&Arg::Word("elf2image")));
        assert!(ELF2IMAGE.arguments.contains(&Arg::Output(APPLICATION)));
        assert!(ELF2IMAGE.arguments.contains(&Arg::Input(ELF)));
        // Four closed sets, and nothing else a caller could put a word into.
        let choices: Vec<(&str, &[&str])> = ELF2IMAGE
            .arguments
            .iter()
            .filter_map(|arg| match arg {
                Arg::Choice { name, allowed } => Some((*name, *allowed)),
                _ => None,
            })
            .collect();
        assert_eq!(
            choices,
            [
                ("chip", CHIPS),
                ("flash_mode", MODES),
                ("flash_freq", FREQUENCIES),
                ("flash_size", SIZES),
            ]
        );
        assert!(!ELF2IMAGE.needs_network());
        assert!(!ELF2IMAGE.runs_what_it_writes());
        assert!(!ELF2IMAGE.stages_a_tree());
    }

    #[test]
    fn an_image_is_validated_by_name_size_and_magic_before_anything_is_adopted() {
        let bootloader = [&[IMAGE_MAGIC][..], &[0u8; 63]].concat();
        assert!(image(BOOTLOADER, &bootloader, 4 * MIB).is_ok());
        assert!(image(APPLICATION, &bootloader, 4 * MIB).is_ok());
        // The magic the boot ROM reads first.
        assert!(
            image(BOOTLOADER, &[0x11; 64], 4 * MIB)
                .expect_err("no magic")
                .contains("ESP image magic")
        );
        // Empty, and larger than the flash it would be written to.
        assert!(image(APPLICATION, &[], 4 * MIB).expect_err("empty").contains("empty"));
        let big = vec![IMAGE_MAGIC; 1024];
        assert!(
            image(APPLICATION, &big, 512)
                .expect_err("past the flash")
                .contains("past the 512 bytes of flash")
        );
        // A name this step does not produce is refused by name, not validated loosely.
        assert!(
            image("firmware.elf", &bootloader, 4 * MIB)
                .expect_err("an unknown name")
                .contains("is not one of the images")
        );
        // The partition table is entries, not an image.
        let mut table = vec![0u8; PARTITION_ENTRY_BYTES];
        table[..2].copy_from_slice(&PARTITION_MAGIC);
        assert!(image(PARTITION_TABLE, &table, 4 * MIB).is_ok());
        assert!(
            image(PARTITION_TABLE, &table[..31], 4 * MIB)
                .expect_err("a partial entry")
                .contains("whole 32-byte entries")
        );
        assert!(
            image(PARTITION_TABLE, &[IMAGE_MAGIC; 32], 4 * MIB)
                .expect_err("an image where a table belongs")
                .contains("partition entry magic")
        );
        // The adapter's own check is the same one, against the largest reviewed flash.
        assert!(validate(BOOTLOADER, &bootloader).is_ok());
        assert!(validate(BOOTLOADER, &[0x00; 8]).is_err());
        assert_eq!(diagnose(APPLICATION, &bootloader).len(), 1);
    }
}
