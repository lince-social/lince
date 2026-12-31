'use strict'
const T = THREE,
  V = T.Vector3,
  Q = T.Quaternion,
  M = T.Matrix4,
  $ = (id) => document.getElementById(id)
const R = 6371008.8,
  pi = Math.PI,
  rad = pi / 180,
  tau = pi * 2,
  clamp = (n, l, h) => Math.max(l, Math.min(h, n)),
  mix = (a, b, t) => a + (b - a) * t
function smooth(a, b, x) {
  let f = clamp((x - a) / (b - a), 0, 1)
  return f * f * (3 - 2 * f)
}
const unit = ({ lat, lon }) =>
  new V(
    Math.sin(lon) * Math.cos(lat),
    Math.sin(lat),
    Math.cos(lon) * Math.cos(lat),
  )
const at = (v) => ({
  lat: Math.atan2(v.y, Math.hypot(v.x, v.z)),
  lon: Math.atan2(v.x, v.z),
})
function frame(p) {
  const east = new V(Math.cos(p.lon), 0, -Math.sin(p.lon)),
    up = unit(p)
  return new Q().setFromRotationMatrix(
    new M().makeBasis(east, up, east.clone().cross(up)),
  )
}
function offset(p, x, z) {
  const a = Math.hypot(x, z) / R
  return a
    ? at(
        new V(x, 0, z)
          .normalize()
          .multiplyScalar(Math.sin(a))
          .applyQuaternion(frame(p))
          .addScaledVector(unit(p), Math.cos(a)),
      )
    : { lat: p.lat, lon: p.lon }
}
function local(p, anchor) {
  const v = unit(p).applyQuaternion(frame(anchor).invert()),
    d = Math.hypot(v.x, v.z)
  return v.multiplyScalar((R * Math.atan2(d, v.y)) / (d || 1))
}
function meters(a, b) {
  return unit(a).distanceTo(unit(b)) * R
}
function place(obj, p, h = 0) {
  obj.position.copy(unit(p)).multiplyScalar(R + h)
  obj.quaternion.copy(frame(p))
  return obj
}
const site = { lat: 51.1789 * rad, lon: -1.8262 * rad }
const start = () => ({
  ...offset(site, -9, 33),
  yaw: 0.12,
  pitch: 0.026,
  mode: 'Walk',
  clear: 0,
})
const views = ['Terrain', 'City']
const visits = {
  Stonehenge: start,
  Salisbury: () => ({
    ...site,
    clear: 1450,
    pitch: -1.36,
    yaw: 0,
    mode: 'Fly',
  }),
  Matterhorn: () => ({
    lat: 45.958 * rad,
    lon: 7.654 * rad,
    clear: 2400,
    pitch: -0.55,
    yaw: 0.15,
    mode: 'Fly',
  }),
  'Porto Alegre': () => ({
    lat: -30.0474 * rad,
    lon: -51.17429 * rad,
    clear: 2980,
    pitch: -pi / 2,
    yaw: 0,
    mode: 'Orbit',
  }),
  Earth: () => ({
    lat: 34 * rad,
    lon: -10 * rad,
    clear: 14100000,
    pitch: -pi / 2,
    yaw: 0,
    mode: 'Orbit',
  }),
}
const defaults = () => ({
  active: 'scale',
  streaming: true,
  followLooks: true,
  scale: start(),
  square: { x: 0, z: 0, zoom: 1 },
  style: {
    view: 'Terrain',
    dem: true,
    gain: 1,
    detail: 12,
    viewDistance: 0,
    fog: false,
    stone: true,
    meadow: true,
    names: true,
    footprints: true,
    places: true,
  },
  speed: 1,
  sensitivity: 1,
  portals: [
    {
      id: 1,
      from: 'scale',
      ...offset(site, -10.85, 26.9),
      radius: 1.55,
      dest: { x: 0, y: 0, z: 0 },
      pair: 2,
    },
    {
      id: 2,
      from: 'square',
      x: 0,
      z: -3.2,
      radius: 1.25,
      dest: { x: -9, y: 0, z: 33 },
      pair: 1,
    },
  ],
  pins: [],
  edits: [],
})
const storeKey = 'park.facade.earth.1'
const state = defaults()
try {
  const data = JSON.parse(localStorage.getItem(storeKey))
  if (data?.scale && data?.portals && data?.square) {
    const { style, ...content } = data
    Object.assign(state, content)
    if (views.includes(style?.view)) Object.assign(state.style, style)
    else if (style?.roads || style?.water)
      Object.assign(state.style, { view: 'City', meadow: false })
    for (const e of state.edits) {
      if (e.paint === 'Map') e.paint = 'City'
      if (e.paint === 'Imagery') e.paint = 'Terrain'
    }
  }
} catch {}
const earth = () => state.active === 'scale'
const player = () => state[state.active]
const other = (from) => (from === 'scale' ? 'square' : 'scale')
const title = (k) => (k === 'scale' ? 'Scale' : 'Square')
const geoFmt = (p) =>
  Math.abs(p.lat / rad).toFixed(4) +
  '° ' +
  (p.lat < 0 ? 'S' : 'N') +
  '  ' +
  Math.abs(p.lon / rad).toFixed(4) +
  '° ' +
  (p.lon < 0 ? 'W' : 'E')
