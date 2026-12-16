//! Deterministic branch search for the one-room timber study. The inputs describe
//! observations and a brief. No known site assignment or expected result is an input.
use super::earth::{self, Densities, Earthworks, Volumes};
use super::stock::{
    Boundary, Change, Component, Draw, Ledger, Location, Lot, MATERIAL_LIMIT, Product,
};
use super::survey::{
    self, Accuracy, Capture, Detection, Landmark, Override, Registration, Scenario, View,
};
use super::{Digest, digest};
use lince_world::site::{HeightGrid, Proxy, SunHours, Water};
use serde::{Deserialize, Serialize};
use std::collections::{BTreeMap, BTreeSet, VecDeque};
use std::sync::Arc;

mod reuse;
pub use reuse::{Planner, Reuse};

type Cell = [usize; 2];

#[derive(Clone, Copy, Debug, Eq, PartialEq, Serialize, Deserialize)]
pub enum Mode {
    Direct,
    Sequential,
    Supernatural,
}

#[derive(Clone, Debug, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Tree {
    pub id: u64,
    pub revision: u64,
    pub base_m: [f64; 3],
    pub sigma_m: f64,
    pub profile_m: Vec<[f64; 2]>,
    pub primitives: BTreeSet<u64>,
    pub length_mm: Option<u64>,
    pub protected: bool,
    pub present: bool,
    pub grade: u8,
    pub defects_mm: Vec<[u64; 2]>,
}

impl Tree {
    fn at(&self) -> Cell {
        [
            self.base_m[0].floor() as usize,
            self.base_m[1].floor() as usize,
        ]
    }
}

#[derive(Clone, Debug, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Brief {
    pub ridge_mm: u64,
    pub trim_mm: u64,
    pub kerf_mm: u64,
    pub required_grade: u8,
    pub retained_trees: usize,
    pub min_hours: f64,
    pub max_ponding_m: f64,
    pub max_extra_drain_cells: usize,
    pub max_settlement_mm: f64,
    pub roof_n_per_m: f64,
    pub max_deflection_mm: f64,
    pub carry_g: u64,
    pub permit_connectors: bool,
    pub max_cost_minor: u64,
    pub stockpile_m3: f64,
    pub max_nodes: usize,
    pub max_position_error_m: f64,
}

impl Default for Brief {
    fn default() -> Self {
        Self {
            ridge_mm: 4200,
            trim_mm: 100,
            kerf_mm: 4,
            required_grade: 2,
            retained_trees: 3,
            min_hours: 3.,
            max_ponding_m: 0.5,
            max_extra_drain_cells: 8,
            max_settlement_mm: 12.,
            roof_n_per_m: 300.,
            max_deflection_mm: 18.,
            carry_g: 600_000,
            permit_connectors: true,
            max_cost_minor: 5_000_000,
            stockpile_m3: 8.,
            max_nodes: 20_000,
            max_position_error_m: 0.1,
        }
    }
}

#[derive(Clone, Debug, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Study {
    pub mode: Mode,
    pub brief: Brief,
    pub capture: Capture,
    pub calibration: u64,
    pub grant: u64,
    pub now_ns: u64,
    pub max_age_ns: u64,
    pub registration: Registration,
    pub trees: Vec<Tree>,
    /// One-metre cells. Mineral surface, with topsoil thickness recorded separately.
    pub size: Cell,
    pub elevations_m: Vec<f64>,
    pub sites: Vec<Cell>,
    pub drainage: BTreeSet<Cell>,
    pub obstacles: BTreeSet<Cell>,
    pub yard: Cell,
    pub pile: Cell,
    pub density: Densities,
    #[serde(default)]
    pub soil_errors: Option<earth::ErrorBounds>,
    pub topsoil_mm: u64,
    pub latitude: f64,
    pub longitude: f64,
    pub day_jd: f64,
}

impl Study {
    /// Reprocess only the pinned window. A later observation must advance its
    /// clock and source through refresh, without borrowing this one's grant.
    pub fn observe(&mut self, views: &[View], protected: &BTreeSet<u64>) -> Result<(), String> {
        if self.capture.digest != survey::fingerprint_views(views)? {
            return Err("survey differs from pinned window".into());
        }
        if !self
            .capture
            .current(self.calibration, self.grant, self.now_ns, self.max_age_ns)
        {
            return Err("unavailable survey capture".into());
        }
        let survey = survey::reconstruct(&self.registration, views)?;
        if !survey.review.is_empty() || survey.accuracy.worst_m > self.brief.max_position_error_m {
            return Err(
                "survey has unresolved identities or check points outside tolerance".into(),
            );
        }
        self.observe_registered(survey.subjects, protected)
    }

    /// Reuse the calibrated measurements retained by the project owner.
    /// Reassociation, permission to cut and grade invalidation follow the
    /// exact same rules as a survey supplied by the camera worker.
    pub(super) fn observe_registered(
        &mut self,
        subjects: Vec<survey::Subject>,
        protected: &BTreeSet<u64>,
    ) -> Result<(), String> {
        let mut trees = Vec::new();
        for subject in subjects.into_iter().filter(|s| s.class == "tree") {
            let mut matches = self.trees.iter().filter(|t| {
                let distance = (t.base_m[0] - subject.at_m[0]).hypot(t.base_m[1] - subject.at_m[1]);
                distance <= self.brief.max_position_error_m + 3. * (t.sigma_m + subject.sigma_m)
            });
            let prior = matches.next();
            let id = prior.map_or(subject.id, |t| t.id);
            if matches.next().is_some()
                || trees.iter().any(|t: &Tree| t.id == id)
                || (prior.is_none() && self.trees.iter().any(|t| t.id == id))
            {
                return Err("identity split or merge requires review".into());
            }
            // A fresh silhouette cannot reauthorize a withdrawn stem or
            // transfer a timber grade to a differently measured billet.
            if prior.is_some_and(|old| !old.present) {
                return Err(format!(
                    "T{id:02} was withdrawn. Review its return before reuse"
                ));
            }
            let length_mm = subject.height_m.map(|h| (h * 1000.).round() as u64);
            let same_material = prior.is_some_and(|old| {
                old.length_mm == length_mm && old.profile_m == subject.profile_m
            });
            let mut next = Tree {
                id,
                revision: prior.map_or(1, |old| old.revision),
                base_m: subject.at_m,
                sigma_m: subject.sigma_m,
                profile_m: subject.profile_m,
                primitives: subject.primitives,
                length_mm,
                protected: protected.contains(&id) || prior.is_some_and(|t| t.protected),
                present: true,
                grade: prior.filter(|_| same_material).map_or(0, |t| t.grade),
                defects_mm: prior.map_or_else(Vec::new, |t| t.defects_mm.clone()),
            };
            if let Some(old) = prior
                && digest(old)? != digest(&next)?
            {
                next.revision = old
                    .revision
                    .checked_add(1)
                    .ok_or("tree revision overflow")?;
            }
            trees.push(next);
        }
        for t in &self.trees {
            if !trees.iter().any(|x| x.id == t.id) {
                // An occluded or missed detection is not evidence of absence.
                let mut unknown = t.clone();
                if unknown.length_mm.take().is_some()
                    || unknown.grade != 0
                    || !unknown.primitives.is_empty()
                {
                    unknown.revision = unknown
                        .revision
                        .checked_add(1)
                        .ok_or("tree revision overflow")?;
                    unknown.grade = 0;
                    unknown.primitives.clear();
                }
                trees.push(unknown);
            }
        }
        if protected.len() > 256
            || protected
                .iter()
                .any(|id| !trees.iter().any(|t| t.id == *id))
        {
            return Err("protected tree identity requires review".into());
        }
        if trees.len() > 256 {
            return Err("Survey exceeds tree capacity".into());
        }
        trees.sort_by_key(|t| t.id);
        self.trees = trees;
        Ok(())
    }

    /// Install a newly timestamped capture only after its measurements,
    /// identity links, footprint and registration have all been accepted.
    pub fn refresh(
        &mut self,
        pin: Capture,
        now_ns: u64,
        views: &[View],
        protected: &BTreeSet<u64>,
    ) -> Result<(), String> {
        if pin.camera != self.capture.camera
            || pin.domain != self.capture.domain
            || now_ns < self.now_ns
            || !pin.current(self.calibration, self.grant, now_ns, self.max_age_ns)
            || pin.interval().ok_or("invalid capture interval")?[1]
                <= self.capture.interval().ok_or("invalid prior interval")?[1]
        {
            return Err("historical, unaligned or unpinned survey".into());
        }
        let mut candidate = self.clone();
        candidate.now_ns = now_ns;
        candidate.capture = pin;
        candidate.observe(views, protected)?;
        candidate.validate()?;
        *self = candidate;
        Ok(())
    }

    fn index(&self, [x, y]: Cell) -> usize {
        y * self.size[0] + x
    }

    fn inside(&self, [x, y]: Cell) -> bool {
        x < self.size[0] && y < self.size[1]
    }

