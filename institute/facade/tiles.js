'use strict'
const Tiles = (() => {
  const samples = new Set(parkFiles),
    cache = new Map(),
    requests = new Map(),
    waiting = new Map(),
    bad = new Set()
  let wanted = new Map(),
    tick = 0,
    paused = 0,
    loading = 0,
    revision = 0,
    dirty = true,
    last = null,
    refreshAt = 0,
    total = 0
  const live = new Map(),
    base = () => state.style
  const urls = {
    sat: 'satellite-raster',
    dem: 'elevation-raster',
    osm: 'osm-vector',
  }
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
  const decode = (str) => Uint8Array.from(atob(str), (c) => c.charCodeAt(0))
  function localData(key) {
    if (window.parkEmbedded)
      return Promise.resolve(decode(window.parkEmbedded[key]))
    return new Promise((ok, fail) => {
      const s = document.createElement('script')
      s.src = 'samples/' + key + '.js'
      s.onerror = () => {
        waiting.delete(key)
        s.remove()
        fail(new Error(key))
      }
      waiting.set(key, (str) => {
        s.remove()
        ok(decode(str))
      })
      document.head.append(s)
    })
  }
  window.parkSample = (key, data) => {
    waiting.get(key)?.(data)
    waiting.delete(key)
  }
  async function fetchTile(key, signal) {
    const [k, z, x, y] = key.split('-')
    let bytes
    if (samples.has(key)) bytes = await localData(key)
    else {
      const url =
        'https://tiles.versatiles.org/tiles/' +
        urls[k] +
        '/' +
        [z, x, y].join('/')
      const res = await fetch(url, {
        signal,
        referrerPolicy: 'strict-origin-when-cross-origin',
      })
      if (res.status === 429) {
        const delay = res.headers.get('Retry-After')
        paused = Math.max(
          paused,
          Number(delay) > 0
            ? Date.now() + 1000 * Number(delay)
            : Date.parse(delay) || Date.now() + 60000,
        )
        throw Error('rate')
      }
      if (!res.ok) throw Error(res.status)
      bytes = new Uint8Array(await res.arrayBuffer())
    }
    if (k === 'osm') {
      if (bytes[0] === 31 && bytes[1] === 139)
        bytes = new Uint8Array(
          await new Response(
            new Blob([bytes])
              .stream()
              .pipeThrough(new DecompressionStream('gzip')),
          ).arrayBuffer(),
        )
      return T.readTile(bytes).layers
    }
    const image = await createImageBitmap(
      new Blob([bytes], { type: 'image/webp' }),
    )
    if (k === 'sat') return image
    const c = canvas(512).getContext('2d')
    c.drawImage(image, 0, 0)
    image.close()
    const rgba = c.getImageData(0, 0, 512, 512).data
    const h = new Float32Array(512 * 512)
    for (let i = 0; i < h.length; i++)
      h[i] = rgba[4 * i] * 256 + rgba[4 * i + 1] + rgba[4 * i + 2] / 256 - 32768
    return h
  }
  function pump() {
    if (!earth() || document.hidden) return
    const order = Array.from(wanted.entries()).sort((a, b) => a[1] - b[1])
    for (let [key] of order) {
      if (loading >= 3) break
      if (cache.has(key) || bad.has(key) || requests.has(key)) continue
      if (!samples.has(key) && (!stream || Date.now() < paused)) continue
      const ctl = new AbortController()
      requests.set(key, ctl)
      loading++
      fetchTile(key, ctl.signal)
        .then((data) => {
          cache.set(key, data)
          total++
          for (let [k, v] of cache)
            if (cache.size > 90 && !wanted.has(k)) {
              v.close?.()
              cache.delete(k)
            }
          if (wanted.has(key)) {
            if (!dirty) refreshAt = performance.now() + 90
            dirty = true
          }
        })
        .catch((e) => {
          if (!ctl.signal.aborted && e.message !== 'rate') bad.add(key)
        })
        .finally(() => {
          requests.delete(key)
          loading--
          pump()
        })
    }
  }
  function cancel() {
    for (const [key, ctl] of requests)
      if (
        !samples.has(key) &&
        (!stream || !wanted.has(key) || !earth() || document.hidden)
      )
        ctl.abort()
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
  function readDEM(u, v) {
    let sum = 0
    for (let z = 6; z <= base().detail; z++) {
      const h = lookup('dem', z, u, v)
      if (!h) continue
      const n = 2 ** z,
        x = clamp(((u * n) % 1) * 512 - 0.5, 0, 510.999),
        y = clamp(((v * n) % 1) * 512 - 0.5, 0, 510.999)
      const i = Math.floor(x) + Math.floor(y) * 512
      const data = mix(
        mix(h[i], h[i + 1], x % 1),
        mix(h[i + 512], h[i + 513], x % 1),
        y % 1,
      )
      let t = 1
      if (x < 48 || x > 463 || y < 48 || y > 463) {
        const d = edges('dem', z, u, v)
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
  function height(p, u, v, raw = false) {
    const s = base()
    let h = 0
    if (s.dem) {
      if (u === undefined) [u, v] = merc(p)
      h = readDEM(u, v)
      if (s.meadow && Math.abs(site.lat - p.lat) < 0.0002) {
        let d = unit(p).distanceTo(pad) * R
        if (d < 280) h = mix(103, h, smooth(90, 280, d))
      }
      h *= s.gain
    }
    return raw ? h : h + delta(p)
  }
  function request(k, z, x, y, d) {
    const key = id(k, z, x, y)
    if (!wanted.has(key) || d < wanted.get(key)) wanted.set(key, d)
    return cache.has(key)
  }
  function vectorAt(z, x, y) {
    if (z !== 14) return null
    return cache.get(id('osm', 14, x, y))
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
  function paintTiles(z, x, y, vector, sat, center, span) {
    const s = base(),
      size = vector ? 1024 : z >= 9 ? 512 : 256,
      tile = canvas(size),
      c = tile.getContext('2d'),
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
    const simple = (ctx) => {
      ctx.fillStyle = s.dem ? '#839889' : '#263949'
      ctx.fillRect(0, 0, size, size)
    }
    simple(c)
    c.globalAlpha = s.sat
    photo(c)
    c.globalAlpha = 1
    const patches = state.edits.filter(
      (e) => !e.depth && meters(center, e) < e.size + span * 1.2,
    )
    const pixels = size / span
    function blend(e) {
      const a = canvas(size),
        draw = a.getContext('2d'),
        [u, v] = bounds(e, z, x, y)
      if (e.paint === 'Imagery') photo(draw)
      else {
        simple(draw)
        vectors(draw, true)
      }
      const r = e.size * pixels,
        grad = draw.createRadialGradient(
          u * size,
          v * size,
          0,
          u * size,
          v * size,
          r,
        )
      grad.addColorStop(1 - e.soft, '#fff')
      grad.addColorStop(1, '#fff0')
      draw.globalCompositeOperation = 'destination-in'
      draw.fillStyle = grad
      draw.fillRect(0, 0, size, size)
      c.drawImage(a, 0, 0)
    }
    function vectors(c, force) {
      if (!vector) return
      c.save()
      c.translate(s.east * pixels, s.south * pixels)
      const paths = (key, paint) => {
        const data = vector[key]
        if (!data) return
        for (let i = 0; i < data.length; i++) {
          const f = data.feature(i),
            a = size / f.extent
          c.beginPath()
          for (const ring of f.loadGeometry())
            for (let a1 = 0; a1 < ring.length; a1++) {
              const p = ring[a1]
              if (a1) c.lineTo(p.x * a, p.y * a)
              else c.moveTo(p.x * a, p.y * a)
            }
          paint(f.properties)
        }
      }
      c.lineJoin = 'round'
      c.lineCap = 'round'
      if (s.roads || force)
        paths('land', (p) => {
          if (
            [
              'grass',
              'park',
              'forest',
              'garden',
              'grassland',
              'recreation_ground',
            ].includes(p.kind)
          ) {
            c.fillStyle = '#528361aa'
            c.fill('evenodd')
          }
        })
      if (s.water || force) {
        paths('water_polygons', () => {
          c.fillStyle = '#358fba'
          c.fill('evenodd')
        })
        paths('water_lines', () => {
          c.strokeStyle = '#58b8d2'
          c.lineWidth = 2
          c.stroke()
        })
      }
      if (s.build !== 'off')
        paths('buildings', () => {
          c.fillStyle = '#9bacb9'
          c.fill('evenodd')
        })
      if (s.roads || force)
        paths('streets', (p) => {
          let major = ['primary', 'secondary', 'tertiary', 'busway'].includes(
            p.kind,
          )
          let path = ['footway', 'path', 'steps', 'cycleway'].includes(p.kind)
          c.lineWidth = (major ? 4 : path ? 1 : 2) * s.roadsWidth
          c.strokeStyle = major ? '#ffda9e' : path ? '#c5d9c9' : '#e9ebee'
          c.stroke()
        })
      c.restore()
    }
    vectors(c, false)
    for (let e of patches) blend(e)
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
  function buildings(obj, vector, z, x, y, center, span, origin, inverse) {
    const data = vector?.buildings,
      s = base()
    if (!data || !['estimated', 'reported'].includes(s.build)) return
    const pos = [],
      rgb = [],
      n = 2 ** z
    let count = 0,
      known = 0
    const push = (a, b, c, ink) => {
      pos.push(a.x, a.y, a.z, b.x, b.y, b.z, c.x, c.y, c.z)
      for (let i = 0; i < 3; i++) rgb.push(...ink)
    }
    for (let i = 0; i < data.length; i++) {
      const f = data.feature(i),
        heightTag = Number(f.properties.height),
        real = heightTag > 0
      if (!real && s.build !== 'estimated') continue
      for (let ring of f.loadGeometry()) {
        if (ring.length < 4) continue
        ring.pop()
        const poly = ring.map(
          (t) =>
            new T.Vector2(
              t.x / f.extent + s.east / span,
              t.y / f.extent + s.south / span,
            ),
        )
        const mid = poly
          .reduce((a, b) => a.add(b), new T.Vector2())
          .multiplyScalar(1 / poly.length)
        if (
          mid.x < 0 ||
          mid.y < 0 ||
          mid.x >= 1 ||
          mid.y >= 1 ||
          T.ShapeUtils.area(poly) <= 0
        )
          continue
        const anchor = coord((x + mid.x) / n, (y + mid.y) / n)
        if (
          state.edits.findLast((e) => !e.depth && layerAt(e, anchor) > 0.5)
            ?.paint === 'Imagery'
        )
          continue
        const b = height(anchor),
          h = b + (real ? heightTag : s.blocks)
        const roof = poly.map((t) =>
          p3(coord((x + t.x) / n, (y + t.y) / n), origin, inverse, h),
        )
        const ground = roof.map((v) => v.clone().add(new V(0, b - h - 4, 0)))
        for (let j = 0; j < roof.length; j++) {
          const k = (j + 1) % roof.length,
            color = real ? [0.79, 0.51, 0.23] : [0.39, 0.46, 0.53]
          push(ground[j], roof[j], roof[k], color)
          push(ground[j], roof[k], ground[k], color)
        }
        for (const [a, b, c] of T.ShapeUtils.triangulateShape(poly, []))
          push(
            roof[c],
            roof[b],
            roof[a],
            real ? [1, 0.68, 0.23] : [0.73, 0.76, 0.78],
          )
        count++
        known += Number(real)
      }
    }
    if (!count) return
    const g = new T.BufferGeometry()
    g.setAttribute('position', new T.Float32BufferAttribute(pos, 3))
    g.setAttribute('color', new T.Float32BufferAttribute(rgb, 3))
    g.computeVertexNormals()
    obj.add(
      new T.Mesh(
        g,
        new T.MeshLambertMaterial({ vertexColors: true, side: T.DoubleSide }),
      ),
    )
    obj.userData.buildings = [known, count]
  }

  function build(z, x, y, center, span, vector, sat) {
    const n = 2 ** z,
      s = base(),
      group = place(new T.Group(), center),
      origin = group.position,
      inverse = group.quaternion.clone().invert()
    const segments = z >= 12 && s.dem ? 74 : z < 7 || z >= 12 ? 48 : 28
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
        const vec = p3(p, origin, inverse, height(p, a, b) - inset)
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
    const mat = new T.MeshLambertMaterial({
      map: paintTiles(z, x, y, vector, sat, center, span),
      side: T.DoubleSide,
    })
    const mesh = new T.Mesh(g, mat)
    mesh.receiveShadow = false
    group.add(mesh)
    group.userData.surface = { u, v, positions: g.attributes.position }
    buildings(group, vector, z, x, y, center, span, origin, inverse)
    return group
  }
  function floor(p) {
    if (Math.abs(p.lat) > 85.05 * rad) return height(p)
    const [a, b] = merc(p)
    for (let z = 14; z >= 10; z--) {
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
  function update(root, camera, time) {
    const p = state.scale,
      s = base()
    const next = time - tick > 165
    if (
      !next ||
      (!dirty &&
        last &&
        meters(last, p) < Math.max(6, p.clear * 0.085) &&
        Math.abs(last.clear - p.clear) < Math.max(1, p.clear * 0.08) &&
        Math.abs(p.yaw - last.yaw) + Math.abs(p.pitch - last.pitch) < 0.09 &&
        time < tick + 1200) ||
      time < refreshAt
    )
      return
    tick = time
    last = { ...p }
    dirty = false
    const observer = unit(p),
      inv = frame(p).invert(),
      heightNow = camera.position.y
    const withVector =
      s.roads ||
      s.water ||
      s.build !== 'off' ||
      state.edits.some((e) => e.paint === 'Map')
    const limit = p.clear < 3000 ? 14 : 12
    const visible = new Set(),
      pieces = []
    wanted = new Map()
    const ty = Math.tan(camera.fov * rad * 0.5),
      tx = ty * camera.aspect
    const toView = camera.quaternion.clone().invert()
    const throughFog = 2.38 / (root.parent.fog.density || 1e-16)
    function intersectsView(n, x, y, span) {
      const planes = [-Infinity, -Infinity, -Infinity, -Infinity, -Infinity]
      for (const i of [0, 1])
        for (const j of [0, 1]) {
          const v = unit(coord((x + i) / n, (y + j) / n))
            .sub(observer)
            .multiplyScalar(R)
            .applyQuaternion(inv)
          v.y -= heightNow
          v.applyQuaternion(toView)
          const d = -v.z
          planes[0] = Math.max(planes[0], d)
          planes[1] = Math.max(planes[1], d * tx - v.x)
          planes[2] = Math.max(planes[2], d * tx + v.x)
          planes[3] = Math.max(planes[3], d * ty - v.y)
          planes[4] = Math.max(planes[4], d * ty + v.y)
        }
      const relief = s.dem
        ? Math.min(9200, span * 0.09 + Math.abs(heightNow - p.clear))
        : 0
      const margin = (span ** 2 / R + relief + 45) * Math.hypot(1, tx, ty)
      return planes.every((v) => v >= -margin)
    }
    function visit(z, x, y) {
      const n = 2 ** z,
        u = (x + 0.5) / n,
        v = (y + 0.5) / n,
        center = coord(u, v)
      const span = (tau * R * Math.cos(center.lat)) / n
      const rel = unit(center).sub(observer).multiplyScalar(R),
        ground = rel.length()
      const margin = span * (z < 4 ? 1.9 : z < 6 ? 1.1 : 0.82)
      if (z >= 4 && ground > margin + throughFog) return
      if (
        z >= 3 &&
        ground > margin + Math.sqrt(2 * R * Math.max(heightNow + 8000, 9000))
      )
        return
      if (
        z >= 3 &&
        ground > margin + 16000 &&
        (ground * ground) / (2 * R) > heightNow + margin + 14000
      )
        return
      if (z >= 4) {
        rel.applyQuaternion(inv)
        rel.y -= heightNow
        rel.applyQuaternion(toView)
        const pad =
          margin +
          (s.dem
            ? Math.min(7500, span * 0.26 + Math.abs(heightNow - p.clear))
            : 0)
        if (
          rel.z > pad ||
          Math.abs(rel.x) + rel.z * tx > pad * Math.hypot(1, tx) ||
          Math.abs(rel.y) + rel.z * ty > pad * Math.hypot(1, ty)
        )
          return
      }
      const d = Math.hypot(ground, p.clear)
      const split =
        z < 3 ||
        (z < limit && d < span * 1.28 && Math.abs(center.lat) < 85.05 * rad)
      if (split) {
        for (let i = 0; i < 4; i++)
          visit(z + 1, x * 2 + (i % 2), y * 2 + (i >> 1))
        return
      }
      if (z < 3 || (z === 3 && p.clear > R * 0.55)) return
      if (z >= 6 && !intersectsView(n, x, y, span)) return
      const priority = d / Math.max(1000, p.clear + 1500) + 0.015 * z
      if (
        s.sat > 0 ||
        state.edits.some(
          (e) => e.paint === 'Imagery' && meters(e, center) < e.size + margin,
        )
      ) {
        for (let l = Math.min(s.detail, z); l >= 4; l--) {
          const f = 2 ** (z - l),
            a = Math.floor(x / f),
            b = Math.floor(y / f)
          if (l === Math.min(s.detail, z) || samples.has(id('sat', l, a, b)))
            request('sat', l, a, b, priority + (z - l))
        }
      }
      if (s.dem && z >= 6 && s.detail >= 6) {
        for (const l of new Set([Math.min(s.detail, z), 9, 6])) {
          if (l > z || l > s.detail) continue
          const f = 2 ** (z - l),
            a = Math.floor(x / f),
            b = Math.floor(y / f)
          if (l === Math.min(s.detail, z) || samples.has(id('dem', l, a, b))) {
            request('dem', l, a, b, priority + 0.12)
          }
        }
      }
      if (
        z === 14 &&
        s.detail === 12 &&
        (s.roads ||
          s.water ||
          s.build !== 'off' ||
          state.edits.some(
            (e) => e.paint === 'Map' && meters(e, center) < e.size + margin,
          ))
      )
        request('osm', 14, x, y, priority - 0.37)
      pieces.push({ z, x, y, center, span, d })
    }
    visit(0, 0, 0)
    cancel()
    pump()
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
    let budget = 5
    for (let { z, x, y, center, span } of pieces.sort((a, b) => a.d - b.d)) {
      const key = [z, x, y].join('/'),
        vector = s.detail === 12 && withVector && vectorAt(z, x, y),
        sat = sample(z, x, y),
        record = live.get(key)
      if (!sat && !vector && z < 7) continue
      visible.add(key)
      const ver = version(z, x, y) + '.' + !!vector
      if (record?.ver === ver) continue
      if (budget-- <= 0) {
        dirty = true
        continue
      }
      if (record) dispose(record.group)
      const group = build(z, x, y, center, span, vector, sat)
      root.add(group)
      live.set(key, { group, ver })
    }
    for (const [key, r] of live)
      if (!visible.has(key)) {
        dispose(r.group)
        live.delete(key)
      }
  }
  function coverage(p) {
    const [u, v] = merc(p),
      s = base()
    const source = (kind, top, min, missing) => {
      if (Math.abs(p.lat) > 85.05 * rad) return 'Polar limit'
      for (let z = top; z >= min; z--) {
        const key = id(kind, z, Math.floor(u * 2 ** z), Math.floor(v * 2 ** z))
        if (cache.has(key))
          return (samples.has(key) ? 'Sample' : 'Streamed') + ' · z' + z
      }
      return missing
    }
    return [
      ['Imagery', source('sat', s.detail, 4, 'NASA globe')],
      ['Elevation', s.dem ? source('dem', s.detail, 6, 'Sphere') : 'Sphere'],
      [
        'OpenStreetMap',
        s.detail < 12
          ? 'Above detail limit'
          : source('osm', 14, 14, 'No tile loaded'),
      ],
    ]
  }
  function status() {
    let known = 0,
      count = 0
    for (const { group } of live.values()) {
      const [k, n] = group.userData.buildings || [0, 0]
      known += k
      count += n
    }
    return {
      count,
      known,
      loading,
      bad: bad.size,
      paused: Date.now() < paused,
      loaded: cache.size,
      visible: live.size,
      total,
      hit: [...wanted.keys()].filter((k) => cache.has(k)).length,
    }
  }
  function invalidate() {
    dirty = true
    revision++
    tick = -300
  }
  function pause() {
    wanted.clear()
    cancel()
    dirty = true
  }
  return {
    height,
    floor,
    update,
    coverage,
    status,
    invalidate,
    pause,
    cancel,
    resume() {
      bad.clear()
      invalidate()
    },
  }
})()
