//! Named evidence for the same numeric inputs available to the controller.
use super::Plant;
use serde::Serialize;

pub(super) const FIELD_WIDTH: usize = 3;

#[derive(Debug, Default, Serialize)]
pub struct Readback {
    pub bodies: Vec<BodyReading>,
    pub fields: Vec<FieldReading>,
    pub forces: Vec<ForceReading>,
    pub redesigns: Vec<RevisionReading>,
}

#[derive(Debug, Serialize)]
pub struct BodyReading {
    pub selection: usize,
    pub mass_kg: f64,
    pub inertia_kg_m2: Option<f64>,
    pub principal_inertia_kg_m2: Option<[f64; 3]>,
    pub contact_half_m: Option<[f64; 3]>,
}

#[derive(Debug, Serialize)]
pub struct FieldReading {
    pub selection: usize,
    pub field: String,
    pub active: bool,
    pub generation: u64,
    /// End-of-boundary gain before force limits. A driven field stays at
    /// zero on late entrants until they receive a fresh control decision.
    pub gain: f64,
}

/// Root coordinates, last integration step. Gravity and impulses are separate.
#[derive(Debug, Serialize)]
pub struct ForceReading {
    pub selection: usize,
    pub sum_n: [f64; 3],
    pub resultant_n: [f64; 3],
}

#[derive(Debug, Serialize)]
pub struct RevisionReading {
    pub selection: usize,
    pub at_ns: u64,
    pub applied: bool,
    pub exchange_j: f64,
}

impl Plant {
    pub(super) fn readback(&self, state: &[f64]) -> Readback {
        let mut out = Readback::default();
        let end = state.len() - self.settings.redesigns.len() * 2;
        for (change, pair) in self
            .settings
            .redesigns
            .iter()
            .zip(state[end..].chunks_exact(2))
        {
            out.redesigns.push(RevisionReading {
                selection: change.selection,
                at_ns: change.at_ns,
                applied: pair[0] != 0.,
                exchange_j: pair[1],
            });
        }
        let width = self.body_width();
        let start = end - width * self.roles.len();
        if width != 0 {
            for (r, pair) in self.roles.iter().zip(state[start..end].chunks_exact(width)) {
                out.bodies.push(BodyReading {
                    selection: r.selection,
                    mass_kg: pair[0],
                    inertia_kg_m2: (width == 2).then_some(pair[1]),
                    principal_inertia_kg_m2: (width == 7)
                        .then(|| std::array::from_fn(|i| pair[i + 1])),
                    contact_half_m: (width == 7).then(|| std::array::from_fn(|i| pair[i + 4])),
                });
            }
        }
        let end = start;
        if self.settings.force_sources() != 0 {
            let width = FIELD_WIDTH * self.settings.fields.len() + 6;
            let start = end - self.roles.len() * width;
            for (r, values) in self.roles.iter().zip(state[start..end].chunks_exact(width)) {
                for (name, field) in self.settings.fields.keys().zip(values.chunks_exact(FIELD_WIDTH)) {
                    out.fields.push(FieldReading {
                        selection: r.selection,
                        field: name.clone(),
                        active: field[0] != 0.,
                        generation: field[1] as u64,
                        gain: field[2],
                    });
                }
                out.forces.push(ForceReading {
                    selection: r.selection,
                    sum_n: std::array::from_fn(|i| values[width - 6 + i]),
                    resultant_n: std::array::from_fn(|i| values[width - 3 + i]),
                });
            }
        }
        out
    }
}
