//! PDBx/mmCIF coordinate and sequence subset. Input serial numbers are provenance;
//! selection keys use model, chain, residue, atom name and alternate identifier.
use crate::{
    Atoms, MAX_SITES, Result, Source, Span,
    cif::{Cif, Number},
    element,
};
use std::{
    collections::{BTreeMap, BTreeSet},
    ops::Range,
};
pub const MISSING_POSITION: u8 = 0x80;
#[derive(Clone, Debug, Ord, PartialOrd, Eq, PartialEq, serde::Serialize, serde::Deserialize)]
pub struct ResidueId {
    pub chain: String,
    pub sequence: i32,
    pub insertion: String,
    pub component: String,
    pub author_numbered: bool,
}
#[derive(Clone, Debug, Ord, PartialOrd, Eq, PartialEq)]
pub struct SiteId {
    pub residue: ResidueId,
    pub model: u32,
    pub atom: String,
    pub alternate: String,
}
#[derive(Clone, Debug)]
pub struct Entry<'a> {
    notes: BTreeMap<ResidueId, String>,
    note_span: Option<Span>,
    pub source: Source<'a>,
    atoms: Atoms,
    keys: Vec<SiteId>,
    serials: Vec<&'a str>,
    xyz: Vec<[Span; 3]>,
    occupancy: Vec<Option<Number>>,
    b_iso: Vec<Option<Number>>,
    residues: BTreeMap<ResidueId, Range<usize>>,
    chains: BTreeMap<String, Range<usize>>,
    pub sequence: BTreeMap<String, Vec<SequencePosition>>,
}
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct SequencePosition {
    pub number: i32,
    pub component: String,
    pub observed: bool,
}
const XYZ: [&str; 3] = [
    "_atom_site.cartn_x",
    "_atom_site.cartn_y",
    "_atom_site.cartn_z",
];
fn known(s: &str) -> bool {
    !matches!(s, "." | "?")
}
pub fn read_mmcif(input: &str) -> Result<Entry<'_>> {
    let source = Source::new(input)?;
    let cif = Cif::parse(input)?;
    let ids = cif.col("_atom_site.id")?;
    if ids.spans.len() > MAX_SITES {
        return Err("site limit exceeded".into());
    }
    let mut rows = Vec::new();
    let mut serials_seen = BTreeSet::new();
    for (i, s) in ids.spans.iter().enumerate() {
        let serial = s.text(input);
        if !known(serial) || !serials_seen.insert(serial) {
            return Err("duplicate or missing atom_site.id".into());
        }
        let field = |k| cif.text(k, i, ids.group);
        let optional = |k| -> Result<Option<&str>> {
            cif.optional(k)
                .map(|_| field(k))
                .transpose()
                .map(|v| v.filter(|s| known(s)))
        };
        let required = |k| -> Result<&str> {
            optional(k)?.ok_or_else(|| format!("missing identity field {k}"))
        };
        let sequence = optional("_atom_site.label_seq_id")?;
        let num = match sequence {
            Some(v) => v,
            None => required("_atom_site.auth_seq_id")?,
        };
        let residue = ResidueId {
            chain: required("_atom_site.label_asym_id")?.into(),
            sequence: num.parse().map_err(|_| "unsupported residue number")?,
            insertion: optional("_atom_site.pdbx_pdb_ins_code")?
                .unwrap_or("")
                .into(),
            component: required("_atom_site.label_comp_id")?.into(),
            author_numbered: sequence.is_none(),
        };
        let site = SiteId {
            residue,
            model: optional("_atom_site.pdbx_pdb_model_num")?
                .unwrap_or("1")
                .parse()
                .map_err(|_| "bad model number")?,
            atom: required("_atom_site.label_atom_id")?.into(),
            alternate: optional("_atom_site.label_alt_id")?.unwrap_or("").into(),
        };
        let mut pos = [0.; 3];
        let mut spans = [*s; 3];
        let mut missing = false;
        for (j, k) in XYZ.iter().enumerate() {
            let span = cif.field(k, i, ids.group)?;
            spans[j] = span;
            let v = span.text(input);
            if known(v) {
                pos[j] = Number::parse(v)?.value as f32
            } else {
                missing = true
            }
        }
        let occ = optional("_atom_site.occupancy")?
            .map(Number::parse)
            .transpose()?;
        if occ.is_some_and(|n| !(0.0..=1.0).contains(&n.value)) {
            return Err("invalid occupancy".into());
        }
        let b_iso = optional("_atom_site.b_iso_or_equiv")?
            .map(Number::parse)
            .transpose()?;
        rows.push((
            site,
            serial,
            spans,
            pos,
            element(required("_atom_site.type_symbol")?)?,
            occ,
            b_iso,
            missing,
        ));
    }
    rows.sort_unstable_by(|a, b| a.0.cmp(&b.0));
    let mut atoms = Atoms::default();
    let mut keys = Vec::new();
    let mut serials = Vec::new();
    let mut xyz = Vec::new();
    let mut occupancy = Vec::new();
    let mut b_isos = Vec::new();
    let mut residues = BTreeMap::new();
    let mut chains = BTreeMap::new();
    let mut observed = BTreeSet::new();
    for (key, serial, spans, pos, z, occ, b_iso, missing) in rows {
        if keys.last() == Some(&key) {
            return Err("ambiguous semantic site identity; correspondence requires repair".into());
        }
        let i = keys.len();
        residues.entry(key.residue.clone()).or_insert(i..i).end = i + 1;
        chains.entry(key.residue.chain.clone()).or_insert(i..i).end = i + 1;
        if !key.residue.author_numbered && !missing {
            observed.insert((
                key.residue.chain.clone(),
                key.residue.sequence,
                key.residue.component.clone(),
            ));
        }
        atoms.push(z, pos, if missing { MISSING_POSITION } else { 0 })?;
        keys.push(key);
        serials.push(serial);
        xyz.push(spans);
        occupancy.push(occ);
        b_isos.push(b_iso);
    }
    let mut sequence = BTreeMap::new();
    if let (Some(asym), Some(poly)) = (
        cif.optional("_struct_asym.id"),
        cif.optional("_entity_poly_seq.entity_id"),
    ) {
        let mut entities: BTreeMap<&str, Vec<(i32, &str)>> = BTreeMap::new();
        for (i, entity) in poly.spans.iter().enumerate() {
            let n = cif
                .text("_entity_poly_seq.num", i, poly.group)?
                .parse()
                .map_err(|_| "bad sequence position")?;
            let mon = cif.text("_entity_poly_seq.mon_id", i, poly.group)?;
            entities
                .entry(entity.text(input))
                .or_default()
                .push((n, mon));
        }
        let mut total = 0;
        for (i, chain) in asym.spans.iter().enumerate() {
            let name = chain.text(input);
            let entity = cif.text("_struct_asym.entity_id", i, asym.group)?;
            if let Some(seq) = entities.get(entity) {
                total += seq.len();
                if total > MAX_SITES {
                    return Err("expanded sequence exceeds limit".into());
                }
                let mut rows: Vec<_> = seq
                    .iter()
                    .map(|&(number, component)| SequencePosition {
                        number,
                        component: component.into(),
                        observed: observed.contains(&(
                            name.to_owned(),
                            number,
                            component.to_owned(),
                        )),
                    })
                    .collect();
                rows.sort_by_key(|r| r.number);
                if sequence.insert(name.to_string(), rows).is_some() {
                    return Err("duplicate chain identity".into());
                }
            }
        }
    }
    let note_span = cif
        .optional(NOTE_TAG)
        .map(|_| cif.scalar(NOTE_TAG))
        .transpose()?;
    let mut notes = BTreeMap::new();
    if let Some(span) = note_span {
        if span.start == 0 || input.as_bytes()[span.start as usize - 1] != b';' {
            return Err("expected multiline residue annotation field".into());
        }
        let raw = span.text(input);
        if raw.len() > 4 * 1024 * 1024 {
            return Err("annotation limit".into());
        }
        let values: Vec<(ResidueId, String)> =
            serde_json::from_str(raw.trim()).map_err(|e| e.to_string())?;
        for (key, text) in values {
            if notes.insert(key, text).is_some() {
                return Err("duplicate residue annotation".into());
            }
        }
    }
    Ok(Entry {
        notes,
        note_span,
        source,
        atoms,
        keys,
        serials,
        xyz,
        occupancy,
        b_iso: b_isos,
        residues,
        chains,
        sequence,
    })
}
impl Entry<'_> {
    pub fn atoms(&self) -> &Atoms {
        &self.atoms
    }
    pub fn sites(&self) -> &[SiteId] {
        &self.keys
    }
    pub fn index(&self, id: &SiteId) -> Option<usize> {
        self.keys.binary_search(id).ok()
    }
    pub fn source_serial(&self, id: &SiteId) -> Option<&str> {
        self.index(id).map(|i| self.serials[i])
    }
    pub fn occupancy(&self, id: &SiteId) -> Option<Number> {
        self.occupancy[self.index(id)?]
    }
    /// The site's isotropic displacement parameter (`_atom_site.B_iso_or_equiv`, Å²), when the
    /// file gives one: the experimental reference of a fluctuation study.
    pub fn b_factor(&self, id: &SiteId) -> Option<Number> {
        self.b_iso[self.index(id)?]
    }
    pub fn residue(&self, id: &ResidueId) -> Option<Range<usize>> {
        self.residues.get(id).cloned()
    }
    pub fn chain(&self, id: &str) -> Option<Range<usize>> {
        self.chains.get(id).cloned()
    }
    pub fn move_site(&mut self, id: &SiteId, p: [f32; 3]) -> Result<()> {
        let i = self.index(id).ok_or("unknown site")?;
        if self.atoms.flags[i] & MISSING_POSITION != 0 {
            return Err("missing coordinates require explicit reconstruction".into());
        }
        if !p.iter().all(|x| x.is_finite()) {
            return Err("non-finite coordinate".into());
        }
        for (span, v) in self.xyz[i].iter().zip(p) {
            self.source.patch(*span, v.to_string())
        }
        self.atoms.positions[i] = p;
        Ok(())
    }
}