    pub(super) fn validate(&self) -> Result<Accuracy, String> {
        if !self
            .capture
            .current(self.calibration, self.grant, self.now_ns, self.max_age_ns)
        {
            return Err("stale camera observation or revoked survey".into());
        }
        let b = &self.brief;
        if !(1..=500_000).contains(&b.max_nodes)
            || self.sites.len() > 32
            || self.trees.len() > 256
            || !(1..=1_000_000_000).contains(&b.carry_g)
            || !(1..=100).contains(&b.kerf_mm)
            || b.trim_mm > 1_000
            || self.topsoil_mm > 500
            || !(3000..=6000).contains(&b.ridge_mm)
            || !(1.0..=1e6).contains(&b.roof_n_per_m)
            || ![
                b.min_hours,
                b.max_ponding_m,
                b.max_settlement_mm,
                b.max_deflection_mm,
                b.max_position_error_m,
                b.stockpile_m3,
            ]
            .iter()
            .all(|v| (0.0..=1e6).contains(v))
            || self.size.iter().any(|n| !(1..=256).contains(n))
            || self.size[0] * self.size[1] != self.elevations_m.len()
            || self
                .elevations_m
                .iter()
                .any(|v| !v.is_finite() || v.abs() > 10_000.)
            || self
                .sites
                .iter()
                .chain(&self.obstacles)
                .chain(&self.drainage)
                .chain([&self.yard, &self.pile])
                .any(|c| !self.inside(*c))
            || self.yard == self.pile
            || self.drainage.is_empty()
            || (0..2).any(|axis| {
                self.capture.coverage_mm[0][axis] > 0
                    || self.capture.coverage_mm[1][axis] < self.size[axis] as i64 * 1000
            })
        {
            return Err("invalid brief, grid or work limit".into());
        }
        let mut ids = BTreeSet::new();
        let mut primitives = BTreeSet::new();
        for t in &self.trees {
            if !ids.insert(t.id)
                || t.primitives
                    .iter()
                    .any(|&key| key == 0 || !primitives.insert(key))
                || !(1..=9999).contains(&t.id)
                || t.revision == 0
                || !self.inside(t.at())
                || t.base_m[0] < 0.
                || t.base_m[1] < 0.
                || t.base_m.iter().any(|v| !v.is_finite())
                || t.base_m[2].abs() > 10_000.
                || !(0.0..=100.).contains(&t.sigma_m)
                || t.length_mm.is_some_and(|v| !(1..=100_000).contains(&v))
                || t.defects_mm.iter().any(|[a, b]| a >= b || *b > 100_000)
                || t.profile_m.len() > 2048
                || t.primitives.len() > 32_768
                || t.profile_m
                    .iter()
                    .any(|[h, r]| !(0.0..=1000.).contains(h) || !(0.001..=5.).contains(r))
            {
                return Err("invalid or duplicate tree evidence".into());
            }
        }
        let (_, accuracy) = self.registration.fit()?;
        if accuracy.worst_m > b.max_position_error_m {
            return Err("withheld survey residual exceeds the spatial tolerance".into());
        }
        Ok(accuracy)
    }
}

impl Default for Study {
    fn default() -> Self {
        let size = [20, 14];
        let sites = vec![[2, 3], [11, 3]];
        let mut heights = vec![10.; size[0] * size[1]];
        for [x, y] in &sites {
            for j in 0..4 {
                for i in 0..4 {
                    // A terraced bank. Both orientations cover equally many upper
                    // and lower cells. Elevations are the source, not cut volumes.
                    heights[(y + j) * size[0] + x + i] +=
                        if (i + j) % 2 == 0 { 2. } else { -4. / 3. };
                }
            }
        }
        let control = |p| Landmark {
            local: p,
            target_m: p,
            sigma_m: 0.001,
        };
        let registration = Registration {
            // This plot is 20 m wide. A 1 m reference triad at its corner
            // amplifies angular error enough to consume the post trim budget.
            // Tie both levels of the synthetic survey to its perimeter.
            controls: [
                [0., 0., 0.],
                [20., 0., 0.],
                [0., 14., 0.],
                [20., 14., 0.],
                [0., 0., 16.],
                [20., 0., 16.],
                [0., 14., 16.],
                [20., 14., 16.],
            ]
            .map(control)
            .to_vec(),
            checks: [[1., 1., 1.], [-1., 2., 0.], [10., 7., 10.], [17., 11., 9.]]
                .map(control)
                .to_vec(),
            vertical_datum: "survey benchmark".into(),
            frame: "local ENU metres".into(),
            revision: 1,
        };
        let mut study = Self {
            mode: Mode::Direct,
            brief: Brief::default(),
            calibration: 1,
            grant: 1,
            now_ns: 2_000_000_000,
            max_age_ns: 2_000_000_000,
            capture: Capture {
                digest: [0; 32],
                camera: "synthetic survey".into(),
                domain: "study".into(),
                exposure_ns: [1_000_000_000, 1_000_010_000],
                offset_ns: 0,
                sync_error_ns: 10_000,
                received_ns: 1_000_020_000,
                calibration: 1,
                grant: 1,
                coverage_mm: [[0, 0], [20_000, 14_000]],
            },
            registration,
            trees: Vec::new(),
            size,
            elevations_m: heights,
            sites,
            drainage: (0..size[1]).map(|y| [0, y]).collect(),
            obstacles: BTreeSet::new(),
            yard: [9, 10],
            pile: [9, 8],
            density: Densities::default(),
            soil_errors: Some(earth::ErrorBounds {
                elevation_m: 0.005,
                density_kg_m3: Densities {
                    bank_kg_m3: 16.,
                    compacted_kg_m3: 18.,
                    loose_kg_m3: 12.,
                },
            }),
            topsoil_mm: 100,
            latitude: -23.5,
            longitude: -46.6,
            day_jd: 2_460_390.5,
        };
        let views = synthetic_views();
        study.capture.digest = survey::fingerprint_views(&views).expect("finite synthetic survey");
        study
            .observe(&views, &BTreeSet::from([1, 2]))
            .expect("calibrated synthetic views");
        // A separate grade survey is required to turn geometry into cuttable stock.
        for tree in &mut study.trees {
            tree.grade = 2;
        }
        study
    }
}

const GROVE_BASES: [[f64; 2]; 12] = [
    [1.5, 11.5],
    [17.5, 11.5],
    [18.5, 9.5],
    [2.5, 3.5],
    [11.5, 3.5],
    [3.5, 10.5],
    [5.5, 10.5],
    [7.5, 10.5],
    [12.5, 10.5],
    [14.5, 10.5],
    [16.5, 10.5],
    [8.5, 12.5],
];

#[derive(Clone, Debug, Default, Serialize, Deserialize)]
pub struct GroveScore {
    pub matched: usize,
    pub misses: usize,
    pub duplicates: usize,
    pub switches: usize,
    pub unmatched: usize,
    pub unknown_heights: usize,
    pub within_3sigma: usize,
    pub rms_m: Option<f64>,
    pub worst_m: Option<f64>,
}

/// Score a completed survey against independently labelled visible bases in
/// the same frame. Association uses distance alone. A wrong label cannot
/// improve the result by steering the assignment. No observation means no
/// positional claim even if a historical inventory entry is still present.
pub fn score_trees(
    trees: &[Tree],
    reference: &BTreeMap<u64, [f64; 3]>,
    tolerance_m: f64,
) -> Result<GroveScore, String> {
    if !(1..=256).contains(&reference.len())
        || trees.len() > 256
        || !(0.0..=1e6).contains(&tolerance_m)
        || reference
            .iter()
            .any(|(&id, p)| id == 0 || !p.iter().all(|x| x.is_finite()))
    {
        return Err("invalid tree comparison".into());
    }
    let mut score = GroveScore::default();
    let mut seen = BTreeMap::<u64, (f64, &Tree)>::new();
    for tree in trees
        .iter()
        .filter(|t| t.present && !t.primitives.is_empty())
    {
        if !tree.base_m.iter().all(|x| x.is_finite()) || !(0.0..=1e6).contains(&tree.sigma_m) {
            return Err("invalid observation in tree comparison".into());
        }
        let [x, y, z] = tree.base_m;
        let mut best = None;
        let mut second = f64::INFINITY;
        for (&id, &[a, b, c]) in reference {
            let d = (x - a).hypot(y - b).hypot(z - c);
            if d > tolerance_m {
                continue;
            }
            if let Some((_, distance)) = best {
                if distance <= d {
                    second = second.min(d);
                    continue;
                }
                second = distance;
            }
            best = Some((id, d));
        }
        let Some((id, distance)) = best.filter(|&(_, d)| second - d > 1e-9) else {
            score.unmatched += 1;
            continue;
        };
        if let Some((prior, other)) = seen.get(&id) {
            score.duplicates += 1;
            if *prior <= distance {
                // Equal-distance duplicate labels remain unresolved.
                if (*prior - distance).abs() <= 1e-9 && other.id != tree.id {
                    score.unmatched += 1;
                }
                continue;
            }
        }
        seen.insert(id, (distance, tree));
    }
    score.matched = seen.len();
    score.misses = reference.len() - score.matched;
    let mut squared = 0.;
    for (id, (d, tree)) in seen {
        score.switches += usize::from(tree.id != id);
        score.unknown_heights += usize::from(tree.length_mm.is_none());
        score.within_3sigma += usize::from(d <= 3. * tree.sigma_m);
        squared += d * d;
        score.worst_m = Some(score.worst_m.map_or(d, |old| old.max(d)));
    }
    if score.matched > 0 {
        score.rms_m = Some((squared / score.matched as f64).sqrt());
    }
    Ok(score)
}

/// The labelled truth belongs to the synthetic renderer and scorer only.
/// Real captures supply their own surveyed references to score_trees.
pub fn score_grove(study: &Study) -> Result<GroveScore, String> {
    let truth = GROVE_BASES
        .iter()
        .enumerate()
        .map(|(i, &[x, y])| (i as u64 + 1, [x, y, 10.]))
        .collect();
    score_trees(&study.trees, &truth, study.brief.max_position_error_m)
}

