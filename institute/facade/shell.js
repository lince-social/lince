'use strict'
const icons = {
  park: 'M3 4l6 4 3-5 3 5 6-4-2 13-7 5-7-5z M7 12l3 2 M17 12l-3 2',
  globe:
    'M22 12a10 10 0 1 1-20 0 10 10 0 1 1 20 0 M2 12h20 M12 2c-6 6-6 14 0 20 6-6 6-14 0-20',
  grid: 'M3 3h7v7H3z M14 3h7v7h-7z M3 14h7v7H3z M14 14h7v7h-7z',
  down: 'M6 9l6 6 6-6',
  right: 'M9 6l6 6-6 6',
  back: 'M15 6l-6 6 6 6',
  walk: 'M15 4a1.65 1.65 0 1 1-3.3 0A1.65 1.65 0 1 1 15 4M5 13l2-4 5-1 4 4 4 1 M12 8l-2 6 5 3 1 5M10 14l-3 6-3 2',
  fly: 'M2 11L22 2l-8 20-3-8zM11 14L22 2',
  focus:
    'M8 3H3v5M16 3h5v5M8 21H3v-5M16 21h5v-5M16 12a4 4 0 1 0-8 0 4 4 0 1 0 8 0',
  layers: 'M2 7l10-5 10 5-10 5zM2 12l10 5 10-5 M2 17l10 5 10-5',
  edit: 'M4 16L17 3l4 4-13 13-5 1z M14 6l4 4',
  minus: 'M5 12h14',
  plus: 'M5 12h14 M12 5v14',
  portal: 'M8 21H3V3h13v4 M11 13h11m-5-5 5 5-5 5 M6 4l6 3v14l-6-2z',
  note: 'M3 3h18v12l-6 6H3zM15 21v-6h6M7 8h9M7 12h5',
  terrain: 'M2 20l7-15 6 10 3-5 4 10zM6 12l4-1 2 2 2-1',
  brush: 'M8 15c-3-2-5 4-6 5 3 1 7 1 8-3zM8 15L18 3q5-3 3 2L10 17',
  x: 'M5 5l14 14M5 19L19 5',
  check: 'M4 12l5 5L20 6',
  help: 'M22 12a10 10 0 1 1-20 0 10 10 0 1 1 20 0M9 9a3 3 0 1 1 4 3l-1 2M12 17v.1',
  location:
    'M20 10q0 5-8 12Q4 15 4 10a8 8 0 1 1 16 0 M15 10a3 3 0 1 0-6 0 3 3 0 1 0 6 0',
  arrow: 'M5 19L19 5 M6 5h13v13',
  undo: 'M9 4l-6 6 6 6M3 10h12q8 0 5 10',
}
function icon(k, l = '') {
  return (
    '<svg aria-hidden="true" class="' +
    l +
    '" viewBox="0 0 24 24" fill="none" stroke="currentColor" stroke-linecap="round" stroke-linejoin="round" stroke-width="1.7"><path d="' +
    icons[k] +
    '"/></svg>'
  )
}
const esc = (s) =>
  String(s)
    .replaceAll('&', '&amp;')
    .replaceAll('<', '&lt;')
    .replaceAll('>', '&gt;')
    .replaceAll('"', '&quot;')
const act = (id, label, cls = '') =>
  '<button class="' + cls + '" data-do="' + esc(id) + '">' + label + '</button>'
const row = (key, id, label, sub = '', picked = false) =>
  act(
    id,
    icon(key) +
      '<span>' +
      label +
      (sub ? '<small>' + esc(sub) + '</small>' : '') +
      '</span>' +
      icon(picked ? 'check' : 'right', 'tiny'),
    'row' + (picked ? ' on' : ''),
  )
const pair = (...s) => '<div class="pair">' + s.join('') + '</div>'
const toggle = (id, name, value) =>
  '<label class="pick">' +
  name +
  '<input type="checkbox" data-field="' +
  id +
  '" ' +
  (value ? 'checked' : '') +
  '></label>'
