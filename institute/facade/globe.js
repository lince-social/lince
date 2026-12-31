'use strict'
const Globe = (() => {
  const scene = new T.Scene(),
    planet = new T.Group(),
    haze = new T.Fog(0xcad5e1),
    camera = new T.PerspectiveCamera(61, 1, 0.055, 1e9)
  const sun = new T.DirectionalLight(0xffe8c5, 2.15),
    skyLight = new T.HemisphereLight(0xe1edff, 0xd4bea3, 1.36)
  const screen = new V(),
    sightRay = new T.Raycaster(),
    pickRay = new T.Raycaster()
  let renderer,
    distance = 5000,
    land,
    sky,
    stars,
    ring,
    readyToDraw = false,
    cursor = null
  const objects = new Map()
  let clearings = ''
  function init() {
    renderer = new T.WebGLRenderer({
      canvas: $('earth'),
      antialias: true,
      logarithmicDepthBuffer: true,
      alpha: false,
      powerPreference: 'high-performance',
    })
    renderer.shadowMap.enabled = true
    renderer.shadowMap.type = T.PCFSoftShadowMap
    scene.background = new T.Color(0x060914)
    scene.add(planet, sun, skyLight, sun.target)
    sun.castShadow = true
    Object.assign(sun.shadow.camera, {
      left: -45,
      right: 45,
      top: 45,
      bottom: -45,
      near: 0.1,
      far: 220,
    })
    sun.shadow.camera.updateProjectionMatrix()
    sun.shadow.mapSize.set(1536, 1536)
    sun.shadow.bias = -0.00019
    sun.shadow.normalBias = 0.018
    const sphere = new T.SphereGeometry(R - 360, 256, 160)
    const globe = new T.Mesh(
      sphere,
      new T.MeshBasicMaterial({ map: texture('globe') }),
    )
    globe.rotation.y = -pi / 2
    planet.add(globe)
    sky = new T.Mesh(
      new T.SphereGeometry(600000, 64, 36),
      new T.MeshBasicMaterial({
        map: texture('sky'),
        side: T.BackSide,
        depthWrite: false,
        fog: false,
        transparent: true,
      }),
    )
    sky.rotation.y = -0.3
    sky.position.y = 0
    sky.renderOrder = -2
    scene.add(sky)
    const skyDots = [],
      rng = seed(65)
    for (let i = 0; i < 5500; i++) {
      const z = rng() * 2 - 1,
        a = rng() * tau,
        r = Math.sqrt(1 - z * z)
      skyDots.push(r * Math.sin(a) * 7e8, z * 7e8, r * Math.cos(a) * 7e8)
    }
    const g = new T.BufferGeometry()
    g.setAttribute('position', new T.Float32BufferAttribute(skyDots, 3))
    stars = new T.Points(
      g,
      new T.PointsMaterial({
        size: 1.55,
        sizeAttenuation: false,
        color: 0xd7deff,
        transparent: true,
        fog: false,
      }),
    )
    scene.add(stars)
    land = landmark(planet)
    ring = new T.Mesh(
      new T.TorusGeometry(1, 0.018, 6, 72).rotateX(pi / 2),
      new T.MeshBasicMaterial({
        color: 0xf2c0ff,
        transparent: true,
        opacity: 0.91,
        depthWrite: false,
      }),
    )
    ring.renderOrder = 99
    ring.visible = false
    planet.add(ring)
    readyToDraw = true
    resize()
  }
  function resize() {
    if (!renderer) return
    renderer.setPixelRatio(Math.min(1.65, devicePixelRatio))
    renderer.setSize(innerWidth, innerHeight, false)
    camera.aspect = innerWidth / innerHeight
    camera.updateProjectionMatrix()
  }
  function portal() {
    const g = new T.Group(),
      rand = seed(135)
    const add = (geo, m, y) => {
      let o = new T.Mesh(geo, m)
      o.position.y = y
      g.add(o)
      return o
    }
    function lit(color, opacity = 1) {
      return new T.MeshBasicMaterial({
        color,
        transparent: true,
        opacity,
        depthWrite: false,
        side: T.DoubleSide,
      })
    }
    const dark = new T.MeshStandardMaterial({
      color: 0x262239,
      roughness: 0.62,
      metalness: 0.26,
    })
    const top = new T.MeshStandardMaterial({ color: 0x635a89, roughness: 0.32 })
    add(new T.CylinderGeometry(1, 1.04, 0.113, 48), dark, 0.012)
    add(new T.CylinderGeometry(0.895, 0.895, 0.022, 48), top, 0.08)
    for (let [r, t, y, c] of [
      [1, 0.013, 0.038, 0xb097ff],
      [0.96, 0.016, 0.079, 0xf8eaff],
      [0.92, 0.023, 0.074, 0x9753ff],
      [0.74, 0.006, 0.095, 0xd6c1ff],
      [0.36, 0.004, 0.096, 0xc692ff],
    ]) {
      add(new T.TorusGeometry(r, t, 6, 72).rotateX(pi / 2), lit(c), y)
    }
    for (let i = 0; i < 16; i++) {
      let a = (tau * i) / 16,
        m = add(new T.BoxGeometry(0.024, 0.01, 0.098), lit(0xcfbeff), 0.095)
      m.position.x = 0.83 * Math.sin(a)
      m.position.z = 0.83 * Math.cos(a)
      m.rotation.y = a
    }
    const sheet = canvas(128),
      ctx = sheet.getContext('2d'),
      grad = ctx.createLinearGradient(0, 0, 0, 128)
    grad.addColorStop(0, '#9d60ff00')
    grad.addColorStop(0.78, '#a178fc12')
    grad.addColorStop(0.96, '#9c5df955')
    grad.addColorStop(1, '#eee2ffb0')
    ctx.fillStyle = grad
    ctx.fillRect(0, 0, 128, 128)
    let shell = lit(0xffffff)
    shell.map = new T.CanvasTexture(sheet)
    shell.blending = T.AdditiveBlending
    add(new T.CylinderGeometry(0.98, 0.98, 0.92, 64, 1, true), shell, 0.55)
    const glints = new T.Group()
    g.add(glints)
    for (let i = 0; i < 62; i++) {
      const a = rand() * tau,
        l = 0.18 + rand() * 0.78,
        r = rand() * 0.009 + 0.004
      const pt = new T.Mesh(
        new T.IcosahedronGeometry(r, 0),
        lit(i % 2 ? 0xf5efff : 0xc7baff),
      )
      pt.position.set(Math.sin(a) * l, rand(), Math.cos(a) * l)
      pt.userData.amp = rand() * 0.55 + 0.65
      glints.add(pt)
    }
    g.userData.glints = glints
    return g
  }
  function pin() {
    const g = new T.Group()
    const pole = new T.Mesh(
      new T.CylinderGeometry(0.025, 0.03, 1.6, 8),
      new T.MeshLambertMaterial({ color: 0x473952 }),
    )
    pole.position.y = 0.8
    g.add(pole)
    const gem = new T.Mesh(
      new T.IcosahedronGeometry(0.14, 0),
      new T.MeshBasicMaterial({ color: 0xffdb94 }),
    )
    gem.position.y = 1.61
    g.add(gem)
    return g
  }
  function sync() {
    const footprint = state.pins
      .filter((p) => p.kind === 'room')
      .map((p) => p.id)
      .join()
    if (footprint !== clearings) {
      land.tufts()
      clearings = footprint
    }
    for (const [item, o] of objects)
      if (!activeItems().includes(item)) {
        planet.remove(o)
        objects.delete(item)
        o.traverse((m) => {
          if (m.isMesh) {
            m.geometry.dispose()
            m.material.map?.dispose()
            m.material.dispose()
          }
        })
      }
    if (!earth()) return
    for (const item of activeItems())
      if (!objects.has(item)) {
        const o = item.dest
          ? portal()
          : item.kind === 'room'
            ? Room.build()
            : pin()
        objects.set(item, o)
        planet.add(o)
      }
  }
  function inRange(p) {
    const view = state.scale
    return (
      view.mode === 'Orbit' ||
      meters(view, p) < Math.min(distance, 15000, 110 + view.clear * 1.85)
    )
  }
  function inSight(p, h) {
    if (!inRange(p)) return false
    if (state.scale.mode === 'Orbit') return true
    const a = unit(state.scale).multiplyScalar(R + camera.position.y)
    const b = unit(p).multiplyScalar(R + (h ?? floor(p) + 0.28))
    const direction = b.clone().sub(a).applyQuaternion(planet.quaternion)
    sightRay.far = direction.length() - 0.02
    sightRay.set(camera.position, direction.normalize())
    const stones = land.stones()
    if (stones && sightRay.intersectObject(stones).length) return false
    for (const [item, o] of objects)
      if (
        item !== p &&
        item.kind === 'room' &&
        o.visible &&
        sightRay.intersectObject(o).length
      )
        return false
    const distance = meters(state.scale, p)
    const samples = clamp(Math.ceil(distance / 0.8), 4, 80)
    const v = new V()
    for (let i = 1; i < samples; i++) {
      v.lerpVectors(a, b, i / samples)
      if (v.length() - R < floor(at(v)) - 0.025) return false
    }
    return true
  }
  function project(p, h, limit = 1.1) {
    if (!inRange(p)) return null
    screen
      .copy(unit(p))
      .multiplyScalar(R + (h ?? floor(p)))
      .applyQuaternion(planet.quaternion)
    screen.y -= R
    screen.project(camera)
    return screen.z > 1 ||
      screen.z < 0 ||
      Math.abs(screen.x) > limit ||
      Math.abs(screen.y) > limit
      ? null
      : [((screen.x + 1) * innerWidth) / 2, ((1 - screen.y) * innerHeight) / 2]
  }
  function floor(p) {
    return Room.floor(p, land.floorHeight(p))
  }
  function pick(x, y, sea = false) {
    pickRay.setFromCamera(
      { x: (x * 2) / innerWidth - 1, y: 1 - (y * 2) / innerHeight },
      camera,
    )
    const ray = pickRay.ray,
      origin = ray.origin.clone().add(new V(0, R, 0)),
      b = origin.dot(ray.direction)
    if (b >= 0) return null
    let radius = sea ? R : R + floor(state.scale),
      p
    for (let i = 0; i < (sea ? 1 : 7); i++) {
      const k = b * b + radius ** 2 - origin.lengthSq()
      if (k < 0) return null
      const t = -b - Math.sqrt(k)
      p = at(
        origin
          .clone()
          .addScaledVector(ray.direction, Math.max(0, t))
          .applyQuaternion(planet.quaternion.clone().invert()),
      )
      radius = R + floor(p)
    }
    return p
  }
  function draw(time) {
    if (!readyToDraw || !earth()) return
    let p = state.scale,
      eye = 1.68 + p.clear,
      light = 1 - smooth(8000, 92000, eye)
    planet.quaternion.copy(frame(p).invert())
    planet.position.y = -R
    let h = floor(p)
    camera.position.set(0, eye + h, 0)
    camera.rotation.order = 'YXZ'

    camera.rotation.set(p.pitch, -p.yaw, 0)
    camera.near = clamp(eye * 0.001, 0.04, 4e5)
    camera.updateProjectionMatrix()
    camera.updateMatrixWorld()
    sky.position.copy(camera.position)
    sky.position.y -= 12500
    sky.visible = light > 0
    sky.material.opacity = light
    stars.visible = light < 1
    stars.material.opacity = 1 - light
    stars.position.copy(camera.position)
    const automatic = Math.max(5000, Math.min(80000, 2000 + 14 * h), 12 * eye)
    const footprint =
      eye * Math.tan((camera.fov * rad) / 2) * Math.hypot(1, camera.aspect)
    distance = Math.max(state.style.viewDistance || automatic, footprint * 1.1)
    scene.fog = state.style.fog && light > 0 ? haze : null
    if (scene.fog) {
      haze.near = Math.hypot(eye, distance * 0.35)
      haze.far = Math.hypot(eye, distance / light)
    }
    const near = meters(site, p) < 120 && eye < 85 && state.style.stone
    if (near) {
      const center = unit(site)
        .multiplyScalar(R + floor(site))
        .applyQuaternion(planet.quaternion)
      center.y -= R
      sun.target.position.copy(center)
    } else sun.target.position.set(0, h, 0)
    sun.position.copy(sun.target.position).add(new V(-62, 51, 32))
    sun.castShadow = near
    sun.intensity = near ? 2.45 : 1.65
    skyLight.intensity = near ? 1.35 : 1.96
    land.update(distance)
    Tiles.update(planet, camera, time, distance)
    camera.position.y = eye + floor(p)
    camera.updateMatrixWorld()
    for (const [item, o] of objects) {
      const a = item.height ?? floor(item),
        room = item.kind === 'room',
        r = item.radius || 1
      o.visible = meters(p, item) < 1800 && eye < 700 && inRange(item)
      place(o, item, room ? a : a + 0.055)
      o.scale.setScalar(r)
      if (room) Room.sync(o, item)
      if (o.visible && o.userData.glints)
        for (let pt of o.userData.glints.children) {
          const phase = (time * 0.00036 * pt.userData.amp + pt.id * 0.382) % 1
          pt.position.y = 0.1 + 0.85 * phase
          pt.material.opacity = Math.sin(phase * pi)
        }
      o.userData.labelHeight = a + (item.dest ? 1.1 : room ? 3.14 : 1.9)
    }
    ring.visible = !!(cursor && tool)
    if (ring.visible) {
      const pt = pick(...cursor)
      if (pt) {
        place(ring, pt, floor(pt) + 0.04)
        ring.scale.setScalar(
          tool === 'portal'
            ? brush.portalRadius || 1.5
            : tool === 'room'
              ? 3.8
              : tool === 'note'
                ? 0.22
                : tool === 'paint'
                  ? brush.radius
                  : brush.size,
        )
      } else ring.visible = false
    }
    renderer.render(scene, camera)
    for (const [item, o] of objects) {
      const el = $('mark' + item.id)
      if (!el) continue
      const h = o.userData.labelHeight
      const pt =
        o.visible &&
        eye < 160 &&
        meters(p, item) < 260 &&
        (item.kind !== 'room' || meters(p, item) > 4 || eye > 6) &&
        project(item, h)
      el.hidden = !pt || !inSight(item, h)
      if (!el.hidden) {
        el.style.left = pt[0] + 'px'
        el.style.top = pt[1] + 'px'
      }
    }
    Tiles.drawNames(project, inSight)
  }
  return {
    init,
    resize,
    draw,
    floor,
    inSight,
    get viewDistance() {
      return distance
    },
    project,
    pick,
    sync,
    edit() {
      land.edit()
      Tiles.invalidate()
    },
    avoid: (p) => Room.avoid(land.avoid(p)),
    pointer: (p) => (cursor = p),
    get ready() {
      return readyToDraw
    },
  }
})()
