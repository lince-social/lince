//! Source-backed, bounded structural exchange. All Cartesian coordinates are in ångströms.
pub mod bcif;
mod cif;
pub mod crystal;
pub mod macromolecule;
pub mod mol;
pub mod properties;

use std::{
    collections::BTreeMap,
    io::{self, Write},
};
pub type Result<T> = std::result::Result<T, String>;
pub(crate) const MAX_BYTES: usize = 256 * 1024 * 1024;
pub(crate) const MAX_SITES: usize = 1_000_000;
const SYMBOLS: &str = "H He Li Be B C N O F Ne Na Mg Al Si P S Cl Ar K Ca Sc Ti V Cr Mn Fe Co Ni Cu Zn Ga Ge As Se Br Kr Rb Sr Y Zr Nb Mo Tc Ru Rh Pd Ag Cd In Sn Sb Te I Xe Cs Ba La Ce Pr Nd Pm Sm Eu Gd Tb Dy Ho Er Tm Yb Lu Hf Ta W Re Os Ir Pt Au Hg Tl Pb Bi Po At Rn Fr Ra Ac Th Pa U Np Pu Am Cm Bk Cf Es Fm Md No Lr Rf Db Sg Bh Hs Mt Ds Rg Cn Nh Fl Mc Lv Ts Og";
pub fn element_symbol(z: u8) -> Option<&'static str> {
    SYMBOLS
        .split_ascii_whitespace()
        .nth(usize::from(z.checked_sub(1)?))
}
fn element(s: &str) -> Result<u8> {
    SYMBOLS
        .split_ascii_whitespace()
        .position(|v| v.eq_ignore_ascii_case(s))
        .map(|n| (n + 1) as u8)
        .ok_or_else(|| format!("unsupported element {s}"))
}
#[derive(Default, Debug, Clone)]
pub struct Atoms {
    pub species: Vec<u8>,
    pub positions: Vec<[f32; 3]>,
    pub flags: Vec<u8>,
}
impl Atoms {
    fn push(&mut self, z: u8, xyz: [f32; 3], flags: u8) -> Result<()> {
        if !xyz.iter().all(|v| v.is_finite()) {
            return Err("non-finite position".into());
        }
        self.positions.push(xyz);
        self.species.push(z);
        self.flags.push(flags);
        Ok(())
    }
}
#[derive(Clone, Copy, Debug, Default, PartialEq, serde::Serialize, serde::Deserialize)]
pub struct Population {
    pub amount_mol: Option<f64>,
    pub represented_population: Option<f64>,
    pub rendered_instances: usize,
    pub sample_sites: usize,
    pub replicas: usize,
}
/// Portable specimen metadata stored with the immutable input by the asset owner.
/// Computational populations are explicit. Exchange coordinates always describe only the authored sites.
#[derive(Clone, Debug, Default, PartialEq, serde::Serialize, serde::Deserialize)]
pub struct Metadata {
    pub origin: Option<String>,
    pub license: Option<String>,
    pub population: Population,
}
#[derive(Clone, Copy, Debug, PartialEq, Eq, PartialOrd, Ord)]
struct Span {
    start: u32,
    end: u32,
}
impl Span {
    fn new(a: usize, b: usize) -> Self {
        Self {
            start: a as u32,
            end: b as u32,
        }
    }
    fn text(self, s: &str) -> &str {
        &s[self.start as usize..self.end as usize]
    }
}
/// Retains the immutable original and overlays edits on individual, disjoint fields.
#[derive(Clone, Debug)]
pub struct Source<'a> {
    original: &'a str,
    patches: BTreeMap<Span, String>,
    pub metadata: Metadata,
}
impl<'a> Source<'a> {
    fn new(s: &'a str) -> Result<Self> {
        if s.len() > MAX_BYTES {
            return Err("source exceeds 256 MiB".into());
        }
        Ok(Self {
            original: s,
            patches: BTreeMap::new(),
            metadata: Metadata::default(),
        })
    }
    pub fn original(&self) -> &'a str {
        self.original
    }
    fn patch(&mut self, span: Span, value: String) {
        self.patches.insert(span, value);
    }
    pub fn write_to(&self, mut out: impl Write) -> io::Result<()> {
        let mut cursor = 0;
        for (span, v) in &self.patches {
            out.write_all(&self.original.as_bytes()[cursor..span.start as usize])?;
            out.write_all(v.as_bytes())?;
            cursor = span.end as usize;
        }
        out.write_all(&self.original.as_bytes()[cursor..])
    }
}
