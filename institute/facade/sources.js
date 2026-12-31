'use strict'
function mapSources(onArrival) {
  const samples = new Set(parkFiles),
    cache = new Map(),
    requests = new Map(),
    waiting = new Map(),
    failures = new Map()
  let wanted = new Map(),
    paused = 0,
    total = 0,
    wake
  const urls = {
    sat: 'satellite-raster',
    dem: 'elevation-raster',
    osm: 'osm-vector',
  }
  const decode = (str) => Uint8Array.from(atob(str), (c) => c.charCodeAt(0))
  function localData(key) {
    if (window.parkEmbedded)
      return Promise.resolve(decode(window.parkEmbedded[key]))
    return new Promise((ok, fail) => {
      const s = document.createElement('script')
      s.src = 'samples/' + key + '.js'
      s.onerror = () => {
        waiting.delete(key)
        s.remove()
        fail(new Error(key))
      }
      waiting.set(key, (str) => {
        s.remove()
        ok(decode(str))
      })
      document.head.append(s)
    })
  }
  window.parkSample = (key, data) => {
    waiting.get(key)?.(data)
    waiting.delete(key)
  }
  async function fetchTile(key, signal) {
    const [k, z, x, y] = key.split('-')
    let bytes
    if (samples.has(key)) bytes = await localData(key)
    else {
      const url =
        'https://tiles.versatiles.org/tiles/' +
        urls[k] +
        '/' +
        [z, x, y].join('/')
      const res = await fetch(url, {
        signal,
        referrerPolicy: 'strict-origin-when-cross-origin',
      })
      if (res.status === 429) {
        const delay = res.headers.get('Retry-After')
        const now = Date.now()
        const until =
          delay && /^\d+$/.test(delay)
            ? now + Number(delay) * 1000
            : Date.parse(delay)
        paused = Math.max(
          paused,
          now + 1000,
          Number.isFinite(until) ? until : now + 60000,
        )
        throw Error('rate')
      }
      if (!res.ok || res.status === 204) throw Error(String(res.status))
      bytes = new Uint8Array(await res.arrayBuffer())
    }
    if (k === 'osm') {
      if (bytes[0] === 31 && bytes[1] === 139)
        bytes = new Uint8Array(
          await new Response(
            new Blob([bytes])
              .stream()
              .pipeThrough(new DecompressionStream('gzip')),
          ).arrayBuffer(),
        )
      return T.readTile(bytes).layers
    }
    const image = await createImageBitmap(
      new Blob([bytes], { type: 'image/webp' }),
    )
    if (k === 'sat') return image
    const c = canvas(512).getContext('2d')
    c.drawImage(image, 0, 0, 512, 512)
    image.close()
    const rgba = c.getImageData(0, 0, 512, 512).data
    const h = new Float32Array(512 * 512)
    for (let i = 0; i < h.length; i++)
      h[i] = rgba[4 * i] * 256 + rgba[4 * i + 1] + rgba[4 * i + 2] / 256 - 32768
    return h
  }
  function load(key) {
    const ctl = new AbortController()
    requests.set(key, ctl)
    const signal = samples.has(key)
      ? ctl.signal
      : AbortSignal.any([ctl.signal, AbortSignal.timeout(15000)])
    fetchTile(key, signal)
      .then((data) => {
        if (ctl.signal.aborted) {
          data.close?.()
          return
        }
        cache.set(key, data)
        failures.delete(key)
        total++
        for (const [k, v] of cache) {
          if (cache.size <= 96) break
          if (wanted.has(k)) continue
          v.close?.()
          cache.delete(k)
        }
        if (wanted.has(key)) onArrival()
      })
      .catch((e) => {
        if (ctl.signal.aborted || e.message === 'rate') return
        const attempts = 1 + (failures.get(key)?.attempts || 0)
        const missing =
          ['204', '403', '404', '410'].includes(e.message) || samples.has(key)
        failures.set(key, {
          attempts,
          retry:
            missing || attempts >= 3
              ? Infinity
              : Date.now() + 1200 * 2 ** (attempts - 1),
        })
        onArrival()
      })
      .finally(() => {
        requests.delete(key)
        pump()
      })
  }
  function pump() {
    clearTimeout(wake)
    if (!earth() || document.hidden) return
    let next = Infinity
    const now = Date.now()
    for (const [key, after] of wanted) {
      if (requests.size >= 3) break
      if (cache.has(key) || requests.has(key)) continue
      const local = samples.has(key)
      if (!local && !stream) continue
      const start = Math.max(
        after,
        local ? 0 : paused,
        failures.get(key)?.retry || 0,
      )
      if (start > now) {
        next = Math.min(next, start)
        continue
      }
      load(key)
    }
    if (Number.isFinite(next))
      wake = setTimeout(pump, Math.min(60000, next - now))
  }
  function select(demand) {
    const next = new Map()
    for (const [key] of [...demand].sort((a, b) => a[1] - b[1])) {
      const after = wanted.get(key) ?? (samples.has(key) ? 0 : Date.now() + 110)
      next.set(key, after)
      if (cache.has(key)) {
        const data = cache.get(key)
        cache.delete(key)
        cache.set(key, data)
      }
    }
    wanted = next
    for (const key of failures.keys())
      if (!wanted.has(key)) failures.delete(key)
    for (const [key, ctl] of requests)
      if (!samples.has(key) && (!stream || !wanted.has(key))) ctl.abort()
    pump()
  }
  function status() {
    let hit = 0,
      missing = 0,
      cityMissing = 0
    for (const key of wanted.keys()) {
      if (cache.has(key)) hit++
      else {
        missing++
        if (key.startsWith('osm-')) cityMissing++
      }
    }
    return {
      hit,
      missing,
      cityMissing,
      total,
      loading: requests.size,
      loaded: cache.size,
      bad: failures.size,
      paused: Date.now() < paused,
    }
  }
  function retry() {
    failures.clear()
    pump()
  }
  window.addEventListener('online', retry)
  return {
    cache,
    samples,
    select,
    status,
    retry,
    unavailable: (key) => failures.get(key)?.retry === Infinity,
  }
}
