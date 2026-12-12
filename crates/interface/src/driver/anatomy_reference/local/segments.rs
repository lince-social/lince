//! Import one already registered, labeled arm segmentation. UTF-8 JSON, version 1.
//! Each points array is a sample of one segmented surface in its own joint's
//! rest frame. There are no file references, private annotations or scripts.
//! The source, edition and attribution come from the separate credit field.
//! Only the fitted capsules and provenance are retained. This is lossy.

pub(super) mod bodyparts;

use super::{Vec3, anatomy, fixture};
use lince_world::skin::Revision;
use serde::Deserialize;
use std::fmt::Write;

pub(super) const HELP: &str = "Arm segments JSON · up to 4 MiB. Enter the source, edition and attribution in the credit field.\n\
Use format \"lince-arm-segments 1\", id (one word), version (positive integer), rights (licence text), units (\"mm\" or \"m\") and structures (array).\n\
Each structure has id, name, kind (bone, muscle, nerve or vessel), region, controls (joint names) and points (at least three [x,y,z] surface samples).\n\
Include both regions. Register upper-arm to Shoulder (0–300 mm along +X) and forearm to Elbow (0–250 mm). List that joint first in controls. Other arm controls may include Wrist. The elbow bends about +Z.\n\
Conversion keeps a coarse enclosing capsule per label, credits and a source digest. Keep your original geometry separately.";

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct Arm {
    format: String,
    id: String,
    version: u32,
    rights: String,
    units: String,
    structures: Vec<Segment>,
}

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct Segment {
    id: String,
    name: String,
    kind: String,
    region: String,
    controls: Vec<String>,
    points: Vec<[f32; 3]>,
}

fn line(text: &str) -> bool {
    !text.trim().is_empty() && !text.chars().any(char::is_control)
}

fn id(text: &str) -> bool {
    line(text) && !text.starts_with('[') && !text.contains(char::is_whitespace)
}

/// An axial capsule spanning the extrema of the registered points, enclosing
/// their transverse section. The regional capsule encloses every fitted shape.
fn fit(
    points: &[[f32; 3]],
    unit: f32,
    length: f32,
    overhang: f32,
) -> Result<(Vec3, Vec3, f32), String> {
    let mut lo = Vec3::splat(f32::INFINITY);
    let mut hi = Vec3::splat(f32::NEG_INFINITY);
    for &xyz in points {
        let p = Vec3::from_array(xyz) * unit;
        if !p.is_finite() || !(-overhang..=length + overhang).contains(&p.x) || p.y.hypot(p.z) > 0.2
        {
            return Err("Check units and joint coordinates. Surface samples must lie within the segment length and 200 mm of its axis.".into());
        }
        lo = lo.min(p);
        hi = hi.max(p);
    }
    if points.len() < 3 || lo.x >= hi.x {
        return Err("Each label needs three or more surface points spanning the arm axis.".into());
    }
    let mid = (lo + hi) * 0.5;
    let radius = points
        .iter()
        .map(|p| (p[1] * unit - mid.y).hypot(p[2] * unit - mid.z))
        .fold(0., f32::max);
    if radius <= 0. {
        return Err("A segment has no transverse extent.".into());
    }
    Ok((
        Vec3::new(lo.x, mid.y, mid.z),
        Vec3::new(hi.x, mid.y, mid.z),
        radius,
    ))
}

pub(super) fn convert(raw: &str, credit: &str, digest: &str) -> Result<String, String> {
    let arm: Arm = serde_json::from_str(raw).map_err(|e| e.to_string())?;
    encode(&arm, credit, digest, 0.)
}

// Only bundled meshes can span a joint. Imported coordinates stay strictly
// within the advertised joint-local interval, regardless of the pack name.
fn encode(arm: &Arm, credit: &str, digest: &str, muscle_overhang: f32) -> Result<String, String> {
    if arm.format != "lince-arm-segments 1"
        || !id(&arm.id)
        || arm.version == 0
        || !line(&arm.rights)
        || !line(credit)
    {
        return Err(
            "Check the format, pack ID, version, rights and single-line attribution.".into(),
        );
    }
    if arm.structures.len() > anatomy::MAX_STRUCTURES.min(131072 / 336) {
        return Err("Too many structures for an arm preview.".into());
    }
    let unit = match arm.units.as_str() {
        "m" => 1.,
        "mm" => 0.001,
        _ => return Err("Use m or mm for all surface points.".into()),
    };
    let rig = fixture::rig();
    let mut pack = format!(
        "{}\npack {} {}\nrights {}\nnames {credit}\nlimit Source BLAKE3 {digest}\nlimit Axial capsule approximation of segmented surfaces.\n",
        anatomy::PACK_HEAD,
        arm.id,
        arm.version,
        arm.rights
    );
    let mut shapes = String::new();
    let regions = [("upper-arm", "Shoulder", 0.30), ("forearm", "Elbow", 0.25)];
    let mut coverage = [(f32::INFINITY, 0.0_f32, 0.0_f32); 2];
    for s in &arm.structures {
        let i = regions
            .iter()
            .position(|r| r.0 == s.region)
            .ok_or("Use upper-arm or forearm.")?;
        let (_, joint, length) = regions[i];
        if !id(&s.id)
            || !line(&s.name)
            || !matches!(s.kind.as_str(), "bone" | "muscle" | "vessel" | "nerve")
            || s.controls.first().map(String::as_str) != Some(joint)
            || s.controls.iter().any(|c| rig.find(c).is_none())
        {
            return Err(format!(
                "Check the structure ID, name, kind and controls for {}. The first control must be {joint}.",
                s.id
            ));
        }
        let overhang = if s.kind == "muscle" {
            muscle_overhang
        } else {
            0.
        };
        let (a, b, r) = fit(&s.points, unit, length, overhang)?;
        let (lo, hi, radius) = &mut coverage[i];
        *lo = lo.min(a.x);
        *hi = hi.max(b.x);
        *radius = radius.max(a.y.hypot(a.z) + r);
        let _ = writeln!(
            pack,
            "structure {} {} {} {}",
            s.id,
            s.kind,
            s.controls.join(","),
            s.name
        );
        let _ = writeln!(
            shapes,
            "shape {} {joint} {} {} {} {} {} {} {r}",
            s.id, a.x, a.y, a.z, b.x, b.y, b.z
        );
    }
    for ((name, joint, _), (lo, hi, radius)) in regions.into_iter().zip(coverage) {
        if radius <= 0. {
            return Err(format!("No segmented structures for {name}."));
        }
        let _ = writeln!(
            pack,
            "region {name} covered {joint} {lo} 0 0 {hi} 0 0 {radius}"
        );
    }
    let _ = writeln!(pack, "detail {}", Revision::of(shapes.as_bytes()));
    pack.push_str(&shapes);
    Ok(pack)
}
