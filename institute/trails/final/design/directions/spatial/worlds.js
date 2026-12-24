// A model may have several readouts, but each selectable object has one Record id.
const Garden = (() => {
  if (!Spatial) return null;
  const {
    T,
    v,
    world,
    place,
    objects,
    sun,
    rim,
    hemi,
    shadow,
    random,
    group,
    object,
    mesh,
    block,
    cyl,
    ball,
    hoop,
    rod,
    tube,
    line,
    edge,
    flat,
    glass,
    texture,
    printed,
    shade,
    batch,
  } = Spatial;
  const rnd = random(733),
    pick = (a) => a[Math.floor(rnd() * a.length)];
  const chalk = '#f9f2dc',
    trim = '#d2ded1',
    slate = '#30494a',
    steel = '#6c8583',
    maple = '#c3814d',
    gold = '#d19446',
    mint = '#77b9a7',
    ink = '#202921';
  const greens = ['#67a454', '#9ebc58', '#48874a', '#76ae46', '#abc856', '#3d7051'];
  const base = group(world);
  const effects = [];
  const dynamic = (m) => {
    m.userData.dynamic = true;
    return m;
  };
  function plate(text, color = ink, bg = chalk, size = 36) {
    return texture(512, 128, (ctx, w, h) => {
      ctx.fillStyle = bg;
      ctx.fillRect(0, 0, w, h);
      ctx.fillStyle = color;
      ctx.font = '600 ' + size + 'px Geist,sans-serif';
      ctx.textAlign = 'center';
      ctx.textBaseline = 'middle';
      ctx.fillText(text, w / 2, h / 2, w - 20);
    });
  }
  function fluid(parent, r, h, y, color, capacity = 500) {
    const water = dynamic(cyl(parent, color, r, h, 0, y, 0, 56));
    const glint = dynamic(hoop(parent, flat('#baf7ff', 0.74), r - 0.012, 0.016, 0, y, 0));
    effects.push((s) => {
      const level = Math.max(0, (s.water / capacity) * h);
      water.scale.y = level;
      water.position.y = y + level / 2;
      glint.position.y = y + level;
      water.visible = glint.visible = level > 0;
    });
  }
  function tank(parent, small = false) {
    const container = group(parent);
    const r = 0.91;
    cyl(container, slate, 1.05, 0.19, 0, 0.1, 0, 48);
    cyl(container, trim, 0.986, 0.22, 0, 0.28, 0, 48);
    cyl(container, glass('#79c8df', 0.21), r, 1.99, 0, 1.36, 0, 56);
    fluid(container, 0.884, 1.92, 0.4, small ? glass('#35cbe7', 0.76) : '#2596ab');
    for (let y of [0.4, 0.51, 1.23, 2.26, 2.36])
      hoop(container, y === 1.23 ? steel : chalk, r, 0.043, 0, y, 0);
    for (let i = 0; i < 6; i++) {
      const a = (i * Math.PI) / 3 + 0.18;
      cyl(container, steel, 0.025, 2, r * Math.sin(a), 1.36, r * Math.cos(a), 8);
    }
    cyl(container, trim, 0.99, 0.125, 0, 2.405, 0, 48);
    cyl(container, chalk, 0.96, 0.17, 0, 2.55, 0, 48, 0.59);
    cyl(container, slate, 0.45, 0.1, 0, 2.67, 0, 40);
    cyl(container, mint, 0.37, 0.07, 0, 2.75, 0, 40);
    const strip = group(container, 0, 0, 0);
    strip.rotation.y = 0.66;
    block(strip, slate, 0.22, 1.8, 0.06, 0, 1.38, 0.934, 0.02);
    for (let i = 0; i < 16; i++)
      block(strip, flat('#fbffff'), i % 5 === 0 ? 0.17 : 0.08, 0.018, 0.012, 0.014, 0.58 + i * 0.102, 0.97);
    tube(container, slate, 0.066, [
      [0.95, 0.32, 0],
      [1.12, 0.3, 0],
      [1.31, 0.19, 0],
      [1.54, 0.12, 0],
    ]);
    cyl(container, gold, 0.106, 0.16, 1.21, 0.42, 0);
    cyl(container, '#b95836', 0.17, 0.064, 1.21, 0.54, 0);
    shade(container, 0, 0.016, 0, 3.8, 3.5, 0.64);
  }
  function sprig(parent, x, y, z, size, full = false) {
    const g = group(parent, x, y, z);
    g.scale.setScalar(size);
    g.rotation.y = rnd() * 6;
    for (let i = 0; i < (full ? 9 : 6); i++) {
      const a = i * 2.4,
        h = 0.13 + rnd() * 0.25;
      const m = ball(g, pick(greens), 1, 0.22 * Math.sin(a), h, 0.22 * Math.cos(a), 0);
      m.scale.set(0.12, 0.23 + rnd() * 0.21, 0.115 + rnd() * 0.13);
      m.quaternion.setFromUnitVectors(
        v(0, 1, 0),
        v(Math.sin(a) * 0.66, 0.4 + rnd(), Math.cos(a) * 0.66).normalize()
      );
    }
    if (full)
      for (let i = 0; i < 3; i++)
        ball(
          g,
          pick(['#ffa449', '#e4532c', '#ff8148']),
          0.087,
          rnd() * 0.36 - 0.18,
          0.52 + rnd() * 0.26,
          rnd() * 0.36 - 0.18,
          1
        );
  }
  function bed(parent, x, z, w, d, high = 0) {
    const g = group(parent, x, high, z);
    block(g, '#674938', w, 0.32, d, 0, 0.21, 0);
    for (let side of [-1, 1]) {
      for (let y of [0.14, 0.34]) {
        block(g, maple, w + 0.12, 0.176, 0.085, 0, y, (side * d) / 2);
        block(g, '#b97644', 0.085, 0.176, d, (side * w) / 2, y, 0);
      }
      for (let r of [-1, 1]) block(g, '#835435', 0.09, 0.49, 0.09, (side * w) / 2, 0.25, (r * d) / 2);
    }
    for (let j = 0; j < Math.round(w / 0.52); j++)
      for (let i = 0; i < Math.round(d / 0.55); i++) {
        sprig(
          g,
          -w / 2 + 0.28 + j * 0.52,
          0.39,
          -d / 2 + 0.28 + i * 0.55,
          0.76 + rnd() * 0.43,
          rnd() > 0.62
        );
      }
    shade(g, 0, 0.02, 0, w * 1.7, d * 1.9);
  }
  function pot(parent, x, y, z, size) {
    const g = group(parent, x, y, z);
    cyl(
      g,
      pick(['#b75e40', '#e29859', '#cc6c47']),
      0.22 * size,
      0.48 * size,
      0,
      0.24 * size,
      0,
      16,
      0.3 * size
    );
    cyl(g, '#dd8862', 0.328 * size, 0.102 * size, 0, 0.46 * size, 0, 20);
    cyl(g, '#4a3126', 0.285 * size, 0.05, 0, 0.509 * size, 0, 16);
    sprig(g, 0, 0.49 * size, 0, size * 1.2);
    shade(g, 0, 0.01, 0, size, size);
  }
  function tree(x, z, scale) {
    const g = group(base, x, 0, z);
    g.scale.setScalar(scale);
    shade(g, 0, 0.018, 0, 3.4, 3.4, 0.75);
    cyl(g, '#805734', 0.146, 2.06, 0, 1.03, 0, 8, 0.067);
    for (let i = 0; i < 9; i++) {
      const a = i * 2.41,
        rr = 0.32 + rnd() * 0.37;
      const top = [rr * Math.sin(a), 1.38 + rnd() * 1.24, rr * Math.cos(a)];
      rod(g, '#805734', 0.052, [0, 0.73 + rnd() * 0.5, 0], top);
      const l = ball(
        g,
        pick(['#739751', '#648e44', '#548243', '#8ba74b', '#9aaf50']),
        0.45 + rnd() * 0.31,
        ...top,
        1
      );
      l.scale.y *= 1.38;
    }
    ball(g, '#78974a', 0.69, 0, 2.7, 0, 1);
  }
  function house(parent) {
    const pane = glass('#9bdac9', 0.17),
      frame = '#f0edd7';
    const h = 2.03,
      span = 2.45,
      deep = 1.48,
      peak = 2.96;
    block(parent, '#acb9a2', 5.05, 0.21, 3.1, 0, 0.115, 0, 0.06);
    for (let i = 0; i < 22; i++)
      block(parent, i % 3 ? maple : '#cd8a52', 0.215, 0.08, 2.95, (i - 10.5) * 0.222, 0.238, 0);
    const plants = dynamic(group(parent, 0, 0.29, 0));
    for (let sign of [-1, 1]) {
      const z = sign * deep;
      bed(plants, -0.18, sign * 0.87, 4.2, 0.81);
      for (let y of [0.36, h]) block(parent, frame, span * 2 + 0.17, 0.117, 0.105, 0, y, z);
      block(parent, frame, 0.105, 0.098, deep * 2, sign * span, h, 0);
      block(parent, pane, span * 2, h - 0.39, 0.03, 0, h / 2 + 0.19, z);
      block(parent, pane, 0.03, h - 0.39, deep * 2, sign * span, h / 2 + 0.19, 0);
      const roof = block(parent, pane, span * 2, 0.035, Math.hypot(deep, 0.93), 0, (peak + h) / 2, z / 2);
      roof.rotation.x = sign * Math.atan(0.93 / deep);
      for (let i = 0; i < 7; i++) {
        const x = (i / 3 - 1) * span;
        block(parent, frame, 0.072, h - 0.24, 0.072, x, h / 2 + 0.12, z);
        rod(parent, frame, 0.057, [x, h - 0.04, z * 1.052], [x, peak, 0], 5);
      }
      block(parent, frame, 0.078, peak - 0.34, 0.08, sign * span, peak / 2 + 0.17, 0);
      for (let i of [-1, 1])
        block(parent, frame, 0.085, h - 0.27, 0.08, sign * span, h / 2 + 0.13, i * 0.61);
      for (let i = -1; i < 2; i++) {
        const pane = block(parent, '#437386', 0.66, 0.04, 1.29, i * 0.72 - 0.85, 2.53, z * 0.5);
        pane.rotation.x = roof.rotation.x;
        for (let j of [-1, 0, 1]) block(pane, flat('#bbe6e7'), 0.65, 0.005, 0.012, 0, 0.024, j * 0.34);
        for (let j of [-1, 1]) block(pane, flat('#c4dce0'), 0.01, 0.007, 1.26, j * 0.16, 0.024, 0);
      }
    }
    block(parent, frame, 5.14, 0.13, 0.16, 0, peak, 0);
    for (let i = 0; i < 3; i++)
      block(parent, '#d9c29e', 0.34, 0.1 + i * 0.065, 1.21, 3.16 - i * 0.33, 0.06 + i * 0.037, 0, 0.025);
    cyl(parent, slate, 0.075, 0.18, 2.55, 1.1, 0.41, 12).rotation.z = Math.PI / 2;
    effects.push((s) => (plants.scale.y = 1 + s.day * 0.034));
  }
  function machine(parent) {
    block(parent, slate, 1.2, 0.22, 1.24, 0, 0.11, 0, 0.08);
    block(parent, trim, 0.98, 1.32, 0.88, 0, 0.85, 0, 0.09);
    block(parent, slate, 1.12, 0.115, 0.99, 0, 1.515, 0, 0.04);
    block(parent, '#25525b', 0.77, 0.49, 0.08, 0, 1, 0.445, 0.04);
    const led = dynamic(ball(parent, flat('#fd9950'), 0.071, -0.2, 1.02, 0.499, 2));
    effects.push((s) => (led.material = flat(s.enabled ? '#74ffd2' : '#fa9b40')));
    for (let i = 0; i < 3; i++) block(parent, steel, 0.68, 0.033, 0.054, 0, 0.43 + i * 0.087, 0.443);
    for (let x of [-0.28, 0.28]) cyl(parent, steel, 0.038, 0.6, x, 1.8, 0);
    const panel = group(parent, 0, 2.06, 0);
    panel.rotation.x = 0.45;
    block(panel, trim, 1.95, 0.09, 1.44, 0, 0, 0, 0.04);
    for (let x of [-0.6, 0, 0.6])
      for (let z of [-0.48, -0.16, 0.16, 0.48]) block(panel, '#314961', 0.57, 0.027, 0.291, x, 0.062, z);
    cyl(parent, steel, 0.035, 2.51, -0.66, 1.26, -0.54);
    ball(parent, flat('#ffe8a1'), 0.09, -0.66, 2.56, -0.54, 2);
    shade(parent, 0, 0.02, 0, 2.6, 2);
  }
  function boxes(parent, x, y, z) {
    const g = group(parent, x, y, z);
    block(g, '#b47e4a', 0.78, 0.5, 0.68, 0, 0.25, 0, 0.04);
    for (let sign of [-1, 1])
      for (let i = 0; i < 3; i++) {
        const color = ['#d79551', '#d08a4a', '#df9a50'][i];
        block(g, color, 0.87, 0.127, 0.07, 0, 0.12 + i * 0.17, sign * 0.345);
        block(g, color, 0.07, 0.127, 0.68, sign * 0.395, 0.12 + i * 0.17, 0);
      }
    for (let i = 0; i < 7; i++)
      ball(
        g,
        i % 2 ? '#fcba53' : '#c1c04b',
        0.103,
        ((i % 3) - 1) * 0.22,
        0.53,
        Math.floor(i / 3) * 0.191 - 0.22
      );
  }
  function wagon(parent) {
    const tire = '#273336',
      paint = '#e3944c';
    for (let x of [-0.79, 0.79])
      for (let z of [-0.57, 0.57]) {
        cyl(parent, tire, 0.305, 0.2, x, 0.325, z, 24).rotation.x = Math.PI * 0.5;
        cyl(parent, chalk, 0.16, 0.213, x, 0.325, z, 24).rotation.x = Math.PI * 0.5;
        cyl(parent, steel, 0.09, 0.23, x, 0.325, z, 12).rotation.x = Math.PI * 0.5;
      }
    block(parent, paint, 2.62, 0.34, 1.15, 0, 0.66, 0, 0.095);
    block(parent, slate, 2.56, 0.074, 1.21, 0, 0.49, 0, 0.034);
    block(parent, paint, 0.99, 0.84, 1.18, 0.79, 1, 0, 0.119);
    block(parent, '#344e54', 0.93, 0.55, 1.199, 0.774, 1.32, 0, 0.12);
    block(parent, chalk, 1.02, 0.13, 1.24, 0.762, 1.62, 0, 0.056);
    block(parent, paint, 0.09, 0.63, 1.22, 0.95, 1.32, 0);
    block(parent, tire, 0.07, 0.17, 0.61, 1.31, 0.67, 0);
    for (let z of [-0.44, 0.44]) block(parent, flat('#ffedb8'), 0.07, 0.15, 0.18, 1.303, 0.782, z, 0.026);
    for (let z of [-0.54, 0.54]) block(parent, paint, 1.54, 0.18, 0.1, -0.51, 0.9, z, 0.036);
    boxes(parent, -0.81, 0.82, 0);
    cyl(parent, mint, 0.279, 0.55, -0.039, 1.097, 0, 24);
    cyl(parent, chalk, 0.245, 0.09, -0.039, 1.4, 0, 24);
    shade(parent, 0, 0.014, 0, 4.1, 2.35, 0.83);
  }
  function canopy() {
    block(base, '#b8c9be', 11.36, 0.53, 8.36, 0, -0.46, 0, 0.17);
    block(base, '#dce1cf', 11.47, 0.25, 8.49, 0, -0.145, 0, 0.117);
    block(base, '#c2cb94', 11.12, 0.13, 8.12, 0, -0.061, 0, 0.06);
    for (let i = 0; i < 16; i++) {
      block(
        base,
        pick(['#e0d8b9', '#e7dfc5', '#ddd2b4']),
        0.57,
        0.045,
        0.84,
        -4.64 + i * 0.61,
        0.022,
        0.87,
        0.02
      );
    }
    for (let i = 0; i < 4; i++)
      block(base, '#e2dbc0', 1.06, 0.041, 0.56, 2.02, 0.022, 1.64 + i * 0.615, 0.019);
    for (let x of [-5.38, 5.38]) for (let z of [-3.94, 3.94]) cyl(base, steel, 0.086, 0.4, x, -0.36, z);
    for (let i = 0; i < 140; i++) {
      const x = rnd() * 10.5 - 5.25,
        z = rnd() * 7.73 - 3.86;
      if (Math.abs(x) > 4.6 || z < -3.43 || z > 3.44)
        ball(base, pick(['#afb77c', '#9bb364', '#d1d391']), rnd() * 0.09 + 0.025, x, 0.032, z, 0).scale.y *=
          0.47;
    }
    tree(-4.49, -2.58, 0.96);
    tree(-5.03, -0.97, 0.68);
    tree(4.5, -2.94, 1.04);
    tree(2.82, -3.14, 0.63);
    bed(base, -2.25, 2.91, 1.42, 1.48);
    bed(base, -0.54, 2.91, 1.42, 1.48);
    pot(base, 2.69, 0.06, 0.06, 1.14);
    pot(base, 3.34, 0.01, 0.29, 0.78);
    for (let i = 0; i < 4; i++) pot(base, -3.01 + 0.74 * i, 0.05, 0.084, 0.75);
    const garden = object('world', -0.93, 0.02, -1.39, [0, 3.05, 0.05]);
    house(garden);
    const stock = object('stock', -4.1, 0.04, 1.74, [-0.01, 2.75, 0]);
    tank(stock);
    const karma = object('rule', 3.25, 0.02, -1.28, [0, 2.36, 0]);
    machine(karma);
    tube(base, '#4e766d', 0.05, [
      [-3.97, 0.1, 1.47],
      [-3.76, 0.09, 0.07],
      [-2.73, 0.11, -0.32],
      [2, 0.11, -0.24],
      [3.2, 0.14, -0.83],
    ]);
    const cart = object('transfer', 3.73, 0.055, 2.4, [0.49, 1.65, 0], 0.08);
    wagon(cart);
    const journal = object('collection', 0.88, 0.05, 3.01, [0, 1.19, 0], 0.14);
    for (let x of [-0.52, 0.52]) block(journal, '#815631', 0.087, 0.9, 0.14, x, 0.46, 0);
    block(journal, maple, 1.62, 1.03, 0.125, 0, 1.16, 0, 0.04);
    block(journal, slate, 1.46, 0.85, 0.127, 0, 1.16, 0.014);
    block(journal, '#8f5136', 1.77, 0.131, 0.34, 0, 1.7, 0, 0.04);
    printed(journal, plate('FIELD NOTES', chalk, slate, 52), 1.28, 0.32, 0, 1.25, 0.081, true);
    for (let i = -1; i <= 1; i++) block(journal, chalk, 0.29, 0.16, 0.031, i * 0.395, 0.994, 0.097);
    shade(journal, 0, 0.02, 0, 2.1, 0.8);
    const floor = block(base, '#c7d4d8', 95, 0.01, 95, 0, -0.91, 0);
    floor.castShadow = false;
    for (let i = 0; i < 8; i++) block(base, '#526462', 0.284, 0.083, 0.026, -4.6 + i * 0.41, -0.45, 4.186);
    shade(base, 0, -0.89, 0, 19.5, 14, 0.65);
    for (const [x, z] of [
      [-4, -3],
      [4, -3],
      [4, 3],
      [-4, 3],
    ])
      shade(base, x, -0.888, z, 6, 4, 0.5);
  }

  function links(pairs, color) {
    for (const [i, [a, b, ca]] of pairs.entries()) {
      const c = ca || color;
      const path = line(
        base,
        c,
        Array.from({ length: 61 }, () => [0, 0, 0]),
        0.82
      );
      const pulse = dynamic(ball(base, flat(c), 0.074, 0, 0, 0, 1));
      pulse.userData.ignore = true;
      const glow = dynamic(ball(base, flat(c, 0.19), 0.15, 0, 0, 0, 1));
      glow.userData.ignore = true;
      const from = objects.get(a),
        to = objects.get(b);
      path.frustumCulled = false;
      effects.push((s) => {
        pulse.visible = glow.visible = path.visible = from.visible && to.visible;
        const start = from.position.clone(),
          end = to.position.clone();
        const orbit = place === 'lumen';
        const lift = orbit ? 1.2 : 0;
        start.y += orbit ? 0.04 : 0.12;
        end.y += orbit ? 0.04 : 0.12;
        const p1 = start.clone().lerp(end, 0.45),
          p2 = start.clone().lerp(end, 0.55);
        p1.y += lift;
        p2.y += lift;
        if (orbit) {
          p1.z += 2;
          p2.z += 2;
        } else {
          p1.z = start.z;
          p2.z = end.z;
        }
        const curve = new T.CubicBezierCurve3(start, p1, p2, end);
        const points = path.geometry.attributes.position;
        for (let j = 0; j <= 60; j++) points.setXYZ(j, ...curve.getPoint(j / 60).toArray());
        points.needsUpdate = true;
        pulse.position.copy(curve.getPoint(0.2 + ((i * 0.21 + s.day * 0.13) % 0.6)));
        glow.position.copy(pulse.position);
      });
    }
  }
  function flux() {
    const cyan = '#69f4ed',
      sea = '#2593a2',
      amber = '#ffae54',
      gray = '#4e718c',
      navy = '#142d43';
    for (let i = -14; i <= 14; i++) {
      const o = i % 5 === 0 ? 0.36 : 0.16;
      line(
        base,
        gray,
        [
          [-16, 0, i],
          [16, 0, i],
        ],
        o
      );
      line(
        base,
        gray,
        [
          [i, 0, -16],
          [i, 0, 16],
        ],
        o
      );
    }
    for (let x = -10; x <= 10; x += 2)
      for (let z = -8; z <= 8; z += 2) {
        line(
          base,
          '#9acdd6',
          [
            [x - 0.065, 0.01, z],
            [x + 0.065, 0.01, z],
            [x, 0.01, z - 0.065],
            [x, 0.01, z + 0.065],
          ],
          0.4,
          true
        );
      }
    const disc = (node, r, c = sea) => {
      cyl(node, '#091727', r, 0.13, 0, 0.1, 0, 64);
      hoop(node, flat(c), r, 0.017, 0, 0.17, 0);
      for (let i = 0; i < 40; i++) {
        const a = (i * Math.PI) / 20;
        const mark = block(
          node,
          flat(c, 0.64),
          0.016,
          0.014,
          i % 5 === 0 ? 0.18 : 0.07,
          Math.cos(a) * (r - 0.14),
          0.177,
          Math.sin(a) * (r - 0.14)
        );
        mark.rotation.y = Math.PI * 0.5 - a;
      }
    };
    const tank = object('stock', -5.32, 0.02, 1.46, [0, 3.54, 0]);
    disc(tank, 1.56, cyan);
    fluid(tank, 1.01, 3.02, 0.31, glass('#1eaccb', 0.71));
    cyl(tank, glass('#45d1d4', 0.075), 1.09, 3.2, 0, 1.9, 0, 64);
    for (let j = 0; j < 18; j++) {
      const y = 0.27 + j * 0.19;
      hoop(
        tank,
        flat(j % 4 === 0 ? cyan : sea, j % 4 === 0 ? 0.75 : 0.43),
        1.1,
        j % 4 === 0 ? 0.018 : 0.009,
        0,
        y,
        0
      );
      block(tank, flat(cyan), j % 4 === 0 ? 0.24 : 0.12, 0.021, 0.01, 0.25, y, 1.11);
    }
    for (let i = 0; i < 10; i++)
      cyl(tank, flat(sea, 0.8), 0.011, 3.3, 1.1 * Math.cos(i * 0.628), 1.88, 1.1 * Math.sin(i * 0.628), 6);
    const limit = dynamic(hoop(tank, flat(amber), 1.15, 0.035, 0, 1.32, 0));
    limit.userData.limit = true;
    effects.push((s) => (limit.position.y = 0.31 + (3.02 * (s.threshold || 160)) / 500));
    const rule = object('rule', -3.14, 0.01, -3.65, [0, 1.85, 0]);
    disc(rule, 1.24, amber);
    for (let i = 0; i < 3; i++) {
      const chip = edge(
        block(rule, i === 2 ? navy : glass('#497791', 0.42), 1.54, 0.17, 1.54, 0, 0.39 + i * 0.48, 0),
        i === 2 ? amber : gray,
        1
      );
      for (let j = -3; j <= 3; j++)
        for (let sign of [-1, 1])
          block(rule, flat(amber, 0.68), 0.07, 0.08, 0.24, j * 0.192, 0.4 + i * 0.48, sign * 0.844);
    }
    const relay = dynamic(block(rule, flat(amber), 0.63, 0.13, 0.63, 0, 1.55, 0, 0.05));
    effects.push((s) => (relay.material = flat(s.enabled ? cyan : amber)));
    const map = object('world', 0, 0.01, 0.58, [0, 0.24, 1.94], 0.12);
    edge(block(map, navy, 4.86, 0.25, 4.13, 0, 0.18, 0), sea);
    for (let j = -5; j <= 5; j++) {
      line(
        map,
        sea,
        [
          [-2.4, 0.34, j * 0.37],
          [2.4, 0.34, j * 0.37],
        ],
        0.48
      );
      line(
        map,
        sea,
        [
          [j * 0.44, 0.34, -2],
          [j * 0.44, 0.34, 2],
        ],
        0.48
      );
    }
    const levels = dynamic(group(map, 0, 0.33, 0));
    for (let x = -5; x <= 5; x++)
      for (let z = -4; z <= 4; z++) {
        const n = Math.max(
          0.11,
          0.48 + (0.51 * Math.cos(x * 0.71) + 0.31 * Math.sin(z * 0.88)) + 0.26 * rnd()
        );
        const shade = n > 0.86 ? '#1caba5' : n > 0.5 ? '#20778b' : '#14546e';
        const cell = block(levels, shade, 0.356, n, 0.33, x * 0.392, n / 2, z * 0.383);
        block(levels, flat(cyan, 0.27), 0.338, 0.019, 0.314, x * 0.392, n, z * 0.383);
      }
    effects.push((s) => (levels.scale.y = 1 + s.day * 0.06));
    for (let i = -2; i <= 2; i++) {
      const x = i * 1.1;
      line(
        map,
        cyan,
        [
          [x, 0.34, 1.8],
          [x, 1.86, 1.8],
          [x, 2.81, 0],
          [x, 1.86, -1.8],
          [x, 0.34, -1.8],
        ],
        0.74
      );
    }
    for (let z of [-1.8, 0, 1.8])
      line(
        map,
        cyan,
        [
          [-2.2, z ? 1.86 : 2.81, z],
          [2.2, z ? 1.86 : 2.81, z],
        ],
        0.79
      );
    const books = object('collection', 3.48, 0.01, -3.3, [0, 2.54, 0]);
    for (let i = 0; i < 5; i++) {
      const board = edge(
        block(books, glass('#6189e2', 0.5), 2.38, 0.075, 1.8, 0, 0.34 + i * 0.44, 0),
        '#aebfff',
        0.95
      );
      for (let j = 0; j < 3; j++)
        block(
          books,
          flat('#bcd7ff'),
          0.72 - j * 0.12,
          0.015,
          0.04,
          -0.55,
          0.39 + i * 0.44,
          -0.57 + j * 0.19
        );
      block(books, flat('#698bff'), 0.54, 0.015, 0.56, 0.64, 0.39 + i * 0.44, -0.32);
    }
    const load = object('transfer', 5.07, 0.04, 1.48, [0, 1.74, 0], -0.17);
    disc(load, 1.91);
    for (let i of [-1, 1]) {
      const x = i * 0.83;
      edge(
        block(load, glass(i < 0 ? '#d78042' : cyan, 0.22), 1.17, 1.24, 1.32, x, 0.98, 0),
        i < 0 ? amber : cyan,
        0.99
      );
      for (let j = 0; j < 3; j++)
        block(load, flat(i < 0 ? amber : cyan, 0.73), 1, 0.047, 1.11, x, 0.51 + j * 0.2, 0);
    }
    links(
      [
        ['stock', 'rule', amber],
        ['rule', 'world', amber],
        ['world', 'collection', '#a9b5fb'],
        ['world', 'transfer'],
        ['stock', 'world'],
      ],
      cyan
    );
  }

  function botanical(label = 'Basil', paper = '#fff6df') {
    return texture(512, 640, (ctx, w, h) => {
      const r = random(58);
      ctx.fillStyle = paper;
      ctx.fillRect(0, 0, w, h);
      ctx.strokeStyle = '#435f38';
      ctx.lineWidth = 3;
      ctx.beginPath();
      ctx.moveTo(176, 530);
      ctx.bezierCurveTo(286, 411, 252, 254, 270, 134);
      ctx.stroke();
      for (let i = 0; i < 9; i++) {
        const k = i / 9;
        ctx.save();
        ctx.translate(271 - 76 * k * k, 161 + 346 * k);
        ctx.rotate(i === 0 ? -0.15 : i % 2 === 0 ? -0.8 - k * 0.96 : 0.74 + k * 0.62);
        const size = 0.74 + 0.08 * i;
        ctx.scale(size, size);
        ctx.fillStyle = ['#7b9453', '#63804a', '#869750', '#496e46'][i % 4];
        ctx.beginPath();
        ctx.moveTo(0, -8);
        ctx.bezierCurveTo(-45, -41, -53, -91, 1, -157);
        ctx.bezierCurveTo(50, -106, 56, -51, 0, -8);
        ctx.fill();
        ctx.lineWidth = 1.7;
        ctx.strokeStyle = '#364e33';
        ctx.beginPath();
        ctx.moveTo(0, 0);
        ctx.lineTo(0, -141);
        ctx.stroke();
        for (let j = 0; j < 12; j++) {
          const y = -18 - j * 8;
          ctx.strokeStyle = '#e4d69588';
          ctx.lineWidth = 1;
          ctx.beginPath();
          ctx.moveTo(0, y);
          ctx.lineTo((j % 2 ? 1 : -1) * (14 + 19 * Math.sin(j * 0.31)), y - r() * 28 - 12);
          ctx.stroke();
        }
        ctx.restore();
      }
      ctx.fillStyle = '#404832';
      ctx.font = 'italic 38px Georgia,serif';
      ctx.textAlign = 'center';
      ctx.fillText(label, w / 2, 595);
    });
  }
  function keepsake() {
    hemi.intensity = 1.52;
    sun.intensity = 2.38;
    sun.color.set('#ffead0');
    rim.color.set('#fff0d8');
    sun.position.set(-8, 12, -7);
    const wood = texture(2048, 1024, (ctx, w, h) => {
      const r = random(93);
      ctx.fillStyle = '#9a5435';
      ctx.fillRect(0, 0, w, h);
      for (let j = 0; j < 7400; j++) {
        const x = r() * w - 380,
          y = r() * h,
          amp = r() ** 2 * 9;
        ctx.lineWidth = 0.45 + r() ** 4 * 3;
        ctx.strokeStyle = j % 2 ? '#ffc78318' : '#431f191a';
        ctx.beginPath();
        ctx.moveTo(x, y);
        for (let i = 0; i < 47; i++)
          ctx.lineTo(x + i * 13, y + Math.sin((x + i * 13) / 94 + y * 0.02) * amp + Math.sin(i * 0.3) * 2);
        ctx.stroke();
      }
      for (let i = 0; i < 5; i++) {
        ctx.fillStyle = '#2e160f55';
        ctx.fillRect(0, (h / 5) * i, w, 2);
        ctx.fillStyle = '#f4c48c42';
        ctx.fillRect(0, (h / 5) * i + 2, w, 1.2);
      }
      const im = ctx.getImageData(0, 0, w, h);
      for (let j = 0; j < im.data.length; j += 4) {
        let n = (r() - 0.5) * 11;
        for (let k = 0; k < 3; k++) im.data[j + k] += n;
      }
      ctx.putImageData(im, 0, 0);
    });
    wood.wrapS = wood.wrapT = T.RepeatWrapping;
    wood.repeat.set(5, 10);
    block(base, new T.MeshStandardMaterial({ map: wood, roughness: 0.95 }), 90, 0.1, 90, 0, -0.065, 0);
    const sunlight = texture(1024, 1024, (ctx, w, h) => {
      ctx.save();
      ctx.translate(512, 512);
      ctx.rotate(-0.56);
      ctx.filter = 'blur(22px)';
      ctx.fillStyle = '#331815';
      for (let i = -4; i < 5; i++) ctx.fillRect(-800, i * 230, 1600, 86);
      ctx.fillRect(-520, -800, 110, 1600);
      ctx.restore();
    });
    printed(base, sunlight, 28, 24, 0, 0.005, -1, false, true).material.opacity = 0.23;
    const book = object('collection', -0.31, 0.035, 1.26, [0, 0.34, 1.94], 0.13);
    const coverColor = '#25493d';
    shade(book, 0.13, 0.01, 0.1, 9.7, 6.85, 0.94);
    block(book, coverColor, 6.17, 0.2, 4.42, 0, 0.12, 0, 0.087);
    for (let sign of [-1, 1]) {
      const x = sign * 1.49;
      block(book, '#decca3', 2.937, 0.186, 4.17, x, 0.282, 0, 0.044);
      for (let j = 0; j < 5; j++)
        block(book, j % 2 ? '#faf0d9' : '#efe2bd', 2.94, 0.021, 4.178 - j * 0.005, x, 0.366 + j * 0.022, 0);
    }
    const leaf = botanical('Ocimum basilicum');
    printed(book, leaf, 2.85, 3.98, 1.482, 0.47, 0);
    const page = texture(580, 800, (ctx, w, h) => {
      ctx.fillStyle = '#fff6df';
      ctx.fillRect(0, 0, w, h);
      ctx.fillStyle = '#323e2d';
      ctx.font = '500 19px Mono, monospace';
      ctx.fillText('14   /   GARDEN JOURNAL', 51, 78);
      ctx.font = 'italic 62px Georgia, serif';
      ctx.fillText('Field notes', 48, 183);
      ctx.strokeStyle = '#b9af94';
      ctx.lineWidth = 1.3;
      for (let j = 0; j < 10; j++) {
        ctx.beginPath();
        ctx.moveTo(50, 287 + 46 * j);
        ctx.lineTo(530, 287 + 46 * j);
        ctx.stroke();
      }
      ctx.font = 'italic 28px Georgia, serif';
      ctx.fillStyle = '#394642';
      [
        'The first green shoots appeared',
        'after two days of rain. The basil',
        'leans toward the morning sun.',
        '',
        'The north bed dries first.',
        'Check it before watering.',
      ].forEach((s, i) => ctx.fillText(s, 50, 276 + i * 46));
      ctx.font = '500 17px Mono, monospace';
      ctx.fillText('SÃO PAULO      /      23° S', 51, 743);
    });
    printed(book, page, 2.85, 3.98, -1.48, 0.47, 0);
    // Keep the page legible at reading scale. The inspector retains the full text.
    const paper = page.image.getContext('2d');
    const cover = paper.getImageData(0, 0, 580, 800);
    let previous;
    effects.push((s) => {
      const entry = s.notes[Garden.page];
      const key = JSON.stringify(entry);
      if (previous === key) return;
      previous = key;
      paper.putImageData(cover, 0, 0);
      if (entry) {
        paper.fillStyle = '#fff6df';
        paper.fillRect(0, 0, 580, 718);
        paper.fillStyle = '#323e2d';
        paper.font = '500 19px monospace';
        paper.fillText(Garden.page + 1 + '   /   FIELD NOTES', 51, 78);
        paper.font = 'italic 58px Georgia, serif';
        paper.fillText(entry.name, 48, 183, 484);
        paper.strokeStyle = '#b9af94';
        for (let j = 0; j < 10; j++) {
          paper.beginPath();
          paper.moveTo(50, 287 + 46 * j);
          paper.lineTo(530, 287 + 46 * j);
          paper.stroke();
        }
        paper.font = 'italic 30px Georgia, serif';
        let line = '',
          row = 0;
        for (const word of entry.body.split(/\s+/)) {
          if (line && paper.measureText(line + ' ' + word).width > 480) {
            paper.fillText(line, 50, 276 + 46 * row, 480);
            line = '';
            row++;
            if (row >= 10) break;
          }
          line += (line ? ' ' : '') + word;
        }
        if (line) paper.fillText(line, 50, 276 + 46 * row, 480);
      }
      page.needsUpdate = true;
    });
    block(book, '#b36536', 0.103, 0.018, 1.32, -1.34, 0.215, 2.01);
    for (let j = 0; j < 12; j++)
      hoop(book, '#a5844d', 0.13, 0.025, 0, 0.45, -1.93 + 0.35 * j).rotation.x = 0;
    const pen = group(book, 3.32, 0.01, 0.12);
    pen.rotation.y = -0.09;
    cyl(pen, '#163a39', 0.08, 2.75, 0, 0.09, 0).rotation.x = Math.PI / 2;
    for (let z of [-1.28, -0.95, 0.98]) cyl(pen, gold, 0.088, 0.058, 0, 0.09, z).rotation.x = Math.PI / 2;
    cyl(pen, gold, 0.08, 0.23, 0, 0.09, 1.45, 16, 0.012).rotation.x = Math.PI / 2;
    const jar = object('stock', -5.06, 0.018, 0.3, [0, 1.75, 1.06], 0.08);
    shade(jar, 0, 0, 0, 4.6, 4.18, 0.92);
    cyl(jar, '#805432', 1.46, 0.12, 0, 0.075, 0, 56);
    hoop(jar, '#bb9261', 1.28, 0.028, 0, 0.142, 0);
    cyl(jar, glass('#ace4de', 0.19), 1.125, 1.97, 0, 1.14, 0, 64);
    fluid(jar, 1.088, 1.88, 0.179, glass('#228398', 0.86));
    for (let y of [0.21, 2.1]) hoop(jar, glass('#b4ede1', 0.66), 1.124, 0.045, 0, y, 0);
    tube(jar, glass('#abe0d1', 0.52), 0.103, [
      [-1.09, 1.93, 0],
      [-1.61, 1.79, 0],
      [-1.63, 0.93, 0],
      [-1.05, 0.71, 0],
    ]);
    for (let i = 0; i < 11; i++)
      block(jar, flat('#efeacb'), i % 5 === 0 ? 0.42 : 0.18, 0.019, 0.015, 0, 0.21 + i * 0.173, 1.126);
    const dial = object('rule', -3.45, 0.023, -3.39, [0, 0.85, 0.3], -0.17);
    shade(dial, 0.06, 0.007, 0.08, 4.23, 3.48, 0.86);
    block(dial, '#315349', 3.39, 0.62, 2, 0, 0.34, 0, 0.26);
    block(dial, '#b5a479', 3.2, 0.05, 1.8, 0, 0.656, 0, 0.04);
    cyl(dial, '#4b4736', 0.79, 0.125, -0.54, 0.73, 0, 56);
    const face = texture(512, 512, (ctx, w, h) => {
      ctx.translate(256, 256);
      ctx.fillStyle = '#f4e8cc';
      ctx.beginPath();
      ctx.arc(0, 0, 252, 0, Math.PI * 2);
      ctx.fill();
      for (let i = 0; i < 60; i++) {
        ctx.fillStyle = '#504230';
        ctx.fillRect(-2, -233, i % 5 ? 3 : 7, i % 5 ? 18 : 37);
        ctx.rotate(Math.PI / 30);
      }
      ctx.font = 'bold 27px Geist';
      ctx.textAlign = 'center';
      ctx.fillText('KARMA', 0, 110);
    });
    printed(dial, face, 1.55, 1.55, -0.54, 0.797, 0);
    const needle = dynamic(group(dial, -0.54, 0.813, 0));
    block(needle, '#a33617', 0.039, 0.015, 0.7, 0, 0, -0.27);
    cyl(needle, gold, 0.081, 0.035, 0, 0.018, 0);
    const knob = dynamic(group(dial, 0.894, 0.76, -0.19));
    cyl(knob, coverColor, 0.355, 0.23).userData.switch = true;
    block(knob, chalk, 0.045, 0.02, 0.24, 0, 0.12, -0.18).userData.switch = true;
    effects.push((s) => (knob.rotation.y = s.enabled ? -1.05 : 0.4));
    const light = dynamic(cyl(dial, '#ce713f', 0.112, 0.03, 0.89, 0.705, 0.47));
    effects.push((s) => {
      needle.rotation.y = 2.35 - (4.7 * s.threshold) / 500;
      light.material = flat(s.enabled ? '#9eff99' : '#e57743');
    });
    const letter = object('transfer', 5.23, 0.06, 1.38, [0, 0.34, 0.93], -0.22);
    shade(letter, 0, 0, 0, 6.55, 4.28, 0.72);
    block(letter, '#d3b477', 3.54, 0.26, 2.35, 0, 0.144, 0, 0.055);
    const flap = texture(700, 460, (ctx, w, h) => {
      ctx.fillStyle = '#ddbd84';
      ctx.fillRect(0, 0, w, h);
      ctx.strokeStyle = '#836442';
      ctx.fillStyle = '#f1d7a0';
      ctx.lineWidth = 2;
      ctx.beginPath();
      ctx.moveTo(0, 0);
      ctx.lineTo(350, 288);
      ctx.lineTo(700, 0);
      ctx.fill();
      ctx.stroke();
      ctx.font = 'italic 36px Georgia';
      ctx.fillStyle = '#51351b';
      ctx.fillText('For Lia', 52, 399);
    });
    printed(letter, flap, 3.5, 2.32, 0, 0.281, 0);
    cyl(letter, '#922f20', 0.315, 0.09, 0, 0.325, 0.182, 12);
    hoop(letter, '#b24529', 0.224, 0.031, 0, 0.373, 0.182);
    cyl(letter, '#c8573c', 0.087, 0.028, 0, 0.386, 0.182, 6);
    const mini = object('world', 2.29, 0.035, -3.12, [0, 1.65, 0], -0.09);
    shade(mini, 0, 0, 0, 6, 4, 0.86);
    block(mini, coverColor, 4.56, 0.27, 2.62, 0, 0.14, 0, 0.12);
    const greenhouse = group(mini, 0, 0.26, 0);
    greenhouse.scale.setScalar(0.7);
    house(greenhouse);
    pot(base, 6.34, 0.035, -3.85, 2.9);
    pot(base, 5.3, 0.035, -3.3, 1.47);
    for (let i = 0; i < 4; i++) {
      const s = group(base, -5.46 + i * 0.42, 0, 3.35 + rnd() * 0.6);
      s.rotation.y = rnd();
      block(s, chalk, 0.38, 0.04, 0.55, 0, 0.042, 0);
      block(s, '#52625b', 0.28, 0.01, 0.25, 0, 0.071, 0);
    }
  }
  function lumen() {
    hemi.intensity = 1.0;
    sun.position.set(-7, 9, 6);
    sun.intensity = 2.13;
    rim.intensity = 1.54;
    rim.color.set('#8b99ff');
    const earth = object('world', 0, 0.64, 0, [0, 2.65, 0]);
    const salt = random(53);
    const pixels = Float32Array.from({ length: 65536 }, () => salt() - 0.5);
    const n = (x, y) => {
      const i = Math.floor(x),
        j = Math.floor(y),
        read = (u, w) => pixels[(u & 255) + (w & 255) * 256];
      let a = x - i,
        b = y - j;
      a *= a * (3 - 2 * a);
      b *= b * (3 - 2 * b);
      return (
        (read(i, j) * (1 - a) + read(i + 1, j) * a) * (1 - b) +
        (read(i, j + 1) * (1 - a) + read(i + 1, j + 1) * a) * b
      );
    };
    function terrain(clouds) {
      return texture(1024, 512, (ctx, w, h) => {
        const pixels = ctx.createImageData(w, h);
        for (let i = 0; i < w; i++)
          for (let j = 0; j < h; j++) {
            const y = j / h,
              x = i / w;
            let q = 0;
            for (let k = 1; k <= 64; k *= 2)
              q += n(11 * x * k + 38, 5 * y * k + 6 + Math.sin(x * 22) * 0.19 * k) * Math.pow(k, -0.78);
            let col =
              y < 0.12 || y > 0.92
                ? [193, 223, 255]
                : q < -0.25
                  ? [25, 48, 108]
                  : q < -0.07
                    ? [40, 84, 159]
                    : q < 0.04
                      ? [62, 145, 186]
                      : q < 0.09
                        ? [191, 215, 164]
                        : q < 0.32
                          ? [79, 163, 132]
                          : [194, 189, 135];
            let alpha = 255;
            if (clouds) {
              col = [238, 251, 255];
              alpha = Math.min(
                230,
                Math.max(
                  0,
                  480 *
                    (n(14 * x + 15, 23 * y + Math.sin(19 * x) * 1.34) +
                      0.38 * q +
                      0.34 * n(65 * x, 55 * y + 8 * q) -
                      0.04)
                )
              );
            }
            const k = 4 * (j * w + i),
              d = salt() * 14 + q * 14;
            for (let a = 0; a < 3; a++) pixels.data[k + a] = col[a] + d;
            pixels.data[k + 3] = alpha;
          }
        ctx.putImageData(pixels, 0, 0);
      });
    }
    const globe = dynamic(
      ball(earth, new T.MeshStandardMaterial({ map: terrain(false), roughness: 0.94 }), 2.34, 0, 0, 0, 3)
    );
    const sky = dynamic(
      ball(
        earth,
        new T.MeshBasicMaterial({
          map: terrain(true),
          transparent: true,
          opacity: 0.65,
          depthWrite: false,
        }),
        2.395,
        0,
        0,
        0,
        3
      )
    );
    ball(earth, new T.MeshBasicMaterial({ color: '#779fff', side: T.BackSide }), 2.411, 0, 0, 0, 3);
    for (let i = 1; i < 6; i++)
      ball(
        earth,
        new T.MeshBasicMaterial({
          color: '#74c9ff',
          side: T.BackSide,
          transparent: true,
          opacity: 0.054,
          depthWrite: false,
        }),
        2.42 + i * 0.035,
        0,
        0,
        0,
        3
      );
    const rings = group(earth);
    rings.rotation.z = 0.22;
    for (let r of [3.08, 3.55, 4.4])
      hoop(rings, flat('#b9ccff', r === 3.55 ? 0.75 : 0.28), r, 0.009, 0, 0, 0);
    const satellite = dynamic(group(rings));
    ball(satellite, flat('#ffe4ae'), 0.176, 3.55, 0, 0, 3);
    ball(satellite, flat('#ffe4ae', 0.16), 0.29, 3.55, 0, 0, 3);
    effects.push((s) => {
      satellite.rotation.y = -0.92 - s.day * 0.59;
      globe.rotation.y = -0.87 + s.day * 0.19;
      sky.rotation.y = -0.23 + s.day * 0.17;
    });
    const globeStock = object('stock', -5.35, 0.52, 0.92, [0, 1.36, 0]);
    const liquid = dynamic(ball(globeStock, glass('#43c4ff', 0.87), 1.19, 0, 0, 0, 3));
    const geom = (liquid.geometry = liquid.geometry.clone());
    const pos = geom.attributes.position,
      unit = pos.array.slice();
    const level = dynamic(cyl(globeStock, flat('#abf7ff', 0.85), 1, 0.022, 0, 0, 0, 60));
    effects.push((s) => {
      const h = s.water / 250 - 1;
      for (let i = 0; i < pos.count; i++) pos.setY(i, Math.min(h, unit[i * 3 + 1]));
      pos.needsUpdate = true;
      geom.computeVertexNormals();
      level.position.y = 1.19 * h;
      level.scale.x = level.scale.z = 1.19 * Math.sqrt(1 - h * h);
    });
    ball(globeStock, glass('#b1e3ff', 0.135), 1.25, 0, 0, 0, 3);
    hoop(globeStock, flat('#98dfff'), 1.34, 0.022, 0, 0, 0).rotation.x = 0.15;
    for (let i = 0; i < 16; i++)
      ball(
        globeStock,
        flat('#a1eeff', 0.36),
        0.055 * rnd(),
        rnd() * 1.31 - 0.655,
        -rnd() * 0.75,
        0.3 + rnd() * 0.4,
        1
      );
    const rule = object('rule', -3.61, 2.54, -2.64, [0, 1.19, 0]);
    const gyros = dynamic(group(rule));
    for (let i = 0; i < 3; i++) {
      const ring = hoop(gyros, flat(['#cbaaff', '#fff1cb', '#a3bbff'][i]), 1.01 - i * 0.18, 0.026, 0, 0, 0);
      ring.rotation.set(0.33 + i * 0.79, i * 0.67, 0.5);
    }
    const dot = dynamic(ball(rule, flat('#fce9bb'), 0.295, 0, 0, 0, 3));
    effects.push((s) => {
      gyros.rotation.z = s.threshold / 86;
      dot.material = flat(s.enabled ? '#8effd6' : '#ffda99');
    });
    const tray = object('collection', 4.6, 2.16, -1.52, [0, 1.49, 0], -0.08);
    for (let i of [-1, 1, 0]) {
      const print = group(tray, i * 0.615, -Math.abs(i) * 0.25, -Math.abs(i) * 0.45);
      print.rotation.z = -i * 0.32;
      print.rotation.x = -0.18;
      block(print, i === 0 ? chalk : i < 0 ? '#c4eaff' : '#7399dd', 1.76, 2.25, 0.054, 0, 0, 0, 0.024);
      printed(print, botanical(['Tomato', 'Basil', 'Oregano'][i + 1]), 1.61, 2.04, 0, 0, 0.03, true, true);
    }
    const orbit = object('transfer', 4.52, -0.23, 2.55, [0, -0.64, 0], -0.13);
    for (let j of [-1, 1]) {
      const crate = group(orbit, j * 1.29, 0, 0);
      crate.rotation.y = j * 0.38;
      const c = j > 0 ? '#ffb0a4' : '#eec38e';
      edge(block(crate, glass(c, 0.51), 0.97, 0.97, 0.97), c, 0.9);
      block(crate, flat(c), 0.12, 1, 1);
      block(crate, flat(c), 1, 1, 0.12);
      hoop(crate, flat(c, 0.6), 0.9, 0.012, 0, -0.57, 0);
    }
    for (let i = -3; i <= 3; i++) ball(orbit, flat('#ffdeb9'), i === 0 ? 0.09 : 0.027, i * 0.208, 0, 0);
    links(
      [
        ['stock', 'rule'],
        ['world', 'transfer', '#ffbc94'],
        ['world', 'collection'],
      ],
      '#8deaff'
    );
  }
  ({ canopy, flux, keepsake, lumen })[place]();
  batch(base);
  for (const obj of objects.values()) batch(obj);
  shadow();
  return {
    page: -1,
    update(state) {
      for (const effect of effects) effect(state);
      shadow();
    },
    object,
    base,
  };
})();
