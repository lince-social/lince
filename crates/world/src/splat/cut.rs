use super::format::SplatCloud;
use crate::camera::{Camera, Frustum, OrthoCamera};
use crate::cull::TIERS;
use crate::math::{DVec3, Vec3};
use crate::world::Pose;
use std::collections::BinaryHeap;

pub const DEFAULT_BUDGET: u32 = 200_000;
pub const TIER_BUDGET_FACTOR: [f32; TIERS] = [1.00, 0.80, 0.60, 0.45, 0.30];
pub const RESORT_ANGLE: f32 = 2.0 * std::f32::consts::PI / 180.0;
pub const RESORT_MOVE: f32 = 0.05;

#[derive(Clone, Copy, Debug, Default, PartialEq)]
pub struct TierSplats {
    pub splats: u32,
    pub fragments: f32,
}

#[derive(Clone, Copy, Debug, PartialEq)]
pub enum CutView {
    Perspective { camera: Camera, height_px: f32 },
    Ortho {
        camera: OrthoCamera,
        px_per_unit: f32,
    },
}

impl CutView {
    fn origin(&self) -> DVec3 {
        match self {
            CutView::Perspective { camera, .. } => camera.pos,
            CutView::Ortho { camera, .. } => camera.centre,
        }
    }

    fn frustum(&self) -> Frustum {
        match self {
            CutView::Perspective { camera, .. } => camera.frustum(),
            CutView::Ortho { camera, .. } => camera.frustum(),
        }
    }
}

#[derive(Clone, Debug)]
pub struct CutParams {
    pub view: CutView,
    pub budgets: [u32; TIERS],
    pub tier: usize,
    pub tolerance_px: f32,
    pub max_radius_px: f32,
}

impl CutParams {
    pub fn new(camera: Camera, height_px: f32, base_budget: u32, tier: usize) -> CutParams {
        let budgets = TIER_BUDGET_FACTOR.map(|f| (base_budget as f32 * f) as u32);
        CutParams {
            view: CutView::Perspective { camera, height_px },
            budgets,
            tier: tier.min(TIERS - 1),
            tolerance_px: 1.0,
            max_radius_px: 512.0,
        }
    }

    pub fn flat(camera: OrthoCamera, px_per_unit: f32, budget: u32) -> CutParams {
        CutParams {
            view: CutView::Ortho {
                camera,
                px_per_unit,
            },
            budgets: [budget; TIERS],
            tier: 0,
            tolerance_px: 1.0,
            max_radius_px: 512.0,
        }
    }
}

#[derive(Clone, Debug, Default)]
pub struct Cut {
    pub chunks: Vec<u32>,
    pub n: u32,
    pub pred_fragments: f32,
    pub per_tier: [TierSplats; TIERS],
    pub missing: Vec<u32>,
    pub depth_ref: f32,
}

struct Frame {
    rel: Vec3,
    radius: f32,
}

fn place(cloud: &SplatCloud, pose: &Pose, cam_pos: DVec3, scale: f32, i: u32) -> Frame {
    let c = cloud.chunk(i);
    let centre = pose.apply(c.centre());
    Frame {
        rel: (centre - cam_pos).as_vec3(),
        radius: c.radius * scale,
    }
}

#[derive(PartialEq, Eq, PartialOrd, Ord)]
struct Item(u32, u32);