/// Generate calibrated detections, with the third crown hidden. No identities
/// or lengths are handed to the estimator.
pub fn synthetic_views() -> Vec<View> {
    let positions = GROVE_BASES;
    [(-3., 1u64), (21., 2)]
        .into_iter()
        .map(|(east, id)| {
            let focal_px = 1000.;
            let detections = positions
                .iter()
                .enumerate()
                .map(|(i, &[e, n])| {
                    let z = n + 18.;
                    let scale = focal_px / z;
                    let height = if i == 3 {
                        4.5
                    } else if i == 2 {
                        1.8
                    } else {
                        2.5
                    };
                    Detection {
                        class: "tree".into(),
                        pixel: [(e - east) * scale, 6. * scale],
                        sigma_px: 0.25,
                        depth: Some(z),
                        profile: vec![[0., 0.23 * scale], [height * scale, 0.20 * scale]],
                        crown_visible: i != 2,
                        visible: true,
                        primitives: vec![id * 100 + i as u64],
                    }
                })
                .collect();
            View {
                id,
                centre: [east, -18., 16.],
                axes: [[1., 0., 0.], [0., 0., -1.], [0., 1., 0.]],
                focal_px,
                principal_px: [0., 0.],
                detections,
            }
        })
        .collect()
}

#[derive(Clone, Copy, Debug, Serialize, Deserialize)]
pub struct Layout {
    pub site: Cell,
    pub rotated: bool,
    pub stepped: bool,
}

impl Layout {
    fn name(self) -> String {
        format!(
            "{} foundation at {}, {} · {} ridge",
            if self.stepped { "Stepped" } else { "Flat" },
            self.site[0],
            self.site[1],
            if self.rotated { "north" } else { "east" }
        )
    }

    fn pad(self) -> Cell {
        if self.rotated { [3, 4] } else { [4, 3] }
    }

    fn garden(self) -> Cell {
        [self.site[0] + 5, self.site[1]]
    }

    fn map(self, [x, y, z]: [f64; 3]) -> [f64; 3] {
        let [a, b] = self.site.map(|v| v as f64);
        if self.rotated {
            [a + 3. - y, b + x, z]
        } else {
            [a + x, b + y, z]
        }
    }
}

#[derive(Clone, Debug, Serialize, Deserialize)]
pub struct Member {
    pub name: String,
    pub tree: u64,
    pub length_mm: u64,
    pub offcut_mm: u64,
    pub lot: u64,
    pub start_m: [f64; 3],
    pub end_m: [f64; 3],
    pub section_mm: [u64; 2],
    pub kerf_g: u64,
    pub trim_g: u64,
}

#[derive(Clone, Debug, Serialize, Deserialize)]
pub struct Panel {
    pub name: String,
    pub lot: u64,
    pub centre_m: [f64; 3],
    pub dimensions_mm: [u64; 3],
}

#[derive(Clone, Debug, Serialize, Deserialize)]
pub struct Step {
    pub id: u64,
    pub after: Vec<u64>,
    pub label: String,
    pub from_s: u64,
    pub until_s: u64,
    pub tool: String,
    pub trips: u64,
    pub route: Vec<Cell>,
    pub transaction: Option<u64>,
}

#[derive(Clone, Debug, Serialize, Deserialize)]
pub struct Support {
    pub ridge_deflection_mm: f64,
    pub weak_connection_mm: f64,
    pub settlement_mm: f64,
    pub wind_margin_n_m: f64,
    pub reactions_n: [f64; 2],
}

#[derive(Clone, Debug, Serialize, Deserialize)]
pub struct Plan {
    pub name: String,
    pub layout: Layout,
    pub mode: Mode,
    pub duration_s: u64,
    pub haul_kg_m: f64,
    pub garden_hours: f64,
    pub cut_m3: f64,
    pub cost_minor: u64,
    pub earth: Earthworks,
    pub soil: Option<earth::Envelope>,
    pub terrain_m: Vec<f64>,
    pub changed_flow_cells: Vec<usize>,
    pub ledgers_checked: usize,
    pub ledger: Ledger,
    pub reservations: BTreeMap<u64, u64>,
    pub members: Vec<Member>,
    pub panels: Vec<Panel>,
    pub scenario: Scenario,
    pub steps: Vec<Step>,
    pub support: Support,
    pub assumptions: Vec<String>,
}

/// Material dependencies are separate from crew order. Independent steps
/// can supply a revised cut list, but their old times never authorize a commit.
#[derive(Clone, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
pub struct Impact {
    pub invalid_steps: Vec<u64>,
    pub independent_steps: Vec<u64>,
    pub derived_lots: Vec<u64>,
}

impl Plan {
    /// A standing tree also participates in shade, site clearance and the
    /// one-metre haul routes. A changed crown needs another final inspection,
    /// without invalidating independent stock transformations.
    pub(super) fn revised_impact(
        &self,
        tree: u64,
        prior: &Study,
        revised: &Study,
    ) -> Option<Impact> {
        let crown = |s: &Study| {
            s.trees.iter().find(|t| t.id == tree && t.present)
                .map(|t| (t.at(), t.base_m, t.length_mm))
        };
        let old = crown(prior);
        let new = crown(revised);
        if !self.reservations.contains_key(&tree) && old == new {
            return None;
        }
        let mut impact = self.impact(tree);
        if old == new {
            return Some(impact);
        }
        let invalid = BTreeSet::from_iter(impact.invalid_steps.drain(..));
        let mut transactions = BTreeSet::new();
        let mut blocked_places = BTreeSet::new();
        if let Some((cell, _, _)) = new {
            if rectangle(self.layout.site, self.layout.pad()).any(|at| at == cell) {
                blocked_places.extend([HOUSE, BANK]);
            }
            if rectangle(self.layout.garden(), [2, 3]).any(|at| at == cell) {
                blocked_places.insert(GARDEN);
            }
            if cell == prior.yard {
                blocked_places.insert(YARD);
            }
            if cell == prior.pile {
                blocked_places.insert(PILE);
            }
            for receipt in self.ledger.postings() {
                if receipt.change.outputs.iter().any(|p| blocked_places.contains(&p.lot.at)) {
                    transactions.insert(receipt.change.transaction);
                }
            }
        }
        impact.independent_steps.clear();
        for step in &self.steps {
            if invalid.contains(&step.id)
                || step.transaction.is_none_or(|id| transactions.contains(&id))
                || new.is_some_and(|(cell, _, _)| step.route.contains(&cell))
            {
                impact.invalid_steps.push(step.id);
            } else {
                impact.independent_steps.push(step.id);
            }
        }
        Some(impact)
    }

    pub fn impact(&self, tree: u64) -> Impact {
        let mut impact = Impact::default();
        if !self.reservations.contains_key(&tree) {
            return impact;
        }
        let mut lots = BTreeSet::from([tree]);
        let mut invalid = BTreeSet::new();
        for receipt in self.ledger.postings() {
            let change = &receipt.change;
            if change.inputs.iter().any(|p| lots.contains(&p.lot)) {
                // If any consumed fraction is invalid the entire atomic
                // transformation must be reissued, including a panel batch.
                invalid.insert(change.transaction);
                lots.extend(change.outputs.iter().map(|p| p.lot.id));
            }
            if change
                .outputs
                .iter()
                .any(|p| p.lot.at == HOUSE && p.lot.grams.contains_key(&Component::DryWood))
            {
                invalid.insert(change.transaction);
            }
        }
        for step in &self.steps {
            if step.transaction.is_none_or(|id| invalid.contains(&id)) {
                impact.invalid_steps.push(step.id);
            } else {
                impact.independent_steps.push(step.id);
            }
        }
        lots.remove(&tree);
        impact.derived_lots = lots.into_iter().collect();
        impact
    }

    pub fn affected_by(&self, tree: u64) -> Vec<String> {
        let mut affected = Vec::new();
        if self.reservations.contains_key(&tree) {
            affected.extend(
                self.members
                    .iter()
                    .filter(|m| m.tree == tree)
                    .map(|m| m.name.clone()),
            );
            affected.extend(
                self.panels
                    .iter()
                    .filter(|p| self.ledger.origins(p.lot).contains(&tree))
                    .map(|p| p.name.clone()),
            );
            affected.extend(
                [
                    "stock reservation",
                    "canopy shade",
                    "load path",
                    "inspection",
                ]
                .map(str::to_owned),
            );
        }
        affected
    }

    pub fn through(&self, at_s: u64) -> impl Iterator<Item = &Step> {
        self.steps.iter().take_while(move |s| s.until_s <= at_s)
    }

    fn dominates(&self, other: &Self) -> bool {
        let no_worse = self.cost_minor <= other.cost_minor
            && self.haul_kg_m <= other.haul_kg_m
            && self.garden_hours >= other.garden_hours
            && self.cut_m3 <= other.cut_m3;
        no_worse
            && (self.cost_minor < other.cost_minor
                || self.haul_kg_m < other.haul_kg_m
                || self.garden_hours > other.garden_hours
                || self.cut_m3 < other.cut_m3)
    }
}

#[derive(Clone, Debug, Serialize, Deserialize)]
pub struct Rejection {
    pub layout: Layout,
    pub reason: String,
    pub exhaustive: bool,
}

#[derive(Clone, Debug, Serialize, Deserialize)]
pub struct Report {
    pub source: Digest,
    pub context: super::ContextEvidence,
    pub accuracy: Accuracy,
    pub alternatives: Vec<Plan>,
    pub frontier: Vec<usize>,
    pub rejected: Vec<Rejection>,
    pub unresolved: Vec<String>,
    pub expanded: usize,
}

#[derive(Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
struct Prepared {
    version: u8,
    source: Digest,
    study: Study,
    branch: u64,
    plan: Plan,
}

