"use strict"

const blendPattern = (() => {
  const layers = new WeakMap()
  return (canvas, duration, fps = 30) => {
    let layer = layers.get(canvas)
    if (!duration || !canvas.isConnected || canvas.width <= 1) {
      if (layer) {
        layer.animation.cancel()
        layer.previous.remove()
        layers.delete(canvas)
      }
      return
    }
    if (!layer) {
      const previous = document.createElement("canvas")
      previous.className = "irisBlend"
      previous.setAttribute("aria-hidden", "true")
      canvas.after(previous)
      layer = { previous, ctx: previous.getContext("2d") }
      layers.set(canvas, layer)
    }
    const { previous, ctx, animation } = layer
    if (previous.width !== canvas.width || previous.height !== canvas.height) {
      previous.width = canvas.width
      previous.height = canvas.height
    }
    const remaining =
      animation?.playState === "running" ? 1 - animation.effect.getComputedTiming().progress : 0
    animation?.cancel()
    if (remaining > 0.02) {
      ctx.globalCompositeOperation = "destination-in"
      ctx.globalAlpha = remaining
      ctx.fillRect(0, 0, previous.width, previous.height)
      ctx.globalAlpha = 1
      ctx.globalCompositeOperation = "destination-over"
    } else ctx.globalCompositeOperation = "copy"
    ctx.drawImage(canvas, 0, 0)
    const frames = Math.max(1, Math.round((duration * fps) / 1000))
    layer.animation = previous.animate([{ opacity: 1 }, { opacity: 0 }], {
      duration,
      easing: `steps(${frames}, end)`,
    })
  }
})()
