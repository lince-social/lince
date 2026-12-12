//! Local provenance for an independently reported control. The retained
//! result identifies its input by digest even when the original file is offline.
use super::*;
use std::io::Read;

pub(super) const KEY: &str = "study.deposited-comparison.v1";
pub(super) const SOURCE: &str = "pdb:1UBQ@1.3";
pub(super) const BYTES: &[u8] = include_bytes!(concat!(
    env!("CARGO_MANIFEST_DIR"),
    "/../laboratory/data/1ubq-v1.3.cif"
));
pub(super) const CREDIT: &str =
    "PDB 1UBQ v1.3 · Vijay-Kumar, Bugg and Cook · doi.org/10.2210/pdb1ubq/pdb · CC0 1.0";

#[derive(serde::Serialize, serde::Deserialize, Clone)]
#[serde(deny_unknown_fields)]
pub(super) struct Reference {
    accession: String,
    revision: String,
    attribution: String,
    licence: String,
    source_blake3: String,
    independent_reference: String,
    cutoff_angstrom: f64,
    modes: usize,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    contributing_modes: Option<usize>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    zero_modes: Option<usize>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    contacts: Option<usize>,
    matched: usize,
    pearson_r: f64,
    tolerance: f64,
}

impl Reference {
    pub(super) fn applies_to(&self, source: &str) -> bool {
        self.source_blake3 == source
    }

    fn read(path: &str) -> Result<Self, String> {
        let mut bytes = Vec::new();
        std::fs::File::open(crate::place_form::path(path))
            .and_then(|f| f.take(16385).read_to_end(&mut bytes))
            .map_err(|e| e.to_string())?;
        if bytes.len() > 16384 {
            return Err("Reference exceeds 16 KiB.".into());
        }
        serde_json::from_slice(&bytes).map_err(|e| e.to_string())
    }

    pub(super) fn compare(&self, results: &Results) -> Result<String, String> {
        if [
            &self.accession,
            &self.revision,
            &self.attribution,
            &self.licence,
            &self.independent_reference,
        ]
        .iter()
        .any(|s| s.trim().is_empty() || s.len() > 2048)
        {
            return Err(
                "Include the deposition, revision, credit, licence and independent reference."
                    .into(),
            );
        }
        let input = &results.specimen;
        if input.source == specimen::identity(FIXTURE.as_bytes()) {
            return Err("The bundled control is synthetic. Choose a deposited file.".into());
        }
        if self.source_blake3 != input.source {
            return Err(format!(
                "Different input revision. Current BLAKE3 {}",
                input.source
            ));
        }
        let control = &results.control;
        let contributing = (3 * input.residues.len()).saturating_sub(control.zero_modes);
        if self.zero_modes.is_some_and(|n| n != control.zero_modes)
            || self.contributing_modes.is_some_and(|n| n != contributing)
            || self.contacts.is_some_and(|n| n != control.contacts)
        {
            return Err(format!(
                "Network mismatch · {} contacts · {} zero modes · {contributing} contributing modes",
                control.contacts, control.zero_modes
            ));
        }
        let matched = input
            .residues
            .iter()
            .zip(&control.predicted)
            .filter(|(r, p)| r.b_factor.is_some_and(f64::is_finite) && p.is_finite())
            .count();
        if self.cutoff_angstrom != CONTROL_CUTOFF
            || control.cutoff != CONTROL_CUTOFF
            || self.modes != control.modes.len()
            || self.matched != matched
        {
            return Err(format!(
                "Match the 15 Å control, {} modes and {matched} observed residues.",
                control.modes.len()
            ));
        }
        if !(-1.0..=1.0).contains(&self.pearson_r)
            || !(self.tolerance.is_finite() && self.tolerance > 0. && self.tolerance < 2.)
        {
            return Err(
                "Supply a finite reference r and positive absolute tolerance below 2.".into(),
            );
        }
        let actual = control
            .correlation
            .filter(|r| r.is_finite())
            .ok_or("No comparable correlation.")?;
        let error = (actual - self.pearson_r).abs();
        let verdict = if control.zero_modes != 6 || !control.rigid {
            "Rigid-mode assumption failed"
        } else if error <= self.tolerance {
            "Within tolerance"
        } else {
            "Outside tolerance"
        };
        Ok(format!(
            "{verdict} · {} revision {} · {} · {} · BLAKE3 {} · 15 Å · {} summarised modes · {contributing} contributing modes · {} zero modes · {matched} matched alpha-carbon B-factors · r {actual:.8} · {} r {:.8} · absolute error {error:.3e} · tolerance {:.3e}",
            self.accession,
            self.revision,
            self.attribution,
            self.licence,
            input.source,
            self.modes,
            control.zero_modes,
            self.independent_reference,
            self.pearson_r,
            self.tolerance
        ))
    }
}

pub(super) fn controls(w: &mut World, frame: NodeIdx, study: &Rc<Study>) {
    look::paragraph(
        w,
        frame,
        look::SMALL,
        look::MUTED,
        "For the bundled 1UBQ deposition, load the offline JSON from crates/laboratory/examples/reference_1ubq.py with the same number of summarised modes. All non-rigid modes contribute to the prediction.",
    );
    look::paragraph(
        w,
        frame,
        look::SMALL,
        look::MUTED,
        "Local reference JSON fields are accession, revision, attribution, licence, source_blake3, independent_reference, cutoff_angstrom, modes, matched, pearson_r and tolerance.",
    );
    let row = look::row(w, frame, 6.);
    let path = look::input(
        w,
        row,
        LayoutStyle::default().w(Sizing::Fill(1.)),
        "Independent reference JSON",
        "",
        4096,
    );
    let s = study.clone();
    look::button(w, row, "Compare deposited observations", move |w| {
        if s.inert {
            return;
        }
        let Some(results) = s.shown.borrow().clone() else {
            w.set(s.evidence, "Run or reopen the study first.".into());
            return;
        };
        let file = look::field_text(w, path);
        let s = s.clone();
        w.job(
            move || Reference::read(&file),
            move |w, answer| {
                if s.gone.get()
                    || !s
                        .shown
                        .borrow()
                        .as_ref()
                        .is_some_and(|v| Arc::ptr_eq(v, &results))
                {
                    return;
                }
                match answer.and_then(|r| r.compare(&results).map(|line| (r, line))) {
                    Ok((reference, line)) => {
                        *s.reference.borrow_mut() = Some(reference);
                        w.set(s.evidence, line.into());
                    }
                    Err(e) => w.set(s.evidence, e.into()),
                }
            },
        );
    });
    let evidence = study.evidence;
    look::status(w, frame, "Deposited observations", move |w| w.get(evidence));
}
