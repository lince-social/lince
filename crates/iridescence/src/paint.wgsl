struct Dye {
  r: f32, g: f32, b: f32,
  dx: f32, dy: f32, phase: f32,
  draw: f32, frequency: f32, polar: f32
}

struct Wave {
  strength: f32, phase: f32, kx: f32, ky: f32,
  sx: f32, sy: f32, bias: f32, falloff: f32
}

struct Scene {
  size: u32, count: u32, dyeCount: u32,
  mirror: f32,
  shear: f32,
  calm: f32,
  ca: f32,
  sa: f32,
  offset: f32,
  tilt: f32,
  curl: f32,
  phase: f32,
  frequency: f32,
  ridges: f32,
  focal: f32,
  ct: f32,
  st: f32,
  lightAngle: f32,
  lc: f32,
  ls: f32,
  cellScale: f32,
  facetScale: f32,
  brushCos: f32,
  brushSin: f32,
  brushWidth: f32,
  brushLength: f32,
  waves: array<Wave, WAVE_COUNT>,
  dyes: array<Dye, MAX_COLORS>,
  enabled: u32, indices: array<u32, WAVE_COUNT>
}

@group(0) @binding(0) var<storage, read> scenes: array<Scene>;
@group(0) @binding(1) var<storage, read> knots: array<f32>;
@group(0) @binding(2) var<storage, read> points: array<u32>;
@group(0) @binding(3) var<storage, read_write> outputPixels: array<u32>;

fn noise(x: f32, y: f32) -> f32 {
  let cell = vec2f(x, y);
  let corner = floor(cell);
  let n = bitcast<u32>(i32(corner.x) + i32(corner.y) * 257) & 65535u;
  let d = cell - corner;
  let t = d * d * (3.0 - 2.0 * d);
  let a = mix(knots[n], knots[((n + 1u) & 65535u)], t.x);
  let b = mix(knots[((n + 257u) & 65535u)], knots[((n + 258u) & 65535u)], t.x);
  return mix(a, b, t.y);
}

fn cloud(x: f32, y: f32) -> f32 {
  return noise(x, y) * 0.54 +
    noise(1.6 * x + 1.3 * y, 1.6 * y - 1.3 * x) * 0.27 +
    noise(-0.9 * x + 4.2 * y, -0.9 * y - 4.2 * x) * 0.13 +
    noise(8.7 * x, 8.7 * y) * 0.06;
}

fn plane(v: f32, scale: f32) -> f32 {
  let scaled = v * scale;
  let a = floor(scaled);
  return (a + 0.5 + 0.5 * tanh((scaled - a - 0.5) * 9.0)) / scale;
}

fn arcSinh(x: f32) -> f32 {
  return sign(x) * log(abs(x) + sqrt(1.0 + x * x));
}

fn square(x: f32) -> f32 { return x * x; }
fn drive(weight: f32) -> f32 { return max(0.0, weight); }
fn transmission(weight: f32) -> f32 { return 1.0 / (1.0 + 7.0 * max(0.0, -weight)); }

