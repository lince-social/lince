//! BinaryCIF 0.3 weak-view export. The source file remains the authority for
//! exchange. The atom-site table carries caller-supplied IDs across row reorder.
//! Format: <https://github.com/molstar/BinaryCIF/blob/master/encoding.md>.
use crate::{Atoms, MAX_SITES, element_symbol};
use std::collections::HashMap;

const MAX_DICTIONARY_BYTES: usize = 32 * 1024 * 1024;

// MessagePack primitives for the fixed BinaryCIF schema. Its container lengths
// use big endian. Numeric column payloads use little endian per BinaryCIF.
struct Pack(Vec<u8>);

impl Pack {
    fn text(&mut self, value: &str) {
        let len = value.len();
        match len {
            0..32 => self.0.push(0xa0 | len as u8),
            32..256 => self.0.extend([0xd9, len as u8]),
            256..65536 => {
                self.0.push(0xda);
                self.0.extend((len as u16).to_be_bytes());
            }
            _ => {
                self.0.push(0xdb);
                self.0.extend((len as u32).to_be_bytes());
            }
        }
        self.0.extend_from_slice(value.as_bytes());
    }

    fn binary(&mut self, bytes: &[u8]) {
        match bytes.len() {
            n @ 0..256 => self.0.extend([0xc4, n as u8]),
            n @ 256..65536 => {
                self.0.push(0xc5);
                self.0.extend((n as u16).to_be_bytes());
            }
            n => {
                self.0.push(0xc6);
                self.0.extend((n as u32).to_be_bytes());
            }
        }
        self.0.extend_from_slice(bytes);
    }

    fn count(&mut self, n: usize) {
        match n {
            0..128 => self.0.push(n as u8),
            128..256 => self.0.extend([0xcc, n as u8]),
            256..65536 => {
                self.0.push(0xcd);
                self.0.extend((n as u16).to_be_bytes());
            }
            _ => {
                self.0.push(0xce);
                self.0.extend((n as u32).to_be_bytes());
            }
        }
    }

    fn pair(&mut self, key: &str, value: &str) {
        self.text(key);
        self.text(value);
    }

    fn byte_array_encoding(&mut self, kind: u8) {
        self.0.extend([0x91, 0x82]); // one encoding, two fields
        self.pair("kind", "ByteArray");
        self.text("type");
        self.0.push(kind);
    }

    fn column(&mut self, name: &str, masked: bool) {
        self.0.push(if masked { 0x83 } else { 0x82 });
        self.pair("name", name);
        self.text("data");
        self.0.push(0x82);
        self.text("encoding");
    }

    fn numeric_column(&mut self, name: &str, kind: u8, bytes: &[u8], mask: Option<&[u8]>) {
        self.column(name, mask.is_some());
        self.byte_array_encoding(kind);
        self.text("data");
        self.binary(bytes);
        if let Some(mask) = mask {
            self.text("mask");
            self.0.push(0x82);
            self.text("encoding");
            self.byte_array_encoding(4);
            self.text("data");
            self.binary(mask);
        }
    }

    fn strings<'a>(
        &mut self,
        name: &str,
        values: impl Iterator<Item = &'a str>,
        unique: bool,
    ) -> Result<(), &'static str> {
        let mut index = HashMap::new();
        let mut dictionary = String::new();
        let mut offsets = vec![0; 4]; // initial Int32 offset
        let mut chars = 0_i32;
        let mut indices = Vec::new();
        for value in values {
            if value.is_empty() || value.len() > 1024 {
                return Err("invalid BinaryCIF identifier length");
            }
            let next = index.len() as i32;
            let entry = match index.entry(value) {
                std::collections::hash_map::Entry::Occupied(e) if !unique => *e.get(),
                std::collections::hash_map::Entry::Occupied(_) => {
                    return Err("duplicate atom-site ID");
                }
                std::collections::hash_map::Entry::Vacant(e) => {
                    if dictionary.len() + value.len() > MAX_DICTIONARY_BYTES {
                        return Err("BinaryCIF dictionary limit exceeded");
                    }
                    dictionary.push_str(value);
                    // StringArray offsets count UTF-16 code units (Mol* substring).
                    chars += value.encode_utf16().count() as i32;
                    offsets.extend(chars.to_le_bytes());
                    *e.insert(next)
                }
            };
            indices.extend(entry.to_le_bytes());
        }
        self.column(name, false);
        self.0.extend([0x91, 0x85]);
        self.pair("kind", "StringArray");
        self.text("dataEncoding");
        self.byte_array_encoding(3); // Int32
        self.pair("stringData", &dictionary);
        self.text("offsetEncoding");
        self.byte_array_encoding(3);
        self.text("offsets");
        self.binary(&offsets);
        self.text("data");
        self.binary(&indices);
        Ok(())
    }

    fn category(&mut self, name: &str, rows: usize, columns: u8) {
        self.0.push(0x83);
        self.pair("name", name);
        self.text("rowCount");
        self.count(rows);
        self.text("columns");
        self.0.push(0x90 | columns);
    }
}

