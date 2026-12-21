//! Coupon studies as reusable experiments (Ailuros 06, "Turn the coupon studies into reusable
//! experiments. Record sample dimensions, conditioning, instrument calibration and raw
//! observations. Fit a model on one set of samples and test it on others. Show residuals, sample
//! variation and the effect of extrapolation. Keep a failed fit available for inspection.").
//!
//! [`fit_density`] takes the coupon table, its metadata and the samples held out. The model is
//! one density for the material: the mean nominal density of the samples it is fitted on, with
//! their sample standard deviation as its variation. Each held-out sample is then tested: its
//! residual is its own nominal density minus the fitted one, and it holds when the residual is
//! within half its own measurement band plus twice the fitted variation. A held-out sample whose
//! volume lies outside the fitted samples' volumes is an extrapolation and is reported apart, so
//! the effect of extrapolating shows; the fit passes only when at least one held-out sample is
//! inside the fitted range and every held-out sample holds.
//!
//! The metadata must state the conditioning and the calibration: a fit without them is not
//! reusable. A failed fit is still a [`Fit`], written whole ([`Fit::to_json`], schema
//! [`SCHEMA`]) beside its table under `evidence/materials/`, so it stays available to inspect.

use std::collections::BTreeSet;

use serde::{Deserialize, Serialize};

use super::material::{Coupon, Observations, density_band};
use crate::Result;

/// The versioned encoding of a coupon fit.
pub const SCHEMA: &str = "lince.coupon-fit/1";

/// One held-out sample tested against the fit.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Residual {
    pub sample_id: String,
    pub volume_cm3: f64,
    pub observed_kg_m3: f64,
    pub residual_kg_m3: f64,
    /// Half the sample's own band plus twice the fitted variation.
    pub allowed_kg_m3: f64,
    /// Outside the fitted samples' volumes.
    pub extrapolated: bool,
    pub holds: bool,
}

/// A density fitted on some coupons and tested on the rest, kept whether or not it passed.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Fit {
    pub schema: String,
    /// The observations' source and revision, as their metadata states them.
    pub source: String,
    pub revision: u32,
    pub temperature_c: f64,
    pub conditioning: String,
    pub calibration: String,
    /// Every sample as measured: id, length, width, thickness (mm) and mass (g).
    pub samples: Vec<(String, f64, f64, f64, f64)>,
    pub fitted_on: Vec<String>,
    pub density_kg_m3: f64,
    /// The sample standard deviation of the fitted samples' densities.
    pub variation_kg_m3: f64,
    /// The fitted samples' smallest and largest volume, cm³.
    pub volume_range_cm3: (f64, f64),
    pub residuals: Vec<Residual>,
    pub passed: bool,
    /// Why it passed or failed, with the mean residual inside and outside the fitted range.
    pub reason: String,
}