function range(id, label, value, min, max, step, suffix = '') {
  return (
    '<label class="pick"><span class="flex">' +
    label +
    '</span><input type="range" data-field="' +
    id +
    '" min="' +
    min +
    '" max="' +
    max +
    '" step="' +
    step +
    '" value="' +
    value +
    '" data-unit="' +
    suffix +
    '"><output>' +
    value +
    suffix +
    '</output></label>'
  )
}
const drop = (id, label, items, value) =>
  '<label class="pick">' +
  label +
  '<select data-field="' +
  id +
  '">' +
  Object.entries(items)
    .map(
      ([v, n]) =>
        '<option value="' +
        esc(v) +
        '" ' +
        (v == value ? 'selected' : '') +
        '>' +
        n +
        '</option>',
    )
    .join('') +
  '</select></label>'
function coords(dst) {
  return (
    '<div class="coords">' +
    ['x', 'y', 'z']
      .map(
        (k) =>
          '<label>' +
          k.toUpperCase() +
          ' · m<input aria-label="Arrival ' +
          k +
          '" type="number" step="any" data-field="dest.' +
          k +
          '" value="' +
          Number(dst[k].toFixed(2)) +
          '" ' +
          (k === 'y' ? (earth() ? 'disabled' : 'min="0"') : '') +
          '></label>',
      )
      .join('') +
    '</div>'
  )
}
function showPanel(id = '') {
  if (document.pointerLockElement) document.exitPointerLock()
  panel = id
  tool = null
  Globe.pointer(null)
  $('stage').classList.remove('aim')
  motion.stop()
  drawPanel()
  dock()
}
function dock() {
  const make = (k, key, tip, text = '', cls = 'icon') =>
    '<button data-do="' +
    key +
    '" aria-label="' +
    tip +
    '" title="' +
    tip +
    '" class="' +
    cls +
    (panel === key ? ' on' : '') +
    '">' +
    (k ? icon(k) : '') +
    text +
    '</button>'
  const div = '<i class="divider"></i>'
  const control = earth() ? state.scale.mode : 'Pan'
  $('dock').innerHTML =
    make(
      'park',
      'spaces',
      'Workspaces · Tab',
      title(state.active) + icon('down', 'tiny'),
      'park',
    ) +
    div +
    (earth()
      ? make(
          { Walk: 'walk', Fly: 'fly', Orbit: 'globe' }[control],
          'move',
          'Movement · F',
          '<span class="hide-sm">' + control + '</span>',
          '',
        )
      : '') +
    make('minus', 'out', 'Zoom out', '', 'step') +
    '<button id="zoom" data-do="home" title="Return to the start · Home"></button>' +
    make('plus', 'in', 'Zoom in', '', 'step') +
    make('focus', 'places', 'Destinations · G') +
    div +
    (earth() ? make('layers', 'layers', 'Earth layers · L') : '') +
    make(
      'edit',
      'edit',
      'Edit workspace · B',
      '<span class="hide-sm">Edit</span>',
      '',
    ) +
    make('help', 'help', 'Navigation help · ?')
  statusLine()
}
function statusLine() {
  if (!$('zoom')) return
  const p = player(),
    s = Tiles.status()
  $('zoom').textContent = earth()
    ? fmt(p.clear + 1.68)
    : Math.round(p.zoom * 100) + '%'
  let place = earth()
    ? meters(site, p) < 1550
      ? 'Stonehenge'
      : meters(visits.Matterhorn(), p) < 6000
        ? 'Matterhorn'
        : meters(visits['Porto Alegre'](), p) < 11000
          ? 'Porto Alegre'
          : 'Earth'
    : 'Square'
  const desc = earth() ? geoFmt(p) : xyz({ x: p.x, y: 0, z: p.z })
  $('where').textContent = tool
    ? {
        portal: 'Click the floor to place an entrance',
        move: 'Click to move the entrance',
        note: 'Click to place a note',
        sculpt: 'Click the ground to shape it',
        paint: 'Click a patch to change its source',
      }[tool] + '  ·  Esc to finish'
    : place +
      '   ·   ' +
      desc +
      (earth() && s.loading ? '   ·   Loading ' + s.loading : '')
  if ($('coverage')) {
    const summary = Tiles.coverage(p)
      .map(
        ([name, value]) =>
          '<div class="pick"><span>' +
          name +
          '</span><span class="caption">' +
          value +
          '</span></div>',
      )
      .join('')
    if ($('coverage').innerHTML !== summary) $('coverage').innerHTML = summary
  }
  if ($('dataStatus'))
    $('dataStatus').textContent =
      (s.paused ? 'Cooling down' : stream ? 'Online' : 'Local only') +
      ' · ' +
      s.hit +
      ' matching tiles · ' +
      s.loaded +
      ' cached' +
      (s.bad ? ' · ' + s.bad + ' unavailable' : '') +
      (s.count ? ' · ' + s.known + ' supplied heights of ' + s.count : '')
}
function updateMarks() {
  $('marks').replaceChildren()
  for (const item of activeItems()) {
    const el = document.createElement('button')
    el.id = 'mark' + item.id
    el.hidden = earth()
    el.className =
      'marker ' + (item.dest ? 'gate' + (earth() ? '' : ' flatgate') : 'pin')
    el.innerHTML = item.dest
      ? '<strong>' +
        icon('portal') +
        'Enter ' +
        title(other(item.from)) +
        ' <span class="key">E</span></strong><small>' +
        xyz(item.dest) +
        ' m</small>'
      : icon('note') + esc(item.text)
    el.title = item.dest
      ? 'Walk onto this platform or click to enter. Right-click to edit.'
      : 'Edit note'
    el.onclick = () => {
      if (!item.dest || panel === 'edit' || panel === 'portal' || tool) {
        inspect(item)
      } else motion.approach(item)
    }
    el.oncontextmenu = (e) => {
      e.preventDefault()
      inspect(item)
    }
    $('marks').append(el)
  }
  Globe.sync()
}
let draft
function inspect(item) {
  selected = item
  brush.portalRadius = item.radius || 1.5
  draft = { ...(item.dest || {}) }
  showPanel(item.dest ? 'portal' : 'note')
}
function preset(name) {
  Object.assign(state.style, looks[name])
  Tiles.invalidate()
  save()
}
function guide() {
  return (
    '<p>Drag the view to look around. Double-click the ground to move there. Roll the wheel to rise into orbit or descend toward the pointer.</p>' +
    [
      ['W A S D', 'Move'],
      ['Shift', 'Move faster'],
      ['F', 'Walk or fly'],
      ['Space / Q', 'Jump or fly up / descend'],
      ['E', 'Enter the nearest portal'],
      ['M', 'Capture the pointer for mouse look'],
      ['G / L', 'Destinations / layers'],
      ['B', 'Edit this workspace'],
      ['Tab', 'Choose workspace'],
      ['Home', 'Return to the starting position'],
      ['Esc', 'Release pointer or close'],
    ]
      .map(([a, b]) => '<div class="pick"><kbd>' + a + '</kbd>' + b + '</div>')
      .join('') +
    '<p>In Square, drag to pan. The white point is your location. Move it onto a platform or click its label. Right-click a portal to edit it.</p>'
  )
}
function sources() {
  const s = state.style
  return (
    '<h3>Starting looks</h3>' +
    pair(
      ...Object.entries(looks).map(([k, v]) =>
        act(
          'look:' + k,
          k,
          Object.keys(v).every((a) => s[a] === v[a]) ? 'on' : '',
        ),
      ),
    ) +
    '<h3>Surface</h3>' +
    range('sat', 'Satellite', s.sat, 0, 1, 0.05) +
    toggle('dem', 'Terrain elevation', s.dem) +
    (s.dem ? range('gain', 'Relief', s.gain, 0.25, 3, 0.05, '×') : '') +
    toggle('roads', 'Streets and park paths', s.roads) +
    toggle('water', 'Rivers and lakes', s.water) +
    drop(
      'build',
      'Buildings',
      {
        off: 'Off',
        flat: 'Footprints',
        reported: 'Supplied heights',
        estimated: 'Fill missing heights',
      },
      s.build,
    ) +
    (s.build === 'estimated'
      ? range('blocks', 'Assumed height', s.blocks, 3, 60, 1, ' m')
      : '') +
    '<p>Gold roofs use height tags. Grey roofs use estimates. Footprints come from OpenStreetMap.</p>' +
    '<details><summary>Landmarks and alignment</summary>' +
    toggle('stone', 'Stonehenge model', s.stone) +
    toggle('meadow', 'Meadow detail', s.meadow) +
    range('roadsWidth', 'Road width', s.roadsWidth, 0.5, 3, 0.25, '×') +
    range('east', 'Move vectors east', s.east, -60, 60, 1, ' m') +
    range('south', 'Move vectors south', s.south, -60, 60, 1, ' m') +
    row('brush', 'patch', 'Blend a local area') +
    '</details>' +
    '<h3>Map data</h3>' +
    toggle('live', 'Stream visible tiles', stream) +
    drop(
      'detail',
      'Detail ceiling',
      {
        0: 'Base globe',
        6: 'Regional · 6',
        9: 'Landscape · 9',
        12: 'Local · 12 / 14',
      },
      s.detail,
    ) +
    (s.detail < 12
      ? '<p class="note">Streets, water and buildings need Local detail.</p>'
      : '') +
    '<p id="dataStatus"></p><details><summary>Data under you</summary><div id="coverage"></div><p>Imagery adds colour. A separate elevation grid shapes the floor. Streets, water and buildings use vector geometry. The Stonehenge meadow is hand placed.</p></details><p>Streaming sends visible tile coordinates to VersaTiles. It switches off on reload. Missing tiles use coarser data where available.</p>' +
    row('location', 'places', 'Go to sample areas')
  )
}
function locate() {
  const p = state.scale
  const fields = [
    ['lat', 'Latitude', p.lat / rad, -85.05, 85.05],
    ['lon', 'Longitude', p.lon / rad, -180, 180],
    ['alt', 'Height · m', p.clear, 0, 65000000],
  ]
  return (
    '<details><summary>Go to coordinates</summary><div class="coords">' +
    fields
      .map(
        ([id, label, n, min, max]) =>
          '<label>' +
          label +
          '<input id="' +
          id +
          '" type="number" step="any" min="' +
          min +
          '" max="' +
          max +
          '" value="' +
          Number(n.toFixed(6)) +
          '" required></label>',
      )
      .join('') +
    '</div>' +
    '<p>Decimal degrees and height above ground. Use negative values for south and west.</p>' +
    pair(act('locate', 'Go here', 'primary')) +
    '</details>'
  )
}
const heads = {
  spaces: 'Workspaces',
  move: 'Movement',
  places: 'Destinations',
  layers: 'Earth layers',
  edit: 'Edit workspace',
  help: 'Navigation',
  portal: 'Portal',
  note: 'Field note',
  patch: 'Surface brush',
  newPortal: 'Place a portal',
}
function drawPanel() {
  let box = $('drawer')
  box.hidden = !panel
  if (!panel) {
    box.replaceChildren()
    return
  }
  let s = '',
    p = player()
  switch (panel) {
    case 'layers':
      s = sources()
      break
    case 'spaces':
      s =
        row('globe', 'switch:scale', 'Scale', 'Earth · Stonehenge', earth()) +
        row('grid', 'switch:square', 'Square', 'Flat workspace', !earth()) +
        '<p class="note">Only the focused workspace runs. Your position is saved on leaving.</p>' +
        row(
          'undo',
          'reset',
          'Reset demo',
          'Restore both starting positions and portals',
        )
      break
    case 'move':
      s =
        row(
          'walk',
          'travel:Walk',
          'Walk',
          'Follow the ground. Space jumps.',
          p.mode === 'Walk',
        ) +
        row(
          'fly',
          'travel:Fly',
          'Fly',
          'W follows your gaze. Space rises, Q descends.',
          p.mode === 'Fly',
        ) +
        row(
          'globe',
          'travel:Orbit',
          'Orbit',
          'Drag the planet. Zoom toward the pointer.',
          p.mode === 'Orbit',
        ) +
        '<h3>Response</h3>' +
        range('speed', 'Movement speed', state.speed, 0.25, 4, 0.25, '×') +
        range(
          'sensitivity',
          'Look sensitivity',
          state.sensitivity,
          0.25,
          3,
          0.05,
          '×',
        ) +
        row(
          'focus',
          'lock',
          'Mouse look',
          'Press Escape to release the pointer',
        )
      break
    case 'places':
      s = earth()
        ? [
            ['Stonehenge', 'Walk · Stone circle and portal'],
            ['Salisbury', 'Fly · Salisbury Plain'],
            ['Earth', 'Orbit · Drag the globe, zoom to land'],
            ['Matterhorn', 'Fly · Satellite and alpine elevation'],
            ['Porto Alegre', 'Fly · Street map and building heights'],
          ]
            .map(([n, d]) => row('location', 'go:' + n, n, d))
            .join('') +
          toggle(
            'followLooks',
            'Use sample layers on arrival',
            state.followLooks,
          ) +
          locate()
        : row('focus', 'home', 'Origin', 'X 0   Y 0   Z 0')
      s +=
        '<h3>Here</h3>' +
        activeItems()
          .map((v) =>
            row(
              v.dest ? 'portal' : 'note',
              'find:' + v.id,
              v.dest
                ? 'Portal to ' + title(other(v.from))
                : esc(v.text).slice(0, 40),
              'Move nearby',
            ),
          )
          .join('')
      break
    case 'edit':
      s =
        row(
          'portal',
          'newPortal',
          'Place a portal',
          'Link this floor to ' + title(other(state.active)),
        ) +
        row(
          'note',
          'placeNote',
          'Place a field note',
          'Keep a label at a fixed position',
        ) +
        (earth()
          ? row(
              'terrain',
              'patch',
              'Shape or paint the surface',
              'Dig, raise or mask local imagery',
            )
          : '') +
        '<h3>On this workspace</h3>' +
        activeItems()
          .map((v) =>
            row(
              v.dest ? 'portal' : 'note',
              'inspect:' + v.id,
              v.dest
                ? 'Enter ' + title(other(v.from))
                : esc(v.text).slice(0, 48),
              v.dest ? xyz(v.dest) : 'Edit note',
            ),
          )
          .join('')
      break
    case 'newPortal':
    case 'portal': {
      const fresh = panel === 'newPortal'
      s =
        '<p>Entering switches to <b>' +
        title(other(state.active)) +
        '</b>. Choose where you arrive.</p>' +
        coords(draft) +
        '<p>' +
        (earth()
          ? 'Square uses X and Z on its plane. Y stays at zero.'
          : 'Metres from Stonehenge. X east, Z south, Y above ground.') +
        '</p>' +
        range(
          'portalRadius',
          'Trigger radius',
          brush.portalRadius,
          0.5,
          6,
          0.25,
          ' m',
        ) +
        (fresh
          ? toggle('twoWay', 'Add a return platform', brush.twoWay) +
            pair(act('armPortal', 'Choose location', 'primary'))
          : pair(
              act('applyPortal', 'Save arrival', 'primary'),
              act('movePortal', 'Move'),
              act('remove', 'Remove', 'warn'),
            ))
      if (!fresh && selected.pair)
        s +=
          '<p>The return platform is independently editable. Removing this pair removes both ends.</p>'
      break
    }
    case 'note':
      s =
        '<textarea id="noteText" maxlength="160" rows="4" aria-label="Field note">' +
        esc(selected.text) +
        '</textarea>' +
        pair(
          act('saveNote', 'Save note', 'primary'),
          act('remove', 'Remove', 'warn'),
        )
      break
    case 'patch':
      s =
        '<p>Choose a brush, then click the ground. Each stroke stays local to this copy.</p>' +
        drop(
          'paint',
          'Operation',
          {
            Dig: 'Dig',
            Raise: 'Raise',
            Map: 'Show map',
            Imagery: 'Show imagery',
          },
          brush.paint,
        ) +
        range(
          'size',
          'Radius',
          brush.size,
          1,
          brush.paint === 'Dig' || brush.paint === 'Raise' ? 35 : 650,
          1,
          ' m',
        ) +
        (['Raise', 'Dig'].includes(brush.paint)
          ? range('power', 'Depth', brush.power, 0.25, 6, 0.25, ' m')
          : '<p>Map strokes reveal nearby streets and water where available. Imagery hides streets and buildings. Painting at Stonehenge switches off Meadow detail.</p>') +
        range('soft', 'Feather', brush.soft, 0.1, 1, 0.05) +
        pair(
          act('armBrush', 'Start painting', 'primary'),
          act('undo', 'Undo last stroke'),
        ) +
        '<p>' +
        state.edits.length +
        ' stored strokes. Dig and Raise reshape the floor. Tunnels are outside this demo.</p>'
      break
    case 'help':
      s = guide()
      break
  }
  box.innerHTML =
    '<header>' +
    (['note', 'portal', 'newPortal', 'patch'].includes(panel)
      ? act('edit', icon('back'))
      : '') +
    '<span>' +
    heads[panel] +
    '</span>' +
    act('close', icon('x')) +
    '</header><article>' +
    s +
    '</article>'
  box.scrollTop = 0
  statusLine()
}