impl Report {
    pub fn prepare(&self, live: &Study, index: usize) -> Result<Vec<u8>, String> {
        if digest(live)? != self.source {
            return Err("capture, inventory, grant or task changed".into());
        }
        let plan = self
            .alternatives
            .get(index)
            .ok_or("unavailable site plan")?;
        let check = homestead(live)?;
        if check.context != self.context
            || digest(&check.accuracy)? != digest(&self.accuracy)?
            || check.alternatives.get(index).map(digest).transpose()? != Some(digest(plan)?)
        {
            return Err("candidate differs from replay".into());
        }
        plan.ledger.audit()?;
        if plan.ledger.pending().next().is_some() {
            return Err("unsettled reservations".into());
        }
        serde_json::to_vec(&Prepared {
            version: 1,
            source: self.source,
            study: live.clone(),
            branch: index as u64,
            plan: plan.clone(),
        })
        .map_err(|e| e.to_string())
    }

    pub fn reopen(bytes: &[u8]) -> Result<(Study, Plan), String> {
        if bytes.len() > 16 << 20 {
            return Err("site product exceeds the read limit".into());
        }
        let p: Prepared = serde_json::from_slice(bytes).map_err(|e| e.to_string())?;
        if p.version != 1
            || digest(&p.study)? != p.source
            || serde_json::to_vec(&p).map_err(|e| e.to_string())? != bytes
        {
            return Err("unknown or changed site product".into());
        }
        let index = usize::try_from(p.branch).map_err(|_| "invalid site plan index")?;
        let replay = homestead(&p.study)?;
        if replay.alternatives.get(index).map(digest).transpose()? != Some(digest(&p.plan)?) {
            return Err("stored site plan disagrees with replay".into());
        }
        p.plan.ledger.audit()?;
        Ok((p.study, p.plan))
    }
}

fn rectangle([x, y]: Cell, [w, h]: Cell) -> impl Iterator<Item = Cell> {
    (y..y + h).flat_map(move |v| (x..x + w).map(move |u| [u, v]))
}

fn blocked(study: &Study, at: Cell) -> bool {
    !study.inside(at) || study.drainage.contains(&at) || study.obstacles.contains(&at)
}

/// Four-neighbour routes preserve a full metre of access. The reconstruction
/// is already in a local metric grid. No diagonal corner cutting is allowed.
fn route(
    study: &Study,
    from: Cell,
    to: Cell,
    obstacles: &BTreeSet<Cell>,
) -> Result<Vec<Cell>, String> {
    if blocked(study, from)
        || blocked(study, to)
        || obstacles.contains(&from)
        || obstacles.contains(&to)
    {
        return Err(format!("route endpoint unavailable at {from:?} or {to:?}"));
    }
    let mut queue = VecDeque::from([from]);
    let mut parent = BTreeMap::from([(from, from)]);
    while let Some(at) = queue.pop_front() {
        if at == to {
            let mut path = vec![to];
            let mut p = to;
            while p != from {
                p = parent[&p];
                path.push(p);
            }
            path.reverse();
            return Ok(path);
        }
        for (x, y) in [(0, 1), (1, 0), (0, -1), (-1, 0)] {
            let Some(e) = at[0].checked_add_signed(x) else {
                continue;
            };
            let Some(n) = at[1].checked_add_signed(y) else {
                continue;
            };
            let next = [e, n];
            if !blocked(study, next) && !obstacles.contains(&next) && !parent.contains_key(&next) {
                parent.insert(next, at);
                queue.push_back(next);
            }
        }
    }
    Err(format!("no 1 m access from {from:?} to {to:?}"))
}

#[derive(Clone)]
struct Need {
    name: &'static str,
    len: u64,
    start: [f64; 3],
    end: [f64; 3],
}

fn bill(brief: &Brief, layout: Layout, ground: f64) -> Vec<Need> {
    let mut needs = Vec::new();
    let ridge = brief.ridge_mm as f64 * 0.001;
    let top = ground + 2.4;
    needs.push(Need {
        name: "Ridge",
        len: brief.ridge_mm,
        start: layout.map([2. - ridge * 0.5, 1.5, top]),
        end: layout.map([2. + ridge * 0.5, 1.5, top]),
    });
    let mut post = |name, x: f64, y, z| {
        let base = ground + if layout.stepped && x > 2. { 0.1 } else { 0. };
        let height: f64 = z - base;
        needs.push(Need {
            name,
            len: (height * 1000.).round() as u64,
            start: layout.map([x, y, base]),
            end: layout.map([x, y, z]),
        });
    };
    post("West ridge support", 0.05, 1.5, top - 0.05);
    post("East ridge support", 3.95, 1.5, top - 0.05);
    post("Southwest post", 0.05, 0.05, top - 0.05);
    post("Southeast post", 3.95, 0.05, top - 0.05);
    post("Northwest post", 0.05, 2.95, top - 0.05);
    post("Northeast post", 3.95, 2.95, top - 0.05);
    needs.sort_by_key(|n| (std::cmp::Reverse(n.len), n.name));
    needs
}

pub fn remainder_mm(log: u64, lengths: &[u64], kerf: u64, cuts: u64, trim: u64) -> Option<u64> {
    if log == 0 || lengths.is_empty() || lengths.contains(&0) {
        return None;
    }
    let waste = kerf.checked_mul(cuts)?.checked_add(trim)?;
    let used = lengths
        .iter()
        .try_fold(waste, |sum, &len| sum.checked_add(len))?;
    log.checked_sub(used)
}

fn cuttable(tree: &Tree, need: &Need, b: &Brief) -> bool {
    let Some(log) = tree.length_mm else {
        return false;
    };
    let start = b.trim_mm + b.kerf_mm;
    // Reserve a three-sigma allowance against apparent height and taper.
    // Keep the nominal dimensions in the material account.
    let allowance = 3. * tree.sigma_m;
    let usable = log.saturating_sub((allowance * 1000.).ceil() as u64);
    tree.present
        && !tree.protected
        && tree.grade >= b.required_grade
        && tree.sigma_m <= b.max_position_error_m
        && !tree.primitives.is_empty()
        && tree.profile_m.len() >= 2
        && tree.profile_m.iter().any(|&[h, _]| h <= 0.0005)
        && tree
            .profile_m
            .iter()
            .all(|&[_, r]| r - allowance >= 0.05 * 2f64.sqrt())
        && tree
            .profile_m
            .iter()
            .any(|&[h, _]| h * 1000. + 0.5 >= log as f64)
        && !tree
            .defects_mm
            .iter()
            .any(|&[a, z]| a < start + need.len && z > start)
        && remainder_mm(usable, &[need.len], b.kerf_mm, 2, b.trim_mm).is_some()
}

struct Search<'a> {
    choices: Vec<Vec<usize>>,
    lengths: Vec<u64>,
    trees: &'a [Tree],
    mandatory: BTreeSet<u64>,
    selected: Vec<usize>,
    expanded: &'a mut usize,
    max: usize,
    stop: &'a dyn Fn() -> bool,
}

impl Search<'_> {
    /// Each continuous member needs one unbroken billet. This template mills
    /// one such billet per log and uses sound milling residue in the panels.
    fn assign(
        &mut self,
        accept: &mut dyn FnMut(&[usize]) -> Result<bool, String>,
    ) -> Result<bool, String> {
        if (self.stop)() {
            return Err("study cancelled".into());
        }
        let missing = self
            .mandatory
            .iter()
            .filter(|&&id| !self.selected.iter().any(|&i| self.trees[i].id == id))
            .count();
        if missing > self.choices.len() - self.selected.len() {
            return Ok(false);
        }
        if self.selected.len() == self.choices.len() {
            return accept(&self.selected);
        }
        let k = self.selected.len();
        // Equal-length members have the same grade, section and eligibility.
        // Enumerate combinations once instead of all post permutations.
        let first = if k > 0 && self.lengths[k] == self.lengths[k - 1] {
            self.choices[k]
                .iter()
                .position(|&i| i == self.selected[k - 1])
                .map_or(0, |j| j + 1)
        } else {
            0
        };
        for j in first..self.choices[k].len() {
            let i = self.choices[k][j];
            if self.selected.contains(&i) {
                continue;
            }
            if *self.expanded >= self.max {
                return Err("assignment node budget exhausted".into());
            }
            *self.expanded += 1;
            self.selected.push(i);
            if self.assign(accept)? {
                return Ok(true);
            }
            self.selected.pop();
        }
        Ok(false)
    }
}

