//! Inputs as sealed memory: a memory file written once by the content store and sealed against
//! every change, then handed to a worker as a descriptor. The worker maps it read-only and reads
//! it in place: 64 MiB reach it with no copy, and the frames carry only its number.

use std::fs::File;
use std::io::{self, Write};
use std::os::fd::{AsFd, BorrowedFd, OwnedFd};

use rustix::fs::{MemfdFlags, SealFlags};

/// The seals that make a memory file immutable.
fn immutable() -> SealFlags {
    SealFlags::SHRINK | SealFlags::GROW | SealFlags::WRITE | SealFlags::SEAL
}

/// Bytes in a sealed memory file.
#[derive(Debug)]
pub struct SealedBlob {
    fd: OwnedFd,
    len: u64,
    hash: blake3::Hash,
}

impl SealedBlob {
    /// A sealed memory file holding `bytes` (the one write, by the store); `name` shows in
    /// `/proc/<pid>/fd`.
    pub fn from_bytes(name: &str, bytes: &[u8]) -> io::Result<SealedBlob> {
        let fd = rustix::fs::memfd_create(name, MemfdFlags::CLOEXEC | MemfdFlags::ALLOW_SEALING)?;
        let mut file = File::from(fd);
        file.write_all(bytes)?;
        let fd = OwnedFd::from(file);
        rustix::fs::fcntl_add_seals(&fd, immutable())?;
        Ok(SealedBlob {
            fd,
            len: bytes.len() as u64,
            hash: blake3::hash(bytes),
        })
    }

    pub fn len(&self) -> u64 {
        self.len
    }

    pub fn is_empty(&self) -> bool {
        self.len == 0
    }

    /// The BLAKE3 hash of its bytes.
    pub fn hash(&self) -> blake3::Hash {
        self.hash
    }

    /// Whether the seals still hold (nothing can write, grow or shrink it).
    pub fn sealed(&self) -> bool {
        rustix::fs::fcntl_get_seals(&self.fd).is_ok_and(|s| s.contains(immutable()))
    }
}

impl AsFd for SealedBlob {
    fn as_fd(&self) -> BorrowedFd<'_> {
        self.fd.as_fd()
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_sealed_blob_cannot_be_written_again() {
        let blob = SealedBlob::from_bytes("test-blob", b"hello").expect("sealed");
        assert_eq!(blob.len(), 5);
        assert!(blob.sealed());
        assert_eq!(blob.hash(), blake3::hash(b"hello"));
        let dup = blob.fd.try_clone().expect("cloned");
        let mut file = File::from(dup);
        assert!(
            file.write_all(b"more").is_err(),
            "a sealed file refuses writes"
        );
    }
}
