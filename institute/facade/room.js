'use strict'
const Room = (() => {
  const half = 2.6,
    post = 0.88,
    radius = 0.24
  const walls = [
    [-half, 0, 0.16, 5.36],
    [half, 0, 0.16, 5.36],
    [0, -half, 5.04, 0.16],
    [-1.7, half, 1.64, 0.16],
    [1.7, half, 1.64, 0.16],
  ]
  function reset(room) {
    room.angle = room.spin = 0
    room.ball = { x: 0.12, z: 0, vx: 0, vz: 0, rollX: 0, rollZ: 0 }
  }
  function localPoint(p, room) {
    const { x, z } = local(p, room),
      c = Math.cos(room.bearing),
      s = Math.sin(room.bearing)
    return { x: x * c + z * s, z: z * c - x * s }
  }
  function point(room, x, z) {
    const c = Math.cos(room.bearing),
      s = Math.sin(room.bearing)
    return offset(room, x * c - z * s, z * c + x * s)
  }
  function entrance(room) {
    return { ...start(), ...point(room, 0, 7), yaw: room.bearing, pitch: -0.15 }
  }
  function create(p) {
    const room = {
      kind: 'room',
      text: 'Pinned room',
      id: uid(),
      from: 'scale',
      ...p,
      bearing: state.scale.yaw,
    }
    const heights = [Globe.floor(p)]
    for (const x of [-half, half])
      for (const z of [-half, half])
        heights.push(Globe.floor(point(room, x, z)))
    if (Math.max(...heights) - Math.min(...heights) > 0.6) {
      toast('Choose a more level patch of ground')
      return
    }
    if (
      activeItems().some(
        (o) => meters(o, p) < (o.kind === 'room' ? 7.6 : 3.8 + (o.radius || 0)),
      ) ||
      (state.style.stone && meters(site, p) < 21)
    ) {
      toast('Choose an open patch clear of stones and other objects')
      return
    }
    room.height = Math.max(...heights) + 0.09
    reset(room)
    return room
  }
  function build() {
    const g = new T.Group(),
      door = new T.Group()
    const wood = 0x99512d,
      trim = 0x402e2a,
      plaster = 0xe7deca,
      brass = 0xffc56d,
      paint = 0x206060
    function box(x, y, z, w, h, d, color, parent = g) {
      const m = new T.Mesh(
        new T.BoxGeometry(w, h, d),
        new T.MeshLambertMaterial({ color }),
      )
      m.position.set(x, y, z)
      m.castShadow = m.receiveShadow = true
      parent.add(m)
    }
    box(0, -0.47, 0, 5.52, 0.91, 5.52, 0x524743)
    for (let i = 0; i < 18; i++)
      box(
        0,
        -0.015,
        (i - 8.5) * 0.3,
        5.4,
        0.03,
        0.295,
        [0xb47f55, 0xc89668, 0xc48a5e, 0xc39265][i % 4],
      )
    for (const [x, z, w, d] of walls) {
      box(x, 1.37, z, w, 2.74, d, plaster)
      for (const h of [0.08, 2.74]) box(x, h, z, w + 0.03, 0.16, d + 0.04, trim)
    }
    for (const s of [-1, 1]) {
      box(s * (post + 0.06), 1.3, half, 0.12, 2.6, 0.24, wood)
      box(s * half, 1.37, half, 0.22, 2.78, 0.22, trim)
      box(s * half, 1.37, -half, 0.22, 2.78, 0.22, trim)
      for (let i = 0; i < 5; i++)
        box(s * (1.2 + i * 0.25), 1.36, half + 0.09, 0.05, 2.54, 0.05, wood)
    }
    box(0, 2.565, half, post * 2, 0.35, 0.16, plaster)
    box(0, 2.37, half, post * 2 + 0.24, 0.1, 0.24, wood)
    box(0, 2.74, half, post * 2, 0.16, 0.2, trim)
    box(0, 0.055, half, post * 2, 0.11, 0.19, wood)
    door.position.set(-post, 0, half)
    g.add(door)
    box(post, 0.66, 0, 1.73, 1.04, 0.085, paint, door)
    box(post, 2.18, 0, 1.73, 0.24, 0.085, paint, door)
    for (const x of [0.1, post, 1.66])
      box(x, 1.62, 0, 0.17, 0.88, 0.085, paint, door)
    for (const side of [-1, 1]) {
      box(1.48, 1.03, side * 0.075, 0.26, 0.05, 0.08, brass, door)
      for (let i = 0; i < 8; i++)
        box(
          0.14 + 0.21 * i,
          0.57,
          side * 0.044,
          0.018,
          0.74,
          0.006,
          0x123e40,
          door,
        )
    }
    const ball = new T.Mesh(
      new T.SphereGeometry(radius, 32, 20),
      new T.MeshStandardMaterial({ color: 0xf26019, roughness: 0.42 }),
    )
    ball.castShadow = true
    for (const side of [-1, 1]) {
      const stripe = new T.Mesh(
        new T.TorusGeometry(radius * 0.95, 0.011, 8, 36),
        new T.MeshLambertMaterial({ color: 0xfff0bd }),
      )
      stripe.position.z = side * 0.071
      ball.add(stripe)
    }
    g.add(ball)
    g.userData = { door, ball }
    return g
  }
  function sync(g, room) {
    const b = room.ball
    g.rotateY(-room.bearing)
    g.userData.door.rotation.y = room.angle
    g.userData.ball.position.set(b.x, radius, b.z)
    g.userData.ball.rotation.set(b.rollX, 0, b.rollZ)
  }
  function floor(p, ground) {
    for (const room of state.pins) {
      if (room.kind !== 'room' || meters(p, room) > 4) continue
      const a = localPoint(p, room)
      if (Math.max(Math.abs(a.x), Math.abs(a.z)) < 2.76)
        ground = Math.max(ground, room.height)
    }
    return ground
  }
  function avoid(p) {
    for (const room of state.pins) {
      if (room.kind !== 'room' || meters(p, room) > 8) continue
      const a = localPoint(state.scale, room),
        b = localPoint(p, room)
      const steps = clamp(
        Math.ceil(Math.hypot(b.x - a.x, b.z - a.z) / 0.16),
        1,
        64,
      )
      const dx = (b.x - a.x) / steps,
        dz = (b.z - a.z) / steps
      for (let i = 0; i < steps; i++) {
        a.x += dx
        a.z += dz
        for (const [x, z, w, d] of walls) {
          const vx = a.x - clamp(a.x, x - w / 2, x + w / 2),
            vz = a.z - clamp(a.z, z - d / 2, z + d / 2)
          const r = Math.hypot(vx, vz)
          if (r > 0 && r < 0.28) {
            a.x += vx * (0.28 / r - 1)
            a.z += vz * (0.28 / r - 1)
          }
        }
      }
      p = point(room, a.x, a.z)
    }
    return p
  }
  function integrate(room, x, z, dt) {
    const b = room.ball
    room.spin -= (room.angle * 4 + room.spin * 2.8) * dt
    room.angle = clamp(room.angle + room.spin * dt, -1.72, 1.72)
    const dx = x + post,
      dz = z - half,
      c = Math.cos(room.angle),
      s = Math.sin(room.angle)
    const arm = c * dx - s * dz,
      normal = s * dx + c * dz
    if (arm > 0 && arm < 2 * post + 0.22 && Math.abs(normal) < 0.34) {
      const turn =
        ((Math.sign(normal) || 1) * (0.34 - Math.abs(normal))) /
        Math.max(0.3, arm)
      room.angle = clamp(room.angle + turn, -1.72, 1.72)
      room.spin = clamp(room.spin + turn * 5, -3, 3)
    }
    const dist = Math.hypot(b.x - x, b.z - z)
    if (dist > 0 && dist < 0.28 + radius) {
      const nx = (b.x - x) / dist,
        nz = (b.z - z) / dist
      const penetration = 0.28 + radius - dist,
        speed = clamp(penetration / dt, 0, 4.5)
      const impulse = Math.max(0, 1.18 * speed - b.vx * nx - b.vz * nz)
      b.x += nx * penetration
      b.z += nz * penetration
      b.vx += nx * impulse
      b.vz += nz * impulse
    }
    const drag = Math.exp(-1.22 * dt)
    b.vx *= drag
    b.vz *= drag
    b.x += b.vx * dt
    b.z += b.vz * dt
    b.rollX += (b.vz * dt) / radius
    b.rollZ -= (b.vx * dt) / radius
    const bound = half - radius - 0.08
    for (const k of ['x', 'z'])
      if (Math.abs(b[k]) > bound) {
        b[k] = clamp(b[k], -bound, bound)
        b['v' + k] = -Math.sign(b[k]) * Math.abs(b['v' + k]) * 0.65
      }
    if (Math.abs(room.angle) + Math.abs(room.spin) < 0.002)
      room.spin = room.angle = 0
    if (Math.hypot(b.vx, b.vz) < 0.006) b.vx = b.vz = 0
  }
  function step(before, dt) {
    if (!dt) return false
    let moving = false
    for (const room of state.pins) {
      if (room.kind !== 'room' || meters(room, state.scale) > 65) continue
      const a = localPoint(before, room),
        b = localPoint(state.scale, room)
      const steps = clamp(
        Math.ceil(Math.max(dt * 90, Math.hypot(b.x - a.x, b.z - a.z) / 0.09)),
        1,
        90,
      )
      for (let i = 1; i <= steps; i++)
        if (state.scale.mode === 'Walk' && state.scale.clear < 0.4)
          integrate(
            room,
            mix(a.x, b.x, i / steps),
            mix(a.z, b.z, i / steps),
            dt / steps,
          )
        else integrate(room, 20, 20, dt / steps)
      if (room.spin || room.angle || room.ball.vx || room.ball.vz) moving = true
    }
    return moving
  }
  return { build, create, reset, entrance, sync, floor, avoid, step }
})()