fn assign(
    study: &Study,
    layout: Layout,
    needs: &[Need],
    expanded: &mut usize,
    stop: &dyn Fn() -> bool,
    accept: &mut dyn FnMut(&[usize]) -> Result<bool, String>,
) -> Result<(), String> {
    let required: BTreeSet<_> = rectangle(layout.site, layout.pad())
        .chain(rectangle(layout.garden(), [2, 3]))
        .chain([study.pile, study.yard])
        .collect();
    if let Some(c) = required.iter().find(|c| blocked(study, **c)) {
        return Err(format!(
            "protected corridor, obstruction or survey edge at {c:?}"
        ));
    }
    if required.len() != 20 {
        return Err("stockpile, yard and work footprints overlap".into());
    }
    let mut mandatory = BTreeSet::new();
    for tree in study
        .trees
        .iter()
        .filter(|t| t.present && required.contains(&t.at()))
    {
        if tree.protected
            || tree.length_mm.is_none()
            || tree.sigma_m > study.brief.max_position_error_m
        {
            return Err(format!(
                "T{:02} is protected or lacks usable evidence",
                tree.id
            ));
        }
        mandatory.insert(tree.id);
    }
    let present = study.trees.iter().filter(|t| t.present).count();
    if present.saturating_sub(needs.len()) < study.brief.retained_trees {
        return Err("retained canopy below minimum".into());
    }
    // A cart needs a clear one-metre loading cell immediately after felling.
    // Removing one stem cannot also remove another stem in the same cell,
    // even when both were reserved for later cuts.
    let mut standing = BTreeMap::<Cell, Vec<u64>>::new();
    if study.mode == Mode::Sequential {
        for t in study.trees.iter().filter(|t| t.present) {
            standing.entry(t.at()).or_default().push(t.id);
        }
    }
    let mut choices = Vec::new();
    for need in needs {
        let mut obstruction = None;
        let mut candidates: Vec<_> = study
            .trees
            .iter()
            .enumerate()
            .filter(|(_, t)| cuttable(t, need, &study.brief) && !blocked(study, t.at()))
            .filter(|(_, t)| {
                study.mode != Mode::Sequential
                    || stem(t).is_ok_and(|dry| dry + dry / 4 <= study.brief.carry_g)
            })
            .filter(|(_, t)| {
                let Some(others) = standing.get(&t.at()) else { return true };
                let Some(&other) = others.iter().find(|&&id| id != t.id) else { return true };
                obstruction.get_or_insert((t.id, other, t.at()));
                false
            })
            .map(|(i, _)| i)
            .collect();
        candidates.sort_by_key(|&i| {
            let t = &study.trees[i];
            let [x, y] = t.at();
            (
                !mandatory.contains(&t.id),
                t.length_mm,
                x.abs_diff(layout.site[0]) + y.abs_diff(layout.site[1]),
                t.id,
            )
        });
        if candidates.is_empty() {
            if let Some((tree, other, cell)) = obstruction {
                return Err(format!(
                    "{} has no clear loading cell. T{tree:02} shares {cell:?} with T{other:02}",
                    need.name
                ));
            }
            return Err(format!(
                "{} requires one continuous {} mm billet with trim and kerf. Revise the span or supply a separately checked splice design.",
                need.name, need.len
            ));
        }
        choices.push(candidates);
    }
    let mut search = Search {
        trees: &study.trees,
        lengths: needs.iter().map(|n| n.len).collect(),
        choices,
        mandatory,
        selected: Vec::new(),
        expanded,
        max: study.brief.max_nodes,
        stop,
    };
    if !search.assign(accept)? {
        return Err("no compatible assignment for reserved logs and required clearing".into());
    }
    Ok(())
}

const YARD: u64 = 10_001;
const HOUSE: u64 = 10_002;
const GARDEN: u64 = 10_003;
const PILE: u64 = 10_004;
const BANK: u64 = 10_005;
const ATMOSPHERE: u64 = 10_006;
const MINERAL: u64 = 10_010;
const TOPSOIL: u64 = 10_011;
const FASTENERS: u64 = 10_012;

fn location(name: &str, at: Cell, capacity_g: u64) -> Location {
    Location {
        name: name.to_owned(),
        east_north_mm: at.map(|x| x as i64 * 1000 + 500),
        capacity_g,
        custodian: 1,
    }
}

fn stem(tree: &Tree) -> Result<u64, String> {
    let h = tree.length_mm.ok_or("tree requires a usable height")? as f64 / 1000.;
    let mut slices = tree.profile_m.clone();
    slices.sort_by(|a, b| a[0].total_cmp(&b[0]));
    let mut volume = 0.;
    for pair in slices.windows(2) {
        let [a, r] = pair[0];
        let [b, s] = pair[1];
        if b <= a || a >= h {
            continue;
        }
        let dz = b.min(h) - a;
        let q = r + (s - r) * dz / (b - a);
        volume += std::f64::consts::PI * dz * (r * r + r * q + q * q) / 3.;
    }
    Ok((volume * 500_000.).round() as u64)
}

fn open_stock(
    study: &Study,
    layout: Layout,
    earth: &Earthworks,
    soil: Option<earth::Envelope>,
    branch: u64,
) -> Result<Ledger, String> {
    let mut locations = BTreeMap::from([
        (YARD, location("Saw yard", study.yard, 100_000_000)),
        (
            HOUSE,
            location("Installed structure", layout.site, 1_000_000_000),
        ),
        (GARDEN, location("Garden beds", layout.garden(), 50_000_000)),
        (
            PILE,
            location(
                "Loose mineral stockpile",
                study.pile,
                ((study.brief.stockpile_m3 * study.density.loose_kg_m3 * 1000.).round() as u64)
                    .max(1),
            ),
        ),
        (BANK, location("Pad", layout.site, 1_000_000_000)),
        (
            ATMOSPHERE,
            location("Local atmosphere", study.yard, 100_000_000),
        ),
    ]);
    let mut opening = Vec::new();
    if earth.bank_g > 0 {
        let mut bank = Lot::single(MINERAL, "Bank cut", BANK, Component::Mineral, earth.bank_g);
        if let Some(interval) = soil {
            bank.uncertainty_g = interval
                .bank_g
                .map(|g| g.abs_diff(earth.bank_g))
                .into_iter()
                .max()
                .unwrap_or(0);
        }
        opening.push(bank);
    }
    if study.topsoil_mm > 0 {
        opening.push(Lot::single(
            TOPSOIL,
            "Stripped horizon",
            BANK,
            Component::Topsoil,
            12 * study.topsoil_mm * 1200,
        ));
    }
    for t in &study.trees {
        if !t.present || t.length_mm.is_none() || t.profile_m.len() < 2 {
            continue;
        }
        let dry = stem(t)?;
        if dry == 0 {
            continue;
        }
        // Each measured stem carries an explicitly modeled residual crown and root
        // system. The remaining unmeasured trees are outside this measured inventory.
        locations.insert(
            t.id,
            location(&format!("T{:02} base", t.id), t.at(), u64::MAX),
        );
        let mut tree = Lot::single(
            t.id,
            &format!("Standing tree T{:02}", t.id),
            t.id,
            Component::DryWood,
            dry + dry / 5 + dry / 10,
        );
        tree.grams.insert(Component::Water, dry / 4);
        tree.uncertainty_g = dry / 20;
        opening.push(tree);
    }
    let mut ledger = Ledger::new(branch, study.registration.revision, locations, opening)?;
    ledger.authorize(study.brief.permit_connectors, false, None)?;
    Ok(ledger)
}

struct Work<'a> {
    draw: Draw,
    material_g: u64,
    study: &'a Study,
    ledger: Ledger,
    steps: Vec<Step>,
    clock: u64,
    haul: f64,
    audits: usize,
}

impl Work<'_> {
    fn step(
        &mut self,
        label: String,
        tool: &str,
        seconds: u64,
        route: Vec<Cell>,
        grams: u64,
    ) -> Result<(), String> {
        let length = route.len().saturating_sub(1) as u64;
        let (trips, duration, tool) = match self.study.mode {
            Mode::Direct => (0, 1, "Direct simulated edit"),
            Mode::Supernatural => (0, seconds, "Conservative relocation"),
            Mode::Sequential => {
                let trips = grams.div_ceil(self.study.brief.carry_g);
                self.haul += grams as f64 / 1000. * length as f64;
                let duration = trips
                    .checked_mul(2 * length + 20)
                    .and_then(|s| s.checked_add(seconds))
                    .ok_or("duration overflow")?;
                (trips, duration, tool)
            }
        };
        let id = self.steps.len() as u64 + 1;
        let until_s = self
            .clock
            .checked_add(duration)
            .ok_or("schedule overflow")?;
        self.steps.push(Step {
            id,
            after: if id > 1 { vec![id - 1] } else { Vec::new() },
            label,
            from_s: self.clock,
            until_s,
            tool: tool.into(),
            trips,
            route,
            transaction: None,
        });
        self.clock = until_s;
        Ok(())
    }

    fn post(&mut self, mut outputs: Vec<Product>, boundary: Boundary) -> Result<(), String> {
        for product in &mut outputs {
            // A whole move preserves its measurement. Newly cut pieces carry
            // a conservative share of all parent error bounds.
            if self.ledger.lot(product.lot.id).is_none() {
                product.lot.uncertainty_g = product
                    .lot
                    .uncertainty_g
                    .max(self.ledger.uncertainty_g(&product.from)?);
            }
        }
        let step = self.steps.last_mut().ok_or("no scheduled operation")?;
        if step.transaction.is_some() {
            return Err("operation already posted".into());
        }
        let change = Change {
            transaction: step.id,
            holder: 1,
            geometry: self.study.registration.revision,
            until_s: self.clock.checked_add(1).ok_or("lease overflow")?,
            inputs: outputs
                .iter()
                .flat_map(|p| p.from.iter().copied())
                .collect(),
            outputs,
            boundary,
        };
        self.draw.charge(&change, self.material_g)?;
        self.ledger
            .reserve(self.ledger.revision(), step.from_s, change.clone())?;
        self.ledger.commit(&change, change.geometry, self.clock)?;
        step.transaction = Some(change.transaction);
        self.ledger.balance()?;
        self.audits += 1;
        Ok(())
    }

    fn move_lot(&mut self, id: u64, at: u64) -> Result<(), String> {
        let mut lot = self.ledger.lot(id).ok_or("unavailable transfer")?.clone();
        lot.at = at;
        self.post(vec![Product::split(id, lot)], Boundary::Internal)
    }

    fn mill(&mut self, tree: &Tree, need: &Need, path: Vec<Cell>) -> Result<Member, String> {
        let b = &self.study.brief;
        let log = tree.length_mm.ok_or("usable height unknown")?;
        let offcut_mm = remainder_mm(log, &[need.len], b.kerf_mm, 2, b.trim_mm)
            .ok_or("insufficient continuous stock")?;
        let dry = stem(tree)?;
        let billet_g = log * 5;
        let residue = dry
            .checked_sub(billet_g)
            .ok_or("profile cannot supply the section")?;
        let id = tree.id * 100 + 100_000;
        let piece =
            |key, name: &str, at, mass| Lot::single(id + key, name, at, Component::DryWood, mass);
        if self.study.mode == Mode::Sequential && dry + dry / 4 > b.carry_g {
            return Err(format!("T{:02} log exceeds single-load capacity", tree.id));
        }
        self.step(
            format!("Fell T{:02} and move its log", tree.id),
            "Saw and log cart",
            600,
            path,
            dry + dry / 4,
        )?;
        let mut trunk = piece(1, "Green stem", YARD, dry);
        trunk.grams.insert(Component::Water, dry / 4);
        let outputs = [
            trunk,
            piece(2, "Crown and branches", tree.id, dry / 5),
            piece(3, "Stump and roots", tree.id, dry / 10),
        ]
        .map(|l| Product::split(tree.id, l));
        self.post(outputs.to_vec(), Boundary::Internal)?;
        self.step(
            format!("Season and square T{:02}", tree.id),
            "Drying rack and mill",
            86_400,
            vec![],
            0,
        )?;
        let mut out = vec![
            Product::split(id + 1, piece(4, "Squared stock", YARD, billet_g)),
            Product::split(
                id + 1,
                Lot::single(
                    id + 5,
                    "Evaporated water",
                    ATMOSPHERE,
                    Component::Water,
                    dry / 4,
                ),
            ),
        ];
        if residue > 0 {
            out.push(Product::split(
                id + 1,
                piece(6, "Milling chips", YARD, residue),
            ));
        }
        self.post(out, Boundary::Internal)?;
        self.step(
            format!("Cut {} from T{:02}", need.name, tree.id),
            "Crosscut saw",
            90,
            vec![],
            0,
        )?;
        let mut products = Vec::new();
        let kerf_g = 2 * b.kerf_mm * 5;
        let trim_g = b.trim_mm * 5;
        for (key, name, g) in [
            (7, need.name, need.len * 5),
            (8, "Trim", trim_g),
            (9, "Saw residue", kerf_g),
            (10, "Offcut", offcut_mm * 5),
        ] {
            if g > 0 {
                products.push(Product::split(id + 4, piece(key, name, YARD, g)));
            }
        }
        self.post(products, Boundary::Internal)?;
        Ok(Member {
            name: need.name.into(),
            tree: tree.id,
            length_mm: need.len,
            offcut_mm,
            lot: id + 7,
            start_m: need.start,
            end_m: need.end,
            section_mm: [100, 100],
            kerf_g,
            trim_g,
        })
    }
}

