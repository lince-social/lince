'use strict'
const motion = (() => {
  const keys = new Set(),
    blocked = new Set()
  let drag = null,
    route = null,
    busy = false,
    speedX = 0,
    speedZ = 0,
    speedY = 0,
    jump = 0,
    goal = null,
    savedPitch = 0.01,
    aim = null,
    lastFrame = 0,
    lastStatus = 0,
    previous = 0,
    activeUntil = 0,
    near = null
  function stop() {
    keys.clear()
    speedX = speedY = speedZ = 0
    route = goal = drag = aim = null
    activeUntil = performance.now() + 1300
  }
  function distance(a, b) {
    return earth() ? meters(a, b) : Math.hypot(a.x - b.x, a.z - b.z)
  }
  function block(v) {
    if (distance(v, player()) < v.radius + 0.6) blocked.add(v.id)
  }
  function move(p, x, z, collision) {
    if (earth()) {
      let q = offset(p, x, z)
      if (collision) q = Globe.avoid(q)
      p.lat = q.lat
      p.lon = q.lon
    } else {
      p.x += x
      p.z += z
    }
  }
  function mount() {
    $('earth').hidden = !earth()
    $('square').hidden = earth()
    $('focus').hidden = earth()
    document.title = 'Park · ' + title(state.active)
    $('credits').innerHTML = earth()
      ? '<a href="https://versatiles.org/sources/" target="_blank" rel="noopener">VersaTiles</a> · <a href="https://www.openstreetmap.org/copyright" target="_blank" rel="noopener">© OpenStreetMap contributors</a> · <a href="https://mapterhorn.com/attribution/" target="_blank" rel="noopener">© Mapterhorn</a> · <a href="https://s2gm.land.copernicus.eu/" target="_blank" rel="noopener">Copernicus Sentinel-2</a> · NASA'
      : ''
    showPanel()
    updateMarks()
    blocked.clear()
    state.portals.filter((v) => v.from === state.active).forEach(block)
    if (earth()) Tiles.invalidate()
    else {
      Tiles.pause()
      flat()
    }
    save()
  }
  function switchTo(ws, dest) {
    if (busy) return
    near = null
    const old = state.active
    state.active = ws
    if (dest) {
      if (earth()) {
        const p = offset(site, dest.x, dest.z)
        state.scale = {
          ...start(),
          ...p,
          clear: dest.y,
          mode: dest.y ? 'Fly' : 'Walk',
        }
      } else state.square = { x: dest.x, z: dest.z, zoom: 1 }
    }
    jump = 0
    mount()
    if (old !== ws) toast(title(old) + ' paused   ·   ' + title(ws) + ' active')
  }
  function enter(v) {
    if (busy || v.from !== state.active) return
    busy = true
    stop()
    $('shade').classList.add('fade')
    setTimeout(() => {
      busy = false
      switchTo(other(v.from), v.dest)
      $('shade').classList.remove('fade')
    }, 165)
  }
  function setPose(p) {
    stop()
    jump = 0
    Object.assign(player(), p)
    showPanel()
    dock()
    for (const v of activeItems()) if (v.dest) block(v)
    Tiles.invalidate()
    save()
  }
  function home() {
    if (earth()) preset('Terrain')
    setPose(earth() ? start() : defaults().square)
  }
  function go(name, applyView = state.followLooks) {
    if (!earth()) switchTo('scale')
    if (applyView) preset(name === 'Porto Alegre' ? 'City' : 'Terrain')
    setPose(visits[name]())
  }
  function approach(v) {
    if (!v || busy) return
    showPanel()
    const p = player()
    blocked.delete(v.id)
    const d = distance(p, v)
    if (d < v.radius && (p.clear || 0) < 2) return enter(v)
    if (d > 75 || (p.clear || 0) > 65) return find(v)
    route = {
      target: v,
      from: { ...p },
      duration: clamp(180 * d, 450, 2400),
      time: performance.now(),
    }
  }
  function find(v) {
    if (!v) return
    if (v.kind === 'room') return setPose(Room.entrance(v))
    if (!earth()) {
      setPose({ x: v.x, z: v.z + 4 + (v.radius || 1), zoom: 1 })
      return
    }
    setPose({
      ...start(),
      ...offset(v, 0, 5 + (v.radius || 1)),
      yaw: 0,
      pitch: -0.14,
    })
  }
  function travel(m) {
    if (!earth()) return
    const p = player()
    stop()
    showPanel()
    jump = 0
    if (m === 'Walk') {
      p.clear = 0
      p.pitch = clamp(p.pitch, -0.24, 0.18)
    }
    if (m === 'Fly' && p.pitch < -1.36) p.pitch = -0.65
    if (m === 'Orbit') {
      p.pitch = -pi / 2
      p.yaw = 0
      p.clear = Math.max(p.clear, 120)
    }
    p.mode = m
    dock()
    save()
  }
  const pixelsPerMeter = () =>
    clamp((innerHeight / 2 - 108) / 4.45, 8, 58) * state.square.zoom
  function flatXY(x, y) {
    const p = player(),
      k = pixelsPerMeter()
    return {
      x: p.x + (x - innerWidth * 0.5) / k,
      z: p.z + (y - innerHeight * 0.5) / k,
    }
  }
  function flat() {
    const p = state.square,
      k = pixelsPerMeter()
    for (let [id, size] of [
      ['square', k],
      ['plane', k * 5],
    ]) {
      const s = $(id).style
      s.backgroundSize = size + 'px ' + size + 'px'
      s.backgroundPosition =
        innerWidth / 2 - p.x * k + 'px ' + (innerHeight / 2 - p.z * k) + 'px'
    }
    for (const v of activeItems()) {
      const el = $('mark' + v.id)
      if (!el) continue
      const left = innerWidth / 2 + (v.x - p.x) * k,
        top = innerHeight / 2 + (v.z - p.z) * k
      el.style.left = left + 'px'
      el.style.top = top + 'px'
      if (v.dest) el.style.setProperty('--r', v.radius * k + 'px')
    }
  }
  function zoom(amount, x = innerWidth / 2, y = innerHeight / 2) {
    if (busy) return
    const p = player(),
      f = Math.exp(clamp(amount, -1.8, 1.8) * 0.48)
    route = null
    if (!earth()) {
      let before = flatXY(x, y)
      p.zoom = clamp(p.zoom / f, 0.14, 4)
      let after = flatXY(x, y)
      move(p, before.x - after.x, before.z - after.z)
      flat()
      statusLine()
      return
    }
    if (p.mode === 'Walk' && goal === null && amount < 0) {
      let t = Globe.pick(x, y)
      if (t && meters(t, p) < 90) walkTo(t)
      else move(p, Math.sin(p.yaw) * 0.6, -Math.cos(p.yaw) * 0.6, true)
      return
    }
    if (p.mode === 'Walk') {
      savedPitch = p.pitch
      p.mode = 'Fly'
      dock()
    }
    const desired = clamp(((goal ?? p.clear) + 3) * f - 3, 0, 65000000)
    if (amount < 0 && p.clear > 80) {
      const t = Globe.pick(x, y)
      if (t) aim = t
    } else aim = null
    goal = desired
    activeUntil = performance.now() + 1000
  }
  function walkTo(t) {
    let p = player()
    if (!t) return
    if (earth() && p.clear > 10) {
      Object.assign(p, t)
      p.pitch = -pi / 2
      aim = null
      goal = clamp(p.clear * 0.175, 0, 65000000)
      return
    }
    let d = distance(p, t)
    if (d > 170) return toast('Pick a closer spot or switch to Fly')
    route = {
      target: t,
      from: { ...p },
      duration: clamp(210 * d, 240, 5400),
      time: performance.now(),
    }
  }
  function wheelStep(p, dt) {
    if (goal === null) return
    const a = p.clear,
      done = Math.abs(a - goal) < Math.max(0.012, goal * 0.002)
    p.clear = done
      ? goal
      : Math.expm1(mix(Math.log1p(a), Math.log1p(goal), 1 - Math.exp(-dt * 11)))
    if (aim && a > p.clear) {
      const delta = local(aim, p),
        fraction = clamp(1 - (p.clear + 1) / (a + 1), 0, 1)
      Object.assign(p, offset(p, delta.x * fraction, delta.z * fraction))
    }
    const m =
      p.clear < 0.012
        ? 'Walk'
        : p.clear >= 5000 ||
            (p.mode === 'Orbit' && p.clear > 90) ||
            (state.style.view === 'City' && p.clear > 90)
          ? 'Orbit'
          : 'Fly'
    if (m !== p.mode) {
      p.mode = m
      dock()
    }
    const target =
      -pi * 0.5 * smooth(0, 5.4, Math.log1p(p.clear)) +
      savedPitch * (1 - smooth(0, 3, Math.log1p(p.clear)))
    p.pitch = done ? target : mix(p.pitch, target, 1 - Math.exp(-dt * 7))
    if (done) goal = aim = null
  }
  function step(time, dt) {
    const p = player(),
      key = (a) => Number(keys.has(a)),
      plane = !earth(),
      before = !plane && state.pins.length ? { ...p } : null
    if (!plane) wheelStep(p, dt)
    if (route) {
      const a = route.from,
        b = route.target,
        k = smooth(0, 1, (time - route.time) / route.duration)
      if (earth()) {
        let d = local(b, a)
        const target = offset(a, d.x * k, d.z * k),
          safe = p.mode === 'Walk' ? Globe.avoid(target) : target
        Object.assign(p, safe)
        p.clear = a.clear * (1 - k)
        if (meters(safe, target) > 0.02) route = null
      } else {
        p.x = mix(a.x, b.x, k)
        p.z = mix(a.z, b.z, k)
      }
      if (k === 1) {
        route = null
        save()
      }
    }
    let x = key('KeyD') - key('KeyA'),
      z = key('KeyS') - key('KeyW')
    let run = key('ShiftLeft') || key('ShiftRight')
    let fly = p.mode === 'Fly',
      walk = p.mode === 'Walk',
      pitch = fly ? p.pitch : 0
    let speed =
      (plane ? 5 / p.zoom : walk ? 3.45 : 9 + p.clear * 0.77) *
      state.speed *
      (run ? 3 : 1)
    let dir = p.yaw || 0,
      f = 1 - Math.exp(-dt * (x || z ? 10 : 16))
    if (!plane) {
      p.yaw += (key('ArrowRight') - key('ArrowLeft')) * dt * 1.61
      p.pitch = clamp(
        p.pitch + (key('ArrowUp') - key('ArrowDown')) * dt * 1.3,
        -pi / 2,
        1.54,
      )
    } else {
      x += key('ArrowRight') - key('ArrowLeft')
      z += key('ArrowDown') - key('ArrowUp')
    }
    const v = Math.max(1, Math.hypot(x, z))
    const dx =
      (speed * (x * Math.cos(dir) - z * Math.cos(pitch) * Math.sin(dir))) / v
    const dz =
      (speed * (x * Math.sin(dir) + z * Math.cos(pitch) * Math.cos(dir))) / v
    speedX = mix(speedX, dx, f)
    speedZ = mix(speedZ, dz, f)
    if (Math.hypot(speedX, speedZ) > 0.001)
      move(p, speedX * dt, speedZ * dt, walk)
    if (fly) {
      const vertical = key('Space') - key('KeyQ') - (z * Math.sin(pitch)) / v
      speedY = mix(speedY, speed * vertical, f)
      p.clear = clamp(p.clear + speedY * dt, 0, 65000000)
    } else if (walk && goal === null) {
      jump -= 9.81 * dt
      p.clear = Math.max(0, p.clear + jump * dt)
      if (!p.clear) jump = 0
    }
    if (before && Room.step(before, dt)) activeUntil = time + 250
    near = null
    for (const v of state.portals)
      if (v.from === state.active) {
        const d = distance(p, v)
        if (d > v.radius + 0.42) blocked.delete(v.id)
        if (!near || d < distance(p, near)) near = v
        if (
          !tool &&
          !panel &&
          d <= v.radius &&
          (p.clear || 0) < 1.55 &&
          !blocked.has(v.id)
        ) {
          enter(v)
          break
        }
      }
  }
  function frameLoop(time) {
    requestAnimationFrame(frameLoop)
    if (busy || document.hidden) return
    const dt = clamp((time - previous) / 1000, 0, 0.085)
    previous = time
    const moving =
      drag ||
      keys.size ||
      route ||
      goal !== null ||
      Math.abs(speedY) + Math.abs(speedX) + Math.abs(speedZ) > 0.001 ||
      (earth() && state.scale.mode === 'Walk' && state.scale.clear > 0)
    if (moving) activeUntil = time + 450
    if (
      !moving &&
      time > activeUntil &&
      time - lastFrame <
        (near && earth() && distance(player(), near) < 40 ? 66 : 260)
    )
      return
    step(time, dt)
    if (earth()) Globe.draw(time)
    else flat()
    if (time - lastStatus > 230) {
      statusLine()
      lastStatus = time
    }
    lastFrame = time
  }
  function look(dx, dy) {
    let p = player()
    p.yaw += dx * 0.0034 * state.sensitivity
    p.pitch = clamp(p.pitch - dy * 0.0034 * state.sensitivity, -pi / 2, 1.53)
    activeUntil = performance.now() + 400
  }
  function samplePaint(e) {
    const at = Globe.pick(e.clientX, e.clientY)
    if (!at || drag.points.length >= 320) return
    const from = drag.points.at(-1)
    if (!from) {
      drag.points.push(at)
      return
    }
    const distance = meters(from, at)
    if (distance < brush.radius * 0.22) return
    const delta = local(at, from)
    const n = Math.min(
      320 - drag.points.length,
      Math.ceil(distance / (brush.radius * 0.38)),
    )
    for (let i = 1; i <= n; i++)
      drag.points.push(offset(from, (delta.x * i) / n, (delta.z * i) / n))
  }
  const stage = $('stage')
  stage.addEventListener('pointerdown', (e) => {
    if (e.target.closest('.marker') || busy || document.pointerLockElement)
      return
    if (panel) {
      showPanel()
      return
    }
    stage.setPointerCapture(e.pointerId)
    drag = {
      x: e.clientX,
      y: e.clientY,
      x0: e.clientX,
      y0: e.clientY,
      button: e.button,
      points: [],
    }
    if (tool === 'paint' && !e.button) samplePaint(e)
    route = goal = null
  })
  stage.onpointermove = (e) => {
    if (tool) Globe.pointer([e.clientX, e.clientY])
    if (!drag) return
    if (tool === 'paint' && !drag.button) {
      samplePaint(e)
      return
    }
    const dx = e.clientX - drag.x,
      dy = e.clientY - drag.y,
      p = player()
    drag.x = e.clientX
    drag.y = e.clientY
    if (!earth()) {
      move(p, -dx / pixelsPerMeter(), -dy / pixelsPerMeter())
      flat()
      return
    }
    if (p.mode === 'Orbit' || drag.button === 2) {
      let ratio =
        (2 * Math.tan((61 * rad) / 2) * (p.clear + 1.68)) / innerHeight
      move(
        p,
        (-dx * Math.cos(p.yaw) + dy * Math.sin(p.yaw)) * ratio,
        (-dx * Math.sin(p.yaw) - dy * Math.cos(p.yaw)) * ratio,
        p.mode === 'Walk',
      )
    } else look(dx, dy)
  }
  stage.onpointerup = (e) => {
    if (drag && tool === 'paint') {
      if (!drag.button) {
        samplePaint(e)
        paintPath(drag.points)
      }
    } else if (
      drag &&
      tool &&
      Math.hypot(e.clientX - drag.x0, e.clientY - drag.y0) < 7
    )
      addAt(
        earth()
          ? Globe.pick(e.clientX, e.clientY)
          : flatXY(e.clientX, e.clientY),
      )
    drag = null
    save()
  }
  stage.onpointercancel = () => (drag = null)
  stage.ondblclick = (e) => {
    if (!tool && !e.target.closest('.marker') && !document.pointerLockElement)
      walkTo(
        earth()
          ? Globe.pick(e.clientX, e.clientY)
          : flatXY(e.clientX, e.clientY),
      )
  }
  stage.oncontextmenu = (e) => e.preventDefault()
  stage.addEventListener(
    'wheel',
    (e) => {
      e.preventDefault()
      zoom((e.deltaY * (e.deltaMode ? 16 : 1)) / 110, e.clientX, e.clientY)
    },
    { passive: false },
  )
  document.addEventListener('mousemove', (e) => {
    if (document.pointerLockElement && earth()) look(e.movementX, e.movementY)
  })
  window.addEventListener('keydown', (e) => {
    if (e.key === 'Escape') {
      showPanel()
      return
    }
    if (e.target.matches('input,textarea,select') || busy || !Globe.ready)
      return
    if ((e.ctrlKey || e.metaKey) && e.code === 'KeyZ' && earth()) {
      e.preventDefault()
      undoStroke()
      return
    }
    if (e.ctrlKey || e.metaKey || e.altKey) return
    if (e.code === 'Tab' && panel) return
    if (['Space', 'Tab', 'Home', 'ArrowDown', 'ArrowUp'].includes(e.code))
      e.preventDefault()
    if (e.repeat) return
    const k = e.code
    if (k === 'KeyE') {
      const closest = activeItems()
        .filter(
          (v) => v.dest && (!earth() || Globe.inSight(v, Globe.floor(v) + 1.1)),
        )
        .sort((a, b) => distance(player(), a) - distance(player(), b))[0]
      if (
        closest &&
        distance(player(), closest) < 75 &&
        (player().clear || 0) < 65
      )
        approach(closest)
      else toast('Move closer to a portal or find it in Destinations')
      return
    }
    if (k === 'KeyF' && earth())
      return travel(player().mode === 'Fly' ? 'Walk' : 'Fly')
    if (k === 'Space' && player().mode === 'Walk' && player().clear === 0)
      jump = 4.9
    const command = {
      Tab: 'spaces',
      KeyB: 'edit',
      KeyG: 'places',
      KeyP: 'porto',
      KeyL: earth() ? 'layers' : '',
      Slash: 'help',
      KeyM: earth() ? 'lock' : '',
      Home: 'home',
      Minus: 'out',
      Equal: 'in',
    }[k]
    if (command) return press(command)
    if (
      ![
        'KeyW',
        'KeyA',
        'KeyS',
        'KeyD',
        'KeyQ',
        'ShiftLeft',
        'ShiftRight',
        'Space',
        'ArrowRight',
        'ArrowLeft',
        'ArrowUp',
        'ArrowDown',
      ].includes(k)
    )
      return
    if (panel) showPanel()
    route = goal = null
    keys.add(k)
  })
  window.addEventListener('keyup', (e) => {
    keys.delete(e.code)
    save()
  })
  window.addEventListener('blur', () => {
    stop()
    save()
  })
  window.addEventListener('resize', () => {
    Globe.resize()
    if (!earth()) flat()
    Tiles.invalidate()
  })
  document.addEventListener('visibilitychange', () => {
    if (document.hidden) {
      stop()
      save()
      Tiles.pause()
    } else Tiles.invalidate()
  })
  function init() {
    mount()
    requestAnimationFrame(frameLoop)
  }
  return {
    init,
    home,
    go,
    setPose,
    stop,
    travel,
    switchTo,
    zoom,
    approach,
    block,
    find,
  }
})()
ready
  .then(() => {
    Globe.init()
    motion.init()
    function openLink() {
      if (location.hash === '#porto-alegre') {
        if (!earth()) motion.switchTo('scale')
        motion.go('Porto Alegre', true)
      }
    }
    openLink()
    window.addEventListener('hashchange', openLink)
    $('load').hidden = true
  })
  .catch((e) => {
    $('load').textContent =
      'Could not start 3D. Open this folder in a WebGL 2 browser. ' + e.message
    console.error(e)
  })
