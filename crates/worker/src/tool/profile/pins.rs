//! Local identities for the executable, Cargo's compiler and Icarus's helpers.
//! Measured only on explicit verification or execution, never during discovery.
use std::{fs, io::Read, path::Path};

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Pins {
    program: String,
    compiler: Option<String>,
    icarus: Option<String>,
}

fn fingerprint(path: &Path) -> Result<String, String> {
    const MAX: u64 = 256 * 1024 * 1024;
    let file = fs::File::open(path).map_err(|e| e.to_string())?;
    let metadata = file.metadata().map_err(|e| e.to_string())?;
    if !metadata.is_file() || metadata.len() == 0 || metadata.len() > MAX {
        return Err("The selected program must be a nonempty file of at most 256 MiB.".into());
    }
    let mut hash = blake3::Hasher::new();
    let mut input = file.take(MAX + 1);
    let mut bytes = [0u8; 32768];
    let mut size = 0;
    loop {
        let n = input.read(&mut bytes).map_err(|e| e.to_string())?;
        if n == 0 {
            break;
        }
        hash.update(&bytes[..n]);
        size += n as u64;
    }
    if size != metadata.len() {
        return Err("The selected file changed while being verified.".into());
    }
    Ok(hash.finalize().to_hex().to_string())
}

impl Pins {
    pub fn capture(program: &Path, expected: &str) -> Result<Self, String> {
        let selected = fingerprint(program)?;
        if selected != expected {
            return Err("The selected installation changed. Verify it again in Tools.".into());
        }
        let compiler = if program.file_name().and_then(|n| n.to_str()) == Some("cargo") {
            let chain = crate::tool::cargo::toolchain(program)
                .ok_or("Select Cargo alongside its own rustc and toolchain libraries.")?;
            Some(fingerprint(&chain.rustc)?)
        } else {
            None
        };
        let icarus = match program.file_name().and_then(|n| n.to_str()) {
            Some("iverilog" | "vvp") => {
                // Fixed order and fixed-length digests, independent of the local prefix.
                let mut hash = blake3::Hasher::new();
                for file in crate::tool::icarus::installation(program)?.1 {
                    hash.update(fingerprint(&file)?.as_bytes());
                }
                Some(hash.finalize().to_hex().to_string())
            }
            _ => None,
        };
        Ok(Self {
            program: selected,
            compiler,
            icarus,
        })
    }
    pub fn verify(&self, path: &Path) -> Result<(), String> {
        if self != &Self::capture(path, &self.program)? {
            return Err(
                "The selected toolchain changed. Verify it again in Tools.".into(),
            );
        }
        Ok(())
    }
    /// The local executable identity captured during explicit admission.
    pub fn program(&self) -> &str {
        &self.program
    }

    pub fn compiler(&self) -> Option<&str> {
        self.compiler.as_deref()
    }

    pub fn icarus(&self) -> Option<&str> {
        self.icarus.as_deref()
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn changing_the_compiler_invalidates_the_toolchain() {
        let root = tempfile::tempdir().unwrap();
        let bin = root.path().join("bin");
        fs::create_dir(&bin).unwrap();
        fs::create_dir(root.path().join("lib")).unwrap();
        let program = bin.join("cargo");
        fs::write(&program, b"program").unwrap();
        let digest = blake3::hash(b"program").to_hex();
        assert!(Pins::capture(&program, digest.as_str()).is_err());
        fs::write(bin.join("rustc"), b"one").unwrap();
        let pins = Pins::capture(&program, digest.as_str()).unwrap();
        pins.verify(&program).unwrap();
        fs::write(bin.join("rustc"), b"two").unwrap();
        assert!(pins.verify(&program).is_err());
    }
}