/// Fits one density on every coupon not named in `held_out` and tests it on those that are.
pub fn fit_density(coupons: &[Coupon], observations: &Observations, held_out: &[&str]) -> Result<Fit> {
    let conditioning = observations
        .conditioning
        .as_ref()
        .filter(|text| !text.trim().is_empty())
        .cloned()
        .ok_or("the metadata states no conditioning: a reusable coupon study records it")?;
    let calibration = observations
        .calibration
        .as_ref()
        .filter(|text| !text.trim().is_empty())
        .cloned()
        .ok_or("the metadata states no instrument calibration: a reusable coupon study records it")?;
    // A duplicate row cannot count as a second independently measured
    // coupon, or stand for two members of the held-out set.
    let mut ids = BTreeSet::new();
    for sample in coupons {
        let id = sample.sample_id.trim();
        if id.is_empty() || id != sample.sample_id || !ids.insert(id) {
            return Err(format!("expected a distinct nonempty sample id, found {id:?}"));
        }
    }
    let mut held = BTreeSet::new();
    for &id in held_out {
        if !ids.contains(id) {
            return Err(format!("no sample {id} to hold out"));
        }
        if !held.insert(id) {
            return Err(format!("sample {id} was held out twice"));
        }
    }
    let mut fitted = Vec::new();
    let mut tested = Vec::new();
    for coupon in coupons {
        let band = density_band(coupon, &observations.bounds)?;
        if !band.volume_cm3.is_finite() || !band.nominal_kg_m3.is_finite() {
            return Err(format!("{}: coupon volume or density is out of range", coupon.sample_id));
        }
        if held.contains(coupon.sample_id.as_str()) {
            tested.push((coupon, band));
        } else {
            fitted.push((coupon, band));
        }
    }
    if fitted.len() < 2 {
        return Err(format!(
            "{} sample(s) left to fit on: a fit needs two, so its variation can be seen",
            fitted.len()
        ));
    }
    if tested.is_empty() {
        return Err("hold out at least one sample to test the fit on".into());
    }
    let n = fitted.len() as f64;
    let density = fitted.iter().map(|(_, b)| b.nominal_kg_m3).sum::<f64>() / n;
    let variation = (fitted
        .iter()
        .map(|(_, b)| (b.nominal_kg_m3 - density).powi(2))
        .sum::<f64>()
        / (n - 1.))
        .sqrt();
    if !density.is_finite() || !variation.is_finite() {
        return Err("coupon mean or variation is outside the numerical range".into());
    }
    let volumes = fitted.iter().map(|(_, b)| b.volume_cm3);
    let range = (
        volumes.clone().fold(f64::INFINITY, f64::min),
        volumes.fold(f64::NEG_INFINITY, f64::max),
    );
    let residuals: Vec<Residual> = tested
        .iter()
        .map(|(coupon, band)| {
            let residual = band.nominal_kg_m3 - density;
            let allowed = 0.5 * (band.high_kg_m3 - band.low_kg_m3) + 2. * variation;
            Residual {
                sample_id: coupon.sample_id.clone(),
                volume_cm3: band.volume_cm3,
                observed_kg_m3: band.nominal_kg_m3,
                residual_kg_m3: residual,
                allowed_kg_m3: allowed,
                extrapolated: band.volume_cm3 < range.0 || band.volume_cm3 > range.1,
                holds: residual.abs() <= allowed,
            }
        })
        .collect();
    let mean_abs = |extrapolated: bool| {
        let picked: Vec<f64> = residuals
            .iter()
            .filter(|r| r.extrapolated == extrapolated)
            .map(|r| r.residual_kg_m3.abs())
            .collect();
        (!picked.is_empty()).then(|| picked.iter().sum::<f64>() / picked.len() as f64)
    };
    let (inside, outside) = (mean_abs(false), mean_abs(true));
    let effect = format!(
        "mean |residual| {} inside the fitted volumes and {} outside them",
        inside.map_or("— (none tested)".to_owned(), |v| format!("{v:.1} kg/m³")),
        outside.map_or("— (none tested)".to_owned(), |v| format!("{v:.1} kg/m³"))
    );
    let failing: Vec<&str> = residuals
        .iter()
        .filter(|r| !r.holds)
        .map(|r| r.sample_id.as_str())
        .collect();
    let (passed, reason) = if inside.is_none() {
        (
            false,
            format!(
                "every held-out sample lies outside the fitted volumes {:.3}–{:.3} cm³: \
                 extrapolation is not validation; {effect}",
                range.0, range.1
            ),
        )
    } else if !failing.is_empty() {
        (false, format!("{} do(es) not hold; {effect}", failing.join(", ")))
    } else {
        (true, format!("every held-out sample holds; {effect}"))
    };
    Ok(Fit {
        schema: SCHEMA.to_owned(),
        source: observations.source.clone(),
        revision: observations.revision,
        temperature_c: observations.temperature_c,
        conditioning,
        calibration,
        samples: coupons
            .iter()
            .map(|c| {
                (c.sample_id.clone(), c.length_mm, c.width_mm, c.thickness_mm, c.mass_g)
            })
            .collect(),
        fitted_on: fitted.iter().map(|(c, _)| c.sample_id.clone()).collect(),
        density_kg_m3: density,
        variation_kg_m3: variation,
        volume_range_cm3: range,
        residuals,
        passed,
        reason,
    })
}

impl Fit {
    /// The fit's bytes: pretty JSON with a closing newline.
    pub fn to_json(&self) -> Vec<u8> {
        let mut out = serde_json::to_vec_pretty(self).unwrap_or_default();
        out.push(b'\n');
        out
    }

    /// Reads a fit, refusing another schema or an unknown field.
    pub fn from_json(bytes: &[u8]) -> Result<Fit> {
        if bytes.len() > 1024 * 1024 {
            return Err("a coupon fit exceeds 1 MiB".into());
        }
        let fit: Fit = serde_json::from_slice(bytes).map_err(|e| e.to_string())?;
        if fit.schema != SCHEMA {
            return Err(format!("expected schema {SCHEMA}, found {}", fit.schema));
        }
        Ok(fit)
    }