/// Export the current atom columns in ångströms. `ids` identifies each atom in
/// the supplied block. Flags are a parallel application category for consumers
/// that use them. Imports and archival exchange continue to use the source file.
pub fn write_atoms(block: &str, atoms: &Atoms, ids: &[&str]) -> Result<Vec<u8>, &'static str> {
    let rows = ids.len();
    if block.is_empty() || block.len() > 1024 || rows > MAX_SITES {
        return Err("invalid BinaryCIF block name or atom count");
    }
    if [
        atoms.species.len(),
        atoms.positions.len(),
        atoms.flags.len(),
    ] != [rows; 3]
    {
        return Err("inconsistent atom column lengths");
    }
    if !atoms.positions.iter().flatten().all(|v| v.is_finite()) {
        return Err("non-finite atom position");
    }
    let symbols = atoms
        .species
        .iter()
        .map(|&z| element_symbol(z).ok_or("unknown atomic number"))
        .collect::<Result<Vec<_>, _>>()?;
    let mut out = Pack(Vec::new());
    out.0.push(0x83);
    out.pair("version", "0.3.0");
    out.pair("encoder", "Lince");
    out.text("dataBlocks");
    out.0.extend([0x91, 0x82]);
    out.pair("header", block);
    out.text("categories");
    out.0.push(0x92);
    out.category("_atom_site", rows, 5);
    out.strings("id", ids.iter().copied(), true)?;
    out.strings("type_symbol", symbols.into_iter(), false)?;
    let missing = |flag: &u8| *flag & crate::macromolecule::MISSING_POSITION != 0;
    let mask = atoms.flags.iter().any(missing).then(|| {
        atoms
            .flags
            .iter()
            .map(|flag| if missing(flag) { 2 } else { 0 })
            .collect::<Vec<u8>>()
    });
    for (axis, name) in ["Cartn_x", "Cartn_y", "Cartn_z"].into_iter().enumerate() {
        let bytes: Vec<u8> = atoms
            .positions
            .iter()
            .flat_map(|p| p[axis].to_le_bytes())
            .collect();
        out.numeric_column(name, 32, &bytes, mask.as_deref()); // Float32
    }
    out.category("_lince_atom", rows, 1);
    out.numeric_column("flags", 4, &atoms.flags, None); // Uint8
    Ok(out.0)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn two_site_transport_matches_binarycif_reference() {
        let mut atoms = Atoms {
            species: vec![8, 8],
            positions: vec![[1.0, -2.0, 3.0], [4.0, 5.0, 6.0]],
            flags: vec![1, 0],
        };
        // Pinned MessagePack/BinaryCIF fixture: one repeated element, two
        // distinct IDs, UTF-16 string offsets and signed fractional-type columns.
        let bytes = write_atoms("test", &atoms, &["🔹", "B"]).unwrap();
        assert_eq!(
            bytes.as_slice(),
            include_bytes!("../tests/data/viewer.bcif").as_slice()
        );
        assert!(write_atoms("test", &atoms, &["B", "B"]).is_err());
        assert!(write_atoms("test", &atoms, &["B"]).is_err());

        atoms.flags[1] = crate::macromolecule::MISSING_POSITION;
        let masked = write_atoms("test", &atoms, &["A", "B"]).unwrap();
        let mask = b"\xa4mask\x82\xa8encoding\x91\x82\xa4kind\xa9ByteArray\xa4type\x04\xa4data\xc4\x02\x00\x02";
        assert_eq!(masked.windows(mask.len()).filter(|w| *w == mask).count(), 3);
    }
}