fn panels(
    work: &mut Work<'_>,
    layout: Layout,
    ground: f64,
    path: &[Cell],
) -> Result<Vec<Panel>, String> {
    let mut panels = Vec::new();
    let mut products = Vec::new();
    let mut chips: VecDeque<_> = work
        .ledger
        .stock()
        .filter(|l| l.name == "Milling chips")
        .map(|l| (l.id, l.grams[&Component::DryWood]))
        .collect();
    let floor = ground + if layout.stepped { 0.1 } else { 0. };
    let height = ((ground + 2.35 - floor) * 1000.).round() as u64;
    let mid = floor + height as f64 * 0.0005;
    // The opening is one metre wide and two metres high. The course above
    // the opening and the door have independent lot identities.
    for (name, at, size) in [
        ("Floor", [2., 1.5, floor], [4000, 3000, 20]),
        ("Roof", [2., 1.5, ground + 2.46], [4200, 3200, 20]),
        ("West wall", [-0.01, 1.5, mid], [20, 3000, height]),
        ("East wall", [4.01, 1.5, mid], [20, 3000, height]),
        ("North wall", [2., 3.01, mid], [4000, 20, height]),
        ("South wall left", [0.75, -0.01, mid], [1500, 20, height]),
        ("South wall right", [3.25, -0.01, mid], [1500, 20, height]),
        (
            "Header",
            [2., -0.01, floor + 1. + height as f64 * 0.0005],
            [1000, 20, height - 2000],
        ),
        ("Door", [2., -0.01, floor + 1.], [1000, 20, 2000]),
    ] {
        let lot = 20_000 + panels.len() as u64;
        let mass = size.iter().product::<u64>() / 2000;
        let mut remaining = mass;
        let mut from = Vec::new();
        while remaining > 0 {
            let Some((source, available)) = chips.pop_front() else {
                return Err("insufficient milling residue for the complete enclosure".into());
            };
            let grams = available.min(remaining);
            from.push(super::stock::Portion {
                lot: source,
                component: Component::DryWood,
                grams,
            });
            remaining -= grams;
            if available > grams {
                chips.push_front((source, available - grams));
            }
        }
        products.push(Product {
            lot: Lot::single(lot, name, YARD, Component::DryWood, mass),
            from,
        });
        let dimensions_mm = if layout.rotated {
            [size[1], size[0], size[2]]
        } else {
            size
        };
        panels.push(Panel {
            name: name.into(),
            lot,
            centre_m: layout.map(at),
            dimensions_mm,
        });
    }
    work.step(
        "Press recovered fibre into enclosure panels".into(),
        "Panel press",
        7200,
        vec![],
        0,
    )?;
    work.post(products, Boundary::Internal)?;
    for p in &panels {
        let grams = work.ledger.lot(p.lot).ok_or("missing panel")?.grams[&Component::DryWood];
        if work.study.mode == Mode::Sequential && grams > work.study.brief.carry_g {
            return Err(format!("{} exceeds cart capacity", p.name));
        }
        work.step(
            format!("Install {}", p.name),
            "Cart, hoist and temporary bracing",
            300,
            path.to_vec(),
            grams,
        )?;
        work.move_lot(p.lot, HOUSE)?;
    }
    Ok(panels)
}

#[derive(Clone)]
struct Grade {
    earth: Earthworks,
    soil: Option<earth::Envelope>,
    terrain: Vec<f64>,
    changed: Vec<usize>,
    garden_hours: f64,
}

/// Check changed drainage across the entire survey. A raised bed or
/// stockpile can dam an outlet outside the edited cells.
fn drainage_changes(
    study: &Study,
    before: &Water,
    after: &Water,
    phase: &str,
) -> Result<Vec<usize>, String> {
    let mut changed = Vec::new();
    for (i, &depth) in after.fill_depth_m.iter().enumerate() {
        if depth > study.brief.max_ponding_m && depth > before.fill_depth_m[i] {
            let cell = [i % study.size[0], i / study.size[0]];
            return Err(format!(
                "drainage ponding at {cell:?} exceeds the limit after {phase}"
            ));
        }
        if before.downstream[i] != after.downstream[i]
            || before.accumulation[i] != after.accumulation[i]
            || before.fill_depth_m[i] != depth
        {
            changed.push(i);
        }
    }
    for &c in &study.drainage {
        let i = study.index(c);
        if after.accumulation[i].saturating_sub(before.accumulation[i])
            > study.brief.max_extra_drain_cells
        {
            return Err(format!(
                "drainage corridor at {c:?} gains too much catchment after {phase}"
            ));
        }
    }
    Ok(changed)
}

fn grade(
    s: &Study,
    layout: Layout,
    target: f64,
    selected: &BTreeMap<u64, u64>,
    before: &Water,
) -> Result<Grade, String> {
    let mut terrain = s.elevations_m.clone();
    if s.topsoil_mm > 0 {
        // The first material transfer spreads 12 m² of topsoil over 6 m².
        // It precedes grading in the schedule, so a later change to the
        // mineral surface cannot excuse flooding during this operation.
        let raised = 2. * s.topsoil_mm as f64 / 1000.;
        for cell in rectangle(layout.garden(), [2, 3]) {
            terrain[s.index(cell)] += raised;
        }
        let interim = HeightGrid::new(s.size[0], s.size[1], 1., terrain.clone())?;
        drainage_changes(s, before, &Water::derive(&interim), "topsoil delivery")?;
    }
    let mut volumes = Volumes::default();
    let [x, y] = layout.site;
    for c in rectangle(layout.site, layout.pad()) {
        let i = s.index(c);
        let along = if layout.rotated { c[1] - y } else { c[0] - x };
        let z = target
            + if layout.stepped && along >= 2 {
                0.1
            } else {
                0.
            };
        // The survey is piecewise constant over each cell. Triangulated source
        // surfaces use earth::integrate to clip partial cells and sign changes.
        let diff = terrain[i] - z;
        volumes.cut_m3 += diff.max(0.);
        volumes.fill_m3 += (-diff).max(0.);
        terrain[i] = z;
    }
    let earth = earth::balance(volumes, s.density, s.brief.stockpile_m3)?;
    let soil = s
        .soil_errors
        .map(|error| {
            earth::envelope(
                rectangle(layout.site, layout.pad())
                    .map(|c| s.elevations_m[s.index(c)] - terrain[s.index(c)]),
                s.density,
                error,
                s.brief.stockpile_m3,
            )
        })
        .transpose()?;
    terrain[s.index(s.pile)] += earth.pile_m3;
    let grid = Arc::new(HeightGrid::new(s.size[0], s.size[1], 1., terrain.clone())?);
    let water = Water::derive(&grid);
    let changed = drainage_changes(s, before, &water, "grading and stockpiling")?;
    for c in rectangle(layout.site, layout.pad()).chain(rectangle(layout.garden(), [2, 3])) {
        if water.fill_depth_m[s.index(c)] > s.brief.max_ponding_m {
            return Err(format!("drainage ponding at {c:?} exceeds the limit"));
        }
    }
    let mut sun = SunHours::compute(grid, s.latitude, s.longitude, s.day_jd, 1, 48)?;
    let [w, h] = layout.pad();
    sun.set_proxy(
        HOUSE,
        Some(Proxy {
            min: [x, y],
            end: [x + w, y + h],
            roof_m: target + 2.47,
        }),
    )?;
    for tree in s
        .trees
        .iter()
        .filter(|t| t.present && !selected.contains_key(&t.id))
    {
        let [e, n] = tree.at();
        let crown = tree.length_mm.map_or(8., |l| l as f64 / 1000.);
        sun.set_proxy(
            tree.id,
            Some(Proxy {
                min: [e, n],
                end: [e + 1, n + 1],
                roof_m: tree.base_m[2] + crown,
            }),
        )?;
    }
    let hours: Vec<_> = sun.hours().collect();
    let garden_hours = rectangle(layout.garden(), [2, 3])
        .map(|c| hours[s.index(c)])
        .fold(24., f64::min);
    if garden_hours < s.brief.min_hours {
        return Err(format!(
            "least-lit bed has only {garden_hours:.1} h of direct sun"
        ));
    }
    Ok(Grade {
        earth,
        soil,
        terrain,
        changed,
        garden_hours,
    })
}

