use crate::limits::{Limits, MIB, Requirement};
use crate::tool::{Adapter, Arg, Redistribute, Rights, STDERR, STDOUT, supported};

pub const ELF: &str = "elf";

pub const APPLICATION: &str = "head.bin";
pub const BOOTLOADER: &str = "bootloader.bin";
pub const PARTITION_TABLE: &str = "partition-table.bin";

pub const IMAGES: [&str; 3] = [BOOTLOADER, PARTITION_TABLE, APPLICATION];

pub const CHIPS: &[&str] = &["esp32c3", "esp32s3"];
pub const MODES: &[&str] = &["dio", "qio", "dout", "qout"];
pub const FREQUENCIES: &[&str] = &["40m", "80m"];
pub const SIZES: &[&str] = &["4MB", "8MB", "16MB", "32MB"];

pub const IMAGE_MAGIC: u8 = 0xE9;

pub const PARTITION_MAGIC: [u8; 2] = [0xAA, 0x50];
pub const PARTITION_ENTRY_BYTES: usize = 32;

pub const MAX_FLASH_BYTES: u64 = 32 * MIB;

pub const RUNTIME: &[&str] = &[
    "/usr/bin/python3",
    "/usr/bin/python",
    "/usr/local/bin/python3",
];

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
        Arg::Output(APPLICATION),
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

pub fn validate(name: &str, bytes: &[u8]) -> Result<(), String> {
    image(name, bytes, MAX_FLASH_BYTES)
}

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
    if bytes[0] != IMAGE_MAGIC {
        return Err(format!(
            "{name} begins with 0x{:02x}, not the ESP image magic 0x{IMAGE_MAGIC:02x}",
            bytes[0]
        ));
    }
    Ok(())
}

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
        assert!(
            image(BOOTLOADER, &[0x11; 64], 4 * MIB)
                .expect_err("no magic")
                .contains("ESP image magic")
        );
        assert!(image(APPLICATION, &[], 4 * MIB).expect_err("empty").contains("empty"));
        let big = vec![IMAGE_MAGIC; 1024];
        assert!(
            image(APPLICATION, &big, 512)
                .expect_err("past the flash")
                .contains("past the 512 bytes of flash")
        );
        assert!(
            image("firmware.elf", &bootloader, 4 * MIB)
                .expect_err("an unknown name")
                .contains("is not one of the images")
        );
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
        assert!(validate(BOOTLOADER, &bootloader).is_ok());
        assert!(validate(BOOTLOADER, &[0x00; 8]).is_err());
        assert_eq!(diagnose(APPLICATION, &bootloader).len(), 1);
    }
}