pub fn cut(
    cloud: &SplatCloud,
    pose: &Pose,
    params: &CutParams,
    resident: impl Fn(u32) -> bool,
) -> Cut {
    let view = params.view;
    let origin = view.origin();
    let frustum = view.frustum();
    let scale = pose.scale.abs().max_element();
    let (focal, near, fwd, ortho) = match view {
        CutView::Perspective { camera, height_px } => (
            camera.focal_px(height_px),
            camera.near,
            camera.forward(),
            false,
        ),
        CutView::Ortho {
            camera,
            px_per_unit,
        } => (px_per_unit, 1.0, camera.view_rows()[2], true),
    };
    let max_quad = 4.0 * params.max_radius_px * params.max_radius_px;
    let n_chunks = cloud.header.n_chunks as usize;
    let mut out = Cut::default();
    let root = cloud.root();
    let visible = |f: &Frame| frustum.sphere(f.rel, f.radius);
    let px_per_unit = |f: &Frame, nearest: bool| {
        if ortho {
            focal
        } else if nearest {
            focal / (f.rel.length() - f.radius).max(near)
        } else {
            focal / f.rel.length().max(f.radius * 0.5).max(near)
        }
    };
    let error_px = |i: u32, f: &Frame| cloud.chunk(i).error * scale * px_per_unit(f, true);
    let fragments = |i: u32, f: &Frame| {
        let c = cloud.chunk(i);
        let k = px_per_unit(f, false);
        (c.area_unit * scale * scale * k * k).min(c.n_splats as f32 * max_quad) + c.n_splats as f32
    };
    let rf = place(cloud, pose, origin, scale, root);
    if n_chunks == 0 || !visible(&rf) {
        return out;
    }
    if !resident(root) {
        out.missing.push(root);
        return out;
    }
    let mut in_cut = vec![false; n_chunks];
    let mut frag_of = vec![0.0f32; n_chunks];
    in_cut[root as usize] = true;
    frag_of[root as usize] = fragments(root, &rf);
    let mut total_n = cloud.chunk(root).n_splats;
    let mut total_f = frag_of[root as usize];
    let mut heap = BinaryHeap::new();
    heap.push(Item(error_px(root, &rf).to_bits(), root));
    let mut done = [false; TIERS];
    let mut chosen: Option<Vec<u32>> = None;
    let mut chosen_totals = (0u32, 0.0f32);
    let frontier = |in_cut: &[bool]| {
        in_cut
            .iter()
            .enumerate()
            .filter(|(_, b)| **b)
            .map(|(i, _)| i as u32)
            .collect::<Vec<u32>>()
    };
    while let Some(Item(bits, node)) = heap.pop() {
        if f32::from_bits(bits) <= params.tolerance_px {
            break;
        }
        let c = cloud.chunk(node);
        if c.is_leaf() {
            continue;
        }
        let mut kids = Vec::with_capacity(c.n_children as usize);
        let mut absent = false;
        for k in c.children() {
            let f = place(cloud, pose, origin, scale, k);
            if visible(&f) {
                if !resident(k) {
                    out.missing.push(k);
                    absent = true;
                }
                kids.push((k, f));
            }
        }
        if absent {
            continue;
        }
        let cost_n: i64 = kids
            .iter()
            .map(|(k, _)| cloud.chunk(*k).n_splats as i64)
            .sum::<i64>()
            - c.n_splats as i64;
        let kid_frags: Vec<f32> = kids.iter().map(|(k, f)| fragments(*k, f)).collect();
        let cost_f: f32 = kid_frags.iter().sum::<f32>() - frag_of[node as usize];
        for t in 0..TIERS {
            if !done[t] && total_n as i64 + cost_n > params.budgets[t] as i64 {
                done[t] = true;
                out.per_tier[t] = TierSplats {
                    splats: total_n,
                    fragments: total_f,
                };
                if t == params.tier {
                    chosen = Some(frontier(&in_cut));
                    chosen_totals = (total_n, total_f);
                }
            }
        }
        if done.iter().all(|&d| d) {
            break;
        }
        in_cut[node as usize] = false;
        for ((k, f), fr) in kids.iter().zip(kid_frags) {
            in_cut[*k as usize] = true;
            frag_of[*k as usize] = fr;
            heap.push(Item(error_px(*k, f).to_bits(), *k));
        }
        total_n = (total_n as i64 + cost_n) as u32;
        total_f += cost_f;
    }
    for t in 0..TIERS {
        if !done[t] {
            out.per_tier[t] = TierSplats {
                splats: total_n,
                fragments: total_f,
            };
        }
    }
    let (chunks, (n, f)) = match chosen {
        Some(c) => (c, chosen_totals),
        None => (frontier(&in_cut), (total_n, total_f)),
    };
    out.n = n;
    out.pred_fragments = f;
    let mut depths: Vec<(f32, u32)> = chunks
        .iter()
        .map(|&i| {
            (
                place(cloud, pose, origin, scale, i).rel.dot(fwd),
                cloud.chunk(i).n_splats,
            )
        })
        .collect();
    depths.sort_by(|a, b| a.0.total_cmp(&b.0));
    let half = n / 2;
    let mut acc = 0;
    for (d, k) in &depths {
        acc += k;
        if acc >= half {
            out.depth_ref = d.max(near);
            break;
        }
    }
    out.chunks = chunks;
    out.missing.dedup();
    out
}

#[derive(Clone, Debug, Default)]
pub struct SortTrigger {
    last: Option<(DVec3, Vec3, f32)>,
}

impl SortTrigger {
    pub fn due(&self, cam: &Camera) -> bool {
        match self.last {
            None => true,
            Some((pos, fwd, dist)) => {
                let angle = fwd.dot(cam.forward()).clamp(-1.0, 1.0).acos();
                angle > RESORT_ANGLE
                    || (cam.pos - pos).length() as f32 > RESORT_MOVE * dist.max(cam.near)
            }
        }
    }

    pub fn started(&mut self, cam: &Camera, dist: f32) {
        self.last = Some((cam.pos, cam.forward(), dist));
    }

    pub fn invalidate(&mut self) {
        self.last = None;
    }
}

#[cfg(test)]
mod tests {
    use super::super::build::{BuildOptions, build, tests::random_cloud};
    use super::*;

