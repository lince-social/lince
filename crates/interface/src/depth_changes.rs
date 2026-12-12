use crate::place_mesh_file::{Surface, encode};
use crate::reconstruction_task as task;
use base64::{Engine as _, engine::general_purpose::STANDARD};
use serde::{Deserialize, Serialize};
use serde_json::json;
use std::path::Path;
const KIND: &str = "depth_changes";
pub(crate) const ENTRY: crate::store::Entry = crate::store::Entry {
    kind: KIND,
    name: "Reconstruct changing geometry",
    description: "Compare calibrated depth against a registered place and accept its changed surface.",
    size: [780., 620.],
    group: lince_workspace::model::StoreGroup::Castles,
};
pub(crate) const COMPONENTS: crate::store::ComponentKinds = crate::store::ComponentKinds {
    is_kind: |k| k == KIND,
    is_default: |_| false,
    seeded: "seeded.depth_changes",
    starting: |_| vec![],
    seed_ops: |_, _| vec![],
    forget: task::forget,
    declare: |w, item, kind, title, settings, pid, _| {
        if kind != KIND {
            return false;
        }
        task::open(w, item, pid, title, settings, &OP);
        true
    },
};
const OP: task::Operation = task::Operation {
    method: KIND,
    pack,
    action: "Run window (lease cameras for live profiles)",
    check_current: Some(check_current),
};
pub(crate) const METHOD: lince_worker::Method = lince_worker::Method {
    name: KIND,
    run: geometry,
};
use lince_av::camera::{Frame, Frames};
use lince_worker::Cancel;
use lince_world::{
    field::{BrickKey, KeyMap},
    math::Vec3,
};
use std::collections::BTreeMap;
type Pixel = [usize; 2];
#[derive(Deserialize, Serialize)]
#[serde(deny_unknown_fields)]
struct Profile {
    registered_base: String,
    revision: String,
    calibration: String,
    epoch: u64,
    size: [usize; 2],
    focal: f32,
    principal: [f32; 2],
    origin: [f32; 3],
    right: [f32; 3],
    down: [f32; 3],
    forward: [f32; 3],
    tolerance: f32,
    voxel: f32,
    anchors: Vec<Pixel>,
    #[serde(default)]
    withheld: Vec<(Pixel, f32)>,
    source: Source,
}
#[derive(Deserialize, Serialize)]
#[serde(tag = "kind", rename_all = "snake_case", deny_unknown_fields)]
enum Source {
    DepthWindow {
        file: String,
    },
    RectifiedStereo {
        devices: [u32; 2],
        baseline_metres: f32,
    },
}
#[derive(Deserialize, Serialize)]
#[serde(deny_unknown_fields)]
struct Window {
    calibration: String,
    epoch: u64,
    time_ns: u64,
    relative: bool,
    depth: Vec<f32>,
}
#[derive(Deserialize, Serialize)]
enum Capture {
    Window(Window),
    Stereo {
        left: String,
        right: String,
        at: [u64; 2],
    },
}
#[derive(Serialize, Deserialize)]
struct Input {
    profile: Profile,
    base: String,
    profile_hash: String,
    base_hash: String,
    window: Capture,
}
fn hash(b: &[u8]) -> String {
    blake3::hash(b).to_hex().to_string()
}
fn read_profile(path: &Path) -> Result<(Profile, String, Vec<u8>), String> {
    let bytes = task::read(path, 128 << 10)?;
    let p: Profile = serde_json::from_slice(&bytes).map_err(|e| e.to_string())?;
    let [w, h] = p.size;
    if !(8..=192).contains(&w)
        || !(8..=160).contains(&h)
        || w * h > 12288
        || p.anchors.len() < 4
        || p.anchors.len() > 512
        || p.withheld.len() > 128
        || p.calibration.is_empty()
        || p.revision.is_empty()
    {
        return Err(
            "Invalid bounded resolution, registration, calibration, anchors or controls".into(),
        );
    }
    let base = task::sibling(path, &p.registered_base, 4 << 20)?;
    Ok((p, hash(&bytes), base))
}
fn check_current(path: &Path, candidate: &[u8]) -> Result<(), String> {
    let (_, p, base) = read_profile(path)?;
    let v: serde_json::Value = serde_json::from_slice(candidate).map_err(|e| e.to_string())?;
    if v["extras"]["profileHash"] != p || v["extras"]["baseHash"] != hash(&base) {
        return Err("Base or calibration changed after dispatch. Run a fresh window.".into());
    }
    Ok(())
}
const MAX_SKEW_NS: u64 = 20_000_000;

