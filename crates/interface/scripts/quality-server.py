#!/usr/bin/env python3
"""Serves the video page of the programs' workloads on 127.0.0.1 and logs what the page reports.

The page (written here, `video.html`) plays the local video muted and in a loop, optionally
fullscreen, and posts `HTMLVideoElement.getVideoPlaybackQuality()` once a second to `/q`; each
report is one JSON line in the log, with the server's receive time. Nothing leaves the machine:
the server listens on the loopback address only and the page loads nothing else.

usage: quality-server.py <media dir> <port> <log.jsonl>
"""
import http.server
import json
import os
import sys
import time

PAGE = """<!doctype html>
<meta charset="utf-8">
<title>Lince video workload</title>
<style>html, body { margin: 0; background: #000; height: 100%; } video { width: 100%; height: 100%; object-fit: contain; }</style>
<video id="v" src="video.mp4" autoplay muted loop playsinline></video>
<script>
const v = document.getElementById("v");
const params = new URLSearchParams(location.search);
const start = performance.now();
if (params.get("fullscreen") === "1") {
  // Allowed without a gesture by the workload profile's full-screen-api.allow-trusted-requests-only.
  v.addEventListener("playing", () => { v.requestFullscreen().catch(e => report({ fullscreen_error: String(e) })); }, { once: true });
}
// Entering fullscreen can leave the element paused: playback resumes, and a report finding it
// paused resumes it too (the page measures playback, not the browser's fullscreen transition).
document.addEventListener("fullscreenchange", () => { v.play().catch(() => {}); });
function report(extra) {
  if (v.paused) v.play().catch(() => {});
  const q = v.getVideoPlaybackQuality();
  const body = Object.assign({
    run: params.get("run"),
    t_ms: performance.now() - start,
    total: q.totalVideoFrames,
    dropped: q.droppedVideoFrames,
    corrupted: q.corruptedVideoFrames || 0,
    playing: !v.paused,
    width: v.videoWidth,
    height: v.videoHeight,
    fullscreen: document.fullscreenElement !== null,
    inner: [innerWidth, innerHeight],
  }, extra || {});
  fetch("/q", { method: "POST", body: JSON.stringify(body) }).catch(() => {});
}
setInterval(report, 1000);
</script>
"""


def main():
    media, port, log_path = sys.argv[1], int(sys.argv[2]), sys.argv[3]
    log = open(log_path, "a", buffering=1)

    class Handler(http.server.SimpleHTTPRequestHandler):
        def __init__(self, *a, **k):
            super().__init__(*a, directory=media, **k)

        def log_message(self, *a):
            pass

        def do_GET(self):
            if self.path.split("?")[0] in ("/", "/video.html"):
                data = PAGE.encode()
                self.send_response(200)
                self.send_header("Content-Type", "text/html; charset=utf-8")
                self.send_header("Content-Length", str(len(data)))
                self.end_headers()
                self.wfile.write(data)
                return
            super().do_GET()

        def do_POST(self):
            n = int(self.headers.get("Content-Length") or 0)
            raw = self.rfile.read(n)
            try:
                rec = json.loads(raw)
            except ValueError:
                rec = {"raw": raw.decode(errors="replace")}
            rec["received"] = time.time()
            log.write(json.dumps(rec) + "\n")
            self.send_response(204)
            self.end_headers()

    http.server.ThreadingHTTPServer(("127.0.0.1", port), Handler).serve_forever()


if __name__ == "__main__":
    main()
