'use strict'
const City = (() => {
  const decoded = new WeakMap()
  const land = {
    residential: '#e8e5e2',
    commercial: '#f4e1dc',
    retail: '#ffded9',
    industrial: '#e3dbe3',
    cemetery: '#b2d8ba',
    park: '#cbf6cd',
    forest: '#b4d59e',
    wood: '#a9cf9b',
    grass: '#cff1bb',
    garden: '#c7f4cb',
    recreation_ground: '#d1f4c6',
    grassland: '#cfe9ac',
    meadow: '#cce8aa',
    sports_centre: '#b6efc8',
    pitch: '#98dfbe',
    school: '#fff6cf',
    university: '#fff5cf',
    college: '#fff3ce',
    hospital: '#ffe6e0',
    kindergarten: '#fff1bd',
    military: '#eedbd8',
    parking: '#f3eddf',
    railway: '#e4dfe2',
    construction: '#e7dbc7',
  }
  const roads = [
    ['#bbab92', '#fffdf4', 1.6],
    ['#c7bfb4', '#fff', 3.6],
    ['#c7bfb4', '#fff', 6.5],
    ['#bfae91', '#fff', 9],
    ['#c8ac72', '#fffca0', 11],
    ['#cc9055', '#ffce85', 13],
    ['#c57b75', '#ffaea2', 16],
  ]
  function rank(kind = '') {
    const k = kind.replace(/_link$/, '')
    if (['motorway', 'trunk'].includes(k)) return 6
    if (k === 'primary') return 5
    if (k === 'secondary') return 4
    if (['tertiary', 'busway'].includes(k)) return 3
    if (['service', 'pedestrian'].includes(k)) return 1
    if (['path', 'footway', 'steps', 'cycleway', 'track'].includes(k)) return 0
    return 2
  }
  function prepare(layers, tx, ty, z) {
    if (decoded.has(layers)) return decoded.get(layers)
    const groups = new Map(),
      roadsByName = [],
      places = []
    const each = (k, fn) => {
      const layer = layers[k]
      for (let i = 0; i < (layer?.length || 0); i++) {
        const f = layer.feature(i)
        fn(f.properties, f.loadGeometry(), 4096 / f.extent)
      }
    }
    function path(key, rings, scale) {
      if (!groups.has(key)) groups.set(key, new Path2D())
      const d = groups.get(key)
      for (const line of rings)
        for (let i = 0; i < line.length; i++) {
          const p = line[i]
          if (i) d.lineTo(p.x * scale, p.y * scale)
          else d.moveTo(p.x * scale, p.y * scale)
        }
    }
    for (const k of ['land', 'sites'])
      each(k, (p, g, s) => {
        if (land[p.kind]) path(k + ':' + p.kind, g, s)
      })
    for (const k of ['water_polygons', 'water_lines', 'street_polygons'])
      each(k, (_, g, s) => path(k, g, s))
    each('buildings', (_, g, s) => {
      const first = g[0]?.[0]
      if (first)
        path(
          'building:' +
            Math.floor((first.x * s) / 256) +
            ':' +
            Math.floor((first.y * s) / 256),
          g,
          s,
        )
    })
    each('streets', (p, g, s) => path('road' + rank(p.kind), g, s))
    each('street_labels', (p, g, s) => {
      if (!p.name || p.tunnel) return
      for (const line of g) {
        let len = 0,
          points = []
        for (let v of line) {
          const x = v.x * s,
            y = v.y * s,
            last = points.at(-1)
          if (last) len += Math.hypot(x - last.x, y - last.y)
          points.push({ x, y, len })
        }
        if (len > 0)
          roadsByName.push({ name: p.name, rank: rank(p.kind), points, len })
      }
    })
    for (const layer of [
      'place_labels',
      'pois',
      'water_polygons_labels',
      'public_transport',
    ])
      each(layer, (p, g, s) => {
        const kind =
          layer === 'place_labels'
            ? 'district'
            : layer === 'water_polygons_labels'
              ? 'water'
              : p.amenity || p.leisure || p.kind || p.shop
        const large = ['district', 'hospital', 'park', 'university'].includes(
          kind,
        )
        const name = p.name
        if (!name || !g[0]?.[0]) return
        places.push({ name, kind, x: g[0][0].x * s, y: g[0][0].y * s, large })
      })
    const result = {
      tx,
      ty,
      z,
      groups,
      roadsByName,
      places,
      buildings: layers.buildings?.length || 0,
    }
    decoded.set(layers, result)
    return result
  }
  function draw(c, tile, z, x, y, span) {
    const size = c.canvas.width,
      factor = 2 ** (z - tile.z),
      width = size * factor,
      scale = width / 4096
    const s = state.style
    c.fillStyle = '#f4f1e9'
    c.fillRect(0, 0, size, size)
    c.save()
    c.translate(-(x % factor) * size, -(y % factor) * size)
    c.scale(scale, scale)
    const fill = (key, color) => {
      const path = tile.groups.get(key)
      if (path) {
        c.fillStyle = color
        c.fill(path, 'nonzero')
      }
    }
    const stroke = (key, color, w) => {
      const path = tile.groups.get(key)
      if (path) {
        c.lineWidth = w
        c.strokeStyle = color
        c.stroke(path)
      }
    }
    const unit = 4096 / (span * factor)
    for (const type of ['land', 'sites'])
      for (const [k, color] of Object.entries(land))
        fill(
          type + ':' + k,
          !s.footprints && k === 'residential' ? '#ddd9d4' : color,
        )
    fill('street_polygons', '#eeeae6')
    fill('water_polygons', '#91c8de')
    stroke('water_lines', '#8fc4dc', Math.max(3 * unit, 5))
    if (s.footprints) {
      const minX = ((x % factor) * 16) / factor,
        minY = ((y % factor) * 16) / factor
      for (let i = minX - 1; i <= minX + 16 / factor; i++)
        for (let j = minY - 1; j <= minY + 16 / factor; j++) {
          const key = 'building:' + i + ':' + j
          fill(key, '#cfc2b9')
          stroke(key, '#b19f93', Math.max(0.48 * unit, 1.4))
        }
    }
    c.lineCap = 'round'
    c.lineJoin = 'round'
    const broad =
      clamp(2.1 - Math.log2(factor) * 0.48, 1, 2.1) * Math.max(1, span / 3000)
    for (let i = 0; i < roads.length; i++) {
      const [edge, color, w] = roads[i]
      if (!i) c.setLineDash([4 * unit, 3 * unit])
      const width = w * unit * broad
      stroke(
        'road' + i,
        edge,
        width + Math.max(1.2 * unit, s.footprints ? 3 : 5),
      )
      stroke('road' + i, color, width)
      if (!i) c.setLineDash([])
    }
    c.restore()
  }
  function pointAt(line, d) {
    const points = line.points
    let i = 1
    while (i < points.length - 1 && points[i].len < d) i++
    const a = points[i - 1],
      b = points[i],
      t = clamp((d - a.len) / (b.len - a.len || 1), 0, 1)
    return { x: mix(a.x, b.x, t), y: mix(a.y, b.y, t) }
  }
  function labels(visible, project, coord, version, inSight) {
    const layer = $('streetText'),
      ctx = layer.getContext('2d'),
      p = state.scale,
      s = state.style
    const dpr = Math.min(devicePixelRatio, 2)
    const stamp = [
      p.lat,
      p.lon,
      p.yaw,
      p.pitch,
      p.clear,
      p.mode,
      version,
      innerWidth,
      innerHeight,
      dpr,
    ].join('/')
    if (layer.dataset.view === stamp) return
    layer.dataset.view = stamp
    if (
      layer.width !== Math.round(innerWidth * dpr) ||
      layer.height !== Math.round(innerHeight * dpr)
    ) {
      layer.width = Math.round(innerWidth * dpr)
      layer.height = Math.round(innerHeight * dpr)
    }
    ctx.setTransform(dpr, 0, 0, dpr, 0, 0)
    ctx.clearRect(0, 0, innerWidth, innerHeight)
    if (!visible.size || (!s.names && !s.places)) return []
    const mpp = ((1.68 + p.clear) * 2 * Math.tan(30.5 * rad)) / innerHeight
    const drawn = new Map(),
      words = [],
      occupied = new Set(),
      candidates = []
    const controls = [$('dock'), $('where'), $('credits')].map((el) =>
      el.getBoundingClientRect(),
    )
    const dots = (x, y, angle, w, fn) => {
      const n = Math.ceil(w / 7)
      for (let i = 0; i <= n; i++) {
        const d = w * (i / n - 0.5),
          gx = Math.round((x + d * Math.cos(angle)) / 7),
          gy = Math.round((y + d * Math.sin(angle)) / 7)
        if (fn(gx, gy)) return true
      }
    }
    const fits = (x, y, a, w) =>
      !dots(x, y, a, w, (i, j) => {
        for (let r = -2; r <= 2; r++)
          for (let t = -2; t <= 2; t++)
            if (
              Math.abs(t) + Math.abs(r) <= 2 &&
              occupied.has((i + r) * 65536 + j + t)
            )
              return true
      })
    function marker(x, y, type) {
      ctx.fillStyle = type === 'hospital' ? '#b72425' : '#3b7297'
      ctx.beginPath()
      ctx.arc(x, y, 6, 0, tau)
      ctx.fill()
      ctx.fillStyle = 'white'
      if (type === 'hospital') {
        ctx.fillRect(x - 4, y - 1, 8, 2)
        ctx.fillRect(x - 1, y - 4, 2, 8)
      } else {
        ctx.font = '700 9px system-ui'
        ctx.fillText('P', x, y)
      }
    }
    ctx.lineJoin = 'round'
    ctx.textAlign = 'center'
    ctx.textBaseline = 'middle'
    const widthMemo = new Map()
    function widthOf(text, font) {
      const k = font + text
      if (!widthMemo.has(k)) {
        ctx.font = font
        widthMemo.set(k, ctx.measureText(text).width)
      }
      return widthMemo.get(k)
    }
    for (const tile of visible) {
      const count = 2 ** tile.z,
        units = count * 4096
      const geo = ({ x, y }) =>
        coord((tile.tx + x / 4096) / count, (tile.ty + y / 4096) / count)
      const center = geo({ x: 2048, y: 2048 }),
        metersPerUnit = (tau * R * Math.cos(center.lat)) / units
      const screen = (g) => project(g, undefined, 1.25)
      const cx = (p.lon / tau + 0.5) * units - tile.tx * 4096,
        cy = (0.5 - Math.asinh(Math.tan(p.lat)) / tau) * units - tile.ty * 4096
      if (s.names)
        for (const line of tile.roadsByName) {
          const major = line.rank > 2
          if (
            (line.rank < 3 && mpp > 8) ||
            (line.rank < 2 && mpp > 1.65) ||
            (line.rank < 1 && mpp > 0.75)
          )
            continue
          const font =
            (major ? '500 ' : '400 ') +
            (mpp > 2 ? (major ? 10.75 : 9.8) : mpp > 1 ? 11 : 12) +
            'px system-ui'
          const w = widthOf(line.name, font),
            half = (w * 0.5 * mpp) / metersPerUnit
          if (line.len < half * 1.9) continue
          let mid = line.len * 0.5
          if (line.len > half * 4) {
            let best = Infinity
            for (let i = 1; i < line.points.length; i++) {
              const a = line.points[i - 1],
                b = line.points[i],
                dx = b.x - a.x,
                dy = b.y - a.y
              const t = clamp(
                ((cx - a.x) * dx + (cy - a.y) * dy) / (dx * dx + dy * dy || 1),
                0,
                1,
              )
              const d = (cx - a.x - t * dx) ** 2 + (cy - a.y - t * dy) ** 2
              if (d < best) {
                best = d
                mid = clamp(mix(a.len, b.len, t), half, line.len - half)
              }
            }
          }
          const trials = [mid, line.len * 0.5, line.len * 0.25, line.len * 0.75]
          for (let j = 0; j < trials.length; j++) {
            const distance = trials[j]
            if (j && ((j === 1 && distance === mid) || line.len < half * 3.8))
              continue
            const anchor = geo(pointAt(line, distance))
            if (!cityAt(anchor)) continue
            const at = screen(anchor)
            if (
              !at ||
              at[0] < 0 ||
              at[0] > innerWidth ||
              at[1] < 0 ||
              at[1] > innerHeight
            )
              continue
            const g0 = geo(pointAt(line, distance - half)),
              g1 = geo(pointAt(line, distance + half))
            if (!cityAt(g0) || !cityAt(g1)) continue
            const a = screen(g0),
              b = screen(g1)
            if (!a || !b) continue
            const dx = b[0] - a[0],
              dy = b[1] - a[1],
              len = Math.hypot(dx, dy)
            if (
              len < w * 0.78 ||
              Math.abs((at[0] - a[0]) * dy - (at[1] - a[1]) * dx) / len > 6
            )
              continue
            const angle = Math.atan2(dy, dx)
            candidates.push({
              anchors: [anchor, g0, g1],
              x: at[0],
              y: at[1],
              a:
                angle > pi / 2
                  ? angle - pi
                  : angle < -pi / 2
                    ? angle + pi
                    : angle,
              w,
              font,
              text: line.name,
              color: '#343035',
              priority: 6 + line.rank - j * 0.14,
            })
          }
        }
      if (s.places)
        for (const place of tile.places) {
          const kind = place.kind
          if (
            kind === 'park' &&
            mpp > 1.55 &&
            /^Pra[cç]a |^Largo /i.test(place.name)
          )
            continue
          const school = [
            'school',
            'college',
            'library',
            'sports_centre',
            'garden',
          ].includes(kind)
          const symbol = kind === 'hospital' || kind === 'parking'
          if (!place.large && mpp > (school ? 1.7 : symbol ? 1 : 0.55)) continue
          const anchor = geo(place)
          if (!cityAt(anchor)) continue
          const at = screen(anchor)
          if (!at) continue
          const district = kind === 'district',
            park = ['park', 'garden', 'sports_centre'].includes(kind)
          const font = district
            ? '400 14px system-ui'
            : park
              ? 'italic 500 11.5px system-ui'
              : '400 11px system-ui'
          const text = symbol && mpp > 1.65 ? '' : place.name
          if (text.length > 32 && mpp > 1.5) continue
          const w = widthOf(text, font) + (symbol ? 16 : 0)
          const color = district
            ? '#746974'
            : park
              ? '#237046'
              : kind === 'water'
                ? '#1f6c97'
                : kind === 'hospital'
                  ? '#a92b31'
                  : '#584969'
          candidates.push({
            anchors: [anchor],
            x: at[0],
            y: at[1],
            a: 0,
            w,
            font,
            text,
            symbol: symbol ? kind : null,
            color,
            priority:
              district || symbol ? 15 : place.large ? 10.1 : school ? 7 : 5,
          })
        }
    }
    for (const {
      x,
      y,
      a,
      w,
      font,
      text,
      symbol,
      color,
      anchors,
    } of candidates.sort((a, b) => b.priority - a.priority)) {
      if (
        x < (Math.abs(Math.cos(a)) * w) / 2 + 4 ||
        x > innerWidth - (Math.abs(Math.cos(a)) * w) / 2 - 4 ||
        y < (Math.abs(Math.sin(a)) * w) / 2 + 9 ||
        y > innerHeight - (Math.abs(Math.sin(a)) * w) / 2 - 9
      )
        continue
      const hw = (Math.abs(Math.cos(a)) * w) / 2 + 6,
        hh = (Math.abs(Math.sin(a)) * w) / 2 + 7
      if (
        controls.some(
          (r) =>
            x + hw >= r.left &&
            x - hw <= r.right &&
            y + hh >= r.top &&
            y - hh <= r.bottom,
        )
      )
        continue
      if (
        text &&
        drawn
          .get(text)
          ?.some(([i, j]) => Math.hypot(x - i, y - j) < (mpp < 1 ? 840 : 520))
      )
        continue
      if (!fits(x, y, a, w)) continue
      if (!anchors.every((point) => inSight(point))) continue
      dots(x, y, a, w, (i, j) => {
        occupied.add(i * 65536 + j)
      })
      ctx.save()
      ctx.translate(x, y)
      ctx.rotate(a)
      if (symbol) marker(-w / 2 + 7, 0, symbol)
      if (text) {
        ctx.font = font
        ctx.lineWidth = 2.5
        ctx.strokeStyle = '#ffffffef'
        ctx.strokeText(text, symbol ? 8 : 0, 0)
        ctx.fillStyle = color
        ctx.fillText(text, symbol ? 8 : 0, 0)
        if (!drawn.has(text)) drawn.set(text, [])
        drawn.get(text).push([x, y])
        words.push(text)
      }
      ctx.restore()
    }
    return words
  }
  return { draw, labels, prepare }
})()
