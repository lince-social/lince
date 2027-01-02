"use strict"

function createPatternCanvas() {
  const stage = $("canvasStage")
  const space = $("canvasSpace")
  const edges = $("canvasEdges")
  const art = $("extendedArt")
  const save = $("saveCanvas")
  const seed = $("canvasSeed")
  const status = $("canvasStatus")
  const fields = { width: $("canvasWidth"), height: $("canvasHeight"), x: $("canvasX"), y: $("canvasY") }
  let box = { width: 1024, height: 1024, x: 0, y: 0 }
  let gesture, redraw, fit, exporting
  const bounds = () => ({ ...box })
  const clamp = (key, v) => clampTo(Math.round(v), [Number(fields[key].min), Number(fields[key].max)])
  const origin = (center, span) => center - Math.floor(span / 2)

  function viewport() {
    if (stage.hidden) return
    const { width, height, x, y } = box
    const limit = gesture ? (gpu ? 512 : 192) : 1024
    const scale = Math.min(1, fit * devicePixelRatio, limit / Math.max(width, height))
    return {
      left: origin(x, width),
      top: origin(y, height),
      width,
      height,
      columns: Math.max(1, Math.round(width * scale)),
      rows: Math.max(1, Math.round(height * scale)),
    }
  }

  function layout() {
    const { width, height } = box
    fit = gesture?.fit ?? Math.max(0.001, Math.min((space.clientWidth - 56) / width, (space.clientHeight - 50) / height))
    const edge = gesture?.edge
    const dx = edge ? ((width - gesture.before.width) * fit) / 2 : 0
    const dy = edge ? ((height - gesture.before.height) * fit) / 2 : 0
    edges.style.marginLeft = (edge?.includes("w") ? -dx : dx) + "px"
    edges.style.marginTop = (edge?.includes("n") ? -dy : dy) + "px"
    edges.style.width = Math.max(1, width * fit) + "px"
    edges.style.height = Math.max(1, height * fit) + "px"
    for (const [id, field] of Object.entries(fields)) {
      if (field !== document.activeElement || gesture) field.value = box[id]
    }
    if (document.activeElement !== seed) seed.value = code(motion.seed)
    $("canvasCenter").disabled = box.x === 0 && box.y === 0
  }

  function refresh() {
    if (stage.hidden || !motion || pending || !space.clientWidth) return
    layout()
    const view = viewport()
    status.textContent = "Rendering…"
    request(art, { ...motion, viewport: view }, view.columns, {
      priority: foreground + 1,
      retain: true,
      ready() {
        status.textContent = "Fit · " + Math.round(fit * 100) + "%"
      },
    })
  }

  function update(next) {
    for (const [id, value] of Object.entries(next)) box[id] = clamp(id, value)
    if (stage.hidden || redraw != null) return
    delete art.dataset.job
    status.textContent = "Rendering…"
    redraw = requestAnimationFrame(() => {
      redraw = null
      refresh()
    })
  }

  function change(next, label = "canvas size") {
    editorAction(label, () => update(next))()
  }

  function open() {
    if (!stage.hidden) return
    if (!motion) {
      if (xenoMode) $("liveView").click()
      else startLive(selection.batch, 0, { paused: true })
    }
    if (!motion) return
    stopFrame()
    stage.hidden = false
    document.body.classList.add("onCanvas")
    $("parameterTitle").textContent = "Parameters"
    $("canvasView").setAttribute("aria-pressed", "true")
    $("liveView").setAttribute("aria-pressed", "false")
    $("history").setAttribute("aria-label", "Canvas")
    $("history").scrollTop = 0
    refresh()
  }

  function close() {
    if (stage.hidden) return
    if (gesture) finishGesture(true)
    cancelAnimationFrame(redraw)
    redraw = null
    stage.hidden = true
    document.body.classList.remove("onCanvas")
    if (!xenoMode) $("parameterTitle").textContent = "Live parameters"
    $("canvasView").setAttribute("aria-pressed", "false")
    $("liveView").setAttribute("aria-pressed", "true")
    $("history").setAttribute("aria-label", "Live photo")
    releaseCanvas(art)
  }

  $("canvasView").onclick = open
  $("extendPhoto").onclick = () => {
    $(xenoMode ? "assign" : "watchPhoto").click()
    open()
    $("canvasView").focus()
  }
  $("liveView").addEventListener("click", () => {
    if (stage.hidden) return
    close()
    refreshMotion(true)
  }, true)
  new ResizeObserver(refresh).observe(space)

  for (const [id, field] of Object.entries(fields)) {
    field.onfocus = () => field.select()
    field.onchange = () => {
      const n = field.valueAsNumber
      if (Number.isFinite(n)) change({ [id]: n }, id === "x" || id === "y" ? "canvas position" : "canvas size")
      field.value = box[id]
    }
    field.onkeydown = (event) => {
      if (event.key === "Escape") field.value = box[id]
      if (["Enter", "Escape"].includes(event.key)) field.blur()
    }
  }

  seed.onfocus = () => seed.select()
  seed.onkeydown = (event) => {
    if (event.key === "Escape") seed.value = code(motion.seed)
    if (["Enter", "Escape"].includes(event.key)) seed.blur()
  }
  seed.onchange = editorAction("seed", () => {
    if (/^[a-f0-9]{1,8}$/i.test(seed.value)) {
      motion.seed = parseInt(seed.value, 16)
      motion.drift = 0
      motion.changes.clear()
      showLiveSeed(motion)
      showLiveStatus()
      refreshMotion(true)
    } else toast("Use up to eight hexadecimal digits")
    seed.value = code(motion.seed)
  })
  $("canvasPreset").onchange = (event) => {
    const [width, height] = event.target.value.split("x").map(Number)
    change({ width, height })
    event.target.selectedIndex = 0
  }
  $("swapSize").onclick = () => change({ width: box.height, height: box.width })
  $("canvasCenter").onclick = () => change({ x: 0, y: 0 }, "center canvas")

  for (const edge of ["n", "ne", "e", "se", "s", "sw", "w", "nw"]) {
    const handle = document.createElement("i")
    handle.dataset.edge = edge
    handle.style.cursor = edge + "-resize"
    handle.title = "Drag to resize this edge"
    edges.appendChild(handle)
  }
  edges.onpointerdown = (event) => {
    if (!event.isPrimary || event.button !== 0 || gesture || pending) return
    const edge = event.target.dataset.edge || ""
    gesture = { before: bounds(), id: event.pointerId, edge, x: event.clientX, y: event.clientY, fit }
    edges.setPointerCapture(event.pointerId)
    edges.style.cursor = edge ? edge + "-resize" : "grabbing"
    art.focus({ preventScroll: true })
    event.preventDefault()
  }
  edges.onpointermove = (event) => {
    if (gesture?.id !== event.pointerId) return
    const { before, edge, fit, x, y } = gesture
    const dx = Math.round((event.clientX - x) / fit)
    const dy = Math.round((event.clientY - y) / fit)
    if (!edge) return update({ x: before.x - dx, y: before.y - dy })
    const next = { ...before }
    function resize(axis, dimension, delta, leading) {
      const old = before[dimension]
      const span = clamp(dimension, old + (leading ? -delta : delta))
      const left = origin(before[axis], old) + (leading ? old - span : 0)
      next[axis] = left + Math.floor(span / 2)
      next[dimension] = span
    }
    if (/[ew]/.test(edge)) resize("x", "width", dx, edge.includes("w"))
    if (/[ns]/.test(edge)) resize("y", "height", dy, edge.includes("n"))
    update(next)
  }
  function finishGesture(cancel) {
    const { id, before, edge } = gesture
    const next = bounds()
    gesture = null
    edges.style.cursor = ""
    if (edges.hasPointerCapture(id)) edges.releasePointerCapture(id)
    box = before
    if (cancel) update(before)
    else change(next, edge ? "canvas size" : "canvas position")
  }
  edges.onpointerup = (event) => {
    if (gesture?.id === event.pointerId) finishGesture(false)
  }
  edges.onlostpointercapture = edges.onpointercancel = (event) => {
    if (gesture?.id === event.pointerId) finishGesture(true)
  }
  art.onkeydown = (event) => {
    if (!event.key.startsWith("Arrow") || gesture) return
    event.preventDefault()
    const axis = ["ArrowLeft", "ArrowRight"].includes(event.key) ? "x" : "y"
    const step = event.shiftKey ? (axis === "x" ? box.width : box.height) : 1
    const sign = ["ArrowLeft", "ArrowUp"].includes(event.key) ? -1 : 1
    change({ [axis]: box[axis] + sign * step }, "canvas position")
  }
  window.addEventListener("keydown", (event) => {
    if (event.key === "Escape" && gesture) {
      event.preventDefault()
      event.stopImmediatePropagation()
      finishGesture(true)
    }
  }, true)

  async function exportCanvas() {
    if (exporting) {
      exporting.cancelled = true
      return
    }
    const task = (exporting = { cancelled: false })
    const { width, height, x, y } = box
    const frozen = liveSample(motion, performance.now())
    frozen.keys = paletteOf(frozen)
    const output = document.createElement("canvas")
    const tile = document.createElement("canvas")
    const label = save.querySelector("span")
    const progress = (pct) => {
      label.textContent = pct + "%"
      save.title = "Cancel PNG export"
      save.setAttribute("aria-label", save.title)
    }
    try {
      output.width = width
      output.height = height
      const context = output.getContext("2d", { alpha: false })
      const side = 1024
      let done = 0
      save.setAttribute("aria-busy", "true")
      progress(0)
      for (let j = 0; j < height; j += side) {
        for (let i = 0; i < width; i += side) {
          const columns = Math.min(side, width - i)
          const rows = Math.min(side, height - j)
          const region = {
            left: origin(x, width) + i,
            top: origin(y, height) + j,
            width: columns,
            height: rows,
            columns,
            rows,
          }
          await new Promise((resolve) => {
            request(tile, { ...frozen, viewport: region }, columns, { save: resolve, priority: foreground })
          })
          if (task.cancelled) return
          context.drawImage(tile, i, j)
          done += columns * rows
          progress(Math.floor((99 * done) / (width * height)))
        }
      }
      const blob = await new Promise((resolve) => output.toBlob(resolve, "image/png"))
      if (task.cancelled) return
      if (!blob) throw new Error("Canvas too large")
      const link = document.createElement("a")
      link.href = URL.createObjectURL(blob)
      link.download = "lince-" + code(frozen.seed) + "-" + width + "x" + height + "-" + x + "_" + y + ".png"
      link.click()
      setTimeout(() => URL.revokeObjectURL(link.href), 15000)
    } catch {
      toast("Could not save this PNG. Try a smaller canvas.")
    } finally {
      releaseCanvas(tile)
      output.width = output.height = 1
      exporting = null
      save.removeAttribute("aria-busy")
      label.textContent = "Save PNG"
      save.title = "Save canvas at full resolution"
      save.setAttribute("aria-label", "Save canvas as PNG")
    }
  }
  save.onclick = exportCanvas
  return {
    get active() { return !stage.hidden },
    bounds,
    close,
    restore: update,
    viewport,
    refresh,
  }
}
