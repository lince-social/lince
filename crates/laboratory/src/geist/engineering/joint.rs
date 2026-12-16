//! One fastener in its own millimetre frame. The bolt follows +z, with
//! z = 0 at the narrow end of the countersink. Grip and pocket depths
//! start there. Washers sit behind the grip. The moving round lug and
//! the bolt head share a plane, so the complete swept arc is analytic.
use super::Bolt;
use serde::{Deserialize, Serialize};
use std::f64::consts::{PI, TAU};

#[derive(Clone, Debug, Serialize, Deserialize, PartialEq)]
#[serde(deny_unknown_fields)]
pub struct Washer {
    pub inner_radius_mm: f64,
    pub outer_radius_mm: f64,
    pub thickness_mm: f64,
    pub density_kg_m3: f64,
}

#[derive(Clone, Debug, Serialize, Deserialize, PartialEq)]
#[serde(deny_unknown_fields)]
pub struct Fold {
    pub pivot_mm: [f64; 2],
    /// Vector from the pivot to the rounded end of the moving lug at zero.
    pub arm_mm: [f64; 2],
    pub lug_radius_mm: f64,
    pub from_rad: f64,
    pub to_rad: f64,
}

impl Fold {
    fn closest(&self, head_radius_mm: f64) -> Result<(f64, f64), String> {
        let [x, y] = self.pivot_mm;
        let [a, b] = self.arm_mm;
        let (from, to) = (self.from_rad, self.to_rad);
        if [x, y, a, b].into_iter().any(|v| v.abs() > 1e5 || !v.is_finite())
            || !positive(self.lug_radius_mm)
            || !(-4.*TAU..=4.*TAU).contains(&from)
            || !(-4.*TAU..=4.*TAU).contains(&to)
            || a.hypot(b) == 0.
        {
            return Err("Invalid moving lug or folding interval".into());
        }
        // At the interior minimum the rotated arm points back towards
        // the bolt. Include both endpoints for shorter arcs and reversals.
        let gap = |theta: f64| {
            let (s, c) = theta.sin_cos();
            (x + c*a - s*b).hypot(y + s*a + c*b) - head_radius_mm - self.lug_radius_mm
        };
        let mut best = (from, gap(from));
        let direction = (to - from).signum();
        let theta = (-y).atan2(-x) - b.atan2(a);
        let travel = ((theta - from) * direction).rem_euclid(TAU);
        for angle in [to, from + direction * travel.min((to - from).abs())] {
            let clearance = gap(angle);
            if clearance < best.1 {
                best = (angle, clearance);
            }
        }
        Ok(best)
    }
}

#[derive(Clone, Debug, Serialize, Deserialize, PartialEq)]
#[serde(deny_unknown_fields)]
pub struct Joint {
    pub parts: [u64; 2],
    pub hole_axis: [f64; 3],
    pub hole_offset_mm: [f64; 2],
    pub hole_radius_mm: f64,
    pub head_radius_mm: f64,
    pub head_height_mm: f64,
    pub countersink_radius_mm: f64,
    pub countersink_depth_mm: f64,
    pub washers: Vec<Washer>,
    pub fold: Fold,
    pub assumed_preload_n: f64,
    pub friction_coefficient: f64,
    pub separating_load_n: f64,
    pub shear_load_n: f64,
}

#[derive(Clone, Debug, Serialize, Deserialize, PartialEq)]
pub struct Fit {
    pub joint: Joint,
    pub occurrence: u64,
    pub face: u64,
    pub washer_mass_kg: f64,
    pub stack_mm: f64,
    pub spare_length_mm: f64,
    pub pocket_clearance_mm: f64,
    pub hole_clearance_mm: f64,
    pub countersink_clearance_mm: f64,
    pub closest_angle_rad: f64,
    pub folding_clearance_mm: f64,
    pub clamp_remaining_n: f64,
    pub slip_margin_n: f64,
    pub clears: bool,
    pub holds_under_assumptions: bool,
}

fn positive(v: f64) -> bool {
    v > 0. && v <= 1e5
}

