"use strict"

;(() => {
  const post = (type, data = {}, transfer = []) =>
    parent.postMessage({ iris: type, ...data }, window.origin === "null" ? "*" : window.origin, transfer)
  const live = $("liveCanvas")
  const stage = $("liveStage")
  const bar = document.querySelector(".bar")
  const themePicker = document.querySelector("nav .theme")
  const store = new Map()
  let open = false,
    destination = "profile",
    mode = "static",
    presetId = null,
    rendering,
    lastDraw = 0
  document.body.classList.add("irisStudio")
  bar.insertAdjacentHTML(
    "afterbegin",
    `
    <button id="exitPattern" title="Back to Xeno" aria-label="Back to Xeno"><svg><use href="#left"/></svg></button>
    <strong>Iridescence Generator</strong>`,
  )
  document.querySelector("nav").insertAdjacentHTML(
    "beforeend",
    `
    <button id="patternLibrary" class="textButton" title="Open saved presets"><svg><use href="#gridIcon"/></svg>Presets <span></span></button>
    <button id="storePattern" class="control" title="Save preset"><svg><use href="#add"/></svg><span>Save preset</span></button>
    <button id="applyPattern" class="primary control">Apply…</button>`,
  )
  document.querySelector(".memory").prepend(themePicker)
  $("liveView").innerHTML = '<svg><use href="#pencil"/></svg>Editor'
  $("liveView").title = "Edit pattern"
  $("listView").title = "Generations"
  $("views").prepend($("liveView"))
  $("views").insertAdjacentHTML(
    "afterend",
    `
    <div id="editHistory" role="group" aria-label="Editor history">
      <button id="undoEdit" class="icon" aria-label="Undo edit" title="Undo edit" aria-keyshortcuts="Control+z Meta+z" disabled><svg><use href="#undoIcon"/></svg></button>
      <button id="redoEdit" class="icon" aria-label="Redo edit" title="Redo edit" aria-keyshortcuts="Control+Shift+z Meta+Shift+z Control+y Meta+y" disabled><svg><use href="#redoIcon"/></svg></button>
    </div>
    <div class="irisPlayback">
      <div class="irisModes"><button id="stillMode" aria-pressed="true" title="Use a still frame">Static</button><button id="slowMode" aria-pressed="false" title="Use a slowly evolving pattern">Live</button></div>
    </div>`,
  )
  document.querySelector(".irisPlayback").append($("pauseLive"))
  const expand = '<svg viewBox="0 0 24 24"><path d="M9 4H4v5m11-5h5v5M4 15v5h5m6 0h5v-5"/></svg>'
  const split =
    '<svg viewBox="0 0 24 24"><rect x="3" y="4" width="18" height="16" rx="2"/><path d="M12 4v16"/></svg>'
  $("liveArt").insertAdjacentHTML(
    "beforebegin",
    `
    <div id="previewPair">
      <div class="irisFrame" id="patternFrame"><div class="irisCaption">Pattern<button id="patternView">${expand}</button></div></div>
      <div class="irisFrame" id="coatFrame"><div class="irisCaption">3D lynx${xenoLynx.eyePicker}<button id="lynxView">${expand}</button></div><div id="coatView"></div></div>
    </div>`,
  )
  $("patternView").before($("saveLive"))
  $("patternFrame").append($("liveArt"))
  const world = $("coatView")
  const picker = $("lynxEyes")
  const drawCoat = xenoLynx.scene(world, blendPattern, picker)
  let eyeColor = picker.value
  picker.onchange = editorAction("eye color", () => {
    eyeColor = picker.value
  })
  const texture = document.createElement("canvas")
  texture.width = texture.height = 512
  const pixels = texture.getContext("2d", { willReadFrequently: true })
  const footer = $("liveInfo").parentElement
  footer.classList.add("irisFooter")
  footer.querySelector(".row").remove()
  footer.insertAdjacentHTML(
    "afterbegin",
    `
    <div class="irisMessage"><span class="irisIcon"><canvas width="96" height="96"></canvas></span><div><strong id="author"></strong><small>In threads</small></div></div>
    <label id="patternSeed">Seed <input aria-label="Hexadecimal seed" maxlength="8" spellcheck="false" autocomplete="off"></label>`,
  )
  const avatar = footer.querySelector("canvas")
  const memory = document.querySelector(".memory")
  const header = document.querySelector(".historyHead")
  function layoutToolbar() {
    if (!motion) {
      clearTimeout(rendering)
      rendering = null
      blendPattern(avatar, 0)
      drawCoat(null)
    }
    const toolbar = motion ? footer : header
    toolbar.append(memory)
  }
  const showSaveAction = () => {
    $("storePattern").querySelector("span").textContent = presetId ? "Save changes" : "Save preset"
    $("storePattern").title = presetId ? "Save changes to preset" : "Save preset"
    $("storePattern")
      .querySelector("use")
      .setAttribute("href", presetId ? "#saveIcon" : "#add")
  }
  const seedBox = $("patternSeed").querySelector("input")
  seedBox.onfocus = () => seedBox.select()
  seedBox.onkeydown = (e) => {
    if (e.key === "Escape") seedBox.value = code(motion.seed)
    if (["Enter", "Escape"].includes(e.key)) seedBox.blur()
  }
  seedBox.onchange = editorAction("seed", () => {
    if (!motion) return
    if (!/^[a-f0-9]{1,8}$/i.test(seedBox.value)) toast("Use up to eight hexadecimal digits")
    else {
      motion.seed = parseInt(seedBox.value, 16)
      motion.drift = 0
      motion.last = null
      motion.changes.clear()
      showLiveStatus()
      refreshMotion(true)
    }
    seedBox.value = code(motion.seed)
  })
  const inspectLive = $("watchPhoto").onclick
  function takePhoto() {
    inspectLive()
    presetId = null
    showSaveAction()
    view()
    setMode("static")
    remember("photo", lastEdit?.draft)
  }
  $("watchPhoto").innerHTML = '<svg><use href="#add"/></svg>Save preset'
  $("watchPhoto").title = "Save a local preset of this photo"
  $("watchPhoto").onclick = () => {
    takePhoto()
    act("save")
  }
  $("assign").innerHTML = '<svg><use href="#pencil"/></svg>Edit pattern'
  $("assign").onclick = takePhoto
  $("save").insertAdjacentHTML("afterend", '<button id="applySelected" class="control">Apply…</button>')
  $("applySelected").onclick = () => {
    takePhoto()
    act("apply")
  }
  function disclosure(heading, expanded = false) {
    const details = document.createElement("details")
    details.open = expanded
    const summary = document.createElement("summary")
    summary.append(heading)
    details.append(summary)
    return details
  }
  function setupPanel() {
    const head = document.querySelector(".controlHead")
    const batch = document.createElement("div")
    batch.className = "irisBatch"
    head.after(batch)
    batch.append(head.querySelector(".line"), head.querySelector(".batchControls"), $("holdLine"))
    $("defaults").replaceChildren($("defaults").querySelector("svg"))
    head.querySelector(".generateRow").append($("defaults"))

    const colors = $("colorsGroup")
    const palette = disclosure(colors.querySelector("h2"), true)
    const fields = document.createElement("div")
    fields.className = "irisFields"
    const count = colors.querySelector(".colorCount")
    fields.append(colors.querySelector(".kind"), count)
    palette.append(fields, $("paintSet"))
    colors.replaceChildren(palette)

    const heading = document.createElement("h2")
    heading.textContent = "Motion"
    const timing = disclosure(heading)
    timing.id = "irisTiming"
    const labels = [
      ["maxMove", "Maximum move", "pt"],
      ["tickMs", "Tick interval", "ms"],
      ["drawMs", "Draw interval", "ms"],
    ]
    for (const [id, text, unit] of labels) {
      const input = $(id)
      const label = input.parentElement
      const suffix = document.createElement("span")
      suffix.textContent = unit
      label.replaceChildren(text, input, suffix)
      timing.append(label)
    }
    colors.after(timing)

    const weights = disclosure($("weightsTitle"), true)
    weights.querySelector("summary").append($("liveLocks"))
    head.querySelectorAll(".liveControls").forEach((row) => row.remove())
    weights.append($("weightTools"), $("weightList"), $("emptyWeights"))
    $("weights").replaceChildren(weights)
    const search = document.createElement("div")
    search.className = "irisSearch"
    search.append(...$("weightTools").children)
    $("weightTools").append(search)
    $("weightGroup").parentElement.title = "Filter by slider group"
    $("weightGroup").parentElement.insertAdjacentHTML(
      "afterbegin",
      '<svg class="filterIcon" aria-hidden="true" viewBox="0 0 20 20"><path d="M3 5h14M5.5 10h9m-6.5 5h4"/></svg>',
    )
    $("filterWeights").placeholder = "Search sliders"

    const families = Array.from($("weightList").children, (section, index) => {
      const fold = disclosure(section.querySelector("h3"), index === 0)
      fold.append(...section.children)
      section.append(fold)
      return fold
    })
    let previous
    function revealMatches() {
      const filtered = $("weightGroup").value || $("filterWeights").value.trim()
      if (filtered) {
        previous ??= families.map((fold) => fold.open)
        for (const fold of families) fold.open = true
      } else if (previous) {
        families.forEach((fold, index) => (fold.open = previous[index]))
        previous = null
      }
    }
    $("weightGroup").addEventListener("change", revealMatches)
    $("filterWeights").addEventListener("input", revealMatches)
    $("defaults").addEventListener("click", revealMatches)
    return revealMatches
  }
  const revealMatches = setupPanel()
  function setMode(next) {
    mode = next
    $("stillMode").setAttribute("aria-pressed", String(mode === "static"))
    $("slowMode").setAttribute("aria-pressed", String(mode === "live"))
    $("pauseLive").hidden = mode === "static"
    document.body.classList.toggle("still", mode === "static")
  }
  function play(enabled) {
    setMode(enabled ? "live" : "static")
    if (motion && motion.paused === enabled) pauseLive()
  }
  $("stillMode").onclick = editorAction("playback mode", () => play(false))
  $("slowMode").onclick = editorAction("playback mode", () => play(true))
  $("pauseLive").addEventListener("click", () => {
    if (!motion.paused) setMode("live")
  })
  function refreshPreview(force = false, duration = 0, data) {
    if (!open || !motion || live.width < 2) return
    const now = performance.now()
    if (now - lastDraw < 95 && !force && !duration) {
      if (!rendering) rendering = setTimeout(() => refreshPreview(true), 100)
      return
    }
    clearTimeout(rendering)
    rendering = null
    lastDraw = now
    blendPattern(avatar, duration, 12)
    avatar.getContext("2d").drawImage(live, 0, 0, avatar.width, avatar.height)
    if (world.clientWidth) {
      if (data) drawCoat(live, duration, data)
      else {
        const size = Math.min(512, live.width)
        if (texture.width !== size) texture.width = texture.height = size
        pixels.drawImage(live, 0, 0, size, size)
        drawCoat(texture, duration)
      }
    }
    if (document.activeElement !== seedBox) seedBox.value = code(motion.seed)
    $("liveSeed").title = "Current seed and fractional drift"
  }
  live.addEventListener("patternPaint", ({ detail }) => refreshPreview(false, detail.duration, detail.pixels))
  let lastEdit
  function recipeSettings(recipe) {
    return {
      ranges: structuredClone(recipe.ranges),
      ...recipe.params,
      colors: [...recipe.keys],
      colorCount: recipe.keys.length,
      source: "fixed",
    }
  }
  function openPhoto(recipe, controls = recipeSettings(recipe)) {
    restoreLocks(recipe.locks)
    for (const id of ["drawMs", "maxMove", "tickMs"]) $(id).value = recipe[id]
    seedBox.value = code(recipe.seed)
    startLive({ settings: controls, photos: [recipe] }, 0, { paused: true, replace: true })
    setMode(recipe.mode)
  }
  function resizePreview(name = "both") {
    stage.dataset.focus = name
    if (name === "pattern") drawCoat(null)
    for (const id of ["pattern", "lynx"]) {
      const button = $(id + "View")
      const solo = id === name
      const label = solo ? "Show both previews" : id === "pattern" ? "Expand pattern" : "Expand 3D lynx"
      button.innerHTML = solo ? split : expand
      button.title = label
      button.setAttribute("aria-label", label)
      button.setAttribute("aria-pressed", String(solo))
    }
    refreshPreview(true)
  }
  function view() {
    if (!motion) {
      if (
        lastEdit?.batch === selection.batch &&
        lastEdit.settings === JSON.stringify(selection.batch.settings)
      ) {
        restoreDraft(lastEdit.draft)
      } else {
        presetId = null
        showSaveAction()
        startLive(selection.batch, 0, { paused: true })
        setMode("static")
        remember("generation", lastEdit?.draft)
      }
    }
    layoutToolbar()
    resizePreview()
  }
  function addVariations(recipe) {
    settings = recipeSettings(recipe)
    const step = makeBatch("fresh")
    Object.assign(step.batch.photos[0], { seed: recipe.seed, drift: recipe.drift, keys: [...recipe.keys] })
    if (selection.batch) undoSteps.push(step)
    redoSteps.length = 0
    attach(step)
  }
  $("listView").onclick = () => {
    if (!motion) return
    const draft = captureDraft()
    const recipe = draft.recipe
    leaveLive()
    const batch = selection.batch
    const first = batch.photos[0]
    if (
      recipe.seed !== first.seed ||
      recipe.drift !== (first.drift || 0) ||
      JSON.stringify(recipe.keys) !== JSON.stringify(first.keys) ||
      JSON.stringify(recipe.params) !== JSON.stringify(first.params) ||
      JSON.stringify(recipe.ranges) !== JSON.stringify(batch.settings.ranges)
    ) {
      addVariations(recipe)
    }
    lastEdit = { draft, batch: selection.batch, settings: JSON.stringify(selection.batch.settings) }
    layoutToolbar()
  }
  $("liveView").onclick = () => {
    if (!motion) view()
  }
  for (const id of ["pattern", "lynx"])
    $(id + "View").onclick = () => resizePreview(stage.dataset.focus === id ? "both" : id)
  function snapshot() {
    const { seed, drift, keys, params, ranges, maxMove, tickMs, drawMs } = motion
    return { seed, drift, keys, params, ranges, locks: [...locks], mode, maxMove, tickMs, drawMs }
  }
  const past = [],
    future = []
  let colorStart
  function captureDraft() {
    return structuredClone({
      recipe: snapshot(),
      canvas: paper.bounds(),
      eyeColor,
      moves: [...motion.changes],
      source: settings.source,
      colors: settings.colors,
      colorCount: settings.colorCount,
      scheme: Object.keys(themes).find((name) => themes[name] === theme),
      randomizing,
      presetId,
    })
  }
  function showHistory() {
    for (const [id, stack, title, shortcut] of [
      ["undoEdit", past, "Undo", "Ctrl+Z"],
      ["redoEdit", future, "Redo", "Ctrl+Shift+Z"],
    ]) {
      const button = $(id)
      button.disabled = !stack.length
      button.title = title + " " + (stack.at(-1)?.label ?? "edit") + " (" + shortcut + ")"
    }
  }
  function remember(label, before, merge) {
    if (!before) return
    if (past[merge]?.label === label) {
      before = past[merge].frame
      past.length = merge
    }
    if (JSON.stringify(before) !== JSON.stringify(captureDraft())) {
      past.push({ label, frame: before })
      future.length = 0
    }
    showHistory()
  }
  editorHistory = {
    position: () => past.length,
    beginColor() {
      colorStart ??= captureDraft()
    },
    change(label, apply, merge) {
      const before = label === "color" && colorStart ? colorStart : captureDraft()
      colorStart = null
      apply()
      remember(label, before, merge)
    },
  }
  function restoreDraft(draft) {
    const { recipe, scheme } = draft
    paper.restore(draft.canvas)
    picker.value = eyeColor = draft.eyeColor
    presetId = draft.presetId
    showSaveAction()
    randomizing = draft.randomizing
    if ($("theme").value !== scheme) {
      $("theme").value = scheme
      setTheme()
    }
    openPhoto(recipe, {
      ...recipeSettings(recipe),
      source: draft.source,
      colorCount: draft.colorCount,
      colors: [...draft.colors],
    })
    motion.changes = new Map(draft.moves)
    showLiveStatus()
  }
  function stepEdit(redo) {
    const from = redo ? future : past
    const to = redo ? past : future
    if (!motion || !from.length) return
    if (pending?.sweep) abortSweep()
    colorStart = null
    const { label, frame } = from.pop()
    to.push({ label, frame: captureDraft() })
    if (label === "eye color") {
      picker.value = eyeColor = frame.eyeColor
      picker.dispatchEvent(new Event("input"))
    } else restoreDraft(frame)
    showHistory()
    $("update").textContent = (redo ? "Redone " : "Undone ") + label
  }
  $("undoEdit").onclick = () => stepEdit(false)
  $("redoEdit").onclick = () => stepEdit(true)
  document.addEventListener("keydown", (event) => {
    if (
      !open ||
      !motion ||
      event.defaultPrevented ||
      event.altKey ||
      !(event.ctrlKey || event.metaKey) ||
      event.target.isContentEditable ||
      event.target.matches("input:not([type=range]),textarea,select") ||
      document.querySelector("dialog[open]")
    )
      return
    const key = event.key.toLowerCase()
    if (key !== "z" && key !== "y") return
    event.preventDefault()
    stepEdit(key === "y" || event.shiftKey)
  })
  function clearHistory() {
    colorStart = null
    past.length = future.length = 0
    lastEdit = null
    showHistory()
  }
  function act(type) {
    if (!motion) return
    if (!motion.paused) pauseLive()
    post(type, { recipe: snapshot(), destination, presetId, eyeColor })
  }
  $("applyPattern").onclick = () => act("apply")
  $("storePattern").onclick = () => act("save")
  $("patternLibrary").onclick = () => {
    if (motion && !motion.paused) pauseLive()
    toggleLoop(false)
    post("library", { destination })
  }
  function close() {
    toggleLoop(false)
    if (motion) leaveLive()
    layoutToolbar()
    cancelPreview()
    hideInfo()
    open = false
    clearHistory()
  }
  $("exitPattern").onclick = () => {
    close()
    post("close")
  }
  document.addEventListener(
    "keydown",
    (e) => {
      if (
        e.key !== "Escape" ||
        e.defaultPrevented ||
        e.target.matches("input,select") ||
        pending ||
        document.querySelector("dialog[open]") ||
        looping ||
        !open
      )
        return
      e.preventDefault()
      e.stopImmediatePropagation()
      $("exitPattern").click()
    },
    true,
  )
  function editPattern({ recipe, target, author, presetId: id, eyeColor: eyes }) {
    const continuing = open && target === destination
    if (!continuing) {
      clearHistory()
      picker.value = eyeColor = eyes
      recipe.params.mosaic = 0
      if (!recipe.locks.includes("mosaic")) recipe.locks.push("mosaic")
      const bounds = recipe.ranges.mosaic
      if (bounds) recipe.ranges.mosaic = [Math.min(0, bounds[0]), Math.max(0, bounds[1])]
    }
    picker.parentElement.hidden = target !== "lynx" && target !== "profile"
    const previous = continuing ? (motion ? captureDraft() : lastEdit?.draft) : null
    lastEdit = null
    presetId = id
    showSaveAction()
    if (!batches.length) addVariations(recipe)
    if (motion) leaveLive()
    open = true
    destination = target
    $("author").textContent = author
    openPhoto(recipe)
    remember("preset", previous)
    $("filterWeights").value = ""
    $("weightGroup").selectedIndex = 0
    filterWeights()
    revealMatches()
    $("panel").scrollTop = 0
    updateRandomize()
    view()
    refreshMotion()
    $("history").focus({ preventScroll: true })
  }
  function drawFrame({ id, recipe, size, tick, live }) {
    let state = store.get(id)
    if (!state) {
      state = {
        ...recipe,
        baseDrift: recipe.drift,
        changes: new Map(),
        tick: 0,
        draw: seeded(recipe.seed ^ 0x3a2971),
      }
      store.set(id, state)
    }
    while (state.tick < tick) {
      state.tick++
      advanceMoves(state)
      if (state.tick % 3 === 0) queueMotion(state, (key) => state.locks.includes(key), state.draw)
    }
    const next = state.changes.size ? 1 : 3 - (tick % 3)
    const drift = state.baseDrift + tick / 240
    const sendFrame = async (image) => {
      const bitmap = await image
      if (store.get(id) !== state) return bitmap.close()
      post("frame", { id, bitmap, next }, [bitmap])
    }
    if (!live) {
      const canvas = document.createElement("canvas")
      request(canvas, { ...state, drift }, size, { save: () => sendFrame(createImageBitmap(canvas)) })
      return
    }
    size = Math.min(size, gpu ? 384 : 160)
    const key = "actor-" + id + "-" + tick
    state.job = {
      key,
      owner: state,
      priority: foreground - 2,
      next: 0,
      completed: 0,
      data: { seed: state.seed, params: { ...state.params }, colors: state.keys, drift, size },
      frame({ sheet, x, pixels }) {
        state.job = null
        sendFrame(
          sheet
            ? createImageBitmap(sheet.bitmap, x, 0, size, size)
            : createImageBitmap(new ImageData(pixels, size, size)),
        )
      },
    }
    jobs.set(key, state.job)
    processJobs()
  }
  window.addEventListener("message", (event) => {
    if (event.source !== parent || event.origin !== window.origin) return
    const data = event.data
    switch (data.iris) {
      case "edit":
        editPattern(data)
        break
      case "close":
        close()
        break
      case "frame":
        drawFrame(data)
        break
      case "forget":
        if (store.get(data.id)?.job) jobs.delete(store.get(data.id).job.key)
        store.delete(data.id)
        break
      case "saved":
        presetId = data.id
        setMode(data.mode)
        showSaveAction()
        break
      case "deleted":
        for (const { frame } of [...past, ...future]) if (frame.presetId === data.id) frame.presetId = null
        if (lastEdit?.draft.presetId === data.id) lastEdit.draft.presetId = null
        if (presetId === data.id) {
          presetId = null
          showSaveAction()
        }
        break
      case "count":
        $("patternLibrary").querySelector("span").textContent = data.count || ""
        break
    }
  })
  post("ready", { defaults: parametersOf(defaults()) })
})()
