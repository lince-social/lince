"use strict"

const iris = (() => {
  const frame = $("#irisEditor")
  const schema = "lince.iridescence.v1"
  const prefix = "xeno.demo."
  const read = (key, fallback) => {
    try {
      return JSON.parse(localStorage.getItem(prefix + key)) ?? fallback
    } catch {
      return fallback
    }
  }
  const write = (key, value) => {
    try {
      localStorage.setItem(prefix + key, JSON.stringify(value))
      return true
    } catch {
      return false
    }
  }
  const hex = (seed) => seed.toString(16).padStart(8, "0").toUpperCase()
  const seed = () => crypto.getRandomValues(new Uint32Array(1))[0]
  let defaults,
    focus,
    selectedTarget = "profile",
    sample,
    lastId = 0,
    pendingEditor
  const user = person(me)
  let records = []
  const animations = matchMedia("(prefers-reduced-motion: reduce)")
  let animate = read("animate", !animations.matches) === true
  function normal(data) {
    if (
      !data ||
      !Number.isInteger(data.seed) ||
      data.seed < 0 ||
      data.seed > 0xffffffff ||
      !Array.isArray(data.keys) ||
      data.keys.length < 1 ||
      data.keys.length > 8 ||
      !data.keys.every((s) => typeof s === "string" && /^#[a-f0-9]{6}$/i.test(s)) ||
      (data.schema && data.schema !== schema)
    )
      throw Error("Invalid pattern")
    const params = {}
    for (const [id, initial] of Object.entries(defaults)) {
      const value = data.params?.[id] ?? initial
      if (!Number.isInteger(value) || Math.abs(value) > 100) throw Error("Invalid weight")
      params[id] = value
    }
    const positive = (n, defaultValue, limit = 2147483647) =>
      Number.isInteger(n) && n > 0 && n <= limit ? n : defaultValue
    return {
      schema,
      seed: data.seed,
      keys: [...data.keys],
      drift: Number.isFinite(data.drift) && data.drift >= 0 && data.drift <= 0xffffffff ? data.drift : 0,
      params,
      locks: Object.keys(params).filter((id) => Array.isArray(data.locks) && data.locks.includes(id)),
      mode: data.mode === "live" ? "live" : "static",
      maxMove: positive(data.maxMove, 10, 200),
      tickMs: positive(data.tickMs, 1000),
      drawMs: positive(data.drawMs, 3000),
    }
  }
  function restore(data, fallback) {
    try {
      return normal(data)
    } catch {
      return fallback
    }
  }
  const palette = ["#9915EE", "#4073E5", "#9EDDF1", "#4DE773"]
  let newUser
  function draftPicture() {
    newUser = random()
    return newUser
  }
  function assignDraft(a, chosen) {
    if (chosen || !a.pattern) a.pattern = chosen ? newUser : random()
    if (a === user) persist()
  }
  function random() {
    return { seed: seed(), keys: Array.from({ length: 4 }, () => "#" + hex(seed()).slice(2)), mode: "static" }
  }
  user.pattern = { seed: 0xe8a701e0, keys: palette, mode: "live", locks: ["saturation", "radius"] }
  person("teo").pattern = {
    seed: 0x336ea041,
    keys: ["#FF732C", "#ED2357", "#6C45CE", "#54EEFA"],
    mode: "live",
    params: { twist: 82, curvature: 68, refraction: 74, gloss: 70 },
    locks: ["twist", "refraction", "gloss"],
  }
  let coat = user.pattern
  function send(iris, data = {}) {
    frame.contentWindow.postMessage({ iris, ...data }, window.origin === "null" ? "*" : window.origin)
  }
  function updateCount() {
    send("count", { count: records.length })
  }
  function init(values) {
    defaults = values
    const saved = read("appearance", {})
    user.pattern = restore(saved.picture, normal(user.pattern))
    coat = restore(saved.coat, normal(coat))
    if (saved.picture === null) delete user.pattern
    person("teo").pattern = normal(person("teo").pattern)
    const extensions = read("extensions", [])
    if (Array.isArray(extensions)) {
      for (const ext of extensions) {
        const recipe = restore(ext?.value)
        if (ext?.schema === schema && recipe && typeof ext.name === "string")
          records.push({ schema, name: ext.name.slice(0, 64), value: recipe })
      }
    }
    updateCount()
    if (!$("#modal").open) render()
    refresh()
    pendingEditor?.()
    pendingEditor = null
  }
  const frames = new Map()
  const canvas = (key) => `<canvas data-iris="${esc(key)}" width="1" height="1" aria-hidden="true"></canvas>`
  function source(key) {
    if (key === "newUser") return newUser
    if (key === "coat") return coat
    if (key === "review") return sample
    if (key.startsWith("saved/")) return records[Number(key.slice(6))]?.value
    return person(key)?.pattern
  }
  function display(el, source) {
    if (el.applyTexture) return el.applyTexture(source)
    if (el.width !== source.width) el.width = el.height = source.width
    el.getContext("2d").drawImage(source, 0, 0)
  }
  function refresh(advance = false) {
    if (!defaults || document.hidden) return
    const active = new Map()
    const scope = $("#modal").open ? $("#modal") : frame.hidden ? document : null
    for (const el of scope?.querySelectorAll("[data-iris]") || []) {
      const r = el.getBoundingClientRect()
      if (
        !r.width ||
        !r.height ||
        r.top >= innerHeight ||
        r.bottom <= 0 ||
        r.right <= 0 ||
        r.left >= innerWidth
      )
        continue
      const key = el.dataset.iris
      const recipe = source(key)
      if (!recipe) continue
      const live = animate && recipe.mode === "live" && !key.startsWith("saved/") && key !== "review"
      const signature = JSON.stringify(recipe) + (live ? "L" : "S")
      if (!active.has(signature)) active.set(signature, { recipe, live, targets: [], size: 96 })
      const set = active.get(signature)
      set.targets.push(el)
      set.size = Math.max(set.size, el.applyTexture ? 512 : r.width > 120 ? 384 : r.width > 48 ? 192 : 96)
    }
    for (const [signature, item] of frames) {
      if (active.has(signature)) continue
      frames.delete(signature)
      send("forget", { id: item.id })
    }
    for (const [signature, { recipe, live, targets, size }] of active) {
      if (!frames.has(signature))
        frames.set(signature, { id: ++lastId, tick: 0, buffer: document.createElement("canvas") })
      const item = frames.get(signature)
      item.targets = targets
      if (item.ready)
        for (const el of targets)
          if (el.frameId !== item.id) {
            display(el, item.buffer)
            el.frameId = item.id
          }
      if (item.busy || (item.ready && size <= item.buffer.width && !(advance && live))) continue
      item.busy = true
      if (live && advance && item.ready) item.tick++
      send("frame", { recipe: normal(recipe), id: item.id, tick: item.tick, size })
    }
  }
  function receive({ id, bitmap }) {
    for (const item of frames.values()) {
      if (item.id !== id) continue
      const c = item.buffer
      c.width = c.height = bitmap.width
      c.getContext("2d", { willReadFrequently: true }).drawImage(bitmap, 0, 0)
      for (const el of item.targets) {
        if (el.isConnected) display(el, c)
        el.frameId = item.id
      }
      item.busy = false
      item.ready = true
    }
    bitmap.close()
  }
  let scheduled
  function queue() {
    if (!scheduled)
      scheduled = requestAnimationFrame(() => {
        scheduled = 0
        refresh()
      })
  }
  new MutationObserver(queue).observe(document.body, {
    childList: true,
    subtree: true,
    attributes: true,
    attributeFilter: ["open", "hidden", "class"],
  })
  document.addEventListener("scroll", queue, true)
  window.addEventListener("resize", queue)
  document.addEventListener("visibilitychange", queue)
  setInterval(() => refresh(true), 1000)
  function edit(recipe, target = "profile") {
    if (!defaults) {
      pendingEditor = () => edit(recipe, target)
      return
    }
    selectedTarget = target
    if (frame.hidden) focus = document.activeElement
    $("#modal").close()
    closePop()
    $("#xeno").inert = true
    frame.hidden = false
    frame.focus()
    send("edit", { recipe: normal(recipe || user.pattern || random()), author: user.name, target })
  }
  function exit() {
    frame.hidden = true
    $("#xeno").inert = false
    focus?.focus({ preventScroll: true })
    queue()
  }
  function persist() {
    return write("appearance", { picture: user.pattern || null, coat })
  }
  function remove(a) {
    delete a.pattern
    if (a === user) persist()
  }
  function setPhoto(blob) {
    if (user.photo?.startsWith("blob:")) URL.revokeObjectURL(user.photo)
    user.photo = URL.createObjectURL(blob)
    delete user.pattern
    render()
    toast("Profile picture updated for this session")
  }
  const summary = (r) =>
    `${r.mode === "live" ? "Live" : "Static"} · ${hex(r.seed)} · ${r.keys.length} colors · ${r.locks?.length || 0} locked`
  const card = (key, r) =>
    `<div class="irisReview">${canvas(key)}<div><strong>${summary(r)}</strong><div class="irisSwatches">${r.keys.map((color) => `<i style="background:${color}"></i>`).join("")}</div></div></div>`
  const playback = (mode) =>
    pick(
      "playback",
      "Playback",
      [
        ["static", "Static frame"],
        ["live", "Live · slow"],
      ],
      mode,
    )
  function choosePattern(recipe, destination) {
    sample = normal(recipe)
    modal(
      "Apply pattern",
      card("review", sample) +
        pick(
          "where",
          "Use on",
          [
            ["profile", "Profile picture"],
            ["lynx", "Lynx body"],
            ["both", "Profile picture and lynx"],
          ],
          destination,
        ) +
        playback(sample.mode) +
        `<small>Live patterns move one point per second. Every three seconds, unlocked weights can start a new move. Eyes keep their original material.${animate ? "" : " Playback is off on this device."}</small>`,
      "Apply",
      (d) => {
        const result = { ...sample, mode: d.playback, tickMs: 1000, drawMs: 3000 }
        if (d.where !== "profile") coat = result
        if (d.where !== "lynx") {
          if (user.photo?.startsWith("blob:")) URL.revokeObjectURL(user.photo)
          user.photo = ""
          user.pattern = result
        }
        const ok = persist()
        send("close")
        exit()
        render()
        toast(ok ? "Pattern applied" : "Pattern applied for this session")
        if (d.where === "lynx") showLynx()
      },
    )
  }
  function save(recipe, name) {
    sample = normal(recipe)
    modal(
      "Save preset",
      card("review", sample) +
        field(
          "name",
          "Preset name",
          name || "Pattern " + hex(sample.seed),
          "maxlength=64 required autofocus",
        ) +
        playback(sample.mode) +
        "<small>Saved on this device as a seed, palette, weights and playback settings. The image is generated when you use it.</small>",
      "Save preset",
      (d) => {
        const next = [{ name: d.name, schema, value: { ...sample, mode: d.playback } }, ...records]
        if (!write("extensions", next)) return "Device storage is unavailable. Copy the preset text instead."
        records = next
        updateCount()
        toast("Preset saved on this device")
      },
    )
  }
  function library(target = "profile") {
    selectedTarget = target
    modal(
      "Saved presets",
      `<div class="flex spread wrap"><small>On this device · ${records.length}</small>${button("Import text", "patternImport", "", "plus")}</div>` +
        (records.length
          ? records
              .map(
                (r, i) => `<div class="irisRecord">
        <button type="button" ${action("loadPreset", i)}>${canvas("saved/" + i)}
        <span><strong>${esc(r.name)}</strong><small>${summary(r.value)}</small></span></button>
        <div class="flex">${ib("copy", "Copy preset text", "patternCopy", "saved/" + i)}${ib("trash", "Delete preset", "patternDelete", i)}</div>
      </div>`,
              )
              .join("")
          : empty("Save a pattern here from the editor or someone’s picture.")),
    )
  }
  function importPreset() {
    modal(
      "Import preset",
      field("text", "Paste preset text", "", "required rows=6 maxlength=18000 autofocus", "area"),
      "Open in generator",
      (d) => {
        try {
          const recipe = JSON.parse(d.text)
          if (
            recipe.schema !== schema ||
            !recipe.params ||
            !Array.isArray(recipe.locks) ||
            !["static", "live"].includes(recipe.mode)
          )
            throw Error()
          edit(normal(recipe), selectedTarget)
        } catch {
          return "Paste a valid Iridescence preset copied from Xeno."
        }
      },
    )
  }
  function showLynx() {
    modal(
      "My lynx",
      `<div id="irisWorld" data-iris="coat"></div>
      <div class="flex spread wrap"><div><strong>${summary(coat)}</strong><small>Drag to rotate · Double-click to reset</small></div>
      <div class="flex wrap">${button("Save preset", "patternSave", "coat", "plus")}${button("Edit coat", "patternEdit", "lynx", "edit", "btn primary")}</div></div>`,
      "",
      null,
      "irisWorld",
    )
    const world = $("#irisWorld")
    world.applyTexture = xenoLynx.scene(world)
  }
  function pictureButton(a, size) {
    if (a !== user && !a.pattern) return avatar(a, size)
    const label = a === user ? "Change profile picture" : "View profile picture and preset"
    return `<button type="button" class="irisPicture" ${action("photoMenu", a.id)} aria-haspopup="true" aria-label="${label}" title="${label}">
      ${avatar(a, size)}${size > 40 ? `<span>${icon(a === user ? "camera" : "pattern", 16)}</span>` : ""}</button>`
  }
  function menu(id, from) {
    const a = person(id)
    const self = a === user
    const links = [
      choice("View profile", "profile", id, "user"),
      self && "<hr>",
      self && choice("Camera", "patternCamera", "", "camera"),
      self && choice("Choose file…", "patternFile", "", "folder"),
      self && choice("Iridescence Generator", "patternEdit", "profile", "pattern"),
      self && choice("Saved presets", "patternLibrary", "", "grid"),
      !self && choice("Preview in generator", "patternPreview", id, "pattern"),
      a.pattern && "<hr>",
      a.pattern && choice("Save preset", "patternSave", id, "plus"),
      a.pattern && choice("Copy preset text", "patternCopy", id, "copy"),
      a.pattern && choice("Copy seed", "seedCopy", id, "key"),
      self && "<hr>",
      self && choice("My 3D lynx", "viewLynx", "", "cube"),
    ]
    popup(
      from,
      `<div class="irisMenuHead">${avatar(a, 42)}<div><strong>${esc(a.name)}</strong><small>${a.pattern ? (a.pattern.mode === "live" ? "Live pattern" : "Static pattern") + " · " + hex(a.pattern.seed) : "Profile picture"}</small></div></div>` +
        links.filter(Boolean).join(""),
    )
  }
  function profile(a) {
    if (a !== user && !a.pattern) return ""
    const appearance = a.pattern
      ? (a.pattern.mode === "live" ? "Live" : "Static") + " · " + hex(a.pattern.seed)
      : "Camera, file or pattern"
    return section(
      "Appearance",
      box(
        line(
          "Profile picture",
          appearance,
          a === user
            ? button("Change", "photoMenu", me, "camera")
            : button("Save preset", "patternSave", a.id, "plus"),
        ) +
          (a === user
            ? line(
                "3D lynx",
                coat.mode === "live" ? "Live coat" : "Static coat",
                button("View lynx", "viewLynx", "", "cube"),
              )
            : line("Iridescence", "Use a local copy", button("Preview", "patternPreview", a.id, "pattern"))),
      ),
      a === user ? button("Saved presets", "patternLibrary", "", "grid", "link") : "",
    )
  }
  function preferences() {
    return section(
      "On this device",
      box(
        line(
          "Animate patterns",
          "Play live profile pictures and lynx coats. Turning this off shows a still frame.",
          `<input class="switch" type="checkbox" role="switch" id="patternMotion" aria-label="Animate patterns" ${animate ? "checked" : ""}>`,
        ) +
          line("Saved presets", "Local iridescence library", button("Browse", "patternLibrary", "", "grid")),
      ),
    )
  }
  document.addEventListener("change", (e) => {
    if (e.target.id !== "patternMotion") return
    animate = e.target.checked
    if (!write("animate", animate)) toast("Playback setting changed for this session")
    refresh()
  })
  Object.assign(commands, {
    photoMenu: menu,
    viewLynx: showLynx,
    patternCamera: () => xenoMedia.camera(setPhoto),
    patternFile: () => $("#profileFile").click(),
    patternEdit: (target) => edit(target === "lynx" ? coat : user.pattern, target),
    patternPreview: (key) => edit(source(key)),
    patternSave: (key) => save(source(key), person(key)?.name),
    seedCopy: (key) => copyText(hex(source(key).seed), "Seed"),
    patternLibrary: () => library(),
    patternImport: importPreset,
    loadPreset: (index) => edit(records[index].value, selectedTarget),
    patternCopy: (key) => copyText(JSON.stringify(normal(source(key))), "Preset"),
    patternDelete: (index) =>
      confirmChange(
        "Delete preset?",
        `Remove “${records[index].name}” from this device? Applied patterns will stay in place.`,
        "Delete",
        () => {
          const next = records.filter((r, i) => i !== Number(index))
          if (write("extensions", next)) {
            records = next
            updateCount()
          } else toast("Could not update device storage")
          library(selectedTarget)
        },
      ),
  })
  $("#profileFile").onchange = (event) => {
    const file = event.target.files[0]
    event.target.value = ""
    if (file) xenoMedia.file(file, setPhoto)
  }
  window.addEventListener("message", (event) => {
    if (event.source !== frame.contentWindow || event.origin !== window.origin) return
    const data = event.data
    switch (data.iris) {
      case "ready":
        init(data.defaults)
        break
      case "frame":
        receive(data)
        break
      case "save":
        save(data.recipe)
        break
      case "apply":
        choosePattern(data.recipe, data.destination)
        break
      case "library":
        library(data.destination)
        break
      case "close":
        exit()
        break
    }
  })
  frame.src = "icon-iridescent-demo.html?xeno"
  return { canvas, pictureButton, profile, preferences, draftPicture, assignDraft, remove }
})()

render()
