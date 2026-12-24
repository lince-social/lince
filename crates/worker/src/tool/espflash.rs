use crate::limits::{Limits, MIB, Requirement};
use crate::tool::{Adapter, Arg, Redistribute, Rights, STDERR, STDOUT, supported};

pub const ELF: &str = "elf";

pub const MERGED: &str = "firmware.bin";

pub const CHIPS: &[&str] = &["esp32c3", "esp32s3"];

pub const IMAGE_MAGIC: u8 = 0xE9;

pub const MAX_FLASH_BYTES: u64 = 32 * MIB;

pub const RUNTIME: &[&str] = &[];

pub const STAGING_ENVIRONMENT: &[(&str, &str)] = &[("HOME", "home")];

pub const SAVE_IMAGE: Adapter = Adapter {
    id: "espflash.save-image",
    program: "espflash",
    reviewed: &["3.3.0", "4.0.1", "4.1.0"],
    arguments: &[
        Arg::Word("save-image"),
        Arg::Word("--chip"),
        Arg::Choice {
            name: "chip",
            allowed: CHIPS,
        },
        Arg::Word("--merge"),
        Arg::Word("--skip-padding"),
        Arg::Word("--flash-freq"),
        Arg::Word("80mhz"),
        Arg::Word("--skip-update-check"),
        Arg::Input(ELF),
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

pub fn validate(name: &str, bytes: &[u8]) -> Result<(), String> {
    image(name, bytes, MAX_FLASH_BYTES)
}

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
        assert!(SAVE_IMAGE.arguments.contains(&Arg::Word("--merge")));
        assert!(SAVE_IMAGE.arguments.contains(&Arg::Word("--skip-padding")));
        assert!(SAVE_IMAGE.arguments.contains(&Arg::Output(MERGED)));
        assert!(SAVE_IMAGE.arguments.contains(&Arg::Input(ELF)));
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
        assert!(image(MERGED, &merged, 1024).is_ok());
        assert!(
            image(MERGED, &merged, 1023)
                .expect_err("past the flash")
                .contains("past the 1023 bytes of flash")
        );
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
        assert!(
            image("head.bin", &merged, 4 * MIB)
                .expect_err("an unknown name")
                .contains("is not the image this step produces")
        );
        assert!(validate(MERGED, &merged).is_ok());
        assert!(validate(MERGED, &[0x00; 8]).is_err());
        assert_eq!(diagnose(MERGED, &merged).len(), 1);
    }
}
