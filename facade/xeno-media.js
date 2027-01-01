"use strict"

const xenoMedia = (() => {
  const side = 256,
    fps = 10,
    limit = 6
  const view = (content) => `<div class="irisMedia">${content}</div>`
  function capture(video, size) {
    const canvas = document.createElement("canvas")
    canvas.width = canvas.height = size
    const w = video.videoWidth,
      h = video.videoHeight,
      edge = Math.min(w, h)
    const ctx = canvas.getContext("2d")
    ctx.drawImage(video, (w - edge) / 2, (h - edge) / 2, edge, edge, 0, 0, size, size)
    return canvas
  }
  function gif() {
    const parts = []
    const word = (n) => [n & 255, n >> 8]
    const put = (...bytes) => parts.push(new Uint8Array(bytes))
    parts.push("GIF89a")
    put(...word(side), ...word(side), 247, 0, 0)
    for (let i = 0; i < 256; i++)
      put(Math.round(((i >> 5) * 255) / 7), Math.round((((i >> 2) & 7) * 255) / 7), (i & 3) * 85)
    put(33, 255, 11)
    parts.push("NETSCAPE2.0")
    put(3, 1, 0, 0, 0)
    function add(canvas) {
      const data = canvas.getContext("2d").getImageData(0, 0, side, side).data
      const dither = [0, 8, 2, 10, 12, 4, 14, 6, 3, 11, 1, 9, 15, 7, 13, 5]
      const indices = new Uint8Array(side * side)
      for (let i = 0; i < indices.length; i++) {
        const bias = (dither[(i & 3) + ((i >> 8) & 3) * 4] + 0.5) / 16
        indices[i] =
          (Math.floor((data[i * 4] * 7) / 255 + bias) << 5) |
          (Math.floor((data[i * 4 + 1] * 7) / 255 + bias) << 2) |
          Math.floor((data[i * 4 + 2] * 3) / 255 + bias)
      }
      put(33, 249, 4, 4, ...word(100 / fps), 0, 0, 44, 0, 0, 0, 0, ...word(side), ...word(side), 0, 8)
      const dict = new Map()
      const bytes = []
      let width = 9,
        next = 258,
        buffer = 0,
        bits = 0
      function emit(code) {
        buffer |= code << bits
        bits += width
        while (bits >= 8) {
          bytes.push(buffer & 255)
          buffer >>>= 8
          bits -= 8
        }
        if (next === 1 << width && width < 12) width++
      }
      emit(256)
      let prefix = indices[0]
      for (let i = 1; i < indices.length; i++) {
        const combined = (prefix << 8) | indices[i]
        const code = dict.get(combined)
        if (code !== undefined) {
          prefix = code
          continue
        }
        emit(prefix)
        if (next < 4096) dict.set(combined, next++)
        else {
          emit(256)
          width = 9
          next = 258
          dict.clear()
        }
        prefix = indices[i]
      }
      emit(prefix)
      emit(257)
      if (bits) bytes.push(buffer & 255)
      for (let i = 0; i < bytes.length; i += 255)
        put(Math.min(255, bytes.length - i), ...bytes.slice(i, i + 255))
      put(0)
    }
    return { add, finish: () => new Blob([...parts, new Uint8Array([59])], { type: "image/gif" }) }
  }
  function review(blob, apply) {
    const url = URL.createObjectURL(blob)
    const animated = blob.type === "image/gif"
    modal(
      animated ? "Review GIF" : "Review picture",
      view(`<img alt="Profile picture preview" src="${url}">`) +
        "<small>The circle shows the profile crop. This demo keeps media in the current tab.</small>",
      "Use picture",
      () => apply(blob),
    )
    const img = $("#modal img")
    const submit = $("#modal [type=submit]")
    submit.disabled = true
    img.onload = () => (submit.disabled = false)
    img.onerror = () =>
      ($("#modal .error").textContent = "This image could not be opened. Choose a different file.")
    $("#modal").addEventListener("close", () => URL.revokeObjectURL(url), { once: true })
  }
  function videoSession(title, actions) {
    modal(
      title,
      view("<video muted playsinline></video>") +
        `<small id="mediaNote" role="status">Loading…</small>
      <div class="flex wrap" id="mediaButtons" hidden>${actions}</div>`,
    )
    const video = $("#modal video"),
      note = $("#mediaNote"),
      actionsRow = $("#mediaButtons")
    const active = () => $("#modal").open && video.isConnected
    let timer
    function stop() {
      clearInterval(timer)
      video.pause()
      video.srcObject?.getTracks().forEach((track) => track.stop())
      if (video.src.startsWith("blob:")) URL.revokeObjectURL(video.src)
      video.srcObject = null
      video.removeAttribute("src")
      video.load()
    }
    $("#modal").addEventListener("close", stop, { once: true })
    function every(fn) {
      timer = setInterval(fn, 1000 / fps)
    }
    function failed(text) {
      if (!active()) return
      $("#modal .error").textContent = text
      note.textContent = ""
      actionsRow.hidden = true
      video.parentElement.hidden = true
      stop()
    }
    return { video, note, actionsRow, stop, active, every, failed }
  }
  async function camera(apply) {
    const { video, note, actionsRow, active, every, stop, failed } = videoSession(
      "Camera",
      `
      <button type="button" class="btn primary" id="takeStill">Take photo</button>
      <button type="button" class="btn" id="recordGif">Record GIF</button>`,
    )
    note.textContent = "Allow camera access to take a picture or record a silent GIF."
    try {
      const stream = await navigator.mediaDevices.getUserMedia({ audio: false, video: true })
      if (!active()) {
        stream.getTracks().forEach((track) => track.stop())
        return
      }
      video.srcObject = stream
      await video.play()
      if (!active()) return
    } catch {
      failed("Camera unavailable. Check camera permission or choose a file from your device.")
      return
    }
    actionsRow.hidden = false
    note.textContent = "The circle shows the profile crop. Record up to six seconds without audio."
    const still = $("#takeStill"),
      record = $("#recordGif")
    still.onclick = () => {
      const shot = capture(video, Math.min(1024, video.videoWidth, video.videoHeight))
      still.disabled = record.disabled = true
      shot.toBlob((blob) => {
        if (!active()) return
        if (!blob) return failed("Could not take the picture.")
        stop()
        review(blob, apply)
      }, "image/png")
    }
    record.onclick = () => {
      still.disabled = true
      record.textContent = "Stop recording"
      const writer = gif()
      let frames = 0
      function finish() {
        stop()
        review(writer.finish(), apply)
      }
      record.onclick = finish
      function frame() {
        if (!active()) return stop()
        writer.add(capture(video, side))
        note.textContent = `Recording · ${(++frames / fps).toFixed(1)} / ${limit} s`
        if (frames === limit * fps) finish()
      }
      frame()
      every(frame)
    }
  }
  function file(blob, apply) {
    if (blob.type.startsWith("image/")) return review(blob, apply)
    if (!blob.type.startsWith("video/")) return toast("Choose an image or video")
    const { video, note, actionsRow, active, stop, failed } = videoSession(
      "Trim to GIF",
      `
      <button type="button" class="btn" id="clipPreview">Play clip</button>
      <button type="button" class="btn primary" id="makeGif">Create GIF</button>`,
    )
    video.src = URL.createObjectURL(blob)
    video.onerror = () => failed("This video cannot be decoded here. Choose a different file.")
    video.onloadeddata = () => {
      if (!active()) return
      video.onloadeddata = null
      const duration = video.duration
      if (!Number.isFinite(duration) || duration <= 0) return failed("This video has no readable duration.")
      const span = Math.min(limit, duration)
      actionsRow.hidden = false
      for (const [id, label, initial] of [
        ["clipIn", "Start", 0],
        ["clipOut", "End", span],
      ]) {
        note.insertAdjacentHTML(
          "beforebegin",
          `<label class="irisTrim">${label}
          <input type="range" id="${id}" min="0" max="${duration}" step="0.01" value="${initial}"><output></output></label>`,
        )
      }
      const start = $("#clipIn"),
        end = $("#clipOut"),
        play = $("#clipPreview"),
        make = $("#makeGif")
      function pause() {
        video.pause()
        play.textContent = "Play clip"
      }
      const clipLength = () => end.valueAsNumber - start.valueAsNumber
      function preview(e) {
        pause()
        const min = Math.min(duration, 1 / fps)
        if (e?.target === start) {
          start.value = Math.min(start.valueAsNumber, duration - min)
          end.value = Math.min(
            duration,
            start.valueAsNumber + span,
            Math.max(start.valueAsNumber + min, end.valueAsNumber),
          )
          video.currentTime = start.valueAsNumber
        } else if (e) {
          end.value = Math.max(end.valueAsNumber, min)
          start.value = Math.max(
            0,
            end.valueAsNumber - span,
            Math.min(start.valueAsNumber, end.valueAsNumber - min),
          )
          video.currentTime = Math.max(start.valueAsNumber, end.valueAsNumber - 0.04)
        }
        for (const el of [start, end]) el.nextElementSibling.value = el.valueAsNumber.toFixed(2) + " s"
        note.textContent = `${clipLength().toFixed(2)} s · Silent GIF · Up to six seconds`
      }
      start.oninput = end.oninput = preview
      preview()
      play.onclick = async () => {
        if (!video.paused) return pause()
        video.currentTime = start.valueAsNumber
        play.textContent = "Pause"
        await video.play().catch(pause)
      }
      video.ontimeupdate = () => {
        if (!video.paused && video.currentTime >= end.valueAsNumber) pause()
      }
      video.onended = pause
      make.onclick = async () => {
        pause()
        play.disabled = make.disabled = start.disabled = end.disabled = true
        const count = Math.max(1, Math.round(clipLength() * fps))
        const writer = gif()
        try {
          for (let i = 0; i < count; i++) {
            const time = start.valueAsNumber + i / fps
            note.textContent = `Creating GIF · ${i + 1} of ${count} frames`
            if (video.seeking || Math.abs(video.currentTime - time) > 0.00001) {
              await new Promise((resolve, reject) => {
                const timer = setTimeout(reject, 6000)
                video.onseeked = () => {
                  clearTimeout(timer)
                  resolve()
                }
                video.currentTime = time
              })
            }
            if (!active()) return
            writer.add(capture(video, side))
          }
          stop()
          review(writer.finish(), apply)
        } catch {
          failed("Could not read the selected clip. Try a different video.")
        }
      }
    }
  }
  return { camera, file }
})()
