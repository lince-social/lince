'use strict'
function landmark(root) {
  const rng = seed(360),
    jitter = (s) => (rng() * 2 - 1) * s
  const field = new T.Group(),
    ruins = new T.Group(),
    wild = new T.Group()
  root.add(field)
  field.add(ruins, wild)
  const boulder = new T.MeshStandardMaterial({
    map: texture('lichen_rock_diff'),
    normalMap: texture('lichen_rock_nor', false),
    normalScale: new T.Vector2(0.85, 0.85),
    roughness: 0.96,
    vertexColors: true,
  })
  const pale = new T.MeshStandardMaterial({
    map: texture('mossy_rock_diff'),
    normalMap: boulder.normalMap,
    roughness: 1,
    vertexColors: true,
  })
  for (const material of [boulder, pale])
    material.onBeforeCompile = (shader) => {
      shader.fragmentShader = shader.fragmentShader.replace(
        '#include <map_fragment>',
        '#include <map_fragment>\n diffuseColor.rgb = mix(vec3(dot(diffuseColor.rgb, vec3(.25,.65,.1))), diffuseColor.rgb, .34) * vec3(1.,.985,.94);',
      )
    }
  const obstacles = []
  function stone(x, z, w, h, d, yaw, y = 0, tilt = 0, fallen = false) {
    const g = new T.BoxGeometry(
      w,
      h,
      d,
      Math.max(5, Math.floor(w * 4)),
      Math.max(6, Math.floor(h * 3)),
      Math.max(5, Math.floor(d * 4)),
    )
    const pos = g.attributes.position,
      uv = g.attributes.uv,
      colors = []
    const b = Math.min(0.26, w * 0.23, d * 0.26, h * 0.31),
      half = new V(w / 2 - b, h / 2 - b, d / 2 - b),
      low = half.clone().negate()
    const phase = rng() * 11,
      light = 0.75 + rng() * 0.37,
      grey = rng() > 0.32
    const grain = (x, y, z) =>
      Math.sin(y * 3.2 + x * 4 + phase) * Math.sin(x * 2 - z * 4 + phase) +
      0.42 * Math.sin(7 * z + phase + 8 * y - 6 * x)
    for (let i = 0; i < pos.count; i++) {
      let p = new V().fromBufferAttribute(pos, i)
      const { x, y, z } = p,
        t = y / h + 0.5
      const q = p.clone().clamp(low, half)
      const n = p.sub(q).normalize()
      p = q.addScaledVector(n, b * (0.77 + 0.18 * grain(x, y, z)))
      p.x +=
        0.065 * Math.sin(y * 1.8 + phase) +
        0.047 * grain(z, x, y) -
        0.052 * t * x
      p.z += 0.05 * grain(y, z, x) + 0.064 * Math.sin(y * 2 + phase)
      p.y +=
        Math.min(0.21, h * 0.1) *
        (0.35 * grain(x, y, z) + 0.64 * Math.cos(1.5 * x + phase + z))
      pos.setXYZ(i, ...p.toArray())
      const face =
        Math.abs(g.attributes.normal.getX(i)) > 0.5
          ? 0
          : Math.abs(g.attributes.normal.getY(i)) > 0.5
            ? 1
            : 2
      uv.setXY(
        i,
        (face === 0 ? z : x) * 0.34 + phase,
        (face === 1 ? z : y) * 0.34 + phase * 0.42,
      )
      const v =
        light *
        clamp(0.5 + t * 1.05, 0.41, 1.2) *
        (0.88 + 0.12 * grain(x * 0.6, y * 0.7, z * 0.7)) *
        (grey ? 2.55 : 0.89)
      colors.push(v * 1.04, v * 1.1, v * 1.13)
    }
    g.setAttribute('color', new T.Float32BufferAttribute(colors, 3))
    g.computeVertexNormals()
    const m = new T.Mesh(g, grey ? boulder : pale)
    m.castShadow = m.receiveShadow = true
    m.position.set(x, y + h * 0.5 - 0.09, z)
    m.rotation.order = 'YXZ'
    m.rotation.set(jitter(0.038), yaw, tilt + jitter(0.027))
    ruins.add(m)
    if (y < 0.5 && !fallen)
      obstacles.push({ x, z, w: w * 0.47, d: d * 0.48, yaw })
  }
  const standing = new Set([
    0, 1, 2, 3, 4, 5, 6, 7, 8, 10, 11, 13, 14, 15, 16, 19, 20, 22, 24, 27, 28,
    29,
  ])
  const caps = new Set([0, 1, 2, 4, 5, 14])
  for (let i = 0; i < 30; i++) {
    let a = (i * tau) / 30 + 0.08
    if (standing.has(i))
      stone(
        15 * Math.sin(a),
        15 * Math.cos(a),
        2.11 + jitter(0.32),
        4.21 + jitter(0.14),
        1.26 + jitter(0.2),
        a,
        0,
        i === 22 ? 0.32 : 0,
      )
    else if (i % 3 !== 0)
      stone(
        14 * Math.sin(a),
        14 * Math.cos(a),
        1.74,
        0.64,
        4.23,
        a + 0.3,
        0,
        0,
        true,
      )
    if (caps.has(i)) {
      a += pi / 30
      stone(14.94 * Math.sin(a), 14.94 * Math.cos(a), 3.31, 0.93, 1.38, a, 4.09)
    }
  }
  for (let i = 0; i < 5; i++) {
    const a = pi + (i - 2) * 0.97,
      h = 6.65 - 0.57 * Math.abs(2 - i),
      r = 7.4
    for (let k of [-1, 1]) {
      if (i === 2 && k < 0) continue
      stone(
        Math.sin(a) * r + Math.cos(a) * 1.19 * k,
        Math.cos(a) * r - Math.sin(a) * 1.19 * k,
        2.15 + jitter(0.15),
        h,
        1.56,
        a,
        0,
        0,
      )
    }
    if (i !== 2 && i !== 0)
      stone(Math.sin(a) * r, Math.cos(a) * r, 4.58, 1.04, 1.69, a, h - 0.11)
  }
  for (let i = 0; i < 42; i++) {
    const a = i * 2.4,
      r = i % 2 ? 10.1 : 5.1
    stone(
      Math.sin(a) * r,
      Math.cos(a) * r,
      0.48 + rng() * 0.6,
      0.45 + rng() * 1.83,
      0.73,
      a,
      0,
      jitter(0.31),
      true,
    )
  }
  let ground
  const grass = texture('grass_ground_diff')
  const floorInk = new T.MeshLambertMaterial({ map: grass, vertexColors: true })
  const layout = (x, z) =>
    Math.sin(x * 0.3 + Math.sin(z * 0.26)) * 0.025 +
    Math.sin(z * 0.37) * 0.026 +
    0.016 * Math.cos((x + z) * 0.65)
  const relief = (x, z) =>
    layout(x, z) +
    smooth(26, 94, Math.hypot(x, z)) *
      (0.46 * Math.sin(z * 0.051) + 0.4 * Math.cos(x * 0.082) - 0.16) -
    smooth(102, 144, Math.hypot(x, z)) * 0.9
  function groundAt(x, z) {
    return relief(x, z) + delta(offset(site, x, z))
  }
  function floor() {
    if (ground) {
      field.remove(ground)
      ground.geometry.dispose()
    }
    const g = new T.PlaneGeometry(296, 296, 340, 340).rotateX(-pi / 2),
      p = g.attributes.position,
      uv = g.attributes.uv,
      colors = []
    for (let i = 0; i < p.count; i++) {
      const x = p.getX(i),
        z = p.getZ(i),
        r = Math.hypot(x, z),
        y = groundAt(x, z)
      p.setY(i, y)
      const v =
        0.8 +
        0.1 * Math.sin(x * 0.3 + z * 0.18) +
        0.15 * Math.sin(x * 0.61 - z * 0.25) +
        0.035 * Math.sin(23 * x)
      const path =
        (1 - smooth(0.4, 1.86, Math.abs(r - 21.6))) * 0.63 +
        (1 - smooth(0.5, 2, Math.abs(x + 10 + 0.55 * Math.sin(z * 0.6)))) *
          smooth(18, 26, z) *
          0.64
      const hole = clamp(-y * 1.7, 0, 1)
      colors.push(
        (1.15 + path * 0.34) * v,
        (2.01 - path - 0.98 * hole) * v,
        (0.93 - path * 0.32) * v,
      )
      uv.setXY(i, x * 0.16, z * 0.16)
    }
    g.setAttribute('color', new T.Float32BufferAttribute(colors, 3))
    g.computeVertexNormals()
    ground = new T.Mesh(g, floorInk)
    ground.receiveShadow = true
    ground.name = 'Meadow'
    field.add(ground)
  }
  floor()
  const hedges = []
  const treeNoise = seed(5984)
  for (let n = 0; n < 170; n++) {
    const x = jitter(1),
      a = n * 2.4,
      d = 109 + jitter(23),
      h = 1.5 + rng() ** 3 * 7
    if (Math.sin(a * 4) < -0.55) continue
    hedges.push([Math.sin(a) * d, Math.cos(a) * d, h, x])
  }
  const trees = new T.InstancedMesh(
    new T.IcosahedronGeometry(1, 1),
    new T.MeshLambertMaterial(),
    hedges.length * 12,
  )
  const mat = new M(),
    color = new T.Color()
  let k = 0
  for (const [x, z, h] of hedges) {
    for (let j = 0; j < 12; j++) {
      let w = h * (j ? 0.21 + treeNoise() * 0.2 : 0.49)
      mat
        .makeScale(w, h * (j ? 0.5 : 0.69), w)
        .setPosition(
          x + (j ? jitter(0.44 * h) : 0),
          j ? h * (0.27 + 0.55 * treeNoise()) : h * 0.53,
          z + jitter(0.2 * h),
        )
      trees.setMatrixAt(k, mat)
      trees.setColorAt(
        k++,
        color.setRGB(
          0.041 + rng() * 0.044,
          0.088 + rng() * 0.062,
          0.029 + rng() * 0.022,
        ),
      )
    }
  }
  wild.add(trees)
  let blades
  function tufts() {
    if (blades) {
      wild.remove(blades)
      blades.geometry.dispose()
      blades.material.dispose()
    }
    const rnd = seed(853),
      pos = [],
      colors = []
    const clearings = state.pins
      .filter((p) => p.kind === 'room' && meters(site, p) < 66)
      .map((p) => local(p, site))
    for (let i = 0; i < 26600; i++) {
      const a = rnd() * tau,
        d = Math.sqrt(rnd()) * 30,
        x = -9 + Math.sin(a) * d,
        z = 30 + Math.cos(a) * d
      if (
        Math.abs(x + 10 + 0.55 * Math.sin(z * 0.6)) < 1.24 &&
        z > 24 &&
        rnd() < 0.95
      )
        continue
      const h =
          (0.06 + rnd() * 0.23) * (0.68 + 0.32 * Math.cos(x * 2.5 + z * 1.6)),
        y = groundAt(x, z) - 0.025
      const g = 0.19 + rnd() * 0.28
      const hidden = clearings.some((p) => Math.hypot(p.x - x, p.z - z) < 4)
      for (let j = 0; j < 3; j++) {
        const dx = rnd() * 0.08 - 0.04,
          dz = rnd() * 0.08 - 0.04
        if (hidden) continue
        pos.push(
          x + dx - 0.014,
          y,
          z + dz,
          x + dx + 0.014,
          y,
          z + dz + 0.014,
          x + dx * 2 + 0.03,
          y + h,
          z + dz * 2,
        )
        colors.push(
          g * 0.34,
          g * 0.54,
          0.03,
          g * 0.34,
          g * 0.54,
          0.03,
          g * 0.89,
          g * 1.2,
          0.11,
        )
      }
    }
    const g = new T.BufferGeometry()
    g.setAttribute('position', new T.Float32BufferAttribute(pos, 3))
    g.setAttribute('color', new T.Float32BufferAttribute(colors, 3))
    blades = new T.Mesh(
      g,
      new T.MeshBasicMaterial({ vertexColors: true, side: T.DoubleSide }),
    )
    wild.add(blades)
  }
  tufts()
  function update(distance) {
    const d = meters(state.scale, site)
    field.visible =
      d < Math.min(4500, distance + 210) && state.scale.clear < 4000
    if (!field.visible) return
    place(field, site, Tiles.height(site, undefined, undefined, true) + 0.27)
    const s = state.style
    ruins.visible = s.stone
    ground.visible = s.meadow
    wild.visible = s.meadow && d < 360 && state.scale.clear < 450
    blades.visible = d < 100 && state.scale.clear < 58
  }
  function floorHeight(p) {
    const terrain = Tiles.floor(p)
    if (!state.style.meadow || meters(site, p) > 211) return terrain
    const { x, z } = local(p, site)
    if (Math.max(Math.abs(x), Math.abs(z)) >= 148) return terrain
    const u = (x / 296 + 0.5) * 340,
      v = (z / 296 + 0.5) * 340
    const idx = Math.floor(v) * 341 + Math.floor(u),
      dx = u % 1,
      dz = v % 1
    const pos = ground.geometry.attributes.position
    const groundY =
      dx + dz <= 1
        ? pos.getY(idx) * (1 - dx - dz) +
          pos.getY(idx + 1) * dx +
          pos.getY(idx + 341) * dz
        : pos.getY(idx + 342) * (dx + dz - 1) +
          pos.getY(idx + 1) * (1 - dz) +
          pos.getY(idx + 341) * (1 - dx)
    const meadow =
      Tiles.height(site, undefined, undefined, true) + 0.27 + groundY
    return Math.hypot(x, z) < 95 ? meadow : Math.max(meadow, terrain)
  }
  function avoid(p) {
    if (!state.style.stone || meters(site, p) > 21) return p
    const v = local(p, site)
    for (let b of obstacles) {
      let c = Math.cos(b.yaw),
        s = Math.sin(b.yaw),
        dx = v.x - b.x,
        dz = v.z - b.z
      let x = dx * c - dz * s,
        z = dx * s + dz * c,
        w = b.w + 0.28,
        d = b.d + 0.28
      if (Math.abs(x) < w && Math.abs(z) < d) {
        if (w - Math.abs(x) < d - Math.abs(z)) x = Math.sign(x || 1) * w
        else z = Math.sign(z || 1) * d
        v.x = b.x + x * c + z * s
        v.z = b.z - x * s + z * c
      }
    }
    return offset(site, v.x, v.z)
  }
  return {
    update,
    avoid,
    floorHeight,
    tufts,
    stones: () => (field.visible && ruins.visible ? ruins : null),
    edit() {
      floor()
      tufts()
    },
    floor: () => ground,
  }
}
