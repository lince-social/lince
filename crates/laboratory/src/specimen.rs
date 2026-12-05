//! A protein specimen opened as a root of its own: a bounded PDBx/mmCIF file read through stage
//! 049's reader (`lince_specimen::macromolecule`), with no parent object, material or scene. Its
//! identity is the BLAKE3 hash of the source bytes; the network nodes are the alpha carbons of
//! the first model, one per residue (the most occupied alternate), each with the file's
//! B-factor when it gives one.

use lince_specimen::macromolecule::{self, MISSING_POSITION, ResidueId};

/// The most residues a study takes: the dense eigen solver holds two (3N)² matrices of f64
/// (144 MiB at 1,000 residues) and its time grows as N³.
pub const MAX_RESIDUES: usize = 1_000;

/// Carbon's atomic number: an alpha carbon, not a calcium ion also named "CA".
const CARBON: u8 = 6;

/// One residue of the network.
#[derive(Clone, Debug, PartialEq, serde::Serialize, serde::Deserialize)]
pub struct Residue {
    pub chain: String,
    pub number: i32,
    pub insertion: String,
    pub component: String,
    /// The alpha carbon, Å.
    pub position: [f64; 3],
    /// `_atom_site.B_iso_or_equiv`, Å².
    pub b_factor: Option<f64>,
    pub occupancy: Option<f64>,
    /// Which alternate site was taken ("" when there is one).
    pub alternate: String,
}

impl Residue {
    /// "A 12 LEU".
    pub fn label(&self) -> String {
        format!(
            "{} {}{} {}",
            self.chain, self.number, self.insertion, self.component
        )
    }
}

/// A specimen: its source identity, what was read and what was left out.
#[derive(Clone, Debug, PartialEq, serde::Serialize, serde::Deserialize)]
pub struct Specimen {
    /// The name the person knows it by (a file name).
    pub name: String,
    /// BLAKE3 of the source bytes, hex.
    pub source: String,
    pub bytes: usize,
    /// The model read (the first).
    pub model: u32,
    pub chains: Vec<String>,
    pub residues: Vec<Residue>,
    /// Atom sites in the file, of every model.
    pub sites: usize,
    /// Alternate alpha-carbon sites not taken.
    pub alternates_left: usize,
    /// Alpha carbons without coordinates, left out.
    pub missing: usize,
    /// Positions of the sequence never observed, over all chains.
    pub unobserved: usize,
}

impl Specimen {
    /// The alpha carbons, Å.
    pub fn positions(&self) -> Vec<[f64; 3]> {
        self.residues.iter().map(|r| r.position).collect()
    }

    /// How many residues carry a B-factor.
    pub fn with_b_factors(&self) -> usize {
        self.residues
            .iter()
            .filter(|r| r.b_factor.is_some())
            .count()
    }

    /// "hairpin.mmcif · 36 residues in 1 chain (A) · 36 B-factors · source 1a2b3c4d".
    pub fn line(&self) -> String {
        format!(
            "{} · {} residues in {} chain{} ({}) · {} B-factors · source {}",
            self.name,
            self.residues.len(),
            self.chains.len(),
            if self.chains.len() == 1 { "" } else { "s" },
            self.chains.join(", "),
            self.with_b_factors(),
            &self.source[..self.source.len().min(16)]
        )
    }
}

/// The hex BLAKE3 hash of `bytes`.
pub fn identity(bytes: &[u8]) -> String {
    blake3::hash(bytes).to_hex().to_string()
}