const fmt = (n) =>
  n >= 10000
    ? Math.round(n / 1000).toLocaleString('en') + ' km'
    : n >= 1000
      ? (n / 1000).toFixed(1) + ' km'
      : (n < 10 ? n.toFixed(1) : Math.round(n)) + ' m'
const xyz = (p) =>
  'X ' + +p.x.toFixed(1) + '   Y ' + +p.y.toFixed(1) + '   Z ' + +p.z.toFixed(1)
let stream =
    state.streaming && !new URLSearchParams(location.search).has('offline'),
  mode = '',
  tool = null,
  brush = { radius: 425, size: 5, power: 1, paint: 'Dig', soft: 0.34 },
  panel = '',
  selected = null,
  timer
function toast(s) {
  $('notice').textContent = s
  clearTimeout(timer)
  timer = setTimeout(() => ($('notice').textContent = ''), 3100)
}
function save() {
  try {
    localStorage.setItem(storeKey, JSON.stringify(state))
  } catch {
    toast('Changes last for this session only')
  }
}
window.addEventListener('pagehide', save)
function activeItems() {
  return [...state.portals, ...state.pins].filter(
    (item) => item.from === state.active,
  )
}
function canvas(n) {
  let out = document.createElement('canvas')
  out.width = out.height = n
  return out
}
function seed(i) {
  return () => {
    i = (Math.imul(i, 1664525) + 1013904223) >>> 0
    return i / 4294967296
  }
}
const images = {}
const ready = Promise.all(
  Object.entries(parkMaps).map(async ([key, src]) => {
    const i = new Image()
    i.src = src
    await i.decode()
    images[key] = i
  }),
)
function texture(id, color = true) {
  const m = new T.Texture(images[id])
  m.needsUpdate = true
  m.wrapS = m.wrapT = T.RepeatWrapping
  m.anisotropy = 4
  if (color) m.colorSpace = T.SRGBColorSpace
  return m
}
function layerAt(e, p) {
  if (Math.abs(p.lat - e.lat) * R > e.size) return 0
  return 1 - smooth(1 - e.soft, 1, meters(e, p) / e.size)
}
function delta(p) {
  let v = 0
  for (let e of state.edits) if (e.depth) v += layerAt(e, p) * e.depth
  return v
}
function uid() {
  return (
    1 +
    Math.max(
      0,
      ...state.portals.map((p) => p.id),
      ...state.pins.map((p) => p.id),
    )
  )
}
function cityAt(p) {
  for (let i = state.edits.length - 1; i >= 0; i--) {
    const op = state.edits[i]
    if (!op.depth && layerAt(op, p) > 0.5) return op.paint === 'City'
  }
  return state.style.view === 'City'
}