#[test]
fn a_bed_or_pile_cannot_close_the_only_outlet_of_a_neighbouring_cell() {
    for ([x, y], phase) in [([9, 4], "topsoil delivery"), ([10, 8], "grading and stockpiling")] {
        let mut study = Study::default();
        study.brief.max_ponding_m = 0.1;
        study.brief.max_extra_drain_cells = 10_000;
        let layout = Layout { site: study.sites[0], rotated: false, stepped: false };
        // The basin initially drains west through the future bed or pile.
        for cell in rectangle([x - 1, y - 1], [3, 3]) {
            if cell != [x, y] && cell != [x - 1, y] {
                let i = study.index(cell);
                study.elevations_m[i] = 11.;
            }
        }
        let grid = HeightGrid::new(study.size[0], study.size[1], 1., study.elevations_m.clone()).unwrap();
        let before = Water::derive(&grid);
        assert_eq!(before.fill_depth_m[study.index([x, y])], 0.);
        let err = grade(&study, layout, 10., &BTreeMap::new(), &before).err().unwrap();
        assert!(err.contains(phase) && err.contains(&format!("[{x}, {y}]")), "{err}");
    }
}

fn support(b: &Brief, members: &[Member], ledger: &Ledger) -> Result<Support, String> {
    let ridge = members
        .iter()
        .find(|m| m.name == "Ridge")
        .ok_or("missing ridge")?;
    let [a, z] = ["West ridge support", "East ridge support"]
        .map(|name| members.iter().find(|m| m.name == name));
    let (a, z) = (
        a.ok_or("missing west support")?,
        z.ok_or("missing east support")?,
    );
    let span = (a.end_m[0] - z.end_m[0]).hypot(a.end_m[1] - z.end_m[1]);
    if ridge.length_mm as f64 * 0.001 < span + 0.1
        || [a, z]
            .iter()
            .any(|m| (m.end_m[2] + 0.05 - ridge.start_m[2]).abs() > 0.001)
        || ledger.lot(FASTENERS).is_none()
    {
        return Err("ridge lacks bearing, contact or connections".into());
    }
    let load = b.roof_n_per_m;
    let inertia = crate::geist::fourth_power(0.1) / 12.;
    let deflection = 1000. * 5. * load * crate::geist::fourth_power(span) / (384. * 11e9 * inertia);
    let weak = deflection * 1.25;
    let mass_kg = ledger
        .stock()
        .filter(|l| l.at == HOUSE)
        .flat_map(|l| l.grams.values())
        .map(|g| *g as f64 / 1000.)
        .sum::<f64>();
    let pressure_kpa = (mass_kg * 9.81 + load * span) / (12. * 1000.);
    let settlement = 2. * 0.5 * pressure_kpa;
    let wind_margin = mass_kg * 9.81 * 1.5 - 300. * 4. * 2.4 * 1.2;
    if weak > b.max_deflection_mm || settlement > b.max_settlement_mm || wind_margin <= 0. {
        return Err(format!(
            "modeled deflection {weak:.2} mm, settlement {settlement:.2} mm, wind margin {wind_margin:.1} N m"
        ));
    }
    Ok(Support {
        ridge_deflection_mm: deflection,
        weak_connection_mm: weak,
        settlement_mm: settlement,
        wind_margin_n_m: wind_margin,
        reactions_n: [load * span * 0.5; 2],
    })
}

fn evaluate(
    s: &Study,
    layout: Layout,
    branch: u64,
    before: &Water,
    expanded: &mut usize,
    stop: &dyn Fn() -> bool,
    material_g: u64,
    planner: &mut Planner,
) -> Result<Plan, String> {
    let [x, y] = layout.site;
    let target = s.elevations_m[s.index([x.saturating_sub(1), y])];
    let needs = bill(&s.brief, layout, target);
    if !s.brief.permit_connectors {
        return Err("connector import is outside the brief".into());
    }
    let mut result = None;
    let mut rejected = None;
    let mut attempts = BTreeSet::new();
    let search = assign(s, layout, &needs, expanded, stop, &mut |selection| {
        // Permuting identical cuts does not change the residual stock. Avoid
        // an expensive sunlight solve for every permutation of the same logs.
        let mut cuts: Vec<_> = selection
            .iter()
            .zip(&needs)
            .map(|(&i, n)| (n.len, s.trees[i].id))
            .collect();
        cuts.sort_unstable();
        if !attempts.insert(cuts) {
            return Ok(false);
        }
        if attempts.len() > 8 {
            return Err("layout evaluation budget exhausted".into());
        }
        match realize(s, layout, branch, before, &needs, selection, material_g, planner) {
            Err(reason) if reason == MATERIAL_LIMIT => Err(reason),
            Ok(plan) => {
                result = Some(plan);
                Ok(true)
            }
            Err(reason) => {
                rejected = Some(reason);
                Ok(false)
            }
        }
    });
    if let Some(plan) = result {
        return Ok(plan);
    }
    let reason = search.err().ok_or("unavailable assignment")?;
    if reason == "study cancelled" || reason == MATERIAL_LIMIT {
        return Err(reason);
    }
    if let Some(rejection) = rejected {
        // This bounded fixture does not enumerate all felling orders or routes.
        return Err(format!(
            "{rejection} · {reason} · other sequences unexamined"
        ));
    }
    Err(reason)
}