/// Opens the PDBx/mmCIF `bytes` (known as `name`) as a specimen.
pub fn open(name: &str, bytes: &[u8]) -> Result<Specimen, String> {
    let text = std::str::from_utf8(bytes).map_err(|e| format!("{name} is not UTF-8 text: {e}"))?;
    let entry = macromolecule::read_mmcif(text)?;
    let sites = entry.sites();
    let atoms = entry.atoms();
    let model = sites
        .iter()
        .map(|s| s.model)
        .min()
        .ok_or_else(|| format!("{name} has no atom sites"))?;
    let mut residues: Vec<Residue> = Vec::new();
    let mut last: Option<ResidueId> = None;
    let mut alternates_left = 0;
    let mut missing = 0;
    for (i, site) in sites.iter().enumerate() {
        if site.model != model || site.atom != "CA" || atoms.species[i] != CARBON {
            continue;
        }
        if atoms.flags[i] & MISSING_POSITION != 0 {
            missing += 1;
            continue;
        }
        let p = atoms.positions[i];
        let residue = Residue {
            chain: site.residue.chain.clone(),
            number: site.residue.sequence,
            insertion: site.residue.insertion.clone(),
            component: site.residue.component.clone(),
            position: [f64::from(p[0]), f64::from(p[1]), f64::from(p[2])],
            b_factor: entry.b_factor(site).map(|b| b.value),
            occupancy: entry.occupancy(site).map(|o| o.value),
            alternate: site.alternate.clone(),
        };
        if last.as_ref() == Some(&site.residue) {
            // Another alternate of the same residue: the more occupied one stays (the first on
            // a tie).
            alternates_left += 1;
            let kept = residues.last_mut().expect("the residue just pushed");
            if residue.occupancy.unwrap_or(1.0) > kept.occupancy.unwrap_or(1.0) {
                *kept = residue;
            }
            continue;
        }
        last = Some(site.residue.clone());
        residues.push(residue);
        if residues.len() > MAX_RESIDUES {
            return Err(format!(
                "{name} has more than {MAX_RESIDUES} residues with alpha carbons, the most a study takes"
            ));
        }
    }
    if residues.len() < 3 {
        return Err(format!(
            "{name} has {} alpha carbons in model {model}: a study needs at least three",
            residues.len()
        ));
    }
    let mut chains: Vec<String> = Vec::new();
    for r in &residues {
        if chains.last() != Some(&r.chain) {
            chains.push(r.chain.clone());
        }
    }
    let unobserved = entry
        .sequence
        .values()
        .flatten()
        .filter(|p| !p.observed)
        .count();
    Ok(Specimen {
        name: name.to_string(),
        source: identity(bytes),
        bytes: bytes.len(),
        model,
        chains,
        residues,
        sites: sites.len(),
        alternates_left,
        missing,
        unobserved,
    })
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::FIXTURE;

    #[test]
    fn the_fixture_opens_as_a_root_with_its_alpha_carbons_and_b_factors() {
        let specimen = open("hairpin.mmcif", FIXTURE.as_bytes()).expect("opened");
        assert_eq!(specimen.residues.len(), 36);
        assert_eq!(
            specimen.chains,
            vec!["A".to_string()],
            "the calcium ion is not a node"
        );
        assert_eq!(specimen.sites, 38);
        assert_eq!(specimen.with_b_factors(), 36);
        assert_eq!(specimen.alternates_left, 1);
        assert_eq!(specimen.missing, 0);
        assert_eq!(specimen.unobserved, 0);
        let nine = &specimen.residues[8];
        assert_eq!(nine.label(), "A 9 LEU");
        assert_eq!(nine.alternate, "A", "the more occupied alternate");
        assert_eq!(nine.occupancy, Some(0.6));
        let first = &specimen.residues[0];
        assert_eq!(first.label(), "A 1 MET");
        assert_eq!(first.position, [2.28f32 as f64, 0.0, 0.0]);
        assert_eq!(first.b_factor, Some(44.05));
        assert_eq!(specimen.source, identity(FIXTURE.as_bytes()));
        assert!(
            specimen
                .line()
                .starts_with("hairpin.mmcif · 36 residues in 1 chain (A) · 36 B-factors · source ")
        );
    }

    #[test]
    fn too_few_alpha_carbons_and_foreign_bytes_are_refused() {
        assert!(open("binary", &[0xff, 0xfe, 0x00]).is_err());
        let one = "data_x\nloop_\n_atom_site.id\n_atom_site.type_symbol\n_atom_site.label_atom_id\n_atom_site.label_comp_id\n_atom_site.label_asym_id\n_atom_site.label_seq_id\n_atom_site.Cartn_x\n_atom_site.Cartn_y\n_atom_site.Cartn_z\n1 C CA GLY A 1 0 0 0\n";
        let refused = open("one.cif", one.as_bytes()).expect_err("one residue");
        assert!(refused.contains("at least three"), "{refused}");
    }
}
