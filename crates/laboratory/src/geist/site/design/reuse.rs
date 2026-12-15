//! Retain pure calculations across private revisions. Candidate scheduling,
//! material draws, costs, search order, grants and selections always run again.
use super::{
    BTreeMap, Digest, FASTENERS, Grade, HOUSE, Layout, Ledger, Member, Report, Study, Support,
    Water, digest, grade, run_internal, support,
};
use serde::{Deserialize, Serialize};

const LIMIT: usize = 16 << 20;

#[derive(Clone, Copy, Debug, Default, Eq, PartialEq, Serialize, Deserialize)]
pub struct Reuse {
    pub terrain_hits: usize,
    pub terrain_rebuilt: usize,
    pub support_hits: usize,
    pub support_rebuilt: usize,
    pub reused_bytes: usize,
    pub retained_bytes: usize,
    pub evictions: usize,
}

#[derive(Default)]
pub struct Planner {
    authority: Option<Digest>,
    surface: Digest,
    grades: BTreeMap<Digest, (Result<Grade, String>, usize)>,
    supports: BTreeMap<Digest, (Result<Support, String>, usize)>,
    stats: Reuse,
}

impl Planner {
    pub fn run(&mut self, study: &Study, stop: impl Fn() -> bool) -> Result<Report, String> {
        self.run_budgeted(study, stop, u64::MAX)
    }

    pub fn run_budgeted(
        &mut self, study: &Study, stop: impl Fn() -> bool, material_g: u64,
    ) -> Result<Report, String> {
        match run_internal(study, stop, material_g, self) {
            Ok(result) => Ok(result),
            Err(reason) => {
                // This also releases observations after an expired grant.
                *self = Self::default();
                Err(reason)
            }
        }
    }

    pub fn reuse(&self) -> Reuse { self.stats }

    pub(super) fn begin(&mut self, s: &Study) -> Result<(), String> {
        let authority = digest(&(
            "site-solver/1", &s.capture.camera, s.calibration, s.grant, &s.registration,
        ))?;
        if self.authority != Some(authority) {
            *self = Self::default();
            self.authority = Some(authority);
        }
        self.stats = Reuse { retained_bytes: self.stats.retained_bytes, ..Reuse::default() };
        self.surface = digest(&(
            s.size, &s.elevations_m, &s.drainage, s.density, s.soil_errors,
            s.topsoil_mm, s.pile, s.latitude, s.longitude, s.day_jd,
            s.brief.min_hours, s.brief.max_ponding_m, s.brief.max_extra_drain_cells,
            s.brief.stockpile_m3,
        ))?;
        Ok(())
    }

    fn reserve(&mut self, bytes: usize) -> bool {
        if bytes > LIMIT {
            return false;
        }
        while self.stats.retained_bytes + bytes > LIMIT {
            // Deterministic eviction does not depend on timing or hash salts.
            let Some(charge) = self.grades.pop_first().map(|(_, (_, n))| n)
                .or_else(|| self.supports.pop_first().map(|(_, (_, n))| n))
            else { return false };
            self.stats.retained_bytes -= charge;
            self.stats.evictions += 1;
        }
        self.stats.retained_bytes += bytes;
        true
    }

    pub(super) fn grade(
        &mut self, s: &Study, layout: Layout, target: f64,
        selected: &BTreeMap<u64, u64>, before: &Water,
    ) -> Result<Grade, String> {
        // Shadow inputs include precisely the trees remaining after removal.
        let crowns: Vec<_> = s.trees.iter().filter(|t| t.present && !selected.contains_key(&t.id))
            .map(|t| (t.id, t.base_m, t.length_mm)).collect();
        let key = digest(&(self.surface, layout, target, crowns))?;
        if let Some((value, bytes)) = self.grades.get(&key) {
            self.stats.terrain_hits += 1;
            self.stats.reused_bytes += *bytes;
            return value.clone();
        }
        self.stats.terrain_rebuilt += 1;
        let value = grade(s, layout, target, selected, before);
        let bytes = 1024 + match &value {
            Err(message) => message.len(),
            Ok(g) => g.terrain.len() * 8 + g.changed.len() * size_of::<usize>(),
        };
        if self.reserve(bytes) {
            self.grades.insert(key, (value.clone(), bytes));
        }
        value
    }

    pub(super) fn support(
        &mut self, s: &Study, members: &[Member], ledger: &Ledger,
    ) -> Result<Support, String> {
        let b = &s.brief;
        let loads: Vec<_> = ledger.stock().filter(|lot| lot.at == HOUSE).collect();
        let sources: Vec<_> = s.trees.iter().filter(|t| members.iter().any(|m| m.tree == t.id))
            .map(|t| (t.id, t.revision, t.grade, &t.profile_m, t.length_mm, &t.defects_mm))
            .collect();
        let key = digest(&(
            members, sources, loads, ledger.lot(FASTENERS),
            b.roof_n_per_m, b.max_deflection_mm, b.max_settlement_mm,
        ))?;
        if let Some((value, bytes)) = self.supports.get(&key) {
            self.stats.support_hits += 1;
            self.stats.reused_bytes += *bytes;
            return value.clone();
        }
        self.stats.support_rebuilt += 1;
        let value = support(b, members, ledger);
        let bytes = 512 + value.as_ref().err().map_or(0, |s| s.len());
        if self.reserve(bytes) {
            self.supports.insert(key, (value.clone(), bytes));
        }
        value
    }
}
