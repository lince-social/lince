//! Private stock plan for several occurrences of a single shank definition.
//! Cutting is prospective. No stock reservation or adopted chair is changed.

use super::{Bolt, cantilever_deflection, joint::{Fit, Joint}};
use serde::{Deserialize, Serialize};
use std::collections::BTreeSet;

#[derive(Clone, Debug, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Mounts {
    pub definition: u64,
    pub radius_mm: f64,
    pub length_mm: f64,
    pub density_kg_m3: f64,
    pub stock_lot: u64,
    pub available_mm: f64,
    pub placements: Vec<Placement>,
    pub selection: String,
    pub turn_grain_to_rad: Option<f64>,
}

#[derive(Clone, Debug, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Placement {
    pub occurrence: u64,
    pub name: String,
    pub face: u64,
    pub length_override_mm: Option<f64>,
    pub grip_mm: f64,
    pub pocket_mm: f64,
    pub joint: Joint,
    pub timber: Timber,
}

/// A single cantilever under an end load and the attached fastener's weight.
#[derive(Clone, Debug, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Timber {
    pub grain_rad: f64,
    pub length_m: f64,
    pub width_m: f64,
    pub depth_m: f64,
    pub end_load_n: f64,
}

#[derive(Clone, Debug, Serialize, Deserialize, PartialEq)]
pub struct Product {
    pub name: String,
    pub bolt: Bolt,
    pub shank_kg: f64,
    pub fit: Fit,
    pub end_load_n: f64,
    pub deflection_m: f64,
}

#[derive(Clone, Debug, Serialize, Deserialize, PartialEq)]
pub struct Stock {
    pub lot: u64,
    pub cut_mm: f64,
    pub remaining_mm: f64,
    pub supplied_kg: f64,
    pub shanks_kg: f64,
    pub remaining_kg: f64,
    pub washers_kg: f64,
}

#[derive(Clone, Debug, Serialize, Deserialize)]
pub struct Rebuild {
    pub document: Mounts,
    pub products: Vec<Product>,
    pub previous: Product,
    pub stock: Stock,
    pub invalidated: Vec<String>,
}

impl Product {
    fn load(&mut self, timber: &Timber) -> Result<(), String> {
        if !timber.end_load_n.is_finite() || timber.end_load_n < 0. {
            return Err("Choose a finite downward end load".into());
        }
        self.end_load_n = timber.end_load_n + (self.shank_kg + self.fit.washer_mass_kg) * 9.80665;
        self.deflection_m = cantilever_deflection(
            timber.grain_rad, self.end_load_n, timber.length_m, timber.width_m, timber.depth_m,
        )?;
        Ok(())
    }
}

impl Mounts {
    pub(super) fn pair(bolt: &Bolt, grip_mm: f64, pocket_mm: f64) -> Self {
        let place = |occurrence, parts| Placement {
            occurrence,
            name: format!("Chair {occurrence} mounting face"),
            face: bolt.face,
            length_override_mm: None,
            grip_mm,
            pocket_mm,
            joint: Joint { parts, ..Joint::default() },
            timber: Timber {
                grain_rad: 0., length_m: 1., width_m: 0.04, depth_m: 0.06, end_load_n: 10.,
            },
        };
        let first = place(bolt.occurrence, [11, 12]);
        Self {
            definition: 1,
            length_mm: bolt.length_mm,
            radius_mm: bolt.radius_mm,
            density_kg_m3: bolt.density_kg_m3,
            stock_lot: 1,
            available_mm: 2. * pocket_mm,
            selection: first.name.clone(),
            placements: vec![first, place(2, [21, 22])],
            turn_grain_to_rad: None,
        }
    }

    fn cut(&self, p: &Placement) -> Result<(Bolt, f64), String> {
        let bolt = Bolt {
            occurrence: p.occurrence,
            face: p.face,
            radius_mm: self.radius_mm,
            length_mm: p.length_override_mm.unwrap_or(self.length_mm),
            density_kg_m3: self.density_kg_m3,
        };
        bolt.rebuild(&[], None, bolt.length_mm, p.grip_mm, p.pocket_mm)
    }

    fn clean(&self) -> Result<Vec<Product>, String> {
        if self.placements.is_empty() || self.placements.len() > 64
            || self.definition == 0 || self.stock_lot == 0
            || ![self.radius_mm, self.length_mm, self.density_kg_m3, self.available_mm]
                .into_iter().all(|x| x > 0. && x.is_finite())
        {
            return Err("Choose one shank definition, stock lot and 1 to 64 placements".into());
        }
        let mut names = BTreeSet::new();
        let mut ids = BTreeSet::new();
        self.placements.iter().map(|p| {
            if p.occurrence == 0 || !ids.insert(p.occurrence)
                || p.name.trim().is_empty() || p.name.len() > 256 || !names.insert(p.name.trim())
            {
                return Err("Every occurrence needs a unique named mounting face".into());
            }
            let (bolt, shank_kg) = self.cut(p)?;
            let fit = p.joint.check(&bolt, p.grip_mm, p.pocket_mm)?;
            let mut product = Product {
                name: p.name.clone(), bolt, shank_kg, fit, end_load_n: 0., deflection_m: 0.,
            };
            product.load(&p.timber)?;
            Ok(product)
        }).collect()
    }