function changeField(input) {
  const key = input.dataset.field,
    v =
      input.type === 'checkbox'
        ? input.checked
        : ['paint', 'build'].includes(key)
          ? input.value
          : Number(input.value)
  if (input.type === 'range')
    input.nextElementSibling.textContent = v + input.dataset.unit
  if (key === 'live') {
    stream = v
    Tiles.cancel()
    Tiles.resume()
    return
  }
  if (key.startsWith('dest.')) {
    draft[key.slice(5)] = clamp(v, key === 'dest.y' ? 0 : -19999000, 19999000)
    return
  }
  if (['speed', 'sensitivity', 'followLooks'].includes(key)) state[key] = v
  else if (key in brush) {
    brush[key] = v
    if (key === 'paint') {
      brush.size = ['Raise', 'Dig'].includes(v) ? 5 : 150
      drawPanel()
    }
  } else {
    state.style[key] = v
    Tiles.invalidate()
    if (['build', 'dem', 'detail'].includes(key)) {
      const pos = $('drawer').scrollTop
      drawPanel()
      $('drawer').scrollTop = pos
    } else if (panel === 'layers') {
      for (const [k, v] of Object.entries(looks))
        $('drawer')
          .querySelector('[data-do="look:' + k + '"]')
          ?.classList.toggle(
            'on',
            Object.keys(v).every((a) => state.style[a] === v[a]),
          )
    }
  }
  save()
}
function arm(kind) {
  showPanel()
  tool = kind
  $('stage').classList.add('aim')
  statusLine()
}
function addAt(pt) {
  if (!pt) return toast('Aim at the ground within view')
  if (tool === 'portal') {
    const entry = {
      id: uid(),
      from: state.active,
      ...pt,
      dest: { ...draft },
      radius: brush.portalRadius,
    }
    state.portals.push(entry)
    if (brush.twoWay) {
      const returnAt = earth()
        ? { x: draft.x, z: draft.z - 3 - entry.radius }
        : offset(site, draft.x, draft.z - 3 - entry.radius)
      const here = earth() ? local(pt, site) : pt
      const back = {
        id: uid(),
        from: other(state.active),
        ...returnAt,
        radius: entry.radius,
        dest: { x: here.x, y: 0, z: here.z + entry.radius + 3 },
        pair: entry.id,
      }
      entry.pair = back.id
      state.portals.push(back)
    }
    motion.block(entry)
    showPanel()
    toast('Portal placed · Right-click the label to edit')
  } else if (tool === 'move') {
    Object.assign(selected, pt, {
      dest: { ...draft },
      radius: brush.portalRadius,
    })
    motion.block(selected)
    showPanel()
  } else if (tool === 'note') {
    let note = { id: uid(), from: state.active, ...pt, text: 'Field note' }
    state.pins.push(note)
    inspect(note)
  } else {
    if (tool === 'sculpt' && player().clear > 1200)
      return toast('Move below 1,200 m to shape the floor')
    let op = {
      ...pt,
      size: brush.size,
      soft: brush.soft,
      paint: brush.paint,
      depth:
        tool === 'sculpt' ? brush.power * (brush.paint === 'Dig' ? -1 : 1) : 0,
    }
    state.edits.push(op)
    if (tool === 'sculpt') Globe.edit()
    else {
      if (meters(site, pt) < 150 + brush.size && state.style.meadow) {
        op.hidMeadow = true
        state.style.meadow = false
      }
      Tiles.invalidate()
    }
    toast(brush.paint + ' · ' + fmt(brush.size) + ' radius · Ctrl Z to undo')
  }
  save()
  updateMarks()
}
function undoStroke() {
  const op = state.edits.pop()
  if (!op) return toast('No more strokes')
  if (op.hidMeadow) state.style.meadow = true
  Globe.edit()
  save()
  toast('Last stroke removed')
  if (panel === 'patch') drawPanel()
}
function press(s) {
  let [key, a] = s.split(':'),
    item = activeItems().find((v) => v.id === Number(a))
  if (key === 'newPortal') {
    draft = earth() ? { x: 4, y: 0, z: 2 } : { x: -9, y: 0, z: 33 }
    brush.twoWay = true
    brush.portalRadius = 1.5
  }
  if (key in heads) {
    showPanel(panel === key ? '' : key)
    return
  }
  switch (key) {
    case 'switch':
      motion.switchTo(a)
      break
    case 'reset':
      if (
        confirm(
          'Reset both demo workspaces, including portals, notes and surface edits?',
        )
      ) {
        Object.assign(state, defaults())
        stream = false
        Globe.edit()
        motion.switchTo('scale')
        save()
      }
      break
    case 'look':
      preset(a)
      drawPanel()
      break
    case 'travel':
      motion.travel(a)
      break
    case 'lock':
      showPanel()
      $('earth')
        .requestPointerLock()
        ?.catch(() => toast('Drag to look around'))
      break
    case 'home':
      motion.home()
      break
    case 'go':
      motion.go(a)
      break
    case 'locate': {
      if (!['lat', 'lon', 'alt'].every((id) => $(id).reportValidity())) return
      const clear = $('alt').valueAsNumber
      motion.setPose({
        lat: $('lat').valueAsNumber * rad,
        lon: $('lon').valueAsNumber * rad,
        yaw: 0,
        pitch: clear > 30 ? -pi / 2 : -0.09,
        clear,
        mode: clear >= 5000 ? 'Orbit' : clear ? 'Fly' : 'Walk',
      })
      break
    }
    case 'out':
    case 'in':
      motion.zoom(key === 'out' ? 1 : -1)
      break
    case 'find':
      motion.find(item)
      break
    case 'inspect':
      inspect(item)
      break
    case 'close':
      showPanel()
      break
    case 'armPortal':
      arm('portal')
      break
    case 'movePortal':
      arm('move')
      break
    case 'placeNote':
      arm('note')
      break
    case 'armBrush':
      arm(['Dig', 'Raise'].includes(brush.paint) ? 'sculpt' : 'paint')
      break
    case 'undo':
      undoStroke()
      break
    case 'applyPortal':
      selected.dest = { ...draft }
      selected.radius = brush.portalRadius
      motion.block(selected)
      showPanel()
      updateMarks()
      save()
      break
    case 'saveNote':
      selected.text = $('noteText').value.trim() || 'Field note'
      showPanel()
      updateMarks()
      save()
      break
    case 'remove':
      if (
        selected.pair &&
        !confirm('Remove this portal and its return platform?')
      )
        break
      state.portals = state.portals.filter(
        (o) => o !== selected && o.id !== selected.pair,
      )
      state.pins = state.pins.filter((o) => o !== selected)
      updateMarks()
      save()
      showPanel('edit')
      break
  }
}
$('shell').addEventListener('click', (e) => {
  const b = e.target.closest('[data-do]')
  if (b) press(b.dataset.do)
})
$('drawer').addEventListener('input', (e) => {
  if (e.target.dataset.field) changeField(e.target)
})
