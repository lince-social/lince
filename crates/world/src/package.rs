pub mod dir;
pub mod export;
pub mod fixture;
pub mod manifest;
pub mod open;
pub mod pack;
pub mod scenario;
pub mod transfer;

#[cfg(test)]
mod tests;

use std::fmt;
use std::io;

use lince_scene::doc::Document;

pub type Hash = [u8; 32];

pub const CHUNK: usize = 16 * 1024;

pub fn digest(bytes: &[u8]) -> Hash {
    *blake3::hash(bytes).as_bytes()
}

pub fn hex(hash: &Hash) -> String {
    let mut out = String::with_capacity(64);
    for byte in hash {
        out.push(char::from(b"0123456789abcdef"[usize::from(byte >> 4)]));
        out.push(char::from(b"0123456789abcdef"[usize::from(byte & 15)]));
    }
    out
}

pub fn from_hex(text: &str) -> Option<Hash> {
    let bytes = text.as_bytes();
    if bytes.len() != 64 {
        return None;
    }
    let digit = |c: u8| match c {
        b'0'..=b'9' => Some(c - b'0'),
        b'a'..=b'f' => Some(c - b'a' + 10),
        _ => None,
    };
    let mut out = [0u8; 32];
    for (i, pair) in bytes.chunks_exact(2).enumerate() {
        out[i] = (digit(pair[0])? << 4) | digit(pair[1])?;
    }
    Some(out)
}

pub fn short(hash: &Hash) -> String {
    hex(hash)[..12].to_string()
}

pub trait DocumentForm {
    fn chunks(&self, doc: &Document) -> (Hash, Vec<(Hash, Vec<u8>)>);
    fn load(
        &self,
        get: &dyn Fn(&Hash) -> io::Result<Vec<u8>>,
        revision: &Hash,
    ) -> Result<Document, String>;
}

pub trait Blobs {
    fn root(&self) -> Hash;
    fn has(&self, hash: &Hash) -> bool;
    fn get(&self, hash: &Hash) -> Option<Vec<u8>>;
    fn hashes(&self) -> Vec<Hash>;
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, PartialOrd, Ord, Hash)]
pub enum Rights {
    Public,
    Shared,
    Private,
}

impl Rights {
    pub fn tag(self) -> u8 {
        match self {
            Rights::Public => 0,
            Rights::Shared => 1,
            Rights::Private => 2,
        }
    }

    pub fn from_tag(tag: u8) -> Option<Rights> {
        match tag {
            0 => Some(Rights::Public),
            1 => Some(Rights::Shared),
            2 => Some(Rights::Private),
            _ => None,
        }
    }

    pub fn word(self) -> &'static str {
        match self {
            Rights::Public => "public",
            Rights::Shared => "shared",
            Rights::Private => "private",
        }
    }
}

impl fmt::Display for Rights {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str(self.word())
    }
}

pub fn bytes_text(n: u64) -> String {
    if n < 1024 {
        format!("{n} B")
    } else if n < 1024 * 1024 {
        format!("{:.1} KiB", n as f64 / 1024.0)
    } else {
        format!("{:.2} MiB", n as f64 / (1024.0 * 1024.0))
    }
}

pub mod visitor;