@compute @workgroup_size(64)
fn paint(@builtin(global_invocation_id) id: vec3u) {
  let iPixel = id.x + id.y * 65536u;
  if iPixel >= scenes[0].count {return;}
  let size = scenes[0].size;
  var uv:vec2f;
  if iPixel >= size * size {
    uv = unpack2x16unorm(points[iPixel - size * size]);
  } else {
    uv = (vec2f(f32(iPixel % size), f32(iPixel / size)) + 0.5) / f32(size);
  }
  let u = 2.0 * uv.x - 1.0;
  let v = 2.0 * uv.y - 1.0;
  let mirror = scenes[0].mirror;
  let shear = scenes[0].shear;
  let calm = scenes[0].calm;
  let ca = scenes[0].ca;
  let sa = scenes[0].sa;
  let offset = scenes[0].offset;
  let tilt = scenes[0].tilt;
  let curl = scenes[0].curl;
  let phase = scenes[0].phase;
  let frequency = scenes[0].frequency;
  let ridges = scenes[0].ridges;
  let focal = scenes[0].focal;
  let ct = scenes[0].ct;
  let st = scenes[0].st;
  let lightAngle = scenes[0].lightAngle;
  let lc = scenes[0].lc;
  let ls = scenes[0].ls;
  let cellScale = scenes[0].cellScale;
  let facetScale = scenes[0].facetScale;
  let brushCos = scenes[0].brushCos;
  let brushSin = scenes[0].brushSin;
  let brushWidth = scenes[0].brushWidth;
  let brushLength = scenes[0].brushLength;
  let dyeCount = scenes[0].dyeCount;
  var pigment: array<f32, MAX_COLORS>;
  var weights: array<f32, WAVE_COUNT>;
  let z = sqrt((1 - u * u) * (1 - v * v));
  let depth = 1.11 - 0.2 * z;
  var axis = (u * ct + v * st) * depth;
  var transverse = (v * ct - u * st) * depth;
  let mirrorFold = scenes[0].waves[K_KALEIDOSCOPE].strength;
  if (mirrorFold != 0) {
    let distanceToCenter = sqrt(axis * axis + transverse * transverse);
    let sides = select(3.0, 6.0, mirrorFold > 0);
    let sector = 6.2831853 / sides;
    let angle = atan2(transverse, axis + 0.000001) / sector;
    let segment = abs(angle - floor(angle + 0.5)) * sector;
    let amount = tanh(2 * abs(mirrorFold));
    axis += amount * (distanceToCenter * cos(segment) - axis);
    transverse += amount * (distanceToCenter * sin(segment) - transverse);
  }
  let repeat = scenes[0].waves[K_REPEAT].strength;
  if (repeat != 0) {
    axis += tanh(2 * abs(repeat)) * (0.72 * sin(5.5 * axis) - axis);
    transverse += tanh(2 * max(0, repeat)) * (0.72 * sin(5.5 * transverse) - transverse);
  }
  let mosaic = scenes[0].waves[K_MOSAIC].strength;
  if (mosaic != 0) {
    let tiles = select(25.0, 9.0, mosaic > 0);
    let snapX = axis * tiles - floor(axis * tiles) - 0.5;
    let snapY = transverse * tiles - floor(transverse * tiles) - 0.5;
    let amount = tanh(2.6 * abs(mosaic)) / tiles;
    axis += amount * (0.5 * tanh(24 * snapX) - snapX);
    transverse += amount * (0.5 * tanh(24 * snapY) - snapY);
  }
  let gx = axis +
    mirror * (sqrt(axis * axis + 0.00064) - 0.32 - axis) +
    0.37 * shear * sin(3.6 * transverse + phase);
  let gy = transverse + 0.34 * shear * axis;
  let wind = calm * cloud(1.78 * gx + 21, 1.78 * gy);
  let tide = calm * cloud(1.78 * gx, 1.78 * gy + 52);
  var sum = 0.0;
  var biasX = 0.0;
  var biasY = 0.0;
  for (var j = 0u; j < dyeCount; j++) {
    let dye = scenes[0].dyes[j];
    let reach = dye.dx * gx + dye.dy * gy;
    let hue = sin(dye.frequency * (dye.dy * gx - dye.dx * gy) + dye.phase + 0.68 * wind);
    let mass = dye.draw * exp(1.65 * reach + 1.42 * hue + 0.52 * dye.polar * tide);
    pigment[j] = mass;
    sum += mass;
    biasX += mass * (dye.r - dye.b + 0.35 * dye.dx);
    biasY += mass * (dye.g - 0.5 * (dye.r + dye.b) + 0.35 * dye.dy);
  }
  biasX /= sum;
  biasY /= sum;
  let x = gx + 0.061 * wind + 0.12 * biasX;
  let y = gy + 0.061 * tide + 0.12 * biasY;
  var h = 0.0;
  var slopeX = 0.0;
  var slopeY = 0.0;
  var pressure = 0.0;
  for (var k = 0u; k < scenes[0].enabled; k++) {
    let j = scenes[0].indices[k];
    let w = scenes[0].waves[j];
    let phaseX = w.kx * x + w.ky * y + w.phase;
    let envelope = w.sx * x + w.sy * y + w.bias + 0.51 * wind - 0.37 * tide;
    let oscillation = sin(phaseX);
    weights[j] = w.strength * (0.61 + 0.39 * sin(envelope + 0.39 * oscillation));
    let amount = max(0, weights[j]);
    let carrier = amount * w.falloff;
    let gradient = carrier * cos(phaseX);
    pressure += amount;
    h += carrier * oscillation;
    slopeX += w.kx * gradient;
    slopeY += w.ky * gradient;
  }
  let gain = 1 / (1 + 0.088 * pressure);
  for (var k = 0u; k < scenes[0].enabled; k++) {
    let j = scenes[0].indices[k];
    weights[j] *= gain;
  }
  let mobility = (1 + 1.9 * (1 - transmission(weights[K_VISCOSITY]))) / (1 + 4.8 * drive(weights[K_VISCOSITY]));
  let brushForce = abs(weights[K_BRUSHWIDTH]) + abs(weights[K_LENGTH]) + abs(weights[K_SLANT]) +
    abs(weights[K_SPLAY]) + abs(weights[K_TAPER]) + abs(weights[K_BRISTLES]) +
    abs(weights[K_DRYNESS]) + abs(weights[K_IMPASTO]);
  let paint = tanh(3.2 * drive(weights[K_PAINTINESS]) + 1.9 * brushForce * transmission(weights[K_PAINTINESS]));
  let texture = (0.23 + 0.77 * transmission(weights[K_PAINTINESS])) * (1 - 0.5 * paint);
  let fine = transmission(weights[K_DETAIL]) * (0.5 + 0.5 * transmission(weights[K_DUST])) * texture;
  let roundness = transmission(weights[K_CELLS]) * transmission(weights[K_LOOPS]);
  let alignment = transmission(weights[K_CURVATURE]);
  let distortion = transmission(weights[K_REFRACTION]);
  let swirl = transmission(weights[K_TWIST]);
  let sheen = transmission(weights[K_GLOSS]);
  let streak = transmission(weights[K_INTENSITY]);
  let angleFilter = transmission(weights[K_POLARIZATION]);
  let colorShift = transmission(weights[K_DISPERSION]);
  let thermal = tanh(1.8 * weights[K_HEAT]);
  let marbling = tanh(2.25 * drive(weights[K_MARBLING]));
  let blend = 0.3 + 0.7 * transmission(weights[K_MARBLING]);
  var mixing = blend * (1 + 2.8 * (1 - transmission(weights[K_DIFFUSION]))) / (1 + 4.7 * drive(weights[K_DIFFUSION]));
  let saturation = drive(weights[K_SATURATION]);
  let iridescence = drive(weights[K_DISPERSION]) * 3.9;
  let flare = drive(weights[K_INTENSITY]) * 5.4;
  let radius = 0.2 * transmission(weights[K_RADIUS]) + max(0, scenes[0].waves[K_RADIUS].strength) * 0.82 + drive(weights[K_RADIUS]) * 0.67;
  let loops = drive(weights[K_LOOPS]) * 1.85 * transmission(weights[K_CELLS]);
  let sparks = drive(weights[K_DUST]) * 2.5 * transmission(weights[K_INTENSITY]) * texture;
  let twist = drive(weights[K_TWIST]) * curl * 9;
  let ribbons = drive(weights[K_RIBBONS]) * 1.65 * transmission(weights[K_FLUTING]);
  let eddy = drive(weights[K_TURBULENCE]) * 2.4 * mobility * swirl;
  let detail = drive(weights[K_DETAIL]) * 2.1 * transmission(weights[K_DUST]) * texture;
  let bend = drive(weights[K_CURVATURE]) * 2.5;
  let ripples = drive(weights[K_RIPPLES]) * 1.65 * roundness;
  let fluting = drive(weights[K_FLUTING]) * 1.9 * transmission(weights[K_FACETS]);
  let refraction = drive(weights[K_REFRACTION]) * 1.6;
  let gloss = drive(weights[K_GLOSS]) * 2.4 * streak;
  h *= gain * alignment;
  let smoothing = gain * alignment * (0.24 + 0.76 * transmission(weights[K_FACETS]));
  slopeX = tanh(smoothing * slopeX);
  slopeY = tanh(smoothing * slopeY);
  let sweep = sin(frequency * gy + phase + 0.5 * h);
  let path = gx + focal + bend * (0.46 * sweep + 0.33 * gy * gy) + 0.22 * h;
  let fold = path / sqrt(0.024 + path * path) - 0.38 * gx;
  let pulse = sin(7 * sqrt(path * path + gy * gy * 0.72) + phase + h);
  let cellX = cellScale * (gx + 0.12 * wind + 0.08 * h) + phase;
  let cellY = cellScale * (gy + 0.12 * tide - 0.06 * h) * 0.866;
  let cells = 1.7 * drive(weights[K_CELLS]);
  let cosCellX = cos(0.5 * cellX);
  let sinCellX = sin(0.5 * cellX);
  let cosCellY = cos(cellY);
  let pocket = (cells * (2 * cosCellX * (cosCellX + cosCellY) - 1)) / 3;
  let slopeA = 0.39 * slopeX +
    0.21 * gx +
    0.64 * bend * fold +
    ripples * (0.84 * pulse + 0.46 * cos(gy * 5 + phase + gx * 2)) +
    fluting * sin(path * ridges) -
    cells * 0.68 * sinCellX * (2 * cosCellX + cosCellY);
  let slopeB = 0.45 * slopeY +
    0.17 * gy +
    0.52 * bend * sin(gy * 2.8 + gx + phase) +
    ripples * cos(6 * path + phase - gy) -
    cells * 1.18 * cosCellX * sin(cellY);
  let crystal = 1 - exp(-6 * square(drive(weights[K_FACETS])));
  let faceX = gx + 0.29 * gy + 0.074 * h;
  let faceY = gy - 0.45 * gx + 0.057 * wind;
  let cutX = plane(faceX, facetScale) - faceX;
  let cutY = plane(faceY, facetScale) - faceY;
  let diagonal = plane(faceX + faceY, facetScale) - faceX - faceY;
  let nx = slopeA + crystal * (1.8 * cutX + diagonal - 0.44 * slopeA);
  let ny = slopeB + crystal * (1.8 * cutY + diagonal - 0.44 * slopeB);
  let transport = refraction * (0.4 + 0.6 * z) * (0.52 + 0.48 * mobility);
  let rx = gx + transport * nx + distortion * (0.22 * h + 0.26 * bend * sweep + 0.1 * biasX);
  let ry = gy + transport * ny + distortion * (-0.1 * h + 0.17 * ripples * pulse + 0.1 * biasY);
  let theta = twist * (1.09 - sqrt(rx * rx + ry * ry));
  let cs = cos(theta);
  let sn = sin(theta);
  var px = rx * cs - ry * sn + ribbons * 0.38 * sin(ry * 2.5 + phase);
  var py = ((rx * sn + ry * cs) * (1 - 0.28 * ribbons)) / (1 + drive(weights[K_VISCOSITY]) * 1.1);
  let scale = (0.94 + 2.8 * detail) * (0.39 + 0.61 * fine) * sqrt(mobility);
  let turbulence = cloud(px * scale + 12, py * scale + 1.8 * h);
  let curlY = cloud(px * scale + 2.8 * turbulence * eddy, py * scale + 28);
  px += 0.15 * eddy * turbulence;
  py += 0.15 * eddy * curlY;
  if (weights[K_BRAID] != 0 || weights[K_WHORLS] != 0 || weights[K_PINCH] != 0 ||
      weights[K_PLEATS] != 0 || weights[K_FINGERS] != 0 || weights[K_DRIPS] != 0) {
    let braid = 0.24 * tanh(3 * weights[K_BRAID]);
    let orbit = 1.7 * tanh(3 * weights[K_WHORLS]) * sin(4 * px + phase) * sin(4 * py - phase);
    let pinch = 0.8 * tanh(3 * weights[K_PINCH]) * exp(-4 * py * py);
    let pleats = 0.19 * tanh(3 * weights[K_PLEATS]);
    let fingers = 0.32 * tanh(3 * weights[K_FINGERS]);
    let drip = 0.72 * tanh(3 * weights[K_DRIPS]);
    let runX = px * (1 + pinch) + braid * sin(7 * py + h) * cos(4 * px) +
      pleats * tanh(3 * sin(13 * px + 1.8 * py + phase)) + fingers * noise(2 * px, 14 * py + h);
    let rivulet = noise(11 * gx, 1.1 * gy + phase);
    let runY = py + braid * cos(7 * px - h) * sin(4 * py) -
      drip * exp(-12 * rivulet * rivulet);
    px = runX * cos(orbit) - runY * sin(orbit);
    py = runX * sin(orbit) + runY * cos(orbit);
  }
  var drag = 0.0;
  var relief = 0.0;
  var veinX = 0.0;
  var veinY = 0.0;
  if (paint > 0) {
    let along = gx * brushCos + gy * brushSin;
    let across = gy * brushCos - gx * brushSin;
    let splay = tanh(3 * weights[K_SPLAY]);
    let tapering = tanh(3 * weights[K_TAPER]);
    let teeth = tanh(3 * weights[K_BRISTLES]);
    let dryness = tanh(3 * weights[K_DRYNESS]);
    let impasto = tanh(3 * weights[K_IMPASTO]);
    let turn = along + 0.12 * sin(3.8 * across + phase + 0.65 * h) + 0.07 * h;
    let track = across + 0.13 * sin(3.9 * turn + phase + 0.94 * h) +
      0.09 * noise(3.1 * turn + phase, 2.8 * across) + 0.075 * h;
    let brushScale = 0.68 + 0.016 * ridges;
    let bx = 4.9 * brushScale * brushLength * turn;
    let by = 9.8 * brushScale * brushWidth * track;
    var deposit = 0.0;
    for (var j = -1.0; j <= 1.0; j += 1.0) {
      for (var i = -1.0; i <= 1.0; i += 1.0) {
        let col = floor(bx) + i;
        let row = floor(by) + j;
        let index = bitcast<u32>(i32(col * 7 + row * 257)) & 65535u;
        let slant = knots[index];
        let colorLoad = knots[((index + 1u) & 65535u)];
        let cx = bx - col - 0.5;
        let cy = by - row - 0.5;
        let taper = 1.5 - max(abs(cx), abs(cy));
        let dx = cx - 0.29 * knots[((index + 2u) & 65535u)];
        let dy = cy - 0.29 * knots[((index + 3u) & 65535u)];
        let run = dx + 0.31 * slant * dy;
        let span = (dy - 1.38 * slant * dx + 0.5 * colorLoad * dx * dx) *
          (1 - 0.72 * splay * tanh(2 * run));
        let tuft = noise(1.22 * run + col, 3 * span + 11 * row);
        let hairline = (12 + 8.7 * teeth) * span + 0.64 * tuft + 17 * row;
        let bristle = noise(col + 1.87 * run, hairline);
        let edge = noise(col + 1.87 * run, hairline - 0.51) - bristle;
        let footprint = 0.85 * run * run + 1.28 * span * span *
          (1 + 0.92 * tapering * tanh(6 * run * run));
        let weight = taper * taper * exp(-17 * footprint + 2.3 * tuft + 1.6 * bristle);
        deposit += weight;
        drag += weight * (1.26 * colorLoad + 0.32 * tuft + 0.11 * bristle);
        relief += weight * (0.87 * colorLoad + 0.75 * tuft + 1.05 * edge + 1.06 * span);
        if (marbling > 0) {
          veinX += weight * (bristle + 0.27 * tuft);
          veinY += weight * (tuft + 0.39 * edge);
        }
      }
    }
    let strength = paint / max(deposit, 1e-25);
    drag *= strength;
    relief *= strength;
    let skip = dryness * (0.5 + 0.5 * tanh(6 * (noise(92 * gx, 92 * gy) + 0.38 * relief - 0.22)));
    drag *= 1 - 0.87 * skip;
    relief = (1 + 0.88 * impasto) * relief + impasto * tanh(4 * drag) - 1.65 * skip;
    px += (0.12 + 0.08 * impasto) * brushCos * drag;
    py += (0.12 + 0.08 * impasto) * brushSin * drag;
    veinX *= strength;
    veinY *= strength;
  }
  let elongation = exp(0.71 * tanh(2.2 * weights[K_OVAL]));
  let dx = (px * ca + py * sa + offset + 0.76 * tanh(2.3 * weights[K_OFFSET])) / elongation;
  let dy = (py * ca - px * sa) * tilt * elongation;
  let twins = tanh(3 * weights[K_TWINS]);
  let coreX = abs(dx) - 0.63 * max(0, twins);
  let coreY = abs(dy) - 0.63 * max(0, -twins);
  let dist = sqrt(dx * dx + dy * dy + 0.00001);
  let radial = (dx * lc + dy * ls) / dist;
  let tangent = (dy * lc - dx * ls) / dist;
  let petals = sin(6 * radial + phase) * cos(5 * tangent);
  let corner = tanh(3 * weights[K_SQUARE]);
  let doubleCore = sqrt(coreX * coreX + coreY * coreY + 0.00001) - dist;
  let outline = doubleCore + max(0, corner) * (max(abs(dx), abs(dy)) - dist) +
    max(0, -corner) * (abs(dx) + abs(dy) - dist);
  var corona = 0.0;
  if (weights[K_SPIRAL] != 0 || weights[K_SPIKES] != 0) {
    let arc = atan2(dy, dx + 0.000001);
    let arm = tanh(3 * weights[K_SPIRAL]);
    let point = 1 - cos(12 * arc + phase);
    corona = 0.32 * abs(arm) * sin(3 * arc + 13 * arm * dist) -
      0.36 * tanh(3 * weights[K_SPIKES]) * exp(-4.7 * point);
  }
  let height = dist - radius + outline + corona + 0.37 * tanh(3 * weights[K_SCALLOPS]) * petals;
  let facing = 0.66 * nx + 0.59 * ny + 0.29 * gy - 0.14 * gx;
  let radialPull = 0.11 +
    (0.34 + flare + drive(weights[K_RADIUS]) + loops + 0.24 * abs(twist)) *
    transmission(weights[K_RADIUS]) *
    roundness *
    (0.4 + 0.6 * transmission(weights[K_SYMMETRY]));
  let foldPull = square(0.78 * bend + 0.85 * refraction + 0.88 * gloss + ripples + fluting + ribbons) *
    transmission(weights[K_RIBBONS]) *
    (0.37 + 0.63 * alignment);
  let pressureLine = 0.31 * path + 0.52 * facing + 0.21 * ribbons * py + 0.11 * pulse * ripples;
  let coarse = (radialPull * height + foldPull * pressureLine) / (radialPull + foldPull) +
    0.079 * drag +
    0.16 * h -
    0.37 * pocket +
    crystal * (0.84 * cutX + 0.46 * cutY - 0.62 * diagonal) +
    0.082 * distortion * (biasX * nx + biasY * ny);
  let filament = sin(8 * coarse + 4 * py + phase + 2.8 * h);
  let vortex = sin(7 * tangent + 5 * coarse + phase + 1.3 * tide);
  let thin = fine *
    transmission(weights[K_TURBULENCE]) *
    (0.4 + 0.6 * swirl) *
    cloud(4 * px + 3 * curlY + 17, 4 * py + 3 * turbulence + phase);
  var thickness = coarse + 0.079 * eddy * thin + 0.123 * loops * vortex + 0.137 * ribbons * filament;
  let frost = tanh(3 * weights[K_FROST]);
  if (weights[K_CROSSING] != 0) {
    let lattice = cos(10 * gx + phase + h) * cos(13 * gy + tide);
    thickness += 0.27 * tanh(3 * weights[K_CROSSING]) * lattice;
  }
  if (weights[K_BUBBLES] != 0 || weights[K_HAMMER] != 0) {
    let beadsX = gx * 6 + 0.44 * tide + phase;
    let beadsY = gy * 6 + 0.47 * wind;
    let ax = beadsX - floor(beadsX) - 0.5;
    let ay = beadsY - floor(beadsY) - 0.5;
    let shell = ax * ax + ay * ay - 0.092 - 0.05 * noise(floor(beadsX),floor(beadsY));
    let bubble = tanh(3 * weights[K_BUBBLES]);
    let dent = noise(8 * gx + 0.51 * wind, 8 * gy + 0.67 * tide);
    let hammer = tanh(3 * weights[K_HAMMER]);
    thickness += 0.12 * bubble * (1 - tanh(49 * shell)) - 0.14 * hammer * dent;
    relief += 1.6 * bubble * exp(-1400 * shell * shell) * (ax - ay + 0.64) + 1.28 * hammer * dent;
  }
  if (weights[K_SCRAPE] != 0) {
    let knife = tanh(3 * weights[K_SCRAPE]);
    let blade = 0.22 * gx - 0.13 * gy + 0.07 * noise(3 * gx,16 * gy);
    let shaved = max(0, (thickness - blade) * knife);
    thickness -= knife * shaved;
    relief -= 1.7 * shaved;
  }
  if (weights[K_STRATA] != 0) {
    let level = thickness * 8;
    let stepped = floor(level) + 0.5 + 0.5 * tanh(15 * (level - floor(level) - 0.5));
    thickness += tanh(3 * drive(weights[K_STRATA])) * (stepped - level) / 8;
    thickness *= 0.37 + 0.63 * transmission(weights[K_STRATA]);
    relief += 0.84 * tanh(3 * weights[K_STRATA]) * cos(6.2831853 * level);
  }
  if (weights[K_FIBERS] != 0 || frost != 0) {
    let fiber = tanh(3 * weights[K_FIBERS]) * noise(12 * gx + phase, 106 * gy + 6 * tide);
    let haze = noise(83 * gx + h, 83 * gy + thin);
    thickness += 0.028 * fiber + 0.054 * max(0, frost) * haze;
    relief += 1.48 * fiber + 0.6 * frost * haze;
  }
  let pathLight = iridescence * (4.1 * facing + 2.4 * arcSinh(15 * thickness) + 0.74 * thin + 0.68 * h);
  let polarAxis = sin(3.2 * (nx * lc + ny * ls) + 1.5 * h + lightAngle);
  let polarFilter = drive(weights[K_POLARIZATION]) * polarAxis;
  let settling = 6.4 * tanh(3 * weights[K_POOLING]) * tanh(4 * thickness + 0.5 * relief);
  var flecks = 0.0;
  var capillary = 0.0;
  if (weights[K_GRANULES] != 0) {
    let grains = tanh(3 * drive(weights[K_GRANULES]));
    flecks = 4.5 * grains * noise(129 * gx, 130 * gy);
    capillary = 4.5 * grains * noise(167 * gy, 174 * gx);
    mixing *= 0.36 + 0.64 * transmission(weights[K_GRANULES]);
  }
  if (marbling > 0) {
    let flow = gx * ca + gy * sa + 0.12 * biasX + 0.08 * wind;
    let foldLine = gy * ca - gx * sa + 0.25 * h + 0.14 * sweep + 0.13 * biasY + 0.17 * thickness;
    let spread = noise(3.6 * flow + phase, 4.6 * foldLine) + 0.27 * drag + 0.19 * tide;
    let separation = 0.5 + 0.5 * tanh(3.5 * spread);
    let contrast = marbling * (1.18 + 4.1 * separation);
    let strand = noise(7 * flow, 42 * foldLine);
    let thread = noise(13 * flow + 71, 77 * foldLine + 0.54 * strand);
    let fleckX = noise(151 * gx + 1.6 * thin, 206 * gy + 2.3 * thickness);
    let fleckY = noise(187 * gy + 1.7 * veinY, 159 * gx + 2 * strand);
    veinX = contrast * (veinX + (1 - paint) * strand + 0.36 * fleckX);
    veinY = contrast * (veinY + (1 - paint) * thread + 0.42 * fleckY);
    mixing *= 1 - 0.65 * marbling * (1 - separation);
  }
  var r = 0.0;
  var g = 0.0;
  var b = 0.0;
  var total = 0.0;
  var pressureX = 0.0;
  var pressureY = 0.0;
  var polar = 0.0;
  for (var j = 0u; j < dyeCount; j++) {
    let dye = scenes[0].dyes[j];
    let affinity = px * dye.dx + py * dye.dy + 0.68 * drag * (ca * dye.dx + sa * dye.dy);
    let preference = weights[K_PIGMENT1 + j];
    let pigmentLift = 5.4 * tanh(2.1 * preference) + settling * (0.52 - (0.26 * dye.r + 0.62 * dye.g + 0.12 * dye.b)) + dye.dx * flecks + dye.dy * capillary;
    let phaseDye = dye.phase + 1.8 * affinity + 2.4 * h + 2.1 * thickness + 0.64 * thin;
    let resonance = sin(phaseDye + pathLight * (1 + 0.29 * dye.polar) + f32(j) * 6.283185307 / f32(dyeCount));
    let balance = 1.45 * affinity +
    (1.01 * colorShift + iridescence) * resonance +
    2.6 * polarFilter * dye.polar +
    1.7 * thermal * (dye.r - dye.b) +
    (veinX * dye.dx + veinY * dye.dy);
    let mass = pow(pigment[j], 0.6 * mixing) * exp(mixing * 12 * tanh((balance + pigmentLift) / 12));
    total += mass;
    r += dye.r * mass;
    g += dye.g * mass;
    b += dye.b * mass;
    pressureX += dye.dx * mass;
    pressureY += dye.dy * mass;
    polar += dye.polar * mass;
  }
  r /= total;
  g /= total;
  b /= total;
  pressureX /= total;
  pressureY /= total;
  polar /= total;
  let concentration = sqrt(pressureX * pressureX + pressureY * pressureY);
  let bendTint = colorShift *
    distortion *
    (0.061 * (pressureX * nx + pressureY * ny) + 0.043 * iridescence * (polar + 0.5 * concentration));
  let micro = fine * cloud(8 * px + 7 * thickness + pressureY, 8 * py + 6 * thin + pressureX);
  let focus = thickness +
    bendTint +
    0.017 * detail * micro +
    0.04 * loops * sin(25 * thickness + 5 * tangent + 0.9 * micro);
  let twistLight = sin(23 * focus + 3.8 * thin + pathLight);
  let grain = noise(47 * px + 12 * thin + 13 * focus, 47 * py + 8 * turbulence + 2 * pathLight);
  let glint = exp(-50 * (grain * grain + micro * micro)) * sparks;
  let strain = foldPull / (foldPull + radialPull);
  let optical = focus + 0.005 * detail * grain + 0.007 * glint + 0.036 * ribbons * twistLight;
  let folds = transmission(weights[K_FLUTING]) *
    transmission(weights[K_RIBBONS]) *
    sin((8.7 + 23 * fluting + 5 * ripples) * optical + 1.7 * h + 0.51 * pathLight + 0.32 * polar);
  let film = optical * (1 + strain * folds * (0.82 + 0.39 * gloss) * (0.54 + 0.46 * transmission(weights[K_FACETS]))) +
    0.043 * loops * folds;
  let coherence = sheen * (1 - exp(-1.48 * flare - 0.91 * gloss - 0.37 * iridescence - 0.26 * strain));
  let bloom = (1 + 3.9 * drive(weights[K_BLOOM])) * (0.33 + 0.67 * transmission(weights[K_BLOOM]));
  let lineWidth = (0.021 * bloom * (1.24 + 0.49 * thin + 0.26 * radial + 0.27 * polar + 0.28 * gloss)) /
    (0.48 + 0.66 * coherence + 0.37 * flare);
  let gap = arcSinh(film / (lineWidth * exp(1.65 * tanh(3 * weights[K_SOFTNESS]) + 0.69 * frost)));
  let glancing = angleFilter * (radial + 0.72 * wind + 0.59 * facing - 0.37 * polar);
  let fringes = transmission(weights[K_RIPPLES]) * sin(gap * 5.1 + pathLight + 5 * thin);
  let concentrationLight = 1 / sqrt(1 + 1.2 * gap * gap);
  var light = 0.0;
  if (weights[K_PRISM] != 0 || weights[K_CAUSTICS] != 0 || weights[K_DIFFRACTION] != 0 || weights[K_PEARL] != 0) {
    let caustic = sin(13 * optical + 4 * thin) + 0.7 * cos(9 * py + h + 4 * wind);
    let pearl = tanh(3 * weights[K_PEARL]) * (0.65 - 0.35 * cos(5 * facing + h));
    let fringe = 55 * film + 2.5 * pathLight + 1.6 * thin;
    let spectrum = 1.38 * tanh(3 * weights[K_DIFFRACTION]);
    let spectral = 1.67 * tanh(3 * weights[K_PRISM]) * tanh(3 * glancing + 1.4 * gap) + 0.52 * pearl * sin(6 * facing);
    r *= exp(spectral + spectrum * sin(fringe));
    g *= exp(spectrum * sin(fringe + 2.0944));
    b *= exp(-spectral + spectrum * sin(fringe - 2.0944));
    light += 2.44 * tanh(3 * weights[K_CAUSTICS]) * exp(-23 * caustic * caustic) + 0.7 * pearl;
  }
  if (weights[K_ECHOES] != 0 || weights[K_RAYS] != 0 || weights[K_STARBURST] != 0 || weights[K_FLAKES] != 0) {
    let beam = min(abs(dx * lc + dy * ls), abs(dy * lc - dx * ls));
    let shard = noise(floor(39 * gx + 2 * wind), floor(39 * gy + 2 * tide));
    let flash = exp(-32 * (shard - 0.48) * (shard - 0.48)) * (0.74 + 0.54 * grain);
    light += 1.16 * tanh(3 * weights[K_ECHOES]) * cos(33 * height + 2.4 * h) / (1 + 3 * abs(height)) +
      1.8 * tanh(3 * weights[K_RAYS]) * noise(11 * tangent, 11 * radial) +
      2.75 * tanh(3 * weights[K_STARBURST]) * exp(-20 * beam) / (1 + 0.64 * (dx * dx + dy * dy)) +
      2.46 * tanh(3 * weights[K_FLAKES]) * flash;
  }
  let terminator = 0.5 - 0.5 * tanh(3.1 * (gx * lc + gy * ls + 0.15 * z + 0.13 * facing));
  let absorption = 2.9 * terminator * weights[K_SHADOW] +
    1.4 * drive(weights[K_POLARIZATION]) * (1 - polarAxis * polarAxis);
  let energy = relief +
    0.42 * glancing +
    0.44 * h +
    gloss * (0.43 + 0.78 * cos(3.2 * facing + film * 5)) +
    1.8 * glint +
    detail * (0.92 * fringes + 0.22 * grain) +
    0.78 * twistLight * ribbons +
    0.36 * thin +
    0.37 * z +
    1.74 * sheen * exp(-10 * z);
  let falloff = (0.47 + 0.21 * coherence) / sqrt(0.63 + 0.37 * bloom);
  let rimLight = 2.22 * tanh(3 * weights[K_RIM]) * exp(-3 * z);
  let backlight = 1.3 * tanh(3 * weights[K_BACKLIGHT]) * z * z / (1 + 2 * abs(focus));
  let vignette = 1.52 * tanh(3 * weights[K_VIGNETTE]) * (1 - z * z);
  let exposure = 1.48 * tanh(2.7 * weights[K_EXPOSURE]);
  let fillLight = 1.6 * tanh(3 * weights[K_FILL]) * (1 - concentrationLight);
  let contrast = 1 + 0.78 * tanh(3 * weights[K_CONTRAST]);
  let tone = -falloff * abs(gap) - absorption + 1.8 * tanh(energy * 0.55) +
    (0.07 + 0.72 * coherence - 2.9 * (1 - streak)) * concentrationLight * concentrationLight;
  let lighting = exposure + rimLight + backlight + fillLight + light - vignette;
  let radiance = (0.57 + 0.69 * coherence + 0.54 * flare + 0.27 * (1 - streak)) *
    exp(contrast * tone + 0.65 * (contrast - 1) + 3 * tanh(lighting / 3));
  let richness = square(transmission(weights[K_SATURATION])) *
    (1 - exp(-(0.66 + saturation * 7) * (1 + 0.64 * concentration + 0.43 * iridescence)));
  let white = 0.021 +
    0.81 *
    sheen *
    streak *
    concentrationLight *
    (0.04 + flare) *
    exp(-3.85 * iridescence * concentration - 0.78 * polar);
  let warmth = thermal * (0.54 + 0.79 * concentrationLight);
  let tint = tanh(3 * weights[K_TINT]);
  let splitTone = tanh(3 * weights[K_SPLIT]) * tanh(1.45 * (tone + 0.69));
  r *= exp(warmth - 0.68 * tint + splitTone);
  g *= exp(0.88 * tint);
  b *= exp(-warmth - 0.68 * tint - splitTone);
  if (weights[K_HUE] != 0) {
    let hueAngle = 2.86 * tanh(2.55 * weights[K_HUE]);
    let spin = sin(hueAngle) * 0.577350269;
    let cosine = cos(hueAngle);
    let gray = (r + g + b) * (1 - cosine) / 3;
    let red = max(0, gray + cosine * r + spin * (b - g));
    let green = max(0, gray + cosine * g + spin * (r - b));
    b = max(0, gray + cosine * b + spin * (g - r));
    r = red;
    g = green;
  }
  if (weights[K_VIBRANCE] != 0) {
    let vivid = tanh(3 * weights[K_VIBRANCE]);
    let gray = 0.26 * r + 0.62 * g + 0.12 * b;
    let chroma = max(r, max(g, b)) - min(r, min(g, b));
    let lift = max(0, vivid) * 2.7 / (1 + 4 * chroma) + min(0, vivid) * tanh(3 * chroma);
    r = max(0, r + (r - gray) * lift);
    g = max(0, g + (g - gray) * lift);
    b = max(0, b + (b - gray) * lift);
  }
  if (dyeCount >= 2u && weights[K_DUOTONE] != 0) {
    let pair = tanh(3 * weights[K_DUOTONE]);
    let shade = 0.5 + 0.5 * tanh(1.4 * (tone + 0.68));
    let pairStart = select(dyeCount - 2u, 0u, pair > 0);
    let low = scenes[0].dyes[pairStart];
    let high = scenes[0].dyes[pairStart + 1u];
    r += abs(pair) * (low.r + (high.r - low.r) * shade - r);
    g += abs(pair) * (low.g + (high.g - low.g) * shade - g);
    b += abs(pair) * (low.b + (high.b - low.b) * shade - b);
  }
  let milk = 0.26 * max(0, frost) + 0.32 * max(0, tanh(3 * weights[K_PEARL]));
  let ink = 1.46 * tanh(3 * weights[K_INK]) * (1 - 0.77 * concentration);
  let binder = exp(-ink);
  r = r * binder + milk;
  g = g * binder + milk;
  b = b * binder + milk;
  let neutral = (0.26 * r + 0.62 * g + 0.12 * b) * (1 - richness) + white;
  let factor = radiance / (1 + white);
  var rgb = vec3f(1.0) - exp(-factor * (vec3f(neutral) + richness * vec3f(r, g, b)));
  if (weights[K_POSTER] != 0) {
    let steps = 4.0;
    let levels = floor(rgb * steps + vec3f(0.5)) / steps;
    let amount = tanh(3 * weights[K_POSTER]);
    rgb += max(0, amount) * (levels - rgb) + min(0, amount) * 0.64 * (rgb - vec3f(0.5));
  }
  outputPixels[iPixel] = pack4x8unorm(vec4f(rgb, 1.0));
}
