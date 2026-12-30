use super::math::{V, smooth};
use super::model::{Model, Skin};

struct Volume {
    center: V,
    radius: f32,
}

pub(super) fn occlusion(model: &Model, frame: usize, light: V, skin: &mut [Skin]) {
    let transforms = model.transforms(frame);
    let mut volumes = Vec::with_capacity(40);
    for (joint, tx) in model.joints.iter().zip(transforms) {
        let side = if joint.name.ends_with("_L") { 1. } else { -1. };
        let mut volume = |p: V, radius: f32| {
            volumes.push(Volume {
                center: tx.apply(p * 0.001),
                radius: radius * 0.001,
            })
        };
        match joint.name {
            "head" => {
                volume(V(0., -483., 641.), 102.);
                volume(V(0., -565., 593.), 65.);
            }
            "scruff" => volume(V(0., -366., 555.), 125.),
            "bib" => volume(V(0., -321., 427.), 93.),
            "ribcage" => {
                volume(V(0., -186., 534.), 148.);
                volume(V(0., -177., 426.), 138.);
            }
            "abdomen" => {
                volume(V(0., -43., 493.), 146.);
                volume(V(0., 121., 500.), 143.);
            }
            "croup" => volume(V(0., 277., 545.), 148.),
            "triceps_L" | "triceps_R" => volume(V(93. * side, -249., 419.), 73.),
            "radius_L" | "radius_R" => {
                volume(V(86. * side, -243., 313.), 58.);
                volume(V(85. * side, -277., 190.), 46.);
            }
            "carpus_L" | "carpus_R" => volume(V(84. * side, -288., 93.), 44.),
            "forepaw_L" | "forepaw_R" => volume(V(84. * side, -329., 41.), 49.),
            "femur_L" | "femur_R" => {
                volume(V(85. * side, 284., 461.), 99.);
                volume(V(91. * side, 217., 376.), 78.);
            }
            "tibia_L" | "tibia_R" => volume(V(84. * side, 274., 263.), 61.),
            "hock_L" | "hock_R" => volume(V(84. * side, 317., 142.), 46.),
            "hindpaw_L" | "hindpaw_R" => volume(V(84. * side, 290., 43.), 52.),
            _ => {}
        }
    }
    for v in skin {
        let mut obscured = 0.0;
        let mut shade = 0.0f32;
        for b in &volumes {
            let d = b.center - v.point;
            let dd = d.dot(d);
            if dd > 0.415 {
                continue;
            }
            let m = v.normal.dot(d);
            if m < -b.radius * 0.699 {
                continue;
            }
            let t = light.dot(d);
            let r = b.radius;
            let area = r * r;
            let dist = dd.max(0.000001).sqrt();
            let ambient = smooth(m, -0.63 * r, dist) * area / (area + dd);
            obscured += ambient * smooth(dist, 0.624, 0.145);
            if t > r * 0.361 {
                let penumbra = r + 0.274 * t;
                let amount = smooth(dd - t * t, penumbra * penumbra, 0.329 * area);
                shade =
                    shade.max(amount * smooth(m, -r * 0.438, r * 0.194) * smooth(t, 0.36 * r, r));
            }
        }
        v.shade = (1. - 0.559 * obscured / (0.86 + obscured))
            * (1. - shade * (0.043 + 0.184 * light.dot(v.normal).max(0.)));
    }
}