    fn stock(&self, products: &[Product]) -> Result<Stock, String> {
        let cut_mm = products.iter().map(|p| p.bolt.length_mm).sum::<f64>();
        let remaining_mm = self.available_mm - cut_mm;
        let kg_mm = std::f64::consts::PI * self.radius_mm.powi(2) * 1e-9 * self.density_kg_m3;
        let supplied_kg = self.available_mm * kg_mm;
        let remaining_kg = remaining_mm * kg_mm;
        let shanks_kg = products.iter().map(|p| p.shank_kg).sum::<f64>();
        if remaining_mm < 0. || !supplied_kg.is_finite() || supplied_kg <= 0.
            || (shanks_kg + remaining_kg - supplied_kg).abs() > 1e-12 * supplied_kg
        {
            return Err("Insufficient shank stock or inconsistent mass".into());
        }
        Ok(Stock {
            lot: self.stock_lot, cut_mm, remaining_mm, supplied_kg, remaining_kg, shanks_kg,
            washers_kg: products.iter().map(|p| p.fit.washer_mass_kg).sum(),
        })
    }

    /// The caller resolves the CAD history and split choice before this transaction.
    /// Resolve the named occurrence against the original document before any edit.
    pub(super) fn replace(
        mut self, original: &Bolt, updated: &Bolt, grip_mm: f64, pocket_mm: f64, joint: &Joint,
    ) -> Result<Rebuild, String> {
        let mut products = self.clean()?;
        self.stock(&products)?;
        let index = products.iter().position(|p| p.name == self.selection && p.bolt == *original)
            .ok_or("Named mounting face or source occurrence has changed")?;
        let previous = products[index].clone();
        let product = &mut products[index];
        let mut invalidated = Vec::new();
        let cut = previous.bolt != *updated;
        let p = &mut self.placements[index];
        let refit = cut || p.grip_mm != grip_mm || p.pocket_mm != pocket_mm || p.joint != *joint;
        let grain = self.turn_grain_to_rad.take().unwrap_or(p.timber.grain_rad);
        let reload = refit || grain != p.timber.grain_rad;
        p.face = updated.face;
        p.length_override_mm = (updated.length_mm != self.length_mm).then_some(updated.length_mm);
        p.grip_mm = grip_mm;
        p.pocket_mm = pocket_mm;
        p.joint = joint.clone();
        p.timber.grain_rad = grain;
        let p = &self.placements[index];
        if cut {
            (product.bolt, product.shank_kg) = self.cut(p)?;
            invalidated.push("cut".into());
        }
        if refit {
            product.fit = joint.check(&product.bolt, grip_mm, pocket_mm)?;
            invalidated.push("joint".into());
        }
        if reload {
            product.load(&p.timber)?;
            invalidated.push("load".into());
        }
        let stock = self.stock(&products)?;
        Ok(Rebuild { document: self, products, previous, stock, invalidated })
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::collections::BTreeMap;

    fn clean_agrees(rebuilt: &Rebuild) {
        // Reopen just the source. No derived witness or retained load survives.
        let bytes = serde_json::to_vec(&rebuilt.document).unwrap();
        let reopened: Mounts = serde_json::from_slice(&bytes).unwrap();
        let full = reopened.clean().unwrap();
        assert_eq!(rebuilt.products, full);
        assert_eq!(rebuilt.stock, reopened.stock(&full).unwrap());
    }

    #[test]
    fn shared_fastener_and_grain_rebuild_only_dependent_operations() {
        let original = Bolt {
            occurrence: 1, face: 6, length_mm: 10., radius_mm: 3., density_kg_m3: 7800.,
        };
        let source = Mounts::pair(&original, 9., 15.);
        let before = source.clean().unwrap();
        let split = [BTreeMap::from([(6, BTreeSet::from([7, 8]))])];
        assert!(original.rebuild(&split, None, 12., 9., 15.).is_err());
        assert!(original.rebuild(&split, Some(9), 12., 9., 15.).is_err());
        let (updated, _) = original.rebuild(&split, Some(8), 12., 9., 15.).unwrap();
        let joint = Joint::default();
        let first = source.replace(&original, &updated, 9., 15., &joint).unwrap();
        assert_eq!(first.invalidated, ["cut", "joint", "load"]);
        assert_eq!(first.previous, before[0]);
        assert_eq!(first.products[1], before[1]);
        assert_ne!(first.products[0].deflection_m, before[0].deflection_m);
        assert_eq!(first.document.length_mm, 10.);
        assert_eq!(first.document.placements[0].length_override_mm, Some(12.));
        assert_eq!(first.document.placements[1].length_override_mm, None);
        assert_eq!(first.stock.remaining_mm, 8.);
        let independent_kg = std::f64::consts::PI * 0.003_f64.powi(2) * 0.022 * 7800.;
        assert!((first.stock.shanks_kg - independent_kg).abs() < 1e-14);
        assert!((first.stock.remaining_kg + independent_kg - first.stock.supplied_kg).abs() < 1e-14);
        clean_agrees(&first);

        let mut turn = first.document.clone();
        turn.turn_grain_to_rad = Some(std::f64::consts::FRAC_PI_2);
        let second = turn.replace(&updated, &updated, 9., 15., &joint).unwrap();
        assert_eq!(second.invalidated, ["load"]);
        assert_eq!(second.stock, first.stock);
        assert_eq!(second.products[0].fit, first.products[0].fit);
        assert_eq!(second.products[1], before[1]);
        let ratio = second.products[0].deflection_m / first.products[0].deflection_m;
        assert!((ratio - 11. / 0.6).abs() < 1e-12);
        clean_agrees(&second);
        let mut overload = joint.clone();
        overload.shear_load_n = 100.;
        let third = second.document.replace(&updated, &updated, 9., 15., &overload).unwrap();
        assert_eq!(third.invalidated, ["joint", "load"]);
        assert!(!third.products[0].fit.holds_under_assumptions);
        assert_eq!(third.products[1], before[1]);
        clean_agrees(&third);
    }
}