const NOTE_TAG: &str = "_lince_specimen.residue_annotations";
impl Entry<'_> {
    /// Local annotations are keyed by the source residue. An unresolved key stays
    /// available for repair after an external file edit.
    pub fn annotations(&self) -> &BTreeMap<ResidueId, String> {
        &self.notes
    }
    pub fn annotate(&mut self, id: &ResidueId, text: &str) -> Result<()> {
        if !self.residues.contains_key(id) {
            return Err("unknown source residue".into());
        }
        if text.len() > 65536 {
            return Err("annotation exceeds 64 KiB".into());
        }
        let mut next = self.notes.clone();
        if text.is_empty() {
            next.remove(id);
        } else {
            next.insert(id.clone(), text.to_owned());
        }
        let json =
            serde_json::to_string(&next.iter().collect::<Vec<_>>()).map_err(|e| e.to_string())?;
        if json.len() + 2 > 4 * 1024 * 1024 {
            return Err("annotation limit".into());
        }
        if let Some(span) = self.note_span {
            self.source.patch(span, format!("\n{json}\n"));
        } else {
            let end = self.source.original().len();
            self.source
                .patch(Span::new(end, end), format!("\n{NOTE_TAG}\n;\n{json}\n;\n"));
        }
        self.notes = next;
        Ok(())
    }
}