trait CameraTap {
    fn take(&self) -> Option<Frame>;
    fn give_back(&self, frame: Frame);
}
impl CameraTap for Frames {
    fn take(&self) -> Option<Frame> {
        Frames::take(self)
    }
    fn give_back(&self, frame: Frame) {
        Frames::give_back(self, frame);
    }
}

fn capture<T: CameraTap>(
    devices: [u32; 2],
    size: [usize; 2],
    cancel: &Cancel,
    mut open: impl FnMut(u32, [u32; 2]) -> Result<T, String>,
) -> Result<Capture, String> {
    use std::time::{Duration, Instant};
    if devices[0] == devices[1] {
        return Err("A rectified stereo rig needs two distinct cameras".into());
    }
    let active = || {
        if cancel.is_cancelled() {
            Err("Stereo capture cancelled")
        } else {
            Ok(())
        }
    };
    let size = size.map(|v| v as u32);
    active()?;
    let a = open(devices[0], size)?;
    active()?;
    let b = open(devices[1], size)?;
    let until = Instant::now() + Duration::from_secs(3);
    let mut left = None;
    let mut right = None;
    let mut pair =
        Err("No calibrated stereo pair within 20 ms before timeout; leases released".into());
    while Instant::now() < until && !cancel.is_cancelled() {
        if left.is_none() {
            left = a.take()
        }
        if right.is_none() && !cancel.is_cancelled() {
            right = b.take()
        }
        if cancel.is_cancelled() {
            break;
        }
        if let (Some(l), Some(r)) = (&left, &right) {
            if l.size != size || r.size != size {
                pair = Err("Camera resolution differs from the stereo calibration".into());
                break;
            }
            if l.at.abs_diff(r.at) <= MAX_SKEW_NS {
                pair = Ok(Capture::Stereo {
                    left: STANDARD.encode(&l.rgb),
                    right: STANDARD.encode(&r.rgb),
                    at: [l.at, r.at],
                });
                break;
            }
            if l.at < r.at {
                a.give_back(left.take().unwrap())
            } else {
                b.give_back(right.take().unwrap())
            }
        }
        std::thread::sleep(Duration::from_millis(6))
    }
    if let Some(f) = left {
        a.give_back(f)
    }
    if let Some(f) = right {
        b.give_back(f)
    }
    active()?;
    pair
}
fn pack(path: &Path, cancel: &Cancel) -> Result<Vec<u8>, String> {
    let (p, profile_hash, bytes) = read_profile(path)?;
    let window = match &p.source {
        Source::DepthWindow { file } => Capture::Window(
            serde_json::from_slice(&task::sibling(path, file, 1 << 20)?)
                .map_err(|e| e.to_string())?,
        ),
        Source::RectifiedStereo {
            devices,
            baseline_metres,
        } => {
            if !baseline_metres.is_finite() || *baseline_metres <= 0. {
                return Err("A measured, positive stereo baseline is required".into());
            }
            Camera::new(&p)?;
            capture(*devices, p.size, cancel, |id, size| {
                crate::media::devices::cameras()
                    .camera(id)
                    .and_then(|c| c.frames(size, None))
                    .map_err(|e| e.to_string())
            })?
        }
    };
    serde_json::to_vec(&Input {
        profile: p,
        base: STANDARD.encode(&bytes),
        base_hash: hash(&bytes),
        profile_hash,
        window,
    })
    .map_err(|e| e.to_string())
}
fn stereo(p: &Profile, left: &str, right: &str, at: u64) -> Result<Window, String> {
    let Source::RectifiedStereo {
        baseline_metres, ..
    } = &p.source
    else {
        return Err("Window profile mismatch".into());
    };
    let [w, h] = p.size;
    let grey = |s: &str| -> Result<Vec<i32>, String> {
        let b = STANDARD.decode(s).map_err(|e| e.to_string())?;
        if b.len() != w * h * 3 {
            return Err("Malformed RGB lease".into());
        }
        Ok(b.chunks_exact(3)
            .map(|p| (i32::from(p[0]) + 2 * i32::from(p[1]) + i32::from(p[2])) / 4)
            .collect())
    };
    let l = grey(left)?;
    let r = grey(right)?;
    let mut depth = vec![0.; w * h];
    for y in 2..h - 2 {
        for x in 4..w - 2 {
            let mut costs = [i32::MAX; 49];
            let max = 48.min(x - 2);
            for (d, c) in costs.iter_mut().enumerate().take(max + 1).skip(1) {
                let mut sum = 0;
                for j in y - 2..=y + 2 {
                    for i in x - 2..=x + 2 {
                        sum += (l[j * w + i] - r[j * w + i - d]).abs()
                    }
                }
                *c = sum
            }
            let best = (1..=max).min_by_key(|&d| costs[d]).unwrap();
            let c = costs[best];
            let next = (1..=max)
                .filter(|&d| d.abs_diff(best) > 1)
                .map(|d| costs[d])
                .min()
                .unwrap_or(0);
            if c > 500 || next <= c + 25 || best == 1 || best == max {
                continue;
            }
            let curvature = (costs[best - 1] + costs[best + 1] - 2 * c) as f32;
            let delta = if curvature > 0. {
                ((costs[best - 1] - costs[best + 1]) as f32 / (2. * curvature)).clamp(-0.5, 0.5)
            } else {
                0.
            };
            depth[y * w + x] = p.focal * baseline_metres / (best as f32 + delta)
        }
    }
    Ok(Window {
        calibration: p.calibration.clone(),
        epoch: p.epoch,
        time_ns: at,
        relative: false,
        depth,
    })
}
struct Camera {
    origin: Vec3,
    right: Vec3,
    down: Vec3,
    forward: Vec3,
    focal: f32,
    centre: [f32; 2],
}
impl Camera {
    fn new(p: &Profile) -> Result<Self, String> {
        let [r, d, f] = [p.right, p.down, p.forward].map(Vec3::from_array);
        if !p.focal.is_finite()
            || p.focal <= 0.
            || !Vec3::from_array(p.origin).is_finite()
            || !p.principal.iter().all(|n| n.is_finite())
            || [r, d, f]
                .iter()
                .any(|v| !v.is_finite() || (v.length() - 1.).abs() > 0.001)
            || [r.dot(d), r.dot(f), d.dot(f)]
                .iter()
                .any(|n| n.abs() > 0.001)
            || r.cross(d).dot(f) < 0.999
        {
            return Err("Invalid calibrated camera axes or intrinsics".into());
        }
        Ok(Self {
            origin: Vec3::from_array(p.origin),
            right: r,
            down: d,
            forward: f,
            focal: p.focal,
            centre: p.principal,
        })
    }
    fn ray(&self, x: usize, y: usize) -> Vec3 {
        self.forward
            + self.right * ((x as f32 - self.centre[0]) / self.focal)
            + self.down * ((y as f32 - self.centre[1]) / self.focal)
    }
    fn screen(&self, v: Vec3) -> Option<(f32, f32, f32)> {
        let v = v - self.origin;
        let z = v.dot(self.forward);
        (z > 0.0001).then(|| {
            (
                v.dot(self.right) * self.focal / z + self.centre[0],
                v.dot(self.down) * self.focal / z + self.centre[1],
                z,
            )
        })
    }
}
fn index([x, y]: Pixel, [w, h]: [usize; 2]) -> Option<usize> {
    (x < w && y < h).then(|| y * w + x)
}
fn align(p: &Profile, window: &Window, base: &[f32]) -> Result<(f32, f32, f32), String> {
    let mut pairs = vec![];
    let mut seen = std::collections::BTreeSet::new();
    for &xy in &p.anchors {
        if !seen.insert(xy) {
            continue;
        }
        let i = index(xy, p.size).ok_or("Anchor out of bounds")?;
        let (x, y) = (window.depth[i], base[i]);
        if x > 0. && y > 0. {
            pairs.push((x, y))
        }
    }
    if pairs.len() < 4 {
        return Err("Static registration requires four observed independent anchor pixels".into());
    }
    let n = pairs.len() as f32;
    let (mut a, mut b) = (1., 0.);
    if window.relative {
        let mx = pairs.iter().map(|x| x.0).sum::<f32>() / n;
        let my = pairs.iter().map(|x| x.1).sum::<f32>() / n;
        let var = pairs.iter().map(|x| (x.0 - mx).powi(2)).sum::<f32>();
        if var < 1e-5 {
            return Err("Static controls cannot determine depth scale and shift".into());
        }
        a = pairs.iter().map(|x| (x.0 - mx) * (x.1 - my)).sum::<f32>() / var;
        b = my - a * mx;
    }
    let worst = pairs
        .iter()
        .map(|&(x, y)| (a * x + b - y).abs())
        .fold(0., f32::max);
    if !a.is_finite() || a <= 0. || !b.is_finite() || worst > p.tolerance {
        return Err(format!(
            "Misaligned window: worst static residual {worst} m"
        ));
    }
    Ok((a, b, worst))
}
type Band = KeyMap<BTreeMap<usize, (f32, u32)>>;
fn cell(v: Vec3, voxel: f32) -> (BrickKey, usize) {
    BrickKey::of_sample(v.to_array().map(|n| (n / voxel).floor() as i32))
}
fn integrate(field: &mut Band, cam: &Camera, ray: Vec3, z: f32, voxel: f32) {
    let half = 3. * voxel;
    for k in -4..=4 {
        let q = cam.origin + ray * (z + k as f32 * voxel);
        let xyz = q.to_array().map(|v| (v / voxel).floor() as i32);
        let centre = Vec3::from_array(xyz.map(|v| (v as f32 + 0.5) * voxel));
        let sdf = (z - (centre - cam.origin).dot(cam.forward)).clamp(-half, half);
        let (key, i) = BrickKey::of_sample(xyz);
        let val = field.entry(key).or_default().entry(i).or_default();
        val.0 += sdf;
        val.1 += 1;
    }
}
fn projected_zero(field: &Band, cam: &Camera, ray: Vec3, z: f32, voxel: f32) -> Option<f32> {
    let mut previous = None;
    for k in -8..=8 {
        let sample = z + k as f32 * voxel * 0.5;
        let q = cam.origin + ray * sample;
        let (key, i) = cell(q, voxel);
        let Some(&(sum, n)) = field.get(&key).and_then(|brick| brick.get(&i)) else {
            previous = None;
            continue;
        };
        let xyz = q.to_array().map(|v| ((v / voxel).floor() + 0.5) * voxel);
        let at = (Vec3::from_array(xyz) - cam.origin).dot(cam.forward);
        let sdf = sum / n as f32;
        if let Some((prev, dist)) = previous {
            if dist >= 0. && sdf <= 0. && dist - sdf > 1e-8 {
                return Some(prev + (at - prev) * dist / (dist - sdf));
            }
        }
        previous = Some((at, sdf));
    }
    None
}
struct Clearing<'a> {
    cam: &'a Camera,
    size: [usize; 2],
    base: &'a [f32],
    cleared: &'a [bool],
    tol: f32,
}
impl Clearing<'_> {
    fn affected(&self, v: Vec3) -> bool {
        let Some((x, y, z)) = self.cam.screen(v) else {
            return false;
        };
        if x < 0. || y < 0. {
            return false;
        }
        let Some(i) = index([x.round() as usize, y.round() as usize], self.size) else {
            return false;
        };
        self.cleared[i] && (z - self.base[i]).abs() < self.tol
    }
    fn split(
        &self,
        tri: [Vec3; 3],
        rgb: [u8; 3],
        level: u8,
        out: &mut Surface,
    ) -> Result<(), String> {
        if out.faces.len() > 14000 {
            return Err("Registered base plus changed region exceeds bounded review mesh".into());
        }
        let [a, b, c] = tri;
        let screens = tri.map(|p| self.cam.screen(p));
        let region = screens.iter().all(Option::is_some) && {
            let s = screens.map(Option::unwrap);
            let xmin = s
                .iter()
                .map(|p| p.0)
                .fold(f32::INFINITY, f32::min)
                .floor()
                .max(0.) as usize;
            let xmax = s
                .iter()
                .map(|p| p.0)
                .fold(f32::NEG_INFINITY, f32::max)
                .ceil()
                .min(self.size[0] as f32 - 1.) as i32;
            let ymin = s
                .iter()
                .map(|p| p.1)
                .fold(f32::INFINITY, f32::min)
                .floor()
                .max(0.) as usize;
            let ymax = s
                .iter()
                .map(|p| p.1)
                .fold(f32::NEG_INFINITY, f32::max)
                .ceil()
                .min(self.size[1] as f32 - 1.) as i32;
            xmin < self.size[0]
                && ymin < self.size[1]
                && xmax >= xmin as i32
                && ymax >= ymin as i32
                && (ymin..=ymax as usize).any(|y| {
                    self.cleared[y * self.size[0] + xmin..=y * self.size[0] + xmax as usize]
                        .iter()
                        .any(|v| *v)
                })
        };
        if region {
            let centre = (a + b + c) / 3.;
            let hit = [a, b, c, centre].map(|p| self.affected(p));
            if hit.iter().all(|v| *v) || (level >= 7 && hit[3]) {
                return Ok(());
            }
            if level < 7 {
                let (ab, bc, ca) = ((a + b) * 0.5, (b + c) * 0.5, (c + a) * 0.5);
                for t in [[a, ab, ca], [ab, b, bc], [ca, bc, c], [ab, bc, ca]] {
                    self.split(t, rgb, level + 1, out)?
                }
                return Ok(());
            }
        }
        let i = out.vertices.len() as u32;
        out.vertices.extend(tri.map(|v| v.to_array()));
        out.colours.extend([rgb; 3]);
        out.faces.push([i, i + 1, i + 2]);
        Ok(())
    }
}
fn geometry(input: &[u8], _: &[u8]) -> Result<Vec<u8>, String> {
    let input: Input = serde_json::from_slice(input).map_err(|e| e.to_string())?;
    let p = &input.profile;
    let [w, h] = p.size;
    if !(8..=192).contains(&w)
        || !(8..=160).contains(&h)
        || w * h > 12288
        || !(0.0001..=1.).contains(&p.voxel)
        || !(0.0001..=2.).contains(&p.tolerance)
    {
        return Err("Window or physical tolerance exceeds the method bounds".into());
    }
    let cam = Camera::new(p)?;
    let (window, stereo_times) = match input.window {
        Capture::Window(d) if matches!(p.source, Source::DepthWindow { .. }) => (d, None),
        Capture::Window(_) => return Err("Window profile mismatch".into()),
        Capture::Stereo { left, right, at } => {
            if at[0].abs_diff(at[1]) > MAX_SKEW_NS {
                return Err("Stereo timestamps differ by more than 20 ms".into());
            }
            (stereo(p, &left, &right, at[0].max(at[1]))?, Some(at))
        }
    };
    if window.calibration != p.calibration
        || window.epoch != p.epoch
        || window.depth.len() != w * h
        || !window.depth.iter().all(|v| v.is_finite() && *v >= 0.)
    {
        return Err("Window calibration, epoch or sample shape mismatch".into());
    }
    let bytes = STANDARD.decode(&input.base).map_err(|e| e.to_string())?;
    if hash(&bytes) != input.base_hash {
        return Err("Registered base changed".into());
    }
    let model = lince_world::model::import(&bytes, None).map_err(|e| e.to_string())?;
    if model.triangles > 12000 {
        return Err("Registered base exceeds 12000 review triangles".into());
    }
    let rays: Vec<_> = (0..w * h).map(|i| cam.ray(i % w, i / w)).collect();
    let expected: Vec<_> = rays
        .iter()
        .map(|&ray| {
            model
                .collider
                .ray(cam.origin, ray, 10000.)
                .map_or(0., |hit| hit.0)
        })
        .collect();
    let (gain, offset, residual) = align(p, &window, &expected)?;
    let mut field = Band::default();
    let mut changed = vec![false; w * h];
    let mut removed = vec![false; w * h];
    let mut depths = vec![0.; w * h];
    for (i, &raw) in window.depth.iter().enumerate() {
        if raw == 0. {
            continue;
        }
        let z = gain * raw + offset;
        if !(0.001..10000.).contains(&z) {
            continue;
        }
        depths[i] = z;
        if expected[i] == 0. || (expected[i] - z).abs() > p.tolerance {
            changed[i] = true;
            removed[i] = expected[i] > 0. && z > expected[i] + p.tolerance;
            integrate(&mut field, &cam, rays[i], z, p.voxel);
        }
    }
    let mut out = Surface::default();
    let clear = Clearing {
        cam: &cam,
        size: p.size,
        base: &expected,
        cleared: &removed,
        tol: p.tolerance,
    };
    for mesh in &model.meshes {
        let d = &mesh.data;
        let level = &d.levels[0];
        for tri in d.indices[level.indices.0 as usize..(level.indices.0 + level.indices.1) as usize]
            .chunks_exact(3)
        {
            let ids = [tri[0], tri[1], tri[2]].map(|k| (level.first_vertex + k) as usize);
            let coords = ids.map(|k| Vec3::from_array(d.vertices[k].pos));
            let [r, g, b, _] = d.vertices[ids[0]].colour.to_le_bytes();
            clear.split(coords, [r, g, b], 0, &mut out)?;
        }
    }
    let mut surface = vec![None; w * h];
    for i in 0..w * h {
        if !changed[i] {
            continue;
        }
        if let Some(z) = projected_zero(&field, &cam, rays[i], depths[i], p.voxel) {
            let at = out.vertices.len() as u32;
            out.vertices.push((cam.origin + rays[i] * z).to_array());
            out.colours.push([240, 159, 69]);
            surface[i] = Some((at, z))
        }
    }
    for y in 0..h - 1 {
        for x in 0..w - 1 {
            let i = y * w + x;
            for [a, b, c] in [[i, i + w, i + 1], [i + 1, i + w, i + w + 1]] {
                if let (Some((u, z)), Some((v, t)), Some((k, q))) =
                    (surface[a], surface[b], surface[c])
                {
                    if (z - t).abs().max((z - q).abs()).max((t - q).abs())
                        < p.voxel * 5. + z / p.focal * 3.
                    {
                        out.faces.push([u, v, k])
                    }
                }
            }
        }
    }
    let controls: Vec<_> = p
        .withheld
        .iter()
        .map(|&(xy, wanted)| {
            index(xy, p.size).and_then(|i| {
                (depths[i] > 0.).then_some(surface[i].map_or(depths[i], |v| v.1) - wanted)
            })
        })
        .collect();
    let mut brick_ids: Vec<_> = field.keys().map(|k| k.0).collect();
    brick_ids.sort();
    let changed_count = changed.iter().filter(|v| **v).count();
    let mut report = json!({
        "newBricks": field.len(),
        "changedPixels": changed_count,
        "unseenPixels": depths.iter().filter(|v| **v == 0.).count(),
        "registeredStaticResidualMetres": residual,
        "depthScale": gain,
        "depthShiftMetres": offset,
        "withheldErrorsMetres": controls,
        "triangles": out.faces.len(),
    });
    if let Some([left, right]) = stereo_times {
        report["stereoCaptureNs"] = json!([left, right]);
        report["stereoSkewNs"] = json!(left.abs_diff(right));
    }
    let bytes = encode(
        &out,
        json!({
            "method": "registered-depth-change-v1",
            "baseHash": input.base_hash,
            "profileHash": input.profile_hash,
            "revision": p.revision,
            "calibration": p.calibration,
            "epoch": p.epoch,
            "capturedNs": window.time_ns,
            "changedBrickKeys": brick_ids,
            "report": report,
        }),
    )?;
    if bytes.len() > lince_worker::child::MAX_ANSWER {
        return Err(
            "Geometry exceeds the bounded response size; select a smaller base or window".into(),
        );
    }
    Ok(bytes)
}
#[cfg(test)]
mod tests {
    use super::*;
    pub(super) fn fixture(i: usize) -> (Input, std::path::PathBuf) {
        let path = Path::new(env!("CARGO_MANIFEST_DIR"))
            .join(format!("src/depth_fixture/capture-{i}.json"));
        let bytes = pack(&path, &Cancel::new().unwrap()).unwrap();
        (serde_json::from_slice(&bytes).unwrap(), path)
    }
    #[test]
    fn static_and_two_changes() {
        for i in 0..3 {
            let (capture, path) = fixture(i);
            let answer = geometry(&serde_json::to_vec(&capture).unwrap(), &[]).unwrap();
            check_current(&path, &answer).unwrap();
            let v: serde_json::Value = serde_json::from_slice(&answer).unwrap();
            let r = &v["extras"]["report"];
            assert_eq!(r["newBricks"].as_u64().unwrap() == 0, i == 0);
            assert!(r["withheldErrorsMetres"][0].as_f64().unwrap().abs() < 0.05);
        }
    }
    #[test]
    fn rejects_wrong_epoch_and_pose() {
        let (mut v, _) = fixture(1);
        v.profile.epoch += 1;
        assert!(geometry(&serde_json::to_vec(&v).unwrap(), &[]).is_err());
        v.profile.epoch -= 1;
        v.profile.origin[1] = 1.;
        assert!(geometry(&serde_json::to_vec(&v).unwrap(), &[]).is_err());
    }
}

#[cfg(test)]
mod stereo_tests;
