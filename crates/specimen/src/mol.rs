//! MDL V2000 MOL/SDF, preserving fields outside the structural edit subset.
use crate::{Atoms, Result, Source, Span, element};
use std::collections::{BTreeMap, BTreeSet};
#[derive(Debug, Copy, Clone, Ord, PartialOrd, Eq, PartialEq)]
pub struct AtomId(pub usize);
/// Canonical pair of endpoints in this record; stable through bond-row reorder.
#[derive(Debug, Copy, Clone, Ord, PartialOrd, Eq, PartialEq)]
pub struct BondId(AtomId, AtomId);
impl BondId {
    pub fn between(a: AtomId, b: AtomId) -> Self {
        Self(a.min(b), a.max(b))
    }
}
#[derive(Debug, Clone)]
pub struct Molecule<'a> {
    pub source: Source<'a>,
    atoms: Atoms,
    charge: Vec<i16>,
    isotope: Vec<i16>,
    mass_difference: Vec<i16>,
    xyz: Vec<Span>,
    bonds: BTreeMap<BondId, (u8, Span)>,
    offsets: Vec<usize>,
    neighbors: Vec<AtomId>,
    pub diagnostics: BTreeSet<String>,
}
fn int(s: &str) -> Result<i16> {
    s.trim().parse().map_err(|_| "invalid V2000 integer".into())
}
fn opt(s: &str, a: usize, b: usize) -> Result<i16> {
    match s.get(a..b).map(str::trim) {
        Some(v) if !v.is_empty() => int(v),
        _ => Ok(0),
    }
}
/// Each record is a separate conformer/structure. A bare MOL file is one record.
pub fn read_sdf(input: &str) -> Result<Vec<Molecule<'_>>> {
    if input.len() > crate::MAX_BYTES {
        return Err("SDF size limit".into());
    }
    let mut out = Vec::new();
    let mut start = 0;
    let mut end = 0;
    for line in input.split_inclusive('\n') {
        end += line.len();
        if line.trim_end_matches(['\n', '\r']) == "$$$$" {
            out.push(read_mol(&input[start..end])?);
            start = end;
        }
    }
    if !input[start..].trim().is_empty() {
        out.push(read_mol(&input[start..])?);
    }
    if out.is_empty() {
        return Err("empty molecule file".into());
    }
    Ok(out)
}
/// Use a source record's title as its conformer key. Duplicate or absent
/// names require an explicit selection repair after record reordering.
pub fn select_conformer<'m, 'a>(
    records: &'m [Molecule<'a>],
    title: &str,
) -> Result<&'m Molecule<'a>> {
    if title.trim().is_empty() {
        return Err("unnamed conformer; selection requires repair".into());
    }
    let mut matches = records
        .iter()
        .filter(|m| m.source.original().lines().next() == Some(title));
    let found = matches.next().ok_or("unknown conformer")?;
    if matches.next().is_some() {
        return Err("duplicate conformer title; selection requires repair".into());
    }
    Ok(found)
}
pub fn read_mol(input: &str) -> Result<Molecule<'_>> {
    let source = Source::new(input)?;
    let mut offset = 0;
    let mut lines = input.split_inclusive('\n').map(|s| {
        let start = offset;
        offset += s.len();
        (start, s.trim_end_matches(['\r', '\n']))
    });
    let (_, counts) = lines.nth(3).ok_or("missing V2000 header")?;
    if !counts.ends_with("V2000") {
        return Err("only V2000 connection tables are supported".into());
    }
    let count = |a, b| -> Result<usize> {
        usize::try_from(int(counts.get(a..b).ok_or("short counts")?)?)
            .map_err(|_| "negative count".into())
    };
    let n = count(0, 3)?;
    let nb = count(3, 6)?;
    let mut atoms = Atoms::default();
    let mut xyz = Vec::new();
    let mut charge = Vec::new();
    let mut isotope = vec![0; n];
    let mut mass_difference = Vec::new();
    let mut diagnostics = BTreeSet::new();
    for _ in 0..n {
        let (off, row) = lines.next().ok_or("truncated atoms")?;
        if !row.is_ascii() || row.len() < 34 {
            return Err("short atom row".into());
        }
        let mut p = [0.; 3];
        for (i, x) in p.iter_mut().enumerate() {
            *x = row[10 * i..10 * i + 10]
                .trim()
                .parse()
                .map_err(|_| "invalid V2000 coordinate")?;
        }
        let sym = row[31..34].trim();
        let z = match sym {
            "D" | "T" => 1,
            _ => element(sym)?,
        };
        if sym == "D" || sym == "T" {
            isotope[atoms.species.len()] = if sym == "D" { 2 } else { 3 };
        }
        let code = opt(row, 36, 39)?;
        let q = match code {
            0 | 4 => 0,
            1..=3 | 5..=7 => 4 - code,
            _ => return Err("invalid charge code".into()),
        };
        let parity = opt(row, 39, 42)?;
        if parity != 0 {
            diagnostics.insert("Atom parity retained as source data; stereo editing and correspondence require review".into());
        }
        if code == 4 {
            diagnostics.insert("Radical preserved as source data".into());
        }
        atoms.push(z, p, u8::try_from(parity).map_err(|_| "negative parity")?)?;
        xyz.push(Span::new(off, off + 30));
        charge.push(q);
        mass_difference.push(opt(row, 34, 36)?);
    }
    let mut bonds = BTreeMap::new();
    let mut adjacent = vec![Vec::new(); n];
    let id = |v: i16| -> Result<AtomId> {
        if v < 1 || v as usize > n {
            return Err("atom reference outside table".into());
        }
        Ok(AtomId(v as usize - 1))
    };
    for _ in 0..nb {
        let (off, line) = lines.next().ok_or("truncated bonds")?;
        let col = |a, b| int(line.get(a..b).ok_or("short bond row")?);
        let a = id(col(0, 3)?)?;
        let b = id(col(3, 6)?)?;
        let order = u8::try_from(col(6, 9)?).map_err(|_| "invalid order")?;
        if !(1..=4).contains(&order) {
            return Err("query bond order unsupported".into());
        }
        if a == b
            || bonds
                .insert(BondId::between(a, b), (order, Span::new(off + 6, off + 9)))
                .is_some()
        {
            return Err("duplicate bond or self bond".into());
        }
        adjacent[a.0].push(b);
        adjacent[b.0].push(a);
        if opt(line, 9, 12)? != 0 {
            diagnostics.insert("Bond stereo retained as source data; stereo editing and correspondence require review".into());
        }
    }
    let mut end = false;
    for (_, row) in lines {
        if row.trim_end() == "M  END" {
            end = true;
            break;
        }
        let mut fields = row.split_ascii_whitespace();
        if fields.next() != Some("M") {
            diagnostics.insert("Uninterpreted CTAB extension retained".into());
            continue;
        }
        let column = match fields.next() {
            Some("ISO") => &mut isotope,
            Some("CHG") => &mut charge,
            _ => {
                diagnostics.insert("Uninterpreted CTAB extension retained".into());
                continue;
            }
        };
        let count = fields
            .next()
            .ok_or("missing property count")?
            .parse::<usize>()
            .map_err(|_| "bad property count")?;
        for _ in 0..count {
            let index = id(int(fields.next().ok_or("missing property site")?)?)?;
            column[index.0] = int(fields.next().ok_or("missing property value")?)?;
        }
        if fields.next().is_some() {
            return Err("invalid property length".into());
        }
    }
    if !end {
        return Err("missing M  END".into());
    }
    let mut offsets = Vec::with_capacity(n + 1);
    let mut neighbors = Vec::new();
    for mut row in adjacent {
        row.sort();
        offsets.push(neighbors.len());
        neighbors.extend(row);
    }
    offsets.push(neighbors.len());
    Ok(Molecule {
        source,
        atoms,
        charge,
        isotope,
        mass_difference,
        xyz,
        bonds,
        offsets,
        neighbors,
        diagnostics,
    })
}
impl Molecule<'_> {
    pub fn atoms(&self) -> &Atoms {
        &self.atoms
    }
    pub fn neighbors(&self, id: AtomId) -> Option<&[AtomId]> {
        let range = self.offsets.get(id.0..)?.get(..2)?;
        Some(&self.neighbors[range[0]..range[1]])
    }
    pub fn charge(&self, id: AtomId) -> Option<i16> {
        self.charge.get(id.0).copied()
    }
    pub fn isotope(&self, id: AtomId) -> Option<i16> {
        self.isotope.get(id.0).copied()
    }
    pub fn bond_order(&self, id: BondId) -> Option<u8> {
        self.bonds.get(&id).map(|v| v.0)
    }
    pub fn set_bond_order(&mut self, id: BondId, order: u8) -> Result<()> {
        if !(1..=4).contains(&order) {
            return Err("unsupported bond order".into());
        }
        let b = self.bonds.get_mut(&id).ok_or("unknown bond")?;
        b.0 = order;
        self.source.patch(b.1, format!("{order:3}"));
        Ok(())
    }
    pub fn move_atom(&mut self, id: AtomId, p: [f32; 3]) -> Result<()> {
        let span = *self.xyz.get(id.0).ok_or("unknown atom")?;
        let field = format!("{:10.4}{:10.4}{:10.4}", p[0], p[1], p[2]);
        if field.len() != 30 || !p.iter().all(|x| x.is_finite()) {
            return Err("coordinate exceeds V2000 field".into());
        }
        self.atoms.positions[id.0] = std::array::from_fn(|i| {
            field[i * 10..i * 10 + 10]
                .trim()
                .parse()
                .expect("formatted finite coordinate")
        });
        self.source.patch(span, field);
        Ok(())
    }
    /// Reconcile two independently ordered records. A unique graph labelling must
    /// also reproduce every edge. Ambiguous symmetry or stereo requires repair.
    pub fn match_reordered(&self, other: &Self) -> Result<Vec<AtomId>> {
        let n = self.atoms.species.len();
        if n != other.atoms.species.len()
            || self.bonds.len() != other.bonds.len()
            || !self.diagnostics.is_empty()
            || !other.diagnostics.is_empty()
        {
            return Err("changed or ambiguous graph; review correspondence".into());
        }
        let mols = [self, other];
        let mut labels = BTreeMap::new();
        let mut colors = mols.map(|m| {
            (0..n)
                .map(|i| {
                    let next = labels.len();
                    *labels
                        .entry((
                            m.atoms.species[i],
                            m.isotope[i],
                            m.mass_difference[i],
                            m.charge[i],
                        ))
                        .or_insert(next)
                })
                .collect::<Vec<_>>()
        });
        loop {
            let old = colors;
            let mut classes = BTreeMap::new();
            colors = std::array::from_fn(|k| {
                let m = mols[k];
                (0..n)
                    .map(|i| {
                        let mut neighborhood = m
                            .neighbors(AtomId(i))
                            .unwrap()
                            .iter()
                            .map(|&j| (old[k][j.0], m.bonds[&BondId::between(AtomId(i), j)].0))
                            .collect::<Vec<_>>();
                        neighborhood.sort();
                        let next = classes.len();
                        *classes.entry((old[k][i], neighborhood)).or_insert(next)
                    })
                    .collect()
            });
            if colors == old {
                break;
            }
        }
        let by_color: BTreeMap<_, _> = colors[1]
            .iter()
            .copied()
            .enumerate()
            .map(|(i, v)| (v, AtomId(i)))
            .collect();
        if by_color.len() != n || colors[0].iter().collect::<BTreeSet<_>>().len() != n {
            return Err("graph-equivalent or unresolved atoms; selection requires repair".into());
        }
        let map: Vec<_> = colors[0]
            .iter()
            .map(|c| {
                by_color
                    .get(c)
                    .copied()
                    .ok_or("different atom connectivity".to_owned())
            })
            .collect::<Result<_>>()?;
        for (id, (order, _)) in &self.bonds {
            if other.bond_order(BondId::between(map[id.0.0], map[id.1.0])) != Some(*order) {
                return Err("different bond graph".into());
            }
        }
        Ok(map)
    }
}
