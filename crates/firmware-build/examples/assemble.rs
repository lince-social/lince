//! Read a bounded source document on stdin and write its firmware ELF to stdout.
use std::io::{Read, Write};
fn main() -> Result<(), String> {
    let mut source = String::new();
    std::io::stdin()
        .take(lince_firmware_build::MAX_SOURCE as u64 + 1)
        .read_to_string(&mut source)
        .map_err(|e| e.to_string())?;
    let image = lince_firmware_build::compile(&source)
        .map_err(|d| format!("line {}: {}", d.line, d.reason))?;
    std::io::stdout()
        .write_all(image.elf())
        .map_err(|e| e.to_string())
}
