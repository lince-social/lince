//! Asymmetric-unit CIF plus explicit symmetry. Lengths in Å, angles in degrees.
pub mod reference;
pub use crate::cif::Number;
use crate::{MAX_SITES, Result, Source, Span, cif::Cif, element};
use std::collections::{BTreeMap, BTreeSet};
#[derive(Clone, Copy, Debug)]
pub struct Operator {
    pub axes: [[i8; 3]; 3],
    pub translation: [(i32, i32); 3],
}
impl Operator {
    pub fn parse(input: &str) -> Result<Self> {
        let text = input.replace(' ', "").to_ascii_lowercase();
        let components: Vec<_> = text.split(',').collect();
        if components.len() != 3 {
            return Err("expected three symmetry axes".into());
        }
        let mut axes = [[0i8; 3]; 3];
        let mut translation = [(0, 1); 3];
        for (row, mut terms) in components.into_iter().enumerate() {
            while !terms.is_empty() {
                let sign = if terms.starts_with('-') { -1 } else { 1 };
                terms = terms
                    .strip_prefix('+')
                    .or_else(|| terms.strip_prefix('-'))
                    .unwrap_or(terms);
                let end = terms.find(['+', '-']).unwrap_or(terms.len());
                let term = &terms[..end];
                terms = &terms[end..];
                if let Some(i) = ["x", "y", "z"].iter().position(|&v| v == term) {
                    if axes[row][i] != 0 {
                        return Err("repeated symmetry axis".into());
                    }
                    axes[row][i] = sign as i8;
                } else {
                    let (a, b) = term.split_once('/').unwrap_or((term, "1"));
                    let num: i32 = a.parse().map_err(|_| "unsupported symmetry term")?;
                    let den: i32 = b.parse().map_err(|_| "invalid rational translation")?;
                    if !(1..=192).contains(&den)
                        || !(0..=192).contains(&num)
                        || translation[row] != (0, 1)
                    {
                        return Err("unsupported rational translation".into());
                    }
                    translation[row] = (sign * num, den);
                }
            }
        }
        let [[a, b, c], [d, e, f], [g, h, i]] = axes;
        let det = a * (e * i - f * h) - b * (d * i - f * g) + c * (d * h - e * g);
        if det.abs() != 1 {
            return Err("non-unimodular symmetry operator".into());
        }
        Ok(Self { axes, translation })
    }
    fn apply(self, p: [f64; 3]) -> [f64; 3] {
        std::array::from_fn(|r| {
            let (n, d) = self.translation[r];
            let reduced = p.map(|v| v.rem_euclid(1.));
            let coordinate = (f64::from(n) / f64::from(d)
                + self.axes[r]
                    .iter()
                    .zip(reduced)
                    .map(|(c, x)| f64::from(*c) * x)
                    .sum::<f64>())
            .rem_euclid(1.);
            if coordinate == 1. { 0. } else { coordinate }
        })
    }
}
#[derive(Clone, Debug)]
pub struct Site {
    pub label: String,
    pub species: u8,
    pub fractional: [Number; 3],
    pub occupancy: Number,
    xyz: [Span; 3],
    occ: Option<Span>,
}
#[derive(Clone, Debug)]
pub struct Crystal<'a> {
    pub source: Source<'a>,
    cell: [Number; 6],
    cell_spans: [Span; 6],
    sites: Vec<Site>,
    operators: Vec<Operator>,
    pub formula: Option<&'a str>,
    pub formula_units: Option<f64>,
    pub reported_density: Option<Number>,
}
#[derive(Clone, Copy, Debug)]
pub struct Image {
    pub source_site: usize,
    pub operator: usize,
    pub lattice: [u16; 3],
    pub fractional: [f64; 3],
}
const CELL: [&str; 6] = [
    "_cell_length_a",
    "_cell_length_b",
    "_cell_length_c",
    "_cell_angle_alpha",
    "_cell_angle_beta",
    "_cell_angle_gamma",
];
const XYZ: [&str; 3] = [
    "_atom_site_fract_x",
    "_atom_site_fract_y",
    "_atom_site_fract_z",
];
fn volume(v: [f64; 6]) -> Result<f64> {
    let [a, b, c, al, be, ga] = v;
    if [a, b, c].iter().any(|&x| x <= 0.)
        || [al, be, ga]
            .iter()
            .any(|&x| !(0.0..180.).contains(&x) || x == 0.)
    {
        return Err("invalid cell edge or angle".into());
    }
    let [x, y, z] = [al, be, ga].map(|q| q.to_radians().cos());
    let vol = a * b * c * (1. + 2. * x * y * z - x * x - y * y - z * z).sqrt();
    if !vol.is_finite() || vol <= 0. {
        return Err("singular cell metric".into());
    }
    Ok(vol)
}
pub fn read_cif(input: &str) -> Result<Crystal<'_>> {
    let source = Source::new(input)?;
    let cif = Cif::parse(input)?;
    let mut cell_spans = [Span::new(0, 0); 6];
    for (i, tag) in CELL.iter().enumerate() {
        cell_spans[i] = cif.scalar(tag)?;
    }
    let mut cell = [Number {
        value: 0.,
        uncertainty: None,
    }; 6];
    for (i, s) in cell_spans.iter().enumerate() {
        cell[i] = Number::parse(s.text(input))?;
    }
    volume(cell.map(|v| v.value))?;
    let labels = cif.col("_atom_site_label")?;
    if labels.spans.len() > MAX_SITES {
        return Err("too many asymmetric sites".into());
    }
    let mut unique = BTreeSet::new();
    let mut sites = Vec::new();
    for (i, l) in labels.spans.iter().enumerate() {
        let label = l.text(input);
        if label == "." || label == "?" || !unique.insert(label) {
            return Err("missing or duplicate site label".into());
        }
        let species = element(
            cif.text("_atom_site_type_symbol", i, labels.group)?
                .trim_end_matches(|c: char| c.is_ascii_digit() || c == '+' || c == '-'),
        )?;
        let mut xyz = [*l; 3];
        let mut fractional = [cell[0]; 3];
        for (j, t) in XYZ.iter().enumerate() {
            xyz[j] = cif.field(t, i, labels.group)?;
            fractional[j] = Number::parse(xyz[j].text(input))?;
        }
        let occ = cif
            .optional("_atom_site_occupancy")
            .map(|_| cif.field("_atom_site_occupancy", i, labels.group))
            .transpose()?;
        let occupancy = Number::parse(occ.map_or("1", |s| s.text(input)))?;
        if !(0.0..=1.0).contains(&occupancy.value) {
            return Err("invalid site occupancy".into());
        }
        sites.push(Site {
            label: label.to_owned(),
            species,
            fractional,
            occupancy,
            xyz,
            occ,
        });
    }
    let symmetry = cif
        .optional("_space_group_symop_operation_xyz")
        .or_else(|| cif.optional("_symmetry_equiv_pos_as_xyz"));
    let operators = if let Some(col) = symmetry {
        if col.spans.len() > 192 {
            return Err("too many symmetry operators".into());
        }
        col.spans
            .iter()
            .map(|s| Operator::parse(s.text(input)))
            .collect::<Result<_>>()?
    } else {
        let p1 = [
            "_space_group_it_number",
            "_symmetry_int_tables_number",
            "_space_group_name_h-m_alt",
            "_symmetry_space_group_name_h-m",
        ]
        .iter()
        .filter_map(|k| cif.scalar(k).ok())
        .map(|s| s.text(input).replace(' ', ""))
        .collect::<Vec<_>>();
        if p1.is_empty() || p1.iter().any(|v| v != "1" && !v.eq_ignore_ascii_case("P1")) {
            return Err("explicit operators required except for declared P1".into());
        }
        vec![Operator::parse("x,y,z")?]
    };
    let scalar = |tag| cif.scalar(tag).ok().map(|s| s.text(input));
    Ok(Crystal {
        source,
        cell,
        cell_spans,
        operators,
        sites,
        formula: scalar("_chemical_formula_sum"),
        formula_units: scalar("_cell_formula_units_z")
            .map(Number::parse)
            .transpose()?
            .map(|v| v.value),
        reported_density: scalar("_exptl_crystal_density_diffrn")
            .map(Number::parse)
            .transpose()?,
    })
}
impl Crystal<'_> {
    pub fn sites(&self) -> &[Site] {
        &self.sites
    }
    pub fn cell(&self) -> [Number; 6] {
        self.cell
    }
    pub fn operators(&self) -> &[Operator] {
        &self.operators
    }
    pub fn volume_angstrom3(&self) -> f64 {
        volume(self.cell.map(|x| x.value)).expect("validated cell")
    }
    pub fn lattice_vectors(&self) -> [[f64; 3]; 3] {
        let [a, b, c, al, be, ga] = self.cell.map(|v| v.value);
        let (sg, cg) = ga.to_radians().sin_cos();
        let cx = c * be.to_radians().cos();
        [
            [a, 0., 0.],
            [b * cg, b * sg, 0.],
            [
                cx,
                (c * al.to_radians().cos() - cx * cg) / sg,
                self.volume_angstrom3() / (a * b * sg),
            ],
        ]
    }
    pub fn set_cell(&mut self, parameters: [&str; 6]) -> Result<()> {
        let mut cell = self.cell;
        for (i, text) in parameters.iter().enumerate() {
            cell[i] = Number::parse(text)?
        }
        volume(cell.map(|v| v.value))?;
        for (s, v) in self.cell_spans.iter().zip(parameters) {
            self.source.patch(*s, v.to_owned())
        }
        self.cell = cell;
        Ok(())
    }
    pub fn edit_site(
        &mut self,
        label: &str,
        coordinates: [&str; 3],
        occupancy: Option<&str>,
    ) -> Result<()> {
        let i = self
            .sites
            .iter()
            .position(|s| s.label == label)
            .ok_or("unknown site label")?;
        let s = &mut self.sites[i];
        let mut pos = s.fractional;
        for (j, v) in coordinates.iter().enumerate() {
            pos[j] = Number::parse(v)?
        }
        if let Some(v) = occupancy {
            let span = s.occ.ok_or("occupancy column absent")?;
            let value = Number::parse(v)?;
            if !(0.0..=1.0).contains(&value.value) {
                return Err("invalid occupancy".into());
            }
            s.occupancy = value;
            self.source.patch(span, v.into());
        }
        s.fractional = pos;
        for (span, v) in s.xyz.iter().zip(coordinates) {
            self.source.patch(*span, v.to_owned())
        }
        Ok(())
    }
    /// Distinct special positions coincide modulo lattice translations within 1e-6 fractional units.
    pub fn supercell(&self, repeats: [u16; 3], cap: usize) -> Result<Vec<Image>> {
        let replicas = repeats
            .iter()
            .try_fold(1usize, |a, &b| a.checked_mul(b as usize))
            .ok_or("replica overflow")?;
        let cap = cap.min(MAX_SITES);
        if replicas == 0 || replicas > cap {
            return Err("invalid supercell size".into());
        }
        let mut result = Vec::new();
        for (i, s) in self.sites.iter().enumerate() {
            let mut orbit = Vec::<[f64; 3]>::new();
            for (j, op) in self.operators.iter().enumerate() {
                let p = op.apply(s.fractional.map(|v| v.value));
                if orbit.iter().any(|q| {
                    p.iter().zip(q).all(|(a, b)| {
                        let d = (a - b).abs();
                        d.min(1. - d) <= 1e-6
                    })
                }) {
                    continue;
                }
                orbit.push(p);
                if result.len() > cap - replicas {
                    return Err("supercell exceeds image cap".into());
                }
                for x in 0..repeats[0] {
                    for y in 0..repeats[1] {
                        for z in 0..repeats[2] {
                            let lattice = [x, y, z];
                            result.push(Image {
                                source_site: i,
                                operator: j,
                                lattice,
                                fractional: std::array::from_fn(|k| p[k] + f64::from(lattice[k])),
                            });
                        }
                    }
                }
            }
        }
        Ok(result)
    }
    /// Explicit validation only. Counts occupancy-weighted species in one full cell.
    pub fn cell_content(&self) -> Result<BTreeMap<u8, f64>> {
        self.cell_population().map(|(counts, _)| counts)
    }

    // Both density and its occupancy derivative use this same validated orbit.
    pub(crate) fn cell_population(&self) -> Result<(BTreeMap<u8, f64>, Vec<usize>)> {
        let mut counts = BTreeMap::new();
        let mut multiplicities = vec![0; self.sites.len()];
        let mut bins: BTreeMap<[i32; 3], Vec<([f64; 3], f64)>> = BTreeMap::new();
        for im in self.supercell([1; 3], MAX_SITES)? {
            let s = &self.sites[im.source_site];
            let p = im.fractional;
            let bin = p.map(|v| (v * 1e6).floor() as i32);
            let mut occupancy = s.occupancy.value;
            for x in -1..=1 {
                for y in -1..=1 {
                    for z in -1..=1 {
                        let key =
                            std::array::from_fn(|i| (bin[i] + [x, y, z][i]).rem_euclid(1_000_000));
                        if let Some(others) = bins.get(&key) {
                            for (q, occ) in others {
                                if p.iter().zip(q).all(|(a, b)| {
                                    let d = (a - b).abs();
                                    d.min(1. - d) <= 1e-6
                                }) {
                                    occupancy += occ;
                                }
                            }
                        }
                    }
                }
            }
            if occupancy > 1. + 1e-6 {
                return Err("overlapping asymmetric sites exceed total occupancy".into());
            }
            bins.entry(bin).or_default().push((p, s.occupancy.value));
            multiplicities[im.source_site] += 1;
            *counts.entry(s.species).or_default() += s.occupancy.value;
        }
        Ok((counts, multiplicities))
    }
    /// A caller supplies isotope-appropriate molar masses in g/mol.
    pub fn density_g_cm3(&self, mass: impl Fn(u8) -> Option<f64>) -> Result<f64> {
        let mut total = 0.;
        for (z, n) in self.cell_content()? {
            let m = mass(z)
                .filter(|v| v.is_finite() && *v > 0.)
                .ok_or("missing atomic mass")?;
            total += m * n;
        }
        Ok(total / (0.602214076 * self.volume_angstrom3()))
    }
    /// Source-preserving CIF export validates periodic overlap before publishing edits.
    pub fn write_to(&self, out: impl std::io::Write) -> Result<()> {
        self.cell_content()?;
        self.source.write_to(out).map_err(|e| e.to_string())
    }
}