fn realize(
    s: &Study,
    layout: Layout,
    branch: u64,
    before: &Water,
    needs: &[Need],
    selected: &[usize],
    material_g: u64,
    planner: &mut Planner,
) -> Result<Plan, String> {
    let [x, y] = layout.site;
    let target = s.elevations_m[s.index([x.saturating_sub(1), y])];
    let reservations: BTreeMap<_, _> = selected
        .iter()
        .map(|&i| {
            let tree = &s.trees[i];
            (tree.id, tree.revision)
        })
        .collect();
    let mut obstacles: BTreeSet<_> = s
        .trees
        .iter()
        .filter(|t| t.present && !reservations.contains_key(&t.id))
        .map(Tree::at)
        .collect();
    let door = if layout.rotated {
        [x + 3, y + 2]
    } else {
        [x + 2, y.checked_sub(1).ok_or("door off plot")?]
    };
    // Keep the finished access path outside the assembly and the occupied
    // stockpile even when bulk transport itself is exempted.
    let mut occupied = obstacles.clone();
    occupied.insert(s.pile);
    occupied.extend(rectangle(layout.site, layout.pad()));
    occupied.extend(rectangle(layout.garden(), [2, 3]));
    let access = route(s, s.yard, door, &occupied)?;
    let transport = |from: Cell, to: Cell, blocked: &BTreeSet<Cell>| {
        if s.mode == Mode::Sequential {
            route(s, from, to, blocked)
        } else {
            Ok(Vec::new())
        }
    };
    let pile_route = transport(layout.site, s.pile, &obstacles)?;
    let garden_route = if s.topsoil_mm > 0 {
        transport(layout.site, layout.garden(), &obstacles)?
    } else {
        Vec::new()
    };
    let grade = planner.grade(s, layout, target, &reservations, before)?;
    let mut work = Work {
        draw: Draw::default(),
        material_g,
        study: s,
        ledger: open_stock(s, layout, &grade.earth, grade.soil, branch)?,
        steps: Vec::new(),
        clock: 0,
        haul: 0.,
        audits: 0,
    };
    let mut members = Vec::new();
    let mut scenario = Scenario::new(&s.capture);
    // A reserved tree still obstructs a cart up to its actual felling step.
    obstacles.extend(selected.iter().map(|&i| s.trees[i].at()));
    for (&index, need) in selected.iter().zip(needs) {
        let tree = &s.trees[index];
        obstacles.remove(&tree.at());
        let path = transport(tree.at(), s.yard, &obstacles)?;
        members.push(work.mill(tree, need, path)?);
        scenario.replace(
            &s.capture,
            Override {
                occurrence: tree.id,
                at_m: tree.base_m,
                extent_m: [0.5, 0.5, tree.length_mm.unwrap_or(0) as f64 / 1000.],
                suppressed: tree.primitives.clone(),
                removed: true,
            },
        )?;
    }
    if s.topsoil_mm > 0 {
        work.step(
            "Strip and retain topsoil in the garden".into(),
            "Soil cart",
            360,
            garden_route,
            12 * s.topsoil_mm * 1200,
        )?;
        work.move_lot(TOPSOIL, GARDEN)?;
    }
    if grade.earth.bank_g > 0 {
        let mut products = Vec::new();
        for (id, at, name, g) in [
            (30_001, BANK, "Compacted fill", grade.earth.fill_g),
            (30_002, PILE, "Loose stockpile", grade.earth.pile_g),
        ] {
            if g > 0 {
                let mut lot = Lot::single(id, name, at, Component::Mineral, g);
                if let Some(interval) = grade.soil {
                    let range = if at == BANK {
                        interval.compacted_g
                    } else {
                        interval.surplus_g
                    };
                    lot.uncertainty_g = range[0].abs_diff(g).max(range[1].abs_diff(g));
                }
                products.push(Product::split(MINERAL, lot));
            }
        }
        work.step(
            "Grade pad and route surplus directly to pile".into(),
            "Soil cart and compactor",
            2400,
            pile_route,
            grade.earth.pile_g,
        )?;
        work.post(products, Boundary::Internal)?;
    }
    work.step(
        "Receive modeled connector kit".into(),
        "Cart",
        180,
        access.clone(),
        20_000,
    )?;
    work.post(
        vec![Product {
            lot: Lot::single(FASTENERS, "Connector kit", HOUSE, Component::Metal, 20_000),
            from: vec![],
        }],
        Boundary::Import { shipment: 1 },
    )?;
    // The bill is cut longest first. Installation reverses the dependency:
    // every post must be supported and braced before the ridge is placed.
    for m in members
        .iter()
        .filter(|m| m.name != "Ridge")
        .chain(members.iter().filter(|m| m.name == "Ridge"))
    {
        if m.name == "Ridge"
            && members
                .iter()
                .filter(|x| x.name != "Ridge")
                .any(|x| work.ledger.lot(x.lot).is_none_or(|l| l.at != HOUSE))
        {
            return Err("missing temporary support".into());
        }
        work.step(
            format!("Install {}", m.name),
            "Cart, brace and hoist",
            360,
            access.clone(),
            m.length_mm * 5,
        )?;
        work.move_lot(m.lot, HOUSE)?;
    }
    let panels = panels(&mut work, layout, target, &access)?;
    work.ledger.audit()?;
    let support = planner.support(s, &members, &work.ledger)?;
    work.step(
        "Remove temporary bracing and inspect".into(),
        "Survey",
        600,
        vec![],
        0,
    )?;
    let cost_minor = work
        .clock
        .checked_add(20_000)
        .and_then(|n| n.checked_add((work.haul * 0.1).ceil() as u64))
        .ok_or("cost overflow")?;
    if cost_minor > s.brief.max_cost_minor {
        return Err(format!("cost {cost_minor} exceeds the budget"));
    }
    Ok(Plan {
        name:layout.name(), layout, mode:s.mode, duration_s:work.clock, haul_kg_m:work.haul,
        garden_hours:grade.garden_hours, cut_m3:grade.earth.volumes.cut_m3, cost_minor,
        earth:grade.earth, soil:grade.soil, terrain_m:grade.terrain, changed_flow_cells:grade.changed,
        ledgers_checked:work.audits, ledger:work.ledger, reservations, members, panels,
        scenario, steps:work.steps, support,
        assumptions:vec![
            match s.mode {
                Mode::Direct => "Direct simulated edits. One tick per operation, no transport cost. The access route is a final clearance witness.",
                Mode::Sequential => "One crew and cart. One-metre grid routes, no diagonal cutting. Turning radii, slope limits and temporary braces require further checks.",
                Mode::Supernatural => "Explicit transport exception only. Relocation consumes no trips. Processing takes simulated time. Material, placement, support and final access checks remain active.",
            }.into(),
            Water::ASSUMPTIONS.into(),
            "One day of half-hour sun samples. Unmeasured crowns use an 8 m shade proxy.".into(),
            "Modeled stock at 500 kg/m³ dry. Crown 20%, stump and roots 10%, water 25% of stem dry mass.".into(),
            "Pressed fibre yield and temporary bracing are assumed. Connector kit imported.".into(),
            "Simply supported ridge at 11 GPa, 25% flexibility sensitivity, 300 Pa wind. Uniform 2 m foundation layer at 0.5 per MPa.".into(),
            "Simulation only. Durability, connection capacity and actual soil response remain unverified.".into(),
        ],
    })
}

pub fn homestead(study: &Study) -> Result<Report, String> {
    run(study, || false)
}

#[test]
fn hauling_a_log_requires_a_clear_loading_cell_after_felling() {
    let mut study = Study { mode: Mode::Sequential, ..Study::default() };
    let ridge = study.trees.iter().find(|t| t.id == 4).unwrap().base_m;
    let retained = study.trees.iter_mut().find(|t| t.id == 1).unwrap();
    assert!(retained.protected);
    retained.base_m = ridge;
    let result = homestead(&study).unwrap();
    assert!(result.alternatives.is_empty());
    assert!(result.rejected.iter().any(|r| {
        r.reason.contains("loading cell") && r.reason.contains("T04") && r.reason.contains("T01")
    }));
    study.trees.iter_mut().find(|t| t.id == 1).unwrap().present = false;
    assert!(!homestead(&study).unwrap().alternatives.is_empty());
}

pub fn run(study: &Study, stop: impl Fn() -> bool) -> Result<Report, String> {
    run_budgeted(study, stop, u64::MAX)
}

/// The ceiling applies to each active candidate including candidates which
/// will later fail a site constraint. The first overrun aborts the entire
/// trial so a successful report always has the original replay ordering.
pub fn run_budgeted(
    study: &Study,
    stop: impl Fn() -> bool,
    material_g: u64,
) -> Result<Report, String> {
    Planner::default().run_budgeted(study, stop, material_g)
}

fn run_internal(
    study: &Study, stop: impl Fn() -> bool, material_g: u64, planner: &mut Planner,
) -> Result<Report, String> {
    if stop() { return Err("study cancelled".into()); }
    let accuracy = study.validate()?;
    planner.begin(study)?;
    let source = digest(study)?;
    let grid = HeightGrid::new(study.size[0], study.size[1], 1., study.elevations_m.clone())?;
    let before = Water::derive(&grid);
    let mut report = Report {
        source,
        context: super::context::measure(study, source)?,
        accuracy,
        alternatives: Vec::new(),
        frontier: Vec::new(),
        rejected: Vec::new(),
        unresolved: Vec::new(),
        expanded: 0,
    };
    if study.soil_errors.is_none() {
        report
            .unresolved
            .push("No surveyed elevation or density bounds. Nominal soil balance only.".into());
    }
    for t in &study.trees {
        if t.present && t.length_mm.is_none() {
            report
                .unresolved
                .push(format!("T{:02} has no measured height", t.id));
        }
    }
    let generated;
    let sites = if study.sites.is_empty() {
        let mut ranked = Vec::new();
        for y in 0..study.size[1].saturating_sub(2) {
            if stop() {
                return Err("study cancelled".into());
            }
            for x in 0..study.size[0].saturating_sub(6) {
                let site = [x, y];
                let garden = Layout {
                    site,
                    rotated: false,
                    stepped: false,
                }
                .garden();
                if rectangle(garden, [2, 3]).any(|c| blocked(study, c)) {
                    continue;
                }
                let target = study.elevations_m[study.index([x.saturating_sub(1), y])];
                let mut best = f64::INFINITY;
                for rotated in [false, true] {
                    let l = Layout {
                        site,
                        rotated,
                        stepped: false,
                    };
                    let mut delta = 0.;
                    for cell in rectangle(site, l.pad()) {
                        if blocked(study, cell) {
                            delta = f64::INFINITY;
                            break;
                        }
                        delta += (study.elevations_m[study.index(cell)] - target).abs();
                    }
                    best = best.min(delta);
                }
                if best.is_finite() {
                    ranked.push((best, site));
                }
            }
        }
        ranked.sort_by(|a, b| a.0.total_cmp(&b.0).then(a.1.cmp(&b.1)));
        let limit = (study.brief.max_nodes / 64).clamp(1, 32);
        if ranked.len() > limit {
            report.unresolved.push(format!("Terrain search retained {limit} of {} candidate origins. Other sites remain unexamined.",ranked.len()));
        }
        generated = ranked
            .into_iter()
            .take(limit)
            .map(|(_, site)| site)
            .collect::<Vec<_>>();
        if generated.is_empty() {
            report
                .unresolved
                .push("No unobstructed footprint fits the selected survey".into());
        }
        &generated
    } else {
        &study.sites
    };
    for (i, &site) in sites.iter().enumerate() {
        for rotated in [false, true] {
            for stepped in [false, true] {
                if stop() {
                    return Err("study cancelled".into());
                }
                if report.alternatives.len() >= 16 {
                    if !report
                        .unresolved
                        .iter()
                        .any(|s| s.starts_with("Alternative retention"))
                    {
                        report.unresolved.push(
                            "Alternative retention budget exhausted. Some sites remain unexamined."
                                .into(),
                        );
                    }
                    continue;
                }
                let layout = Layout {
                    site,
                    rotated,
                    stepped,
                };
                let branch = 1 + 4 * i as u64 + 2 * u64::from(rotated) + u64::from(stepped);
                match evaluate(
                    study,
                    layout,
                    branch,
                    &before,
                    &mut report.expanded,
                    &stop,
                    material_g,
                    planner,
                ) {
                    Ok(plan) => report.alternatives.push(plan),
                    Err(reason) if reason == "study cancelled" || reason == MATERIAL_LIMIT => {
                        return Err(reason);
                    }
                    Err(reason) => {
                        let exhaustive =
                            !reason.contains("budget exhausted") && !reason.contains("unexamined");
                        if !exhaustive {
                            report
                                .unresolved
                                .push(format!("{} · {reason}", layout.name()));
                        }
                        report.rejected.push(Rejection {
                            layout,
                            reason,
                            exhaustive,
                        });
                    }
                }
            }
        }
    }
    report.frontier = report
        .alternatives
        .iter()
        .enumerate()
        .filter(|(_, a)| !report.alternatives.iter().any(|b| b.dominates(a)))
        .map(|(i, _)| i)
        .collect();
    Ok(report)
}