impl Joint {
    pub fn check(&self, bolt:&Bolt, grip_mm:f64, pocket_mm:f64) -> Result<Fit,String> {
        let [x,y,z] = self.hole_axis;
        let [dx,dy] = self.hole_offset_mm;
        let depth = self.countersink_depth_mm;
        if self.parts.contains(&0) || self.parts[0] == self.parts[1]
            || self.washers.len() > 32
            || !(0.5..=1.).contains(&z)
            || (x*x + y*y + z*z - 1.).abs() > 1e-8
            || [x,y,dx,dy].into_iter().any(|v| !v.is_finite() || v.abs() > 1e5)
            || ![bolt.radius_mm, bolt.length_mm, grip_mm, pocket_mm,
                self.hole_radius_mm, self.head_height_mm, self.head_radius_mm,
                self.countersink_radius_mm].into_iter().all(positive)
            || self.head_radius_mm <= bolt.radius_mm
            || self.countersink_radius_mm < self.hole_radius_mm
            || self.countersink_radius_mm >= self.head_radius_mm
            || !(0. ..=self.head_height_mm).contains(&depth)
            || !(0. ..=10.).contains(&self.friction_coefficient)
            || [self.assumed_preload_n,self.separating_load_n,self.shear_load_n]
                .into_iter().any(|v| !(0. ..=1e12).contains(&v))
        {
            return Err("Choose two parts, a unit hole axis, a supported head and finite loads".into());
        }
        // Through-bores and countersinks are disks in the part's z slices.
        // Both centres and radii interpolate linearly. The norm of a linear
        // offset is convex, so the two end sections bound the whole fit.
        let offset = |height:f64| (dx + height*x/z).hypot(dy + height*y/z);
        let mut hole = self.hole_radius_mm - bolt.radius_mm - offset(0.).max(offset(grip_mm));
        let top = bolt.radius_mm + (self.head_radius_mm-bolt.radius_mm)*depth/self.head_height_mm;
        let seat = (self.countersink_radius_mm - top - offset(-depth))
            .min(self.hole_radius_mm - bolt.radius_mm - offset(0.));
        let mut stack = 0.;
        let mut mass = 0.;
        for w in &self.washers {
            if ![w.inner_radius_mm,w.outer_radius_mm,w.thickness_mm,w.density_kg_m3]
                .into_iter().all(positive) || w.inner_radius_mm >= w.outer_radius_mm
            {
                return Err("Invalid washer bore, outside radius, thickness or density".into());
            }
            hole = hole.min(w.inner_radius_mm - bolt.radius_mm);
            stack += w.thickness_mm;
            mass += PI * (w.outer_radius_mm.powi(2) - w.inner_radius_mm.powi(2))
                * w.thickness_mm * 1e-9 * w.density_kg_m3;
        }
        let (angle, clearance) = self.fold.closest(self.head_radius_mm)?;
        let spare = bolt.length_mm - grip_mm - stack;
        let pocket = pocket_mm - bolt.length_mm;
        let clears = [spare,pocket,clearance,hole,seat].into_iter().all(|v|v >= 0.);
        // Single sliding interface under an assumed net preload. This is
        // a static slip check, with no thread strength or fatigue claim.
        let clamp = (self.assumed_preload_n - self.separating_load_n).max(0.);
        let margin = self.friction_coefficient * clamp - self.shear_load_n;
        Ok(Fit {
            joint:self.clone(), occurrence:bolt.occurrence, face:bolt.face,
            washer_mass_kg:mass, stack_mm:stack, spare_length_mm:spare,
            pocket_clearance_mm:pocket, hole_clearance_mm:hole,
            countersink_clearance_mm:seat, closest_angle_rad:angle,
            folding_clearance_mm:clearance, clamp_remaining_n:clamp, slip_margin_n:margin,
            clears, holds_under_assumptions:clears && clamp > 0. && margin >= 0.,
        })
    }
}

impl Default for Joint {
    fn default() -> Self {
        Self {
            parts:[11,12], hole_axis:[0.,0.,1.], hole_offset_mm:[0.,0.],
            hole_radius_mm:3.25, head_radius_mm:6., head_height_mm:3.,
            countersink_radius_mm:5., countersink_depth_mm:1.5,
            washers:vec![Washer{inner_radius_mm:3.25,outer_radius_mm:6.5,
                thickness_mm:0.5,density_kg_m3:7850.};2],
            fold:Fold{pivot_mm:[14.,0.],arm_mm:[6.,0.],lug_radius_mm:1.,
                from_rad:PI/2.,to_rad:3.*PI/2.},
            assumed_preload_n:120., friction_coefficient:0.3,
            separating_load_n:20., shear_load_n:15.,
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn fit(joint:&Joint)->Fit {
        joint.check(&Bolt{occurrence:1,face:3,length_mm:45.,radius_mm:3.,density_kg_m3:7850.},
            42.,48.).unwrap()
    }

    #[test]
    fn folding_sweep_detects_hidden_collision_in_either_direction() {
        let mut joint=Joint::default();
        let good=fit(&joint);
        assert!(good.holds_under_assumptions);
        assert_eq!(good.folding_clearance_mm,1.);
        assert_eq!(good.spare_length_mm,2.);
        assert_eq!(good.slip_margin_n,15.);
        assert!((good.washer_mass_kg-PI*(6.5_f64.powi(2)-3.25_f64.powi(2))*1e-9*7850.).abs()<1e-12);
        joint.fold.pivot_mm[0]=12.;
        for _ in 0..2 {
            let hit=fit(&joint);
            assert!(!hit.clears);
            assert!((hit.closest_angle_rad-PI).abs()<1e-12);
            assert_eq!(hit.folding_clearance_mm,-1.);
            std::mem::swap(&mut joint.fold.from_rad,&mut joint.fold.to_rad);
        }
        joint.fold.to_rad=PI/2.;
        assert!(fit(&joint).clears);
    }

    #[test]
    fn hole_seat_stack_and_assumed_load_have_distinct_witnesses() {
        let mut joint=Joint::default();
        joint.hole_axis=[0.02,0.,(1.-0.02_f64.powi(2)).sqrt()];
        assert!(fit(&joint).hole_clearance_mm<0.);
        joint.hole_axis=[0.,0.,1.];
        joint.countersink_radius_mm=4.;
        assert!(fit(&joint).countersink_clearance_mm<0.);
        joint.countersink_radius_mm=5.;
        joint.washers[0].thickness_mm=4.;
        assert!(fit(&joint).spare_length_mm<0.);
        joint.washers.clear();
        joint.assumed_preload_n=50.;
        let weak=fit(&joint);
        assert!(weak.clears && !weak.holds_under_assumptions);
        assert_eq!(weak.slip_margin_n,-6.);
    }
}
