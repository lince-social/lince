use crate::{render::Scene, weights::*};
use std::f32::consts::TAU;
fn select(a: f32, b: f32, condition: bool) -> f32 {
    if condition { b } else { a }
}
fn plane(v: f32, scale: f32) -> f32 {
    let x = v * scale;
    let a = x.floor();
    (a + 0.5 + 0.5 * ((x - a - 0.5) * 9.).tanh()) / scale
}
fn transmission(w: f32) -> f32 {
    1. / (1. + 7. * (-w).max(0.))
}
fn drive(w: f32) -> f32 {
    w.max(0.)
}
fn square(x: f32) -> f32 {
    x * x
}
fn noise_at(knots: &[f32], x: f32, y: f32) -> f32 {
    let (a, b) = (x.floor(), y.floor());
    let n = (a as i32 + (b as i32) * 257) as usize & 65535;
    let ease = |p: f32| p * p * (3. - 2. * p);
    let (p, q) = (ease(x - a), ease(y - b));
    let line = |k: usize| knots[k & 65535] * (1. - p) + knots[(k + 1) & 65535] * p;
    line(n) * (1. - q) + line(n + 257) * q
}
pub(super) fn sample(
    scene: &Scene,
    u: f32,
    v: f32,
    mut probe: Option<&mut crate::Probe>,
) -> [u8; 4] {
    let [
        mirror,
        shear,
        calm,
        ca,
        sa,
        offset,
        tilt,
        curl,
        phase,
        frequency,
        ridges,
        focal,
        ct,
        st,
        light_angle,
        lc,
        ls,
        cell_scale,
        facet_scale,
        brush_cos,
        brush_sin,
        brush_width,
        brush_length,
    ] = scene.coeffs;
    let knots = &scene.knots;
    let noise = |a, b| noise_at(knots, a, b);
    let cloud = |x: f32, y: f32| {
        noise(x, y) * 0.54
            + noise(1.6 * x + 1.3 * y, 1.6 * y - 1.3 * x) * 0.27
            + noise(-0.9 * x + 4.2 * y, -0.9 * y - 4.2 * x) * 0.13
            + noise(8.7 * x, 8.7 * y) * 0.06
    };
    let (sqrt, abs, atan2, cos, sin, tanh, exp, floor, min, max, pow) = (
        f32::sqrt,
        f32::abs,
        f32::atan2,
        f32::cos,
        f32::sin,
        f32::tanh,
        f32::exp,
        f32::floor,
        f32::min,
        f32::max,
        f32::powf,
    );
    let dye_count = scene.dyes.len();
    let mut weights = [0.; COUNT];
    let mut pigment = [0.; 8];
    let z = sqrt((1.0 - u * u) * (1.0 - v * v));
    let depth = 1.11 - 0.2 * z;
    let mut axis = (u * ct + v * st) * depth;
    let mut transverse = (v * ct - u * st) * depth;
    let mirror_fold = scene.waves[KALEIDOSCOPE].strength;
    if mirror_fold != 0.0 {
        let distance_to_center = sqrt(axis * axis + transverse * transverse);
        let sides = select(3.0, 6.0, mirror_fold > 0.0);
        let sector = TAU / sides;
        let angle = atan2(transverse, axis + 0.000001) / sector;
        let segment = abs(angle - floor(angle + 0.5)) * sector;
        let amount = tanh(2.0 * abs(mirror_fold));
        axis += amount * (distance_to_center * cos(segment) - axis);
        transverse += amount * (distance_to_center * sin(segment) - transverse);
    }
    let repeat = scene.waves[REPEAT].strength;
    if repeat != 0.0 {
        axis += tanh(2.0 * abs(repeat)) * (0.72 * sin(5.5 * axis) - axis);
        transverse += tanh(2.0 * max(0.0, repeat)) * (0.72 * sin(5.5 * transverse) - transverse);
    }
    let mosaic = scene.waves[MOSAIC].strength;
    if mosaic != 0.0 {
        let tiles = select(25.0, 9.0, mosaic > 0.0);
        let snap_x = axis * tiles - floor(axis * tiles) - 0.5;
        let snap_y = transverse * tiles - floor(transverse * tiles) - 0.5;
        let amount = tanh(2.6 * abs(mosaic)) / tiles;
        axis += amount * (0.5 * tanh(24.0 * snap_x) - snap_x);
        transverse += amount * (0.5 * tanh(24.0 * snap_y) - snap_y);
    }
    let gx = axis
        + mirror * (sqrt(axis * axis + 0.00064) - 0.32 - axis)
        + 0.37 * shear * sin(3.6 * transverse + phase);
    let gy = transverse + 0.34 * shear * axis;
    let wind = calm * cloud(1.78 * gx + 21.0, 1.78 * gy);
    let tide = calm * cloud(1.78 * gx, 1.78 * gy + 52.0);
    let mut sum = 0.0;
    let mut bias_x = 0.0;
    let mut bias_y = 0.0;
    for j in 0..dye_count {
        let dye = scene.dyes[j];
        let reach = dye.dx * gx + dye.dy * gy;
        let hue = sin(dye.frequency * (dye.dy * gx - dye.dx * gy) + dye.phase + 0.68 * wind);
        let mass = dye.draw * exp(1.65 * reach + 1.42 * hue + 0.52 * dye.polar * tide);
        pigment[j] = mass;
        sum += mass;
        bias_x += mass * (dye.r - dye.b + 0.35 * dye.dx);
        bias_y += mass * (dye.g - 0.5 * (dye.r + dye.b) + 0.35 * dye.dy);
    }
    bias_x /= sum;
    bias_y /= sum;
    let x = gx + 0.061 * wind + 0.12 * bias_x;
    let y = gy + 0.061 * tide + 0.12 * bias_y;
    let mut h = 0.0;
    let mut slope_x = 0.0;
    let mut slope_y = 0.0;
    let mut pressure = 0.0;
    for &j in &scene.indices {
        let w = scene.waves[j];

        let phase_x = w.kx * x + w.ky * y + w.phase;
        let envelope = w.sx * x + w.sy * y + w.bias + 0.51 * wind - 0.37 * tide;
        let oscillation = sin(phase_x);
        weights[j] = w.strength * (0.61 + 0.39 * sin(envelope + 0.39 * oscillation));
        let amount = max(0.0, weights[j]);
        let carrier = amount * w.falloff;
        let gradient = carrier * cos(phase_x);
        pressure += amount;
        h += carrier * oscillation;
        slope_x += w.kx * gradient;
        slope_y += w.ky * gradient;
    }
    let gain = 1.0 / (1.0 + 0.088 * pressure);
    for &j in &scene.indices {
        weights[j] *= gain;
    }
    let mobility = (1.0 + 1.9 * (1.0 - transmission(weights[VISCOSITY])))
        / (1.0 + 4.8 * drive(weights[VISCOSITY]));
    let brush_force = abs(weights[BRUSHWIDTH])
        + abs(weights[LENGTH])
        + abs(weights[SLANT])
        + abs(weights[SPLAY])
        + abs(weights[TAPER])
        + abs(weights[BRISTLES])
        + abs(weights[DRYNESS])
        + abs(weights[IMPASTO]);
    let paint = tanh(
        3.2 * drive(weights[PAINTINESS]) + 1.9 * brush_force * transmission(weights[PAINTINESS]),
    );
    let texture = (0.23 + 0.77 * transmission(weights[PAINTINESS])) * (1.0 - 0.5 * paint);
    let fine = transmission(weights[DETAIL]) * (0.5 + 0.5 * transmission(weights[DUST])) * texture;
    let roundness = transmission(weights[CELLS]) * transmission(weights[LOOPS]);
    let alignment = transmission(weights[CURVATURE]);
    let distortion = transmission(weights[REFRACTION]);
    let swirl = transmission(weights[TWIST]);
    let sheen = transmission(weights[GLOSS]);
    let streak = transmission(weights[INTENSITY]);
    let angle_filter = transmission(weights[POLARIZATION]);
    let color_shift = transmission(weights[DISPERSION]);
    let thermal = tanh(1.8 * weights[HEAT]);
    let marbling = tanh(2.25 * drive(weights[MARBLING]));
    let blend = 0.3 + 0.7 * transmission(weights[MARBLING]);
    let mut mixing = blend * (1.0 + 2.8 * (1.0 - transmission(weights[DIFFUSION])))
        / (1.0 + 4.7 * drive(weights[DIFFUSION]));
    let saturation = drive(weights[SATURATION]);
    let iridescence = drive(weights[DISPERSION]) * 3.9;
    let flare = drive(weights[INTENSITY]) * 5.4;
    let radius = 0.2 * transmission(weights[RADIUS])
        + max(0.0, scene.waves[RADIUS].strength) * 0.82
        + drive(weights[RADIUS]) * 0.67;
    let loops = drive(weights[LOOPS]) * 1.85 * transmission(weights[CELLS]);
    let sparks = drive(weights[DUST]) * 2.5 * transmission(weights[INTENSITY]) * texture;
    let twist = drive(weights[TWIST]) * curl * 9.0;
    let ribbons = drive(weights[RIBBONS]) * 1.65 * transmission(weights[FLUTING]);
    let eddy = drive(weights[TURBULENCE]) * 2.4 * mobility * swirl;
    let detail = drive(weights[DETAIL]) * 2.1 * transmission(weights[DUST]) * texture;
    let bend = drive(weights[CURVATURE]) * 2.5;
    let ripples = drive(weights[RIPPLES]) * 1.65 * roundness;
    let fluting = drive(weights[FLUTING]) * 1.9 * transmission(weights[FACETS]);
    let refraction = drive(weights[REFRACTION]) * 1.6;
    let gloss = drive(weights[GLOSS]) * 2.4 * streak;
    h *= gain * alignment;
    let smoothing = gain * alignment * (0.24 + 0.76 * transmission(weights[FACETS]));
    slope_x = tanh(smoothing * slope_x);
    slope_y = tanh(smoothing * slope_y);
    let sweep = sin(frequency * gy + phase + 0.5 * h);
    let path = gx + focal + bend * (0.46 * sweep + 0.33 * gy * gy) + 0.22 * h;
    let fold = path / sqrt(0.024 + path * path) - 0.38 * gx;
    let pulse = sin(7.0 * sqrt(path * path + gy * gy * 0.72) + phase + h);
    let cell_x = cell_scale * (gx + 0.12 * wind + 0.08 * h) + phase;
    let cell_y = cell_scale * (gy + 0.12 * tide - 0.06 * h) * 0.866;
    let cells = 1.7 * drive(weights[CELLS]);
    let cos_cell_x = cos(0.5 * cell_x);
    let sin_cell_x = sin(0.5 * cell_x);
    let cos_cell_y = cos(cell_y);
    let pocket = (cells * (2.0 * cos_cell_x * (cos_cell_x + cos_cell_y) - 1.0)) / 3.0;
    let slope_a = 0.39 * slope_x
        + 0.21 * gx
        + 0.64 * bend * fold
        + ripples * (0.84 * pulse + 0.46 * cos(gy * 5.0 + phase + gx * 2.0))
        + fluting * sin(path * ridges)
        - cells * 0.68 * sin_cell_x * (2.0 * cos_cell_x + cos_cell_y);
    let slope_b = 0.45 * slope_y
        + 0.17 * gy
        + 0.52 * bend * sin(gy * 2.8 + gx + phase)
        + ripples * cos(6.0 * path + phase - gy)
        - cells * 1.18 * cos_cell_x * sin(cell_y);
    let crystal = 1.0 - exp(-6.0 * square(drive(weights[FACETS])));
    let face_x = gx + 0.29 * gy + 0.074 * h;
    let face_y = gy - 0.45 * gx + 0.057 * wind;
    let cut_x = plane(face_x, facet_scale) - face_x;
    let cut_y = plane(face_y, facet_scale) - face_y;
    let diagonal = plane(face_x + face_y, facet_scale) - face_x - face_y;
    let nx = slope_a + crystal * (1.8 * cut_x + diagonal - 0.44 * slope_a);
    let ny = slope_b + crystal * (1.8 * cut_y + diagonal - 0.44 * slope_b);
    let transport = refraction * (0.4 + 0.6 * z) * (0.52 + 0.48 * mobility);
    let rx = gx + transport * nx + distortion * (0.22 * h + 0.26 * bend * sweep + 0.1 * bias_x);
    let ry = gy + transport * ny + distortion * (-0.1 * h + 0.17 * ripples * pulse + 0.1 * bias_y);
    let theta = twist * (1.09 - sqrt(rx * rx + ry * ry));
    let cs = cos(theta);
    let sn = sin(theta);
    let mut px = rx * cs - ry * sn + ribbons * 0.38 * sin(ry * 2.5 + phase);
    let mut py =
        ((rx * sn + ry * cs) * (1.0 - 0.28 * ribbons)) / (1.0 + drive(weights[VISCOSITY]) * 1.1);
    let scale = (0.94 + 2.8 * detail) * (0.39 + 0.61 * fine) * sqrt(mobility);
    let turbulence = cloud(px * scale + 12.0, py * scale + 1.8 * h);
    let curl_y = cloud(px * scale + 2.8 * turbulence * eddy, py * scale + 28.0);
    px += 0.15 * eddy * turbulence;
    py += 0.15 * eddy * curl_y;
    if weights[BRAID] != 0.0
        || weights[WHORLS] != 0.0
        || weights[PINCH] != 0.0
        || weights[PLEATS] != 0.0
        || weights[FINGERS] != 0.0
        || weights[DRIPS] != 0.0
    {
        let braid = 0.24 * tanh(3.0 * weights[BRAID]);
        let orbit =
            1.7 * tanh(3.0 * weights[WHORLS]) * sin(4.0 * px + phase) * sin(4.0 * py - phase);
        let pinch = 0.8 * tanh(3.0 * weights[PINCH]) * exp(-4.0 * py * py);
        let pleats = 0.19 * tanh(3.0 * weights[PLEATS]);
        let fingers = 0.32 * tanh(3.0 * weights[FINGERS]);
        let drip = 0.72 * tanh(3.0 * weights[DRIPS]);
        let run_x = px * (1.0 + pinch)
            + braid * sin(7.0 * py + h) * cos(4.0 * px)
            + pleats * tanh(3.0 * sin(13.0 * px + 1.8 * py + phase))
            + fingers * noise(2.0 * px, 14.0 * py + h);
        let rivulet = noise(11.0 * gx, 1.1 * gy + phase);
        let run_y =
            py + braid * cos(7.0 * px - h) * sin(4.0 * py) - drip * exp(-12.0 * rivulet * rivulet);
        px = run_x * cos(orbit) - run_y * sin(orbit);
        py = run_x * sin(orbit) + run_y * cos(orbit);
    }
    let mut drag = 0.0;
    let mut relief = 0.0;
    let mut vein_x = 0.0;
    let mut vein_y = 0.0;
    if paint > 0.0 {
        let along = gx * brush_cos + gy * brush_sin;
        let across = gy * brush_cos - gx * brush_sin;
        let splay = tanh(3.0 * weights[SPLAY]);
        let tapering = tanh(3.0 * weights[TAPER]);
        let teeth = tanh(3.0 * weights[BRISTLES]);
        let dryness = tanh(3.0 * weights[DRYNESS]);
        let impasto = tanh(3.0 * weights[IMPASTO]);
        let turn = along + 0.12 * sin(3.8 * across + phase + 0.65 * h) + 0.07 * h;
        let track = across
            + 0.13 * sin(3.9 * turn + phase + 0.94 * h)
            + 0.09 * noise(3.1 * turn + phase, 2.8 * across)
            + 0.075 * h;
        let brush_scale = 0.68 + 0.016 * ridges;
        let bx = 4.9 * brush_scale * brush_length * turn;
        let by = 9.8 * brush_scale * brush_width * track;
        let mut deposit = 0.0;
        for j in [-1.0, 0.0, 1.0] {
            for i in [-1.0, 0.0, 1.0] {
                let col = floor(bx) + i;
                let row = floor(by) + j;
                let index = ((col * 7.0 + row * 257.0) as i32 as usize) & 65535;
                let slant = knots[index];
                let color_load = knots[(index + 1) & 65535];
                let cx = bx - col - 0.5;
                let cy = by - row - 0.5;
                let taper = 1.5 - max(abs(cx), abs(cy));
                let dx = cx - 0.29 * knots[(index + 2) & 65535];
                let dy = cy - 0.29 * knots[(index + 3) & 65535];
                let run = dx + 0.31 * slant * dy;
                let span = (dy - 1.38 * slant * dx + 0.5 * color_load * dx * dx)
                    * (1.0 - 0.72 * splay * tanh(2.0 * run));
                let tuft = noise(1.22 * run + col, 3.0 * span + 11.0 * row);
                let hairline = (12.0 + 8.7 * teeth) * span + 0.64 * tuft + 17.0 * row;
                let bristle = noise(col + 1.87 * run, hairline);
                let edge = noise(col + 1.87 * run, hairline - 0.51) - bristle;
                let footprint = 0.85 * run * run
                    + 1.28 * span * span * (1.0 + 0.92 * tapering * tanh(6.0 * run * run));
                let weight = taper * taper * exp(-17.0 * footprint + 2.3 * tuft + 1.6 * bristle);
                deposit += weight;
                drag += weight * (1.26 * color_load + 0.32 * tuft + 0.11 * bristle);
                relief += weight * (0.87 * color_load + 0.75 * tuft + 1.05 * edge + 1.06 * span);
                if marbling > 0.0 {
                    vein_x += weight * (bristle + 0.27 * tuft);
                    vein_y += weight * (tuft + 0.39 * edge);
                }
            }
        }
        let strength = paint / max(deposit, 1e-25);
        drag *= strength;
        relief *= strength;
        let skip = dryness
            * (0.5 + 0.5 * tanh(6.0 * (noise(92.0 * gx, 92.0 * gy) + 0.38 * relief - 0.22)));
        drag *= 1.0 - 0.87 * skip;
        relief = (1.0 + 0.88 * impasto) * relief + impasto * tanh(4.0 * drag) - 1.65 * skip;
        px += (0.12 + 0.08 * impasto) * brush_cos * drag;
        py += (0.12 + 0.08 * impasto) * brush_sin * drag;
        vein_x *= strength;
        vein_y *= strength;
    }
    let elongation = exp(0.71 * tanh(2.2 * weights[OVAL]));
    let dx = (px * ca + py * sa + offset + 0.76 * tanh(2.3 * weights[OFFSET])) / elongation;
    let dy = (py * ca - px * sa) * tilt * elongation;
    let twins = tanh(3.0 * weights[TWINS]);
    let core_x = abs(dx) - 0.63 * max(0.0, twins);
    let core_y = abs(dy) - 0.63 * max(0.0, -twins);
    let dist = sqrt(dx * dx + dy * dy + 0.00001);
    let radial = (dx * lc + dy * ls) / dist;
    let tangent = (dy * lc - dx * ls) / dist;
    let petals = sin(6.0 * radial + phase) * cos(5.0 * tangent);
    let corner = tanh(3.0 * weights[SQUARE]);
    let double_core = sqrt(core_x * core_x + core_y * core_y + 0.00001) - dist;
    let outline = double_core
        + max(0.0, corner) * (max(abs(dx), abs(dy)) - dist)
        + max(0.0, -corner) * (abs(dx) + abs(dy) - dist);
    let mut corona = 0.0;
    if weights[SPIRAL] != 0.0 || weights[SPIKES] != 0.0 {
        let arc = atan2(dy, dx + 0.000001);
        let arm = tanh(3.0 * weights[SPIRAL]);
        let point = 1.0 - cos(12.0 * arc + phase);
        corona = 0.32 * abs(arm) * sin(3.0 * arc + 13.0 * arm * dist)
            - 0.36 * tanh(3.0 * weights[SPIKES]) * exp(-4.7 * point);
    }
    let height = dist - radius + outline + corona + 0.37 * tanh(3.0 * weights[SCALLOPS]) * petals;
    let facing = 0.66 * nx + 0.59 * ny + 0.29 * gy - 0.14 * gx;
    let radial_pull = 0.11
        + (0.34 + flare + drive(weights[RADIUS]) + loops + 0.24 * abs(twist))
            * transmission(weights[RADIUS])
            * roundness
            * (0.4 + 0.6 * transmission(weights[SYMMETRY]));
    let fold_pull =
        square(0.78 * bend + 0.85 * refraction + 0.88 * gloss + ripples + fluting + ribbons)
            * transmission(weights[RIBBONS])
            * (0.37 + 0.63 * alignment);
    let pressure_line = 0.31 * path + 0.52 * facing + 0.21 * ribbons * py + 0.11 * pulse * ripples;
    let coarse = (radial_pull * height + fold_pull * pressure_line) / (radial_pull + fold_pull)
        + 0.079 * drag
        + 0.16 * h
        - 0.37 * pocket
        + crystal * (0.84 * cut_x + 0.46 * cut_y - 0.62 * diagonal)
        + 0.082 * distortion * (bias_x * nx + bias_y * ny);
    let filament = sin(8.0 * coarse + 4.0 * py + phase + 2.8 * h);
    let vortex = sin(7.0 * tangent + 5.0 * coarse + phase + 1.3 * tide);
    let thin = fine
        * transmission(weights[TURBULENCE])
        * (0.4 + 0.6 * swirl)
        * cloud(
            4.0 * px + 3.0 * curl_y + 17.0,
            4.0 * py + 3.0 * turbulence + phase,
        );
    let mut thickness =
        coarse + 0.079 * eddy * thin + 0.123 * loops * vortex + 0.137 * ribbons * filament;
    let frost = tanh(3.0 * weights[FROST]);
    if weights[CROSSING] != 0.0 {
        let lattice = cos(10.0 * gx + phase + h) * cos(13.0 * gy + tide);
        thickness += 0.27 * tanh(3.0 * weights[CROSSING]) * lattice;
    }
    if weights[BUBBLES] != 0.0 || weights[HAMMER] != 0.0 {
        let beads_x = gx * 6.0 + 0.44 * tide + phase;
        let beads_y = gy * 6.0 + 0.47 * wind;
        let ax = beads_x - floor(beads_x) - 0.5;
        let ay = beads_y - floor(beads_y) - 0.5;
        let shell = ax * ax + ay * ay - 0.092 - 0.05 * noise(floor(beads_x), floor(beads_y));
        let bubble = tanh(3.0 * weights[BUBBLES]);
        let dent = noise(8.0 * gx + 0.51 * wind, 8.0 * gy + 0.67 * tide);
        let hammer = tanh(3.0 * weights[HAMMER]);
        thickness += 0.12 * bubble * (1.0 - tanh(49.0 * shell)) - 0.14 * hammer * dent;
        relief +=
            1.6 * bubble * exp(-1400.0 * shell * shell) * (ax - ay + 0.64) + 1.28 * hammer * dent;
    }
    if weights[SCRAPE] != 0.0 {
        let knife = tanh(3.0 * weights[SCRAPE]);
        let blade = 0.22 * gx - 0.13 * gy + 0.07 * noise(3.0 * gx, 16.0 * gy);
        let shaved = max(0.0, (thickness - blade) * knife);
        thickness -= knife * shaved;
        relief -= 1.7 * shaved;
    }
    if weights[STRATA] != 0.0 {
        let level = thickness * 8.0;
        let stepped = floor(level) + 0.5 + 0.5 * tanh(15.0 * (level - floor(level) - 0.5));
        thickness += tanh(3.0 * drive(weights[STRATA])) * (stepped - level) / 8.0;
        thickness *= 0.37 + 0.63 * transmission(weights[STRATA]);
        relief += 0.84 * tanh(3.0 * weights[STRATA]) * cos(TAU * level);
    }
    if weights[FIBERS] != 0.0 || frost != 0.0 {
        let fiber = tanh(3.0 * weights[FIBERS]) * noise(12.0 * gx + phase, 106.0 * gy + 6.0 * tide);
        let haze = noise(83.0 * gx + h, 83.0 * gy + thin);
        thickness += 0.028 * fiber + 0.054 * max(0.0, frost) * haze;
        relief += 1.48 * fiber + 0.6 * frost * haze;
    }
    let path_light =
        iridescence * (4.1 * facing + 2.4 * f32::asinh(15.0 * thickness) + 0.74 * thin + 0.68 * h);
    let polar_axis = sin(3.2 * (nx * lc + ny * ls) + 1.5 * h + light_angle);
    let polar_filter = drive(weights[POLARIZATION]) * polar_axis;
    let settling = 6.4 * tanh(3.0 * weights[POOLING]) * tanh(4.0 * thickness + 0.5 * relief);
    let mut flecks = 0.0;
    let mut capillary = 0.0;
    if weights[GRANULES] != 0.0 {
        let grains = tanh(3.0 * drive(weights[GRANULES]));
        flecks = 4.5 * grains * noise(129.0 * gx, 130.0 * gy);
        capillary = 4.5 * grains * noise(167.0 * gy, 174.0 * gx);
        mixing *= 0.36 + 0.64 * transmission(weights[GRANULES]);
    }
    if marbling > 0.0 {
        let flow = gx * ca + gy * sa + 0.12 * bias_x + 0.08 * wind;
        let fold_line =
            gy * ca - gx * sa + 0.25 * h + 0.14 * sweep + 0.13 * bias_y + 0.17 * thickness;
        let spread = noise(3.6 * flow + phase, 4.6 * fold_line) + 0.27 * drag + 0.19 * tide;
        let separation = 0.5 + 0.5 * tanh(3.5 * spread);
        let contrast = marbling * (1.18 + 4.1 * separation);
        let strand = noise(7.0 * flow, 42.0 * fold_line);
        let thread = noise(13.0 * flow + 71.0, 77.0 * fold_line + 0.54 * strand);
        let fleck_x = noise(151.0 * gx + 1.6 * thin, 206.0 * gy + 2.3 * thickness);
        let fleck_y = noise(187.0 * gy + 1.7 * vein_y, 159.0 * gx + 2.0 * strand);
        vein_x = contrast * (vein_x + (1.0 - paint) * strand + 0.36 * fleck_x);
        vein_y = contrast * (vein_y + (1.0 - paint) * thread + 0.42 * fleck_y);
        mixing *= 1.0 - 0.65 * marbling * (1.0 - separation);
    }
    let mut r = 0.0;
    let mut g = 0.0;
    let mut b = 0.0;
    let mut total = 0.0;
    let mut pressure_x = 0.0;
    let mut pressure_y = 0.0;
    let mut polar = 0.0;
    for j in 0..dye_count {
        let dye = scene.dyes[j];
        let affinity = px * dye.dx + py * dye.dy + 0.68 * drag * (ca * dye.dx + sa * dye.dy);
        let preference = weights[PIGMENT1 + j];
        let pigment_lift = 5.4 * tanh(2.1 * preference)
            + settling * (0.52 - (0.26 * dye.r + 0.62 * dye.g + 0.12 * dye.b))
            + dye.dx * flecks
            + dye.dy * capillary;
        let phase_dye = dye.phase + 1.8 * affinity + 2.4 * h + 2.1 * thickness + 0.64 * thin;
        let resonance = sin(phase_dye
            + path_light * (1.0 + 0.29 * dye.polar)
            + (j as f32) * TAU / (dye_count as f32));
        let balance = 1.45 * affinity
            + (1.01 * color_shift + iridescence) * resonance
            + 2.6 * polar_filter * dye.polar
            + 1.7 * thermal * (dye.r - dye.b)
            + (vein_x * dye.dx + vein_y * dye.dy);
        let mass = pow(pigment[j], 0.6 * mixing)
            * exp(mixing * 12.0 * tanh((balance + pigment_lift) / 12.0));
        if probe.is_some() {
            pigment[j] = mass;
        }
        total += mass;
        r += dye.r * mass;
        g += dye.g * mass;
        b += dye.b * mass;
        pressure_x += dye.dx * mass;
        pressure_y += dye.dy * mass;
        polar += dye.polar * mass;
    }
    if let Some(out) = probe.take() {
        out.local = weights;
        out.shares = pigment.map(|v| v / total);
    }
    r /= total;
    g /= total;
    b /= total;
    pressure_x /= total;
    pressure_y /= total;
    polar /= total;
    let concentration = sqrt(pressure_x * pressure_x + pressure_y * pressure_y);
    let bend_tint = color_shift
        * distortion
        * (0.061 * (pressure_x * nx + pressure_y * ny)
            + 0.043 * iridescence * (polar + 0.5 * concentration));
    let micro = fine
        * cloud(
            8.0 * px + 7.0 * thickness + pressure_y,
            8.0 * py + 6.0 * thin + pressure_x,
        );
    let focus = thickness
        + bend_tint
        + 0.017 * detail * micro
        + 0.04 * loops * sin(25.0 * thickness + 5.0 * tangent + 0.9 * micro);
    let twist_light = sin(23.0 * focus + 3.8 * thin + path_light);
    let grain = noise(
        47.0 * px + 12.0 * thin + 13.0 * focus,
        47.0 * py + 8.0 * turbulence + 2.0 * path_light,
    );
    let glint = exp(-50.0 * (grain * grain + micro * micro)) * sparks;
    let strain = fold_pull / (fold_pull + radial_pull);
    let optical = focus + 0.005 * detail * grain + 0.007 * glint + 0.036 * ribbons * twist_light;
    let folds = transmission(weights[FLUTING])
        * transmission(weights[RIBBONS])
        * sin((8.7 + 23.0 * fluting + 5.0 * ripples) * optical
            + 1.7 * h
            + 0.51 * path_light
            + 0.32 * polar);
    let film = optical
        * (1.0
            + strain
                * folds
                * (0.82 + 0.39 * gloss)
                * (0.54 + 0.46 * transmission(weights[FACETS])))
        + 0.043 * loops * folds;
    let coherence =
        sheen * (1.0 - exp(-1.48 * flare - 0.91 * gloss - 0.37 * iridescence - 0.26 * strain));
    let bloom = (1.0 + 3.9 * drive(weights[BLOOM])) * (0.33 + 0.67 * transmission(weights[BLOOM]));
    let line_width =
        (0.021 * bloom * (1.24 + 0.49 * thin + 0.26 * radial + 0.27 * polar + 0.28 * gloss))
            / (0.48 + 0.66 * coherence + 0.37 * flare);
    let gap =
        f32::asinh(film / (line_width * exp(1.65 * tanh(3.0 * weights[SOFTNESS]) + 0.69 * frost)));
    let glancing = angle_filter * (radial + 0.72 * wind + 0.59 * facing - 0.37 * polar);
    let fringes = transmission(weights[RIPPLES]) * sin(gap * 5.1 + path_light + 5.0 * thin);
    let concentration_light = 1.0 / sqrt(1.0 + 1.2 * gap * gap);
    let mut light = 0.0;
    if weights[PRISM] != 0.0
        || weights[CAUSTICS] != 0.0
        || weights[DIFFRACTION] != 0.0
        || weights[PEARL] != 0.0
    {
        let caustic = sin(13.0 * optical + 4.0 * thin) + 0.7 * cos(9.0 * py + h + 4.0 * wind);
        let pearl = tanh(3.0 * weights[PEARL]) * (0.65 - 0.35 * cos(5.0 * facing + h));
        let fringe = 55.0 * film + 2.5 * path_light + 1.6 * thin;
        let spectrum = 1.38 * tanh(3.0 * weights[DIFFRACTION]);
        let spectral = 1.67 * tanh(3.0 * weights[PRISM]) * tanh(3.0 * glancing + 1.4 * gap)
            + 0.52 * pearl * sin(6.0 * facing);
        r *= exp(spectral + spectrum * sin(fringe));
        g *= exp(spectrum * sin(fringe + 2.0944));
        b *= exp(-spectral + spectrum * sin(fringe - 2.0944));
        light +=
            2.44 * tanh(3.0 * weights[CAUSTICS]) * exp(-23.0 * caustic * caustic) + 0.7 * pearl;
    }
    if weights[ECHOES] != 0.0
        || weights[RAYS] != 0.0
        || weights[STARBURST] != 0.0
        || weights[FLAKES] != 0.0
    {
        let beam = min(abs(dx * lc + dy * ls), abs(dy * lc - dx * ls));
        let shard = noise(floor(39.0 * gx + 2.0 * wind), floor(39.0 * gy + 2.0 * tide));
        let flash = exp(-32.0 * (shard - 0.48) * (shard - 0.48)) * (0.74 + 0.54 * grain);
        light += 1.16 * tanh(3.0 * weights[ECHOES]) * cos(33.0 * height + 2.4 * h)
            / (1.0 + 3.0 * abs(height))
            + 1.8 * tanh(3.0 * weights[RAYS]) * noise(11.0 * tangent, 11.0 * radial)
            + 2.75 * tanh(3.0 * weights[STARBURST]) * exp(-20.0 * beam)
                / (1.0 + 0.64 * (dx * dx + dy * dy))
            + 2.46 * tanh(3.0 * weights[FLAKES]) * flash;
    }
    let terminator = 0.5 - 0.5 * tanh(3.1 * (gx * lc + gy * ls + 0.15 * z + 0.13 * facing));
    let absorption = 2.9 * terminator * weights[SHADOW]
        + 1.4 * drive(weights[POLARIZATION]) * (1.0 - polar_axis * polar_axis);
    let energy = relief
        + 0.42 * glancing
        + 0.44 * h
        + gloss * (0.43 + 0.78 * cos(3.2 * facing + film * 5.0))
        + 1.8 * glint
        + detail * (0.92 * fringes + 0.22 * grain)
        + 0.78 * twist_light * ribbons
        + 0.36 * thin
        + 0.37 * z
        + 1.74 * sheen * exp(-10.0 * z);
    let falloff = (0.47 + 0.21 * coherence) / sqrt(0.63 + 0.37 * bloom);
    let rim_light = 2.22 * tanh(3.0 * weights[RIM]) * exp(-3.0 * z);
    let backlight = 1.3 * tanh(3.0 * weights[BACKLIGHT]) * z * z / (1.0 + 2.0 * abs(focus));
    let vignette = 1.52 * tanh(3.0 * weights[VIGNETTE]) * (1.0 - z * z);
    let exposure = 1.48 * tanh(2.7 * weights[EXPOSURE]);
    let fill_light = 1.6 * tanh(3.0 * weights[FILL]) * (1.0 - concentration_light);
    let contrast = 1.0 + 0.78 * tanh(3.0 * weights[CONTRAST]);
    let tone = -falloff * abs(gap) - absorption
        + 1.8 * tanh(energy * 0.55)
        + (0.07 + 0.72 * coherence - 2.9 * (1.0 - streak))
            * concentration_light
            * concentration_light;
    let lighting = exposure + rim_light + backlight + fill_light + light - vignette;
    let radiance = (0.57 + 0.69 * coherence + 0.54 * flare + 0.27 * (1.0 - streak))
        * exp(contrast * tone + 0.65 * (contrast - 1.0) + 3.0 * tanh(lighting / 3.0));
    let richness = square(transmission(weights[SATURATION]))
        * (1.0
            - exp(-(0.66 + saturation * 7.0) * (1.0 + 0.64 * concentration + 0.43 * iridescence)));
    let white = 0.021
        + 0.81
            * sheen
            * streak
            * concentration_light
            * (0.04 + flare)
            * exp(-3.85 * iridescence * concentration - 0.78 * polar);
    let warmth = thermal * (0.54 + 0.79 * concentration_light);
    let tint = tanh(3.0 * weights[TINT]);
    let split_tone = tanh(3.0 * weights[SPLIT]) * tanh(1.45 * (tone + 0.69));
    r *= exp(warmth - 0.68 * tint + split_tone);
    g *= exp(0.88 * tint);
    b *= exp(-warmth - 0.68 * tint - split_tone);
    if weights[HUE] != 0.0 {
        let hue_angle = 2.86 * tanh(2.55 * weights[HUE]);
        let spin = sin(hue_angle) * 0.577350269;
        let cosine = cos(hue_angle);
        let gray = (r + g + b) * (1.0 - cosine) / 3.0;
        let red = max(0.0, gray + cosine * r + spin * (b - g));
        let green = max(0.0, gray + cosine * g + spin * (r - b));
        b = max(0.0, gray + cosine * b + spin * (g - r));
        r = red;
        g = green;
    }
    if weights[VIBRANCE] != 0.0 {
        let vivid = tanh(3.0 * weights[VIBRANCE]);
        let gray = 0.26 * r + 0.62 * g + 0.12 * b;
        let chroma = max(r, max(g, b)) - min(r, min(g, b));
        let lift =
            max(0.0, vivid) * 2.7 / (1.0 + 4.0 * chroma) + min(0.0, vivid) * tanh(3.0 * chroma);
        r = max(0.0, r + (r - gray) * lift);
        g = max(0.0, g + (g - gray) * lift);
        b = max(0.0, b + (b - gray) * lift);
    }
    if dye_count >= 2 && weights[DUOTONE] != 0.0 {
        let pair = tanh(3.0 * weights[DUOTONE]);
        let shade = 0.5 + 0.5 * tanh(1.4 * (tone + 0.68));
        let pair_start = if pair > 0.0 { 0 } else { dye_count - 2 };
        let low = scene.dyes[pair_start];
        let high = scene.dyes[pair_start + 1];
        r += abs(pair) * (low.r + (high.r - low.r) * shade - r);
        g += abs(pair) * (low.g + (high.g - low.g) * shade - g);
        b += abs(pair) * (low.b + (high.b - low.b) * shade - b);
    }
    let milk = 0.26 * max(0.0, frost) + 0.32 * max(0.0, tanh(3.0 * weights[PEARL]));
    let ink = 1.46 * tanh(3.0 * weights[INK]) * (1.0 - 0.77 * concentration);
    let binder = exp(-ink);
    r = r * binder + milk;
    g = g * binder + milk;
    b = b * binder + milk;
    let neutral = (0.26 * r + 0.62 * g + 0.12 * b) * (1.0 - richness) + white;
    let factor = radiance / (1.0 + white);

    let [r, g, b] = [r, g, b].map(|color| {
        let mut c = 1. - exp(-factor * (neutral + richness * color));
        if weights[POSTER] != 0. {
            let amount = tanh(3. * weights[POSTER]);
            c += max(0., amount) * ((c * 4. + 0.5).floor() * 0.25 - c)
                + min(0., amount) * 0.64 * (c - 0.5);
        }
        (c * 255.).round() as u8
    });
    [r, g, b, 255]
}