    /// The fit in a builder's words: verdict, model, variation and each residual.
    pub fn text(&self) -> String {
        let residuals = self
            .residuals
            .iter()
            .map(|r| {
                format!(
                    "{} {:+.1} (allowed ±{:.1}){}{}",
                    r.sample_id,
                    r.residual_kg_m3,
                    r.allowed_kg_m3,
                    if r.extrapolated { " extrapolated" } else { "" },
                    if r.holds { "" } else { " FAILS" }
                )
            })
            .collect::<Vec<_>>()
            .join("; ");
        format!(
            "{} · density {:.1} kg/m³ fitted on {} ({}), variation {:.1} kg/m³, volumes \
             {:.3}–{:.3} cm³ · held out: {residuals} · {} · conditioned {} · calibration {}",
            if self.passed { "passed" } else { "failed, kept for inspection" },
            self.density_kg_m3,
            self.fitted_on.len(),
            self.fitted_on.join(", "),
            self.variation_kg_m3,
            self.volume_range_cm3.0,
            self.volume_range_cm3.1,
            self.reason,
            self.conditioning,
            self.calibration
        )
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::properties::material::{read_csv, read_metadata};

    const TABLE: &str = "sample_id,length_mm,width_mm,thickness_mm,mass_g\n\
        C1,100.00,20.00,2.00,10.00\n\
        C2,100.00,20.00,2.00,10.04\n\
        C3,100.00,20.00,2.00,9.97\n\
        C4,100.00,20.00,2.00,10.01\n\
        C5,200.00,40.00,4.00,80.20\n\
        C6,100.00,20.00,2.00,11.50\n";

    fn metadata(extra: &str) -> Vec<u8> {
        format!(
            r#"{{"source":"bench scale","revision":1,"temperature_C":23.0,
               "absolute_bounds":{{"length_mm":0.02,"width_mm":0.02,"thickness_mm":0.01,"mass_g":0.01}}{extra}}}"#
        )
        .into_bytes()
    }

    const STATED: &str = r#","conditioning":"48 h at 23 °C, 50 % RH",
        "calibration":"caliper C-12 and balance B-3, calibrated 2026-03-01""#;

    #[test]
    fn a_fit_needs_distinct_samples_and_a_finite_variation() {
        let rows = read_csv(TABLE).unwrap();
        let observed = read_metadata(&metadata(STATED)).unwrap();
        assert!(fit_density(&rows, &observed, &["C4", "C4"]).unwrap_err().contains("twice"));
        for id in ["", " ", "C2", " C2 "] {
            let mut bad = rows.clone();
            bad[0].sample_id = id.into();
            assert!(fit_density(&bad, &observed, &["C4"]).unwrap_err().contains("sample id"));
        }
        let mut bad = rows.clone();
        bad[0].mass_g = 1e200;
        assert!(fit_density(&bad, &observed, &["C4"]).unwrap_err().contains("variation"));
        let mut blank = observed;
        blank.calibration = Some("  ".into());
        assert!(fit_density(&rows, &blank, &["C4"]).unwrap_err().contains("calibration"));
    }

    #[test]
    fn a_fit_is_tested_on_held_out_coupons_and_a_failed_one_is_kept() {
        let coupons = read_csv(TABLE).unwrap();
        let observations = read_metadata(&metadata(STATED)).unwrap();
        assert!(observations.conditioning.is_some() && observations.calibration.is_some());

        // Metadata written before conditioning and calibration still reads, but does not fit.
        let old = read_metadata(&metadata("")).unwrap();
        assert!(old.conditioning.is_none());
        let refused = fit_density(&coupons[..4], &old, &["C4"]).unwrap_err();
        assert!(refused.contains("conditioning"), "{refused}");

        // Fitted on C1–C3, tested on C4 (inside) and C5 (twice the size: extrapolated).
        let fit = fit_density(&coupons[..5], &observations, &["C4", "C5"]).unwrap();
        assert_eq!(fit.fitted_on, ["C1", "C2", "C3"]);
        assert!((fit.density_kg_m3 - 2500.83).abs() < 0.1, "{}", fit.density_kg_m3);
        assert!(fit.variation_kg_m3 > 0.);
        assert_eq!(fit.residuals.len(), 2);
        assert!(!fit.residuals[0].extrapolated && fit.residuals[0].holds);
        assert!(fit.residuals[1].extrapolated, "C5 lies outside the fitted volumes");
        assert!(fit.passed, "{}", fit.text());
        assert!(fit.reason.contains("outside them"), "{}", fit.reason);
        assert_eq!(Fit::from_json(&fit.to_json()).unwrap(), fit);

        // C6 is 15 % heavy: the fit fails on it and is kept whole for inspection.
        let failed = fit_density(&coupons, &observations, &["C4", "C6"]).unwrap();
        assert!(!failed.passed);
        assert!(failed.reason.contains("C6"), "{}", failed.reason);
        assert!(failed.text().starts_with("failed, kept for inspection"));
        assert_eq!(Fit::from_json(&failed.to_json()).unwrap(), failed);

        // Holding out only the extrapolated sample validates nothing.
        let outside = fit_density(&coupons[..5], &observations, &["C5"]).unwrap();
        assert!(!outside.passed);
        assert!(outside.reason.contains("extrapolation is not validation"));

        assert!(fit_density(&coupons[..3], &observations, &["C1", "C2"]).is_err(), "two to fit");
        assert!(fit_density(&coupons, &observations, &[]).is_err(), "one to test");
        assert!(fit_density(&coupons, &observations, &["C9"]).is_err());
    }
}