    fn cloud() -> SplatCloud {
        SplatCloud::from_bytes(&build(
            random_cloud(60_000, 7),
            &BuildOptions {
                leaf_max: 1024,
                max_depth: 21,
            },
        ))
        .unwrap()
    }

    #[test]
    fn budgets_bound_every_tier_and_counts_are_nested() {
        let c = cloud();
        let cam = Camera::from_yaw_pitch(
            DVec3::new(0.0, 2500.0, 400.0),
            0.0,
            -0.25,
            1.0,
            0.5,
            16.0 / 9.0,
        );
        let p = CutParams::new(cam, 1080.0, 20_000, 2);
        let k = cut(&c, &Pose::IDENTITY, &p, |_| true);
        for t in 0..TIERS {
            assert!(
                k.per_tier[t].splats <= p.budgets[t],
                "tier {t}: {} > {}",
                k.per_tier[t].splats,
                p.budgets[t]
            );
        }
        assert!(k.per_tier.windows(2).all(|w| w[0].splats >= w[1].splats));
        assert_eq!(k.n, k.per_tier[2].splats);
        assert_eq!(
            k.chunks.iter().map(|&i| c.chunk(i).n_splats).sum::<u32>(),
            k.n
        );
        assert!(
            k.n > p.budgets[2] / 2,
            "refined close to the budget: {}",
            k.n
        );
        assert!(k.pred_fragments > k.n as f32);
        for &i in &k.chunks {
            let mut a = c.chunk(i).parent;
            while a != super::super::format::NONE {
                assert!(!k.chunks.contains(&a));
                a = c.chunk(a).parent;
            }
        }
        assert!(k.missing.is_empty());
    }

    #[test]
    fn nothing_outside_the_view_and_refinement_waits_for_residency() {
        let c = cloud();
        let away = Camera::from_yaw_pitch(
            DVec3::new(0.0, 2500.0, 400.0),
            std::f32::consts::PI,
            0.6,
            1.0,
            0.5,
            1.5,
        );
        assert_eq!(
            cut(
                &c,
                &Pose::IDENTITY,
                &CutParams::new(away, 1080.0, 50_000, 0),
                |_| true
            )
            .n,
            0
        );
        let cam = Camera::from_yaw_pitch(DVec3::new(0.0, 2500.0, 400.0), 0.0, -0.25, 1.0, 0.5, 1.5);
        let only_root = cut(
            &c,
            &Pose::IDENTITY,
            &CutParams::new(cam, 1080.0, 50_000, 0),
            |i| i == c.root(),
        );
        assert_eq!(only_root.chunks, vec![c.root()]);
        assert!(!only_root.missing.is_empty());
        let none = cut(
            &c,
            &Pose::IDENTITY,
            &CutParams::new(cam, 1080.0, 50_000, 0),
            |_| false,
        );
        assert_eq!(none.missing, vec![c.root()]);
    }

    #[test]
    fn closer_views_refine_more_and_predict_more_fragments_per_splat() {
        let c = cloud();
        let far = Camera::from_yaw_pitch(DVec3::new(0.0, 9000.0, 2000.0), 0.0, -0.2, 1.0, 0.5, 1.5);
        let near = Camera::from_yaw_pitch(DVec3::new(0.0, 1800.0, 200.0), 0.0, -0.1, 1.0, 0.5, 1.5);
        let kf = cut(
            &c,
            &Pose::IDENTITY,
            &CutParams::new(far, 1080.0, 1_000_000, 0),
            |_| true,
        );
        let kn = cut(
            &c,
            &Pose::IDENTITY,
            &CutParams::new(near, 1080.0, 1_000_000, 0),
            |_| true,
        );
        assert!(kn.depth_ref < kf.depth_ref);
        assert!(kn.pred_fragments / kn.n as f32 > kf.pred_fragments / kf.n.max(1) as f32);
    }

    #[test]
    fn the_trigger_follows_turns_and_moves() {
        let cam = Camera::from_yaw_pitch(DVec3::new(0.0, 0.0, 100.0), 0.0, 0.0, 1.0, 0.5, 1.5);
        let mut t = SortTrigger::default();
        assert!(t.due(&cam));
        t.started(&cam, 1000.0);
        assert!(!t.due(&cam));
        let turned = Camera::from_yaw_pitch(cam.pos, 0.03, 0.0, 1.0, 0.5, 1.5);
        assert!(!t.due(&turned), "1.7° is not enough");
        let turned = Camera::from_yaw_pitch(cam.pos, 0.04, 0.0, 1.0, 0.5, 1.5);
        assert!(t.due(&turned), "2.3°");
        let mut moved = cam;
        moved.pos.x += 49.0;
        assert!(!t.due(&moved));
        moved.pos.x += 2.0;
        assert!(t.due(&moved), "5.1 % of 1,000 units");
    }
}
