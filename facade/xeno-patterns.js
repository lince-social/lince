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
  const localFiote = (a) => a?.type === "Fiote" && a.org === local && !a.deleted
  const savedFiotes = actors.filter(localFiote)
  const targetActor = (target) => (target === "profile" || target === "lynx" ? user : person(target))
  let records = []
  const otherExtensions = []
  const belongsHere = (ext) => ext?.schema === schema && (ext.owner === me || ext.owner === undefined)
  const newId = () => hex(seed()) + hex(seed())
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
    const params = {},
      ranges = {}
    for (const [id, initial] of Object.entries(defaults)) {
      const original = id === "diversity" && data.schema === schema
      const value = data.params?.[id] ?? (original ? 0 : initial)
      if (!Number.isInteger(value) || Math.abs(value) > 100) throw Error("Invalid weight")
      const range = data.ranges?.[id]
      if (range !== undefined) {
        if (
          !Array.isArray(range) ||
          range.length !== 2 ||
          !range.every((n) => Number.isInteger(n) && Math.abs(n) <= 100) ||
          range[0] > range[1] ||
          value < range[0] ||
          value > range[1]
        )
          throw Error("Invalid range")
        ranges[id] = [...range]
      }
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
      ranges,
      locks: Object.keys(params).filter(
        (id) =>
          (["mosaic", "diversity", "scale", "dominance"].includes(id) && data.params?.[id] == null) ||
          (Array.isArray(data.locks) && data.locks.includes(id)),
      ),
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
    if (a === user || savedFiotes.includes(a)) persist(a)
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
  let eyeColor = xenoLynx.defaultEyes
  const validEyeColor = (value) => typeof value === "string" && /^#[0-9a-f]{6}$/i.test(value)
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
    if (validEyeColor(saved.eyeColor)) eyeColor = saved.eyeColor
    if (saved.picture === null) delete user.pattern
    const pictures = read("fiotes", {})
    for (const actor of savedFiotes) {
      const picture = restore(pictures[actor.id])
      if (picture) actor.pattern = picture
    }
    person("teo").pattern = normal(person("teo").pattern)
    const extensions = read("extensions", [])
    if (Array.isArray(extensions)) {
      for (const ext of extensions) {
        if (!belongsHere(ext)) {
          otherExtensions.push(ext)
          continue
        }
        const recipe = restore(ext.value)
        if (recipe && typeof ext.name === "string")
          records.push({
            schema,
            owner: me,
            id: typeof ext.id === "string" ? ext.id : newId(),
            name: ext.name.slice(0, 64),
            value: recipe,
          })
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
  function display(el, source, duration = 0) {
    if (el.applyTexture) return el.applyTexture(source, duration)
    blendPattern(el, duration, source.width <= 128 ? 12 : 30)
    if (el.width !== source.width) el.width = el.height = source.width
    el.getContext("2d").drawImage(source, 0, 0)
  }
  function renderFrame(item, steps = 0) {
    if (item.busy || document.hidden) return
    clearTimeout(item.timer)
    item.busy = true
    item.tick += steps
    item.duration = steps * 1000
    item.requested = item.size
    item.started = performance.now()
    send("frame", {
      id: item.id,
      recipe: item.ready ? undefined : normal(item.recipe),
      tick: item.tick,
      size: item.size,
      live: item.live,
    })
  }
  function refresh() {
    if (!defaults) return
    const active = new Map()
    const scope = document.hidden ? null : $("#modal").open ? $("#modal") : frame.hidden ? document : null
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
      if (!active.has(signature)) active.set(signature, { recipe, live, targets: [], size: 0 })
      const set = active.get(signature)
      set.targets.push(el)
      const size = el.applyTexture ? 512 : r.width > 120 ? 384 : r.width > 48 ? 192 : 96
      set.size = Math.max(set.size, live ? Math.ceil((size * 2) / 3 / 16) * 16 : size)
    }
    for (const [signature, item] of frames) {
      if (active.has(signature)) continue
      clearTimeout(item.timer)
      for (const el of item.targets) {
        if (el.applyTexture) el.applyTexture(null)
        else blendPattern(el, 0)
      }
      frames.delete(signature)
      send("forget", { id: item.id })
    }
    for (const [signature, { recipe, live, targets, size }] of active) {
      if (!frames.has(signature))
        frames.set(signature, {
          id: ++lastId,
          tick: 0,
          recipe,
          live,
          buffer: document.createElement("canvas"),
        })
      const item = frames.get(signature)
      item.targets = targets
      item.size = size
      if (item.ready)
        for (const el of targets)
          if (el.frameId !== item.id) {
            display(el, item.buffer)
            el.frameId = item.id
          }
      if (!item.ready || size > item.requested) renderFrame(item)
    }
  }
  function receive({ id, bitmap, next }) {
    for (const item of frames.values()) {
      if (item.id !== id) continue
      const c = item.buffer
      if (c.width !== bitmap.width) c.width = c.height = bitmap.width
      c.getContext("2d", { willReadFrequently: item.targets.some((el) => el.applyTexture) }).drawImage(
        bitmap,
        0,
        0,
      )
      for (const el of item.targets) {
        if (el.isConnected) display(el, c, el.frameId === item.id ? item.duration : 0)
        el.frameId = item.id
      }
      item.busy = false
      item.ready = true
      if (item.size > item.requested) renderFrame(item)
      else if (item.live) {
        const wait = Math.max(0, item.duration - (performance.now() - item.started))
        item.timer = setTimeout(() => renderFrame(item, next), wait)
      }
      break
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
  document.addEventListener("visibilitychange", refresh)
  function edit(recipe, target = "profile", presetId = null) {
    if (!defaults) {
      pendingEditor = () => edit(recipe, target, presetId)
      return
    }
    const actor = targetActor(target)
    if (actor !== user && !localFiote(actor)) return
    selectedTarget = target
    if (frame.hidden) focus = document.activeElement
    $("#modal").close()
    closePop()
    $("#xeno").inert = true
    frame.hidden = false
    frame.focus()
    send("edit", {
      recipe: normal(recipe || actor.pattern || random()),
      author: actor.name,
      eyeColor,
      target,
      presetId,
    })
  }
  function exit() {
    frame.hidden = true
    $("#xeno").inert = false
    focus?.focus({ preventScroll: true })
    queue()
  }
  function persist(actor = user) {
    if (actor !== user) {
      if (!savedFiotes.includes(actor)) return false
      const pictures = read("fiotes", {})
      if (actor.pattern) pictures[actor.id] = actor.pattern
      else delete pictures[actor.id]
      return write("fiotes", pictures)
    }
    return write("appearance", { picture: user.pattern || null, coat, eyeColor })
  }
  function remove(a) {
    delete a.pattern
    if (a === user || savedFiotes.includes(a)) persist(a)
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
  function choosePattern(recipe, eyes) {
    const actor = targetActor(selectedTarget)
    if (actor !== user && !localFiote(actor)) return
    const fiote = actor !== user
    const nextEyes = validEyeColor(eyes) ? eyes : eyeColor
    sample = normal(recipe)
    modal(
      fiote ? `Apply to ${actor.name}’s profile picture` : "Apply pattern",
      card("review", sample) +
        (fiote
          ? ""
          : pick(
              "where",
              "Use on",
              [
                ["profile", "Profile picture"],
                ["lynx", "Lynx"],
                ["both", "Profile picture and lynx"],
              ],
              selectedTarget,
            )) +
        (!fiote && nextEyes !== eyeColor
          ? `<small>Include your lynx to save the new eye color (${nextEyes.toUpperCase()}).</small>`
          : "") +
        playback(sample.mode) +
        `<small>Live patterns move one point per second. Every three seconds, unlocked weights can start a new move.${animate ? "" : " Playback is off on this device."}</small>`,
      "Apply",
      (d) => {
        const result = { ...sample, mode: d.playback, tickMs: 1000, drawMs: 3000 }
        const where = fiote ? "profile" : d.where
        if (where !== "profile") {
          coat = result
          eyeColor = nextEyes
        }
        if (where !== "lynx") {
          if (actor.photo?.startsWith("blob:")) URL.revokeObjectURL(actor.photo)
          actor.photo = ""
          actor.pattern = result
        }
        const ok = persist(actor)
        send("close")
        exit()
        render()
        toast(ok ? "Pattern applied" : "Pattern applied for this session")
        if (where === "lynx") showLynx()
      },
    )
  }
  function storeRecords(next) {
    if (!write("extensions", [...otherExtensions, ...next])) return false
    records = next
    updateCount()
    return true
  }
  function storePreset(name, value, id = newId()) {
    const entry = { schema, owner: me, id, name: name.slice(0, 64), value: normal(value) }
    const index = records.findIndex((r) => r.id === id)
    const next = records.slice()
    if (index < 0) next.push(entry)
    else next[index] = entry
    if (!storeRecords(next)) return false
    return id
  }
  function copyPattern(key) {
    const a = person(key)
    if (!a?.pattern || !defaults) return toast("Pattern is still loading")
    const saved = storePreset(a.name + " · " + hex(a.pattern.seed), a.pattern)
    toast(saved ? "Copied to your presets" : "Could not save preset on this device")
  }
  function save(recipe, presetId) {
    sample = normal(recipe)
    const current = records.find((r) => r.id === presetId)
    modal(
      current ? "Edit preset" : "Save preset",
      card("review", sample) +
        field(
          "name",
          "Preset name",
          current?.name || "Pattern " + hex(sample.seed),
          "maxlength=64 required autofocus",
        ) +
        playback(sample.mode) +
        (current
          ? pick(
              "saveAs",
              "Save to",
              [
                ["update", "This preset"],
                ["new", "New preset"],
              ],
              "update",
            )
          : ""),
      current ? "Save changes" : "Save preset",
      (d) => {
        const id = storePreset(
          d.name,
          { ...sample, mode: d.playback },
          d.saveAs === "update" ? current.id : undefined,
        )
        if (!id) return "Could not save preset on this device."
        if (!frame.hidden) send("saved", { id, mode: d.playback })
        toast(d.saveAs === "update" ? "Preset updated" : "Preset saved")
      },
    )
  }
  function library(target = "profile") {
    selectedTarget = target
    modal(
      "Presets",
      records.length
        ? `<div class="irisList">${records
            .map(
              (r, i) => `<div class="irisRecord">
        <button type="button" ${action("loadPreset", i)} title="Open in editor">${canvas("saved/" + i)}
        <span><strong>${esc(r.name)}</strong><small>${summary(r.value)}</small></span></button>
        <div class="flex">${ib("edit", "Rename preset", "patternRename", i)}${ib("x", "Delete preset", "patternDelete", i)}</div>
        </div>`,
            )
            .reverse()
            .join("")}</div>`
        : empty("Save a preset in the editor or copy one from a profile picture."),
    )
  }
  function changeRecord(index, remove) {
    const current = records[index]
    modal(
      remove ? "Delete preset?" : "Rename preset",
      remove
        ? `<p>Remove “${esc(current.name)}” from your presets? Applied patterns will stay in place.</p>`
        : field("name", "Preset name", current.name, "maxlength=64 required autofocus"),
      remove ? "Delete" : "Rename",
      (d) => {
        const ok = remove
          ? storeRecords(records.filter((r) => r !== current))
          : storePreset(d.name, current.value, current.id)
        if (!ok) return "Could not update presets on this device."
        if (remove) send("deleted", { id: current.id })
        library(selectedTarget)
      },
      "",
      remove,
    )
    $("#modal footer [data-do=close]").dataset.do = "patternLibrary"
  }
  function showLynx() {
    modal(
      "My lynx",
      `<div id="irisWorld" data-iris="coat"></div>
      <div class="flex spread wrap"><div><strong>${summary(coat)}</strong><small>Drag to rotate · Double-click to reset</small></div>
      <div class="flex wrap">${xenoLynx.eyePicker}${button("Save preset", "patternSave", "coat", "plus")}${button("Edit coat", "patternEdit", "lynx", "edit", "btn primary")}</div></div>`,
      "",
      null,
      "irisWorld",
    )
    const world = $("#irisWorld")
    const picker = $("#lynxEyes")
    picker.value = eyeColor
    picker.onchange = () => {
      eyeColor = picker.value
      if (!persist()) toast("Eye color changed for this session")
    }
    world.applyTexture = xenoLynx.scene(world, blendPattern, picker)
  }
  function pictureButton(a, size) {
    const editable = a === user || localFiote(a)
    if (!editable && !a.pattern) return avatar(a, size)
    const label = editable ? "Change profile picture" : "View pattern"
    return `<button type="button" class="irisPicture" ${action("photoMenu", a.id)} aria-haspopup="true" aria-label="${label}" title="${label}">
      ${avatar(a, size)}${size > 40 ? `<span>${icon(editable ? "camera" : "pattern", 16)}</span>` : ""}</button>`
  }
  function menu(id, from) {
    const a = person(id)
    const self = a === user
    const editable = self || localFiote(a)
    const links = [
      self && choice("Camera", "patternCamera", "", "camera"),
      self && choice("Choose file…", "patternFile", "", "folder"),
      editable && choice("Iridescence Generator", "patternEdit", self ? "profile" : id, "pattern"),
      editable && a.pattern && "<hr>",
      a.pattern &&
        choice(
          "Copy",
          "patternCopy",
          id,
          "copy",
          false,
          "",
          'title="Save this preset and seed to your presets"',
        ),
    ]
    popup(
      from,
      (!editable ? `<div class="irisView">${avatar(a, 188)}</div>` : "") + links.filter(Boolean).join(""),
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
        ),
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
    patternEdit: (target) => edit(target === "lynx" ? coat : null, target),
    patternSave: (key) => save(source(key)),
    patternLibrary: () => library(selectedTarget),
    loadPreset: (index) => edit(records[index].value, selectedTarget, records[index].id),
    patternCopy: copyPattern,
    patternRename: (index) => changeRecord(index, false),
    patternDelete: (index) => changeRecord(index, true),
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
        save(data.recipe, data.presetId)
        break
      case "apply":
        choosePattern(data.recipe, data.eyeColor)
        break
      case "library":
        library(selectedTarget)
        break
      case "close":
        exit()
        break
    }
  })
  frame.src = "icon-iridescent-demo.html?xeno"
  return { canvas, pictureButton, preferences, draftPicture, assignDraft, remove }
})()

render()
