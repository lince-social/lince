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
  $("views").prepend($("liveView"))
  $("views").insertAdjacentHTML(
    "afterend",
    `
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
      <div class="irisFrame" id="coatFrame"><div class="irisCaption">3D lynx<button id="lynxView">${expand}</button></div><div id="coatView"></div></div>
    </div>`,
  )
  $("patternView").before($("saveLive"))
  $("patternFrame").append($("liveArt"))
  const world = $("coatView")
  const drawCoat = xenoLynx.scene(world)
  const texture = document.createElement("canvas")
  texture.width = texture.height = 512
  const pixels = texture.getContext("2d", { willReadFrequently: true })
  const footer = $("liveInfo").parentElement
  footer.classList.add("irisFooter")
  footer.querySelector(".row").remove()
  footer.insertAdjacentHTML(
    "afterbegin",
    `
    <div class="irisMessage"><canvas width="96" height="96"></canvas><div><strong id="author"></strong><small>In threads</small></div></div>
    <label id="patternSeed">Seed <input aria-label="Hexadecimal seed" maxlength="8" spellcheck="false" autocomplete="off"></label>`,
  )
  const avatar = footer.querySelector("canvas")
  const memory = document.querySelector(".memory")
  const header = document.querySelector(".historyHead")
  function layoutToolbar() {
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
  seedBox.onchange = () => {
    if (!motion) return
    if (!/^[a-f0-9]{1,8}$/i.test(seedBox.value)) toast("Use up to eight hexadecimal digits")
    else {
      motion.seed = parseInt(seedBox.value, 16)
      motion.drift = 0
      motion.changes.clear()
      showLiveStatus()
      refreshMotion()
    }
    seedBox.value = code(motion.seed)
  }
  const inspectLive = $("watchPhoto").onclick
  function takePhoto() {
    inspectLive()
    presetId = null
    showSaveAction()
    view()
    setMode("static")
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
  $("stillMode").onclick = () => play(false)
  $("slowMode").onclick = () => play(true)
  $("pauseLive").addEventListener("click", () => {
    if (!motion.paused) setMode("live")
  })
  function refreshPreview(force = false) {
    if (!open || !motion || live.width < 2) return
    const now = performance.now()
    if (now - lastDraw < 95 && !force) {
      if (!rendering) rendering = setTimeout(() => refreshPreview(true), 100)
      return
    }
    clearTimeout(rendering)
    rendering = null
    lastDraw = now
    avatar.getContext("2d").drawImage(live, 0, 0, avatar.width, avatar.height)
    if (world.clientWidth) {
      pixels.drawImage(live, 0, 0, texture.width, texture.height)
      drawCoat(texture)
    }
    if (document.activeElement !== seedBox) seedBox.value = code(motion.seed)
    $("liveSeed").title = "Current seed and fractional drift"
  }
  live.addEventListener("patternPaint", () => refreshPreview())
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
  function openPhoto(recipe) {
    startLive({ settings: recipeSettings(recipe), photos: [recipe] }, 0, { paused: true })
    setMode(recipe.mode)
  }
  function resizePreview(name = "both") {
    stage.dataset.focus = name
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
        openPhoto(lastEdit.recipe)
      } else {
        presetId = null
        showSaveAction()
        startLive(selection.batch, 0, { paused: true })
        setMode("static")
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
    const recipe = snapshot()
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
    lastEdit = { recipe, batch: selection.batch, settings: JSON.stringify(selection.batch.settings) }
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
  function act(type) {
    if (!motion) return
    if (!motion.paused) pauseLive()
    post(type, { recipe: snapshot(), destination, presetId })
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
    cancelPreview()
    hideInfo()
    open = false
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
  function editPattern({ recipe, target, author, presetId: id }) {
    lastEdit = null
    presetId = id
    showSaveAction()
    if (!batches.length) addVariations(recipe)
    if (motion) leaveLive()
    open = true
    destination = target
    $("author").textContent = author
    locks.clear()
    recipe.locks.forEach((id) => locks.add(id))
    document.querySelectorAll(".lock").forEach((el) => el.dispatchEvent(new Event("syncLock")))
    for (const id of ["drawMs", "maxMove", "tickMs"]) $(id).value = recipe[id]
    openPhoto(recipe)
    $("filterWeights").value = ""
    $("weightGroup").selectedIndex = 0
    filterWeights()
    revealMatches()
    $("panel").scrollTop = 0
    updateRandomize()
    seedBox.value = code(recipe.seed)
    view()
    refreshMotion()
    $("history").focus({ preventScroll: true })
  }
  function drawFrame({ id, recipe, size, tick }) {
    let state = store.get(id)
    if (!state || tick < state.tick) {
      state = {
        ...recipe,
        params: { ...recipe.params },
        changes: new Map(),
        tick: 0,
        draw: seeded(recipe.seed ^ 0x3a2971),
      }
      store.set(id, state)
    }
    while (state.tick < tick) {
      state.tick++
      if (state.tick % 3 === 0) queueMotion(state, (key) => state.locks.includes(key), state.draw)
      advanceMoves(state)
    }
    state.drift = recipe.drift + tick / 240
    const canvas = document.createElement("canvas")
    request(canvas, state, size, {
      save: async () => {
        const bitmap = await createImageBitmap(canvas)
        post("frame", { id, bitmap }, [bitmap])
      },
    })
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
        store.delete(data.id)
        break
      case "saved":
        presetId = data.id
        setMode(data.mode)
        showSaveAction()
        break
      case "deleted":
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
