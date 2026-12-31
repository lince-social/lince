'use strict'
const Tiles = (() => {
  let tick = -100,
    revision = 0,
    dirty = true,
    last = '',
    generation = 0
  const live = new Map(),
    staging = new Map(),
    radiusSquared = { value: 0 },
    base = () => state.style,
    sources = mapSources(() => {
      dirty = true
    }),
    { cache } = sources
  const merc = (p) => [
    (p.lon / tau + 0.5 + 1) % 1,
    clamp(0.5 - Math.asinh(Math.tan(p.lat)) / tau, 0, 0.999999999),
  ]
  const coord = (u, v) => ({
    lon: tau * (u - 0.5),
    lat: Math.atan(Math.sinh(pi * (1 - v * 2))),
  })
  function id(k, z, x, y) {
    return k + '-' + z + '-' + x + '-' + y
  }
  function lookup(k, z, u, v) {
    const n = 2 ** z
    return cache.get(
      id(k, z, Math.floor(u * n) % n, clamp(Math.floor(v * n), 0, n - 1)),
    )
  }
  const pad = unit(site)
  function edges(kind, z, u, v) {
    let n = 2 ** z,
      i = Math.floor(u * n),
      j = Math.floor(v * n)
    return [
      [-1, 0],
      [1, 0],
      [0, -1],
      [0, 1],
    ].map(([dx, dy]) => cache.has(id(kind, z, (i + dx + n) % n, j + dy)))
  }
  function elevations(u, v, top = base().detail) {
    const layers = []
    for (let z = 6; z <= top; z++) {
      const h = lookup('dem', z, u, v)
      if (!h) continue
      const n = 2 ** z
      layers.push({
        n,
        h,
        x0: Math.floor(n * u),
        y0: Math.floor(n * v),
        sides: edges('dem', z, u, v),
      })
    }
    return layers
  }
  function readDEM(u, v, layers = elevations(u, v)) {
    let sum = 0
    for (const { n, h, x0, y0, sides: d } of layers) {
      const x = clamp((u * n - x0) * 512 - 0.5, 0, 510.999),
        y = clamp((v * n - y0) * 512 - 0.5, 0, 510.999)
      const i = Math.floor(x) + Math.floor(y) * 512
      const data = mix(
        mix(h[i], h[i + 1], x % 1),
        mix(h[i + 512], h[i + 513], x % 1),
        y % 1,
      )
      let t = 1
      if (x < 48 || x > 463 || y < 48 || y > 463) {
        t = smooth(
          0,
          48,
          Math.min(
            d[0] ? 512 : x,
            d[1] ? 512 : 511 - x,
            d[2] ? 512 : y,
            d[3] ? 512 : 511 - y,
          ),
        )
      }
      sum = mix(sum, data, t)
    }
    return sum
  }
  function height(p, u, v, raw = false, layers) {
    const s = base()
    let h = 0
    if (s.dem) {
      if (u === undefined) [u, v] = merc(p)
      h = readDEM(u, v, layers)
      if (s.meadow && Math.abs(site.lat - p.lat) < 0.0002) {
        let d = unit(p).distanceTo(pad) * R
        if (d < 280) h = mix(103, h, smooth(90, 280, d))
      }
      h *= s.gain
    }
    return raw ? h : h + delta(p)
  }
  function vectorAt(z, x, y) {
    for (let l = Math.min(z, 14); l >= 6; l--) {
      const tx = x >> (z - l),
        ty = y >> (z - l)
      const layers = cache.get(id('osm', l, tx, ty))
      if (layers) return City.prepare(layers, tx, ty, l)
    }
    return null
  }
  function sample(z, x, y) {
    let found = null
    for (let l = 3; l <= Math.min(z, base().detail); l++) {
      const factor = 2 ** (z - l),
        image = cache.get(
          id('sat', l, Math.floor(x / factor), Math.floor(y / factor)),
        )
      if (image)
        found = {
          image,
          l,
          x: (x % factor) / factor,
          y: (y % factor) / factor,
          size: 1 / factor,
          parent: found,
        }
    }
    return found
  }
  function bounds(p, z, x, y) {
    const [u, v] = merc(p),
      n = 2 ** z
    return [u * n - x, v * n - y]
  }
  function paintTiles(z, x, y, vector, sat, center, span, size) {
    const s = base(),
      tile = canvas(size),
      c = tile.getContext('2d', { willReadFrequently: true }),
      n = 2 ** z
    const lat0 = coord(0, y / n).lat,
      lat1 = coord(0, (y + 1) / n).lat
    const photo = (ctx, src = sat) => {
      if (src) {
        const sides = edges('sat', src.l, (x + 0.5) / n, (y + 0.5) / n),
          s = src.size
        if (sides.every(Boolean)) {
          ctx.drawImage(
            src.image,
            src.x * 512,
            src.y * 512,
            512 * s,
            512 * s,
            0,
            0,
            size,
            size,
          )
          return
        }
        photo(ctx, src.parent)
        const a = canvas(size),
          layer = a.getContext('2d')
        layer.drawImage(
          src.image,
          src.x * 512,
          src.y * 512,
          512 * s,
          512 * s,
          0,
          0,
          size,
          size,
        )
        layer.globalCompositeOperation = 'destination-in'
        for (let i = 0; i < 4; i++) {
          const start = (((i % 2) - (i < 2 ? src.x : src.y)) / s) * size,
            stop = start + ((i % 2 ? -1 : 1) * size * 0.08) / s
          if (
            sides[i] ||
            Math.max(start, stop) <= 0 ||
            Math.min(start, stop) >= size
          )
            continue
          const grad =
            i < 2
              ? layer.createLinearGradient(start, 0, stop, 0)
              : layer.createLinearGradient(0, start, 0, stop)
          grad.addColorStop(0, '#fff0')
          grad.addColorStop(1, '#fff')
          layer.fillStyle = grad
          layer.fillRect(0, 0, size, size)
        }
        ctx.drawImage(a, 0, 0)
      } else {
        const i = images.globe
        ctx.drawImage(
          i,
          (x / n) * i.width,
          (0.5 - lat0 / pi) * i.height,
          i.width / n,
          ((lat0 - lat1) * i.height) / pi,
          0,
          0,
          size,
          size,
        )
      }
    }
    const patches = state.edits.filter(
      (e) => !e.depth && meters(center, e) < e.size + span * 1.2,
    )
    const globalCity = s.view === 'City'
    if (!vector || !globalCity || patches.length) photo(c)
    if (vector) {
      const city = patches.length ? canvas(size) : tile
      City.draw(
        city.getContext('2d', { willReadFrequently: true }),
        vector,
        z,
        x,
        y,
        span,
      )
      if (patches.length) {
        const mask = canvas(size),
          ctx = mask.getContext('2d')
        if (globalCity) ctx.fillRect(0, 0, size, size)
        for (const e of patches) {
          const [u, v] = bounds(e, z, x, y),
            r = (e.size * size) / span
          const grad = ctx.createRadialGradient(
            u * size,
            v * size,
            0,
            u * size,
            v * size,
            r,
          )
          grad.addColorStop(1 - e.soft, '#fff')
          grad.addColorStop(1, '#fff0')
          ctx.globalCompositeOperation =
            e.paint === 'Terrain' ? 'destination-out' : 'source-over'
          ctx.fillStyle = grad
          ctx.fillRect(u * size - r, v * size - r, r * 2, r * 2)
        }
        const cityCtx = city.getContext('2d')
        cityCtx.globalCompositeOperation = 'destination-in'
        cityCtx.drawImage(mask, 0, 0)
        c.drawImage(city, 0, 0)
      }
    }
    const tex = new T.CanvasTexture(tile)
    tex.colorSpace = T.SRGBColorSpace
    tex.anisotropy = 4
    return tex
  }
  const p3 = (p, origin, inverse, h) =>
    unit(p)
      .multiplyScalar(R + h)
      .sub(origin)
      .applyQuaternion(inverse)
  function clipDistance(shader) {
    shader.uniforms.uMapRadiusSquared = radiusSquared
    shader.vertexShader =
      'varying vec2 vGroundOffset;\n' +
      shader.vertexShader.replace(
        '#include <project_vertex>',
        '#include <project_vertex>\n vGroundOffset = (mvPosition.xyz * mat3(viewMatrix)).xz;',
      )
    shader.fragmentShader =
      'varying vec2 vGroundOffset;\nuniform float uMapRadiusSquared;\n' +
      shader.fragmentShader.replace(
        '#include <clipping_planes_fragment>',
        '#include <clipping_planes_fragment>\n if (dot(vGroundOffset,vGroundOffset) > uMapRadiusSquared) discard;',
      )
  }
  function build(z, x, y, center, span, vector, sat, size) {
    const n = 2 ** z,
      s = base(),
      group = place(new T.Group(), center),
      origin = group.position,
      inverse = group.quaternion.clone().invert()
    const layers = elevations(
      (x + 0.5) / n,
      (y + 0.5) / n,
      Math.min(z, s.detail),
    )
    const samples = ((layers.at(-1)?.n || 0) * 512) / n
    const segments =
      z < 7 ? 48 : clamp(samples, z < 12 ? 24 : 12, z < 12 ? 32 : 72)
    function steps(axis) {
      const set = new Set(
        Array.from({ length: segments + 1 }, (_, i) => i / segments),
      )
      if (z >= 12)
        for (const e of state.edits)
          if (e.depth && meters(e, center) < span * 1.1 + e.size) {
            const c = bounds(e, z, x, y)[axis]
            for (let j = -7; j <= 7; j++)
              set.add(clamp(c + (j * e.size) / (span * 6), 0, 1))
          }
      return Array.from(set).sort((a, b) => a - b)
    }
    const u = steps(0),
      v = steps(1),
      col = u.length,
      g = new T.BufferGeometry(),
      xyz = [],
      uv = [],
      faces = []
    for (let j = 0; j < v.length; j++)
      for (let i = 0; i < u.length; i++) {
        const a = (x + u[i]) / n,
          b = (y + v[j]) / n,
          p = coord(a, b)
        const inset =
          s.meadow && Math.abs(site.lat - p.lat) < 0.00004
            ? 14 * (1 - smooth(91, 129, meters(site, p)))
            : 0
        const vec = p3(
          p,
          origin,
          inverse,
          height(p, a, b, false, layers) - inset,
        )
        xyz.push(vec.x, vec.y, vec.z)
        uv.push(u[i], 1 - v[j])
        const k = j * col + i
        if (i * j) faces.push(k - col - 1, k - 1, k, k, k - col, k - col - 1)
      }
    const topIndexCount = faces.length
    const edge = [
      ...u.map((_, i) => i),
      ...v.slice(1).map((_, i) => (i + 2) * col - 1),
      ...u.slice(1).map((_, i) => v.length * col - 2 - i),
      ...v.slice(1).map((_, i) => (v.length - i - 2) * col),
    ]
    let last
    for (const index of edge) {
      const i = xyz.length / 3
      xyz.push(
        xyz[index * 3],
        xyz[index * 3 + 1] - Math.max(35, span * 0.003),
        xyz[index * 3 + 2],
      )
      uv.push(uv[index * 2], uv[index * 2 + 1])
      if (last !== undefined) faces.push(last, index, i, last, i, i - 1)
      last = index
    }
    g.setAttribute('position', new T.Float32BufferAttribute(xyz, 3))
    g.setAttribute('uv', new T.Float32BufferAttribute(uv, 2))
    g.setIndex(faces.slice(0, topIndexCount))
    g.computeVertexNormals()
    const normals = g.attributes.normal
    for (let i = 0; i < edge.length; i++)
      normals.copyAt(col * v.length + i, normals, edge[i])
    g.setIndex(faces)
    const Surface = vector ? T.MeshBasicMaterial : T.MeshLambertMaterial
    const mat = new Surface({
      map: paintTiles(z, x, y, vector, sat, center, span, size),
      side: T.DoubleSide,
    })
    mat.onBeforeCompile = clipDistance
    const mesh = new T.Mesh(g, mat)
    mesh.receiveShadow = false
    group.add(mesh)
    group.userData.surface = { u, v, positions: g.attributes.position }
    group.userData.city = vector
    return group
  }
  function floor(p) {
    if (Math.abs(p.lat) > 85.05 * rad) return height(p)
    const [a, b] = merc(p)
    for (let z = 18; z >= 10; z--) {
      const n = 2 ** z,
        x = Math.floor(a * n),
        y = Math.floor(b * n)
      const group = live.get([z, x, y].join('/'))?.group
      if (!group) continue
      const { u, v, positions } = group.userData.surface,
        dx = a * n - x,
        dy = b * n - y
      const i = Math.max(0, u.findIndex((f) => f > dx) - 1),
        j = Math.max(0, v.findIndex((f) => f > dy) - 1)
      const fx = (dx - u[i]) / (u[i + 1] - u[i]),
        fy = (dy - v[j]) / (v[j + 1] - v[j])
      const idx = i + j * u.length,
        corner = idx + 1 + u.length,
        side = idx + (fx > fy ? 1 : u.length)
      const pos = new V()
        .fromBufferAttribute(positions, idx)
        .multiplyScalar(1 - Math.max(fx, fy))
      pos.addScaledVector(
        new V().fromBufferAttribute(positions, corner),
        Math.min(fx, fy),
      )
      pos.addScaledVector(
        new V().fromBufferAttribute(positions, side),
        Math.abs(fx - fy),
      )
      return (
        pos.applyQuaternion(group.quaternion).add(group.position).length() - R
      )
    }
    return height(p)
  }
  function dispose(group) {
    group.removeFromParent()
    group.traverse((o) => {
      if (o.isMesh) {
        o.material.map?.dispose()
        o.geometry.dispose()
        o.material.dispose()
      }
    })
  }
  function overlaps(a, b) {
    if (a.z > b.z) return overlaps(b, a)
    const level = b.z - a.z
    return a.x === b.x >> level && a.y === b.y >> level
  }
  function update(root, camera, time, distance) {
    radiusSquared.value = distance * distance
    const p = state.scale,
      s = base(),
      eye = p.clear + 1.68,
      reference = camera.position.y - eye
    const stamp = [
      p.lat,
      p.lon,
      p.clear,
      p.yaw,
      p.pitch,
      p.mode,
      distance,
      reference,
      camera.fov,
      innerWidth,
      innerHeight,
      devicePixelRatio,
    ].join('/')
    if ((!dirty && stamp === last) || time - tick < 72) return
    last = stamp
    tick = time
    dirty = false
    const observer = unit(p),
      inv = frame(p).invert(),
      heightNow = camera.position.y,
      toView = camera.quaternion.clone().invert(),
      ty = Math.tan(camera.fov * rad * 0.5),
      tx = ty * camera.aspect
    const pixelScale =
      Math.min(
        Math.max(576, innerHeight * Math.min(1.65, devicePixelRatio)),
        1360,
        2200 / camera.aspect,
      ) /
      (2 * ty)
    const city = s.view === 'City',
      painted = state.edits.filter((e) => !e.depth),
      cityStrokes = painted.filter((e) => e.paint === 'City'),
      terrainStrokes = painted.filter((e) => e.paint === 'Terrain')
    const cityScale = (tau * R * Math.cos(p.lat) * pixelScale) / eye > 256 * 260
    const demand = new Map(),
      pieces = []
    const centerRay = new V(0, 0, -1).applyQuaternion(camera.quaternion)
    const focus = centerRay.multiplyScalar(
      Math.min(eye / Math.max(0.05, -centerRay.y), distance * 0.6),
    )
    function request(k, z, x, y, priority) {
      const key = id(k, z, x, y)
      if (priority < (demand.get(key) ?? Infinity)) demand.set(key, priority)
    }
    function source(k, z, x, y, limit, priority) {
      const level = Math.min(limit, z)
      let fallback = level
      for (let l = level; l >= (k === 'sat' ? 4 : 6); l--) {
        const tx = x >> (z - l),
          ty = y >> (z - l),
          key = id(k, l, tx, ty)
        if (l === fallback || cache.has(key) || sources.samples.has(key))
          request(k, l, tx, ty, priority + (level - l) * 0.1)
        if (l === fallback && l > level - 2 && sources.unavailable(key))
          fallback--
        if (cache.has(key) && k === 'osm') break
      }
    }
    function intersectsView(n, x, y, span) {
      const planes = [-Infinity, -Infinity, -Infinity, -Infinity, -Infinity]
      for (const i of [0, 1])
        for (const j of [0, 1]) {
          const v = unit(coord((x + i) / n, (y + j) / n))
            .sub(observer)
            .multiplyScalar(R + reference)
            .applyQuaternion(inv)
          v.y -= eye
          v.applyQuaternion(toView)
          const d = -v.z
          planes[0] = Math.max(planes[0], d)
          planes[1] = Math.max(planes[1], d * tx - v.x)
          planes[2] = Math.max(planes[2], d * tx + v.x)
          planes[3] = Math.max(planes[3], d * ty - v.y)
          planes[4] = Math.max(planes[4], d * ty + v.y)
        }
      const relief = s.dem ? Math.min(9200, span * 0.085 + 12) : 0
      const margin =
        span ** 2 / R +
        3 +
        (p.pitch === -pi / 2
          ? Math.min(relief, Math.max(0, reference) + 18) * Math.max(tx, ty)
          : relief * Math.hypot(1, tx, ty))
      return planes.every((v) => v >= -margin)
    }
    function visit(z, x, y) {
      const n = 2 ** z,
        u = (x + 0.5) / n,
        v = (y + 0.5) / n,
        center = coord(u, v)
      const span = (tau * R * Math.cos(center.lat)) / n
      const rel = unit(center)
          .sub(observer)
          .multiplyScalar(R + reference),
        ground = rel.length()
      const margin = span * (z < 4 ? 1.9 : z < 6 ? 1.1 : 0.82)
      if (z >= 4 && ground > margin + distance) return
      if (
        z >= 3 &&
        ground > margin + Math.sqrt(2 * R * Math.max(heightNow + 8000, 9000))
      )
        return
      rel.applyQuaternion(inv)
      rel.y -= eye
      const priority = rel.distanceTo(focus) / Math.max(eye, 150)
      rel.applyQuaternion(toView)
      if (z >= 4) {
        const pad = margin + (s.dem ? Math.min(9200, span * 0.26 + 12) : 0)
        if (
          rel.z > pad ||
          Math.abs(rel.x) + rel.z * tx > pad * Math.hypot(1, tx) ||
          Math.abs(rel.y) + rel.z * ty > pad * Math.hypot(1, ty)
        )
          return
      }
      const inTile = (e) => meters(e, center) < e.size + margin
      const renderCity = cityScale && (city || cityStrokes.some(inTile))
      const depth = Math.max(eye, -rel.z - margin * Math.abs(Math.cos(p.pitch)))
      const grazing =
        Math.abs(Math.cos(p.pitch)) *
        smooth(1.8, 6, ground / Math.max(500, eye))
      const targetPixels = span * pixelScale * (1 - 0.62 * grazing)
      const pixels = targetPixels / depth
      const budget = renderCity ? (z < 14 ? 510 : 1050) : 560
      const maxLevel = renderCity ? 18 : 14
      const split =
        z < 3 ||
        (z < maxLevel &&
          (pixels > budget ||
            (z < 14 && span > 1300 && Math.hypot(ground, eye) < span * 0.95)))
      if (split) {
        for (let i = 0; i < 4; i++)
          visit(z + 1, x * 2 + (i % 2), y * 2 + (i >> 1))
        return
      }
      if (z === 3 && p.clear > R * 0.55) return
      if (z >= 6 && !intersectsView(n, x, y, span)) return
      const mapped = renderCity && z >= 6
      if (mapped) source('osm', z, x, y, 14, priority)
      if (
        !mapped ||
        !city ||
        terrainStrokes.some(inTile) ||
        (!stream && !vectorAt(z, x, y))
      )
        source('sat', z, x, y, s.detail, priority)
      if (s.dem && z >= 6) source('dem', z, x, y, s.detail, priority + 0.2)
      const projected = targetPixels / Math.max(eye, -rel.z)
      const size =
        mapped && projected > 330 ? 1024 : projected > 145 ? 512 : 256
      pieces.push({ z, x, y, center, span, priority, mapped, size })
    }
    visit(0, 0, 0)
    sources.select(demand)
    function version(z, x, y) {
      let v = revision + ''
      const a = (x + 0.5) / 2 ** z,
        b = (y + 0.5) / 2 ** z
      for (let l = 4; l <= Math.min(s.detail, z); l++) {
        for (const kind of ['sat', 'dem']) {
          if ((kind === 'dem' && !s.dem) || !lookup(kind, l, a, b)) continue
          v += '.' + kind + l + ':' + edges(kind, l, a, b).map(Number).join('')
        }
      }
      return v
    }
    const next = new Map(),
      deferred = []
    let builds = 0
    for (const { z, x, y, center, span, mapped, size } of pieces.sort(
      (a, b) => a.priority - b.priority,
    )) {
      const key = [z, x, y].join('/'),
        vector = mapped && vectorAt(z, x, y),
        sat = sample(z, x, y)
      if (!sat && !vector && z < 7) continue
      const strokes = vector
        ? painted
            .filter((e) => meters(e, center) < e.size + span * 1.2)
            .map((e) => e.stroke ?? e.paint)
        : []
      const ver = [
        version(z, x, y),
        vector?.z,
        size,
        vector && s.footprints,
        ...strokes,
      ].join('.')
      const current = live.get(key)
      if (current?.ver === ver) {
        next.set(key, current)
        continue
      }
      const pending = staging.get(key)
      if (pending?.ver === ver) {
        next.set(key, pending)
        continue
      }
      if (builds >= 5) {
        deferred.push({ z, x, y })
        dirty = true
        continue
      }
      builds++
      next.set(key, {
        z,
        x,
        y,
        group: build(z, x, y, center, span, vector, sat, size),
        ver,
      })
    }
    for (const [key, record] of staging)
      if (next.get(key) !== record) dispose(record.group)
    staging.clear()
    const covering = []
    for (const [key, record] of live) {
      if (next.get(key) === record) continue
      if (deferred.some((tile) => overlaps(record, tile))) {
        covering.push(record)
        continue
      }
      dispose(record.group)
      generation++
      live.delete(key)
    }
    for (const [key, record] of next) {
      if (live.get(key) === record) continue
      if (covering.some((tile) => overlaps(tile, record))) {
        staging.set(key, record)
        continue
      }
      live.set(key, record)
      root.add(record.group)
      generation++
    }
  }
  function visibleData() {
    return new Set(
      [...live.values()]
        .map(({ group }) => group.userData.city)
        .filter(Boolean),
    )
  }
  let words = []
  function drawNames(project, inSight) {
    const stamp = [
      generation,
      revision,
      base().view,
      base().viewDistance,
      base().names,
      base().places,
      state.edits.length,
      ...state.pins
        .filter((p) => p.kind === 'room')
        .map((p) => p.id + '/' + p.angle.toFixed(2)),
    ].join(':')
    words = City.labels(visibleData(), project, coord, stamp, inSight) ?? words
  }
  function status() {
    const tiles = visibleData()
    let count = 0
    for (const tile of tiles) count += tile.buildings
    return {
      count,
      words,
      cityTiles: tiles.size,
      detail: Math.max(
        0,
        ...[...live.keys()].map((key) => Number(key.split('/')[0])),
      ),
      visible: live.size,
      ...sources.status(),
      refining: dirty,
      vectorZoom: Math.max(0, ...Array.from(tiles, (t) => t.z)),
    }
  }
  function invalidate(rebuild = true) {
    dirty = true
    if (rebuild) revision++
    tick = -300
  }
  function pause() {
    sources.select(new Map())
    dirty = true
  }
  return {
    height,
    floor,
    update,
    drawNames,
    status,
    invalidate,
    pause,
    resume() {
      sources.select(new Map())
      sources.retry()
      invalidate(false)
    },
  }
})()
