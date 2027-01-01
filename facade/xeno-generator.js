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
    rendering,
    lastDraw = 0
  document.body.classList.add("irisStudio")
  bar.insertAdjacentHTML(
    "afterbegin",
    `
    <button id="exitPattern" title="Back to Xeno" aria-label="Back to Xeno"><svg><use href="#left"/></svg><span>Xeno</span></button>
    <strong>Iridescence Generator</strong>`,
  )
  document.querySelector("nav").insertAdjacentHTML(
    "beforeend",
    `
    <button id="patternLibrary" class="textButton"><svg><use href="#gridIcon"/></svg>Presets <span></span></button>
    <button id="storePattern" class="control"><span>Save preset</span></button>
    <button id="applyPattern" class="primary control">Apply…</button>`,
  )
  document.querySelector(".memory").prepend(themePicker)
  $("views").insertAdjacentHTML(
    "beforeend",
    `
    <button id="lynxView" aria-pressed="false" aria-controls="liveStage">
      <svg viewBox="0 0 24 24"><path d="m12 2 10 5.5v9L12 22 2 16.5v-9L12 2ZM2 7.5l10 5.6 10-5.6M12 13v9"/></svg>
      3D lynx
    </button>`,
  )
  $("liveArt").insertAdjacentHTML(
    "afterend",
    `
    <div id="coatView"></div>
    <aside id="patternUses">
      <div class="irisPanelHead"><span id="otherView"></span><button id="swapView" title="Switch main preview">Expand ↗</button></div>
      <div id="smallView"></div>
      <div class="irisMessage"><canvas width="96" height="96"></canvas><div><strong id="author"></strong><small>In a thread</small></div></div>
      <div class="irisPanelHead">Playback</div>
      <div class="irisModes"><button id="stillMode" aria-pressed="true">Static</button><button id="slowMode" aria-pressed="false">Live</button></div>
      <small id="modeNote"></small>
    </aside>`,
  )
  const world = $("coatView")
  const drawCoat = xenoLynx.scene(world)
  const mini = $("smallView")
  const miniature = document.createElement("canvas")
  miniature.width = miniature.height = 256
  const texture = document.createElement("canvas")
  texture.width = texture.height = 512
  const pixels = texture.getContext("2d", { willReadFrequently: true })
  const avatar = document.querySelector(".irisMessage canvas")
  const footer = $("liveInfo").parentElement
  footer.classList.add("irisFooter")
  $("liveInfo").insertAdjacentHTML("beforebegin", `<canvas id="smallAvatar" width="80" height="80"></canvas>`)
  $("liveInfo").insertAdjacentHTML(
    "beforeend",
    `<label id="patternSeed">Seed <input aria-label="Hexadecimal seed" maxlength="8" spellcheck="false" autocomplete="off"></label>`,
  )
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
    view(false)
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
  function setMode(next) {
    mode = next
    $("stillMode").setAttribute("aria-pressed", String(mode === "static"))
    $("slowMode").setAttribute("aria-pressed", String(mode === "live"))
    $("modeNote").textContent =
      mode === "live"
        ? "Slow playback on the profile and coat. Locks stay fixed."
        : "Keep the current frame, including the seed and palette."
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
    for (const canvas of [avatar, $("smallAvatar"), miniature])
      canvas.getContext("2d").drawImage(live, 0, 0, canvas.width, canvas.height)
    if (world.clientWidth) {
      pixels.drawImage(live, 0, 0, texture.width, texture.height)
      drawCoat(texture)
    }
    if (document.activeElement !== seedBox) seedBox.value = code(motion.seed)
    $("liveSeed").title = "Current seed and fractional drift"
  }
  live.addEventListener("patternPaint", () => refreshPreview())
  let lastEdit
  function openPhoto(recipe) {
    const settings = {
      ...recipe.params,
      colors: [...recipe.keys],
      colorCount: recipe.keys.length,
      source: "fixed",
    }
    startLive({ settings, photos: [recipe] }, 0, { paused: true })
    setMode(recipe.mode)
  }
  function view(lynx) {
    if (!motion) {
      if (
        lastEdit?.batch === selection.batch &&
        lastEdit.settings === JSON.stringify(selection.batch.settings)
      ) {
        openPhoto(lastEdit.recipe)
      } else {
        startLive(selection.batch, 0, { paused: true })
        setMode("static")
      }
    }
    stage.classList.toggle("onLynx", lynx)
    $("lynxView").setAttribute("aria-pressed", String(lynx))
    $("liveView").setAttribute("aria-pressed", String(!lynx))
    $("otherView").textContent = lynx ? "Pattern" : "3D lynx"
    if (lynx) {
      stage.insertBefore(world, $("patternUses"))
      mini.replaceChildren(miniature)
    } else mini.replaceChildren(world)
    refreshPreview(true)
  }
  $("listView").onclick = () => {
    if (motion)
      lastEdit = {
        recipe: snapshot(),
        batch: selection.batch,
        settings: JSON.stringify(selection.batch.settings),
      }
    leaveLive()
    $("lynxView").setAttribute("aria-pressed", "false")
  }
  $("liveView").onclick = () => view(false)
  $("lynxView").onclick = () => view(true)
  $("swapView").onclick = () => view(!stage.classList.contains("onLynx"))
  function snapshot() {
    const { seed, drift, keys, params, maxMove, tickMs, drawMs } = motion
    return { seed, drift, keys, params, locks: [...locks], mode, maxMove, tickMs, drawMs }
  }
  function act(type) {
    if (!motion) return
    if (!motion.paused) pauseLive()
    post(type, { recipe: snapshot(), destination })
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
  function editPattern({ recipe, target, author }) {
    lastEdit = null
    if (!batches.length) fillGallery()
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
    $("panel").scrollTop = 0
    updateRandomize()
    seedBox.value = code(recipe.seed)
    view(target === "lynx")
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
      case "count":
        $("patternLibrary").querySelector("span").textContent = data.count || ""
        break
    }
  })
  post("ready", { defaults: parametersOf(defaults()) })
})()
