#!/usr/bin/env python3
"""A/B listening page for a folder of time-aligned WAV files.

    python3 tools/listen.py <folder> [port]

Serves the folder on localhost with a player page: all files play in sync and
the number keys (or clicking a name) switch between them instantly at the same
position, so differences between renders are easy to hear. Space plays and
pauses, clicking the waveform seeks, and dragging on it sets a loop.
"""

import http.server
import json
import os
import subprocess
import sys

PAGE = r"""<!doctype html>
<html><head><meta charset="utf-8"><title>A/B</title>
<style>
  body { font: 15px system-ui, sans-serif; background: #16161a; color: #ddd; margin: 2rem; }
  h1 { font-size: 1rem; color: #888; font-weight: normal; }
  canvas { width: 100%; height: 120px; background: #222228; border-radius: 6px; cursor: pointer; display: block; }
  ul { list-style: none; padding: 0; }
  li { padding: .5rem .8rem; margin: .3rem 0; border-radius: 6px; cursor: pointer; background: #222228; }
  li.on { background: #3b5bdb; color: #fff; }
  kbd { display: inline-block; width: 1.4em; color: #aaa; }
  li.on kbd { color: #fff; }
  .help { color: #777; font-size: 13px; margin-top: 1.5rem; }
  #time { color: #888; font-variant-numeric: tabular-nums; margin: .5rem 0; }
</style></head><body>
<h1 id="dir"></h1>
<canvas id="wave"></canvas>
<div id="time">loading…</div>
<ul id="list"></ul>
<div class="help">space play/pause · 1–9 or click to switch · click waveform to seek · drag on it to loop · esc clears loop · ← → skip 2 s</div>
<script>
const files = __FILES__;
document.getElementById('dir').textContent = __DIR__;
const ctx = new AudioContext();
let buffers = [], gains = [], sources = [], active = 0, playing = false;
let startedAt = 0, offset = 0, loop = null, drag = null;
const list = document.getElementById('list');
files.forEach((f, i) => {
  const li = document.createElement('li');
  li.innerHTML = `<kbd>${i + 1}</kbd>${f}`;
  li.onclick = () => select(i);
  list.appendChild(li);
});
const duration = () => Math.min(...buffers.map(b => b.duration));
const now = () => playing ? offset + ctx.currentTime - startedAt : offset;
function select(i) {
  if (i >= files.length) return;
  active = i;
  gains.forEach((g, j) => g.gain.setTargetAtTime(j === i ? 1 : 0, ctx.currentTime, 0.005));
  [...list.children].forEach((li, j) => li.classList.toggle('on', j === i));
  draw();
}
function stop() {
  sources.forEach(s => { s.onended = null; s.stop(); });
  sources = [];
}
function play(at) {
  stop();
  ctx.resume();
  offset = at;
  startedAt = ctx.currentTime + 0.02;
  sources = buffers.map((b, i) => {
    const s = ctx.createBufferSource();
    s.buffer = b;
    if (loop) { s.loop = true; s.loopStart = loop[0]; s.loopEnd = loop[1]; }
    s.connect(gains[i]);
    s.start(startedAt, at);
    return s;
  });
  sources[0].onended = () => { playing = false; offset = 0; };
  playing = true;
}
function seek(t) {
  t = Math.max(0, Math.min(t, duration() - 0.01));
  if (playing) play(t); else offset = t;
}
function position() {
  let t = now();
  if (loop && playing && t > loop[1]) t = loop[0] + (t - loop[0]) % (loop[1] - loop[0]);
  return t;
}
const canvas = document.getElementById('wave');
let peaks = [];
function computePeaks() {
  const w = canvas.width = canvas.clientWidth * devicePixelRatio;
  canvas.height = canvas.clientHeight * devicePixelRatio;
  peaks = buffers.map(b => {
    const d = b.getChannelData(0), step = Math.floor(d.length / w), p = [];
    for (let x = 0; x < w; x++) {
      let m = 0;
      for (let i = x * step; i < (x + 1) * step; i++) m = Math.max(m, Math.abs(d[i]));
      p.push(m);
    }
    return p;
  });
}
function draw() {
  if (!peaks.length) return;
  const g = canvas.getContext('2d'), w = canvas.width, h = canvas.height, d = duration();
  g.clearRect(0, 0, w, h);
  if (loop) { g.fillStyle = '#2f3a5c'; g.fillRect(loop[0] / d * w, 0, (loop[1] - loop[0]) / d * w, h); }
  g.fillStyle = '#7b8cde';
  peaks[active].forEach((p, x) => g.fillRect(x, h / 2 - p * h / 2, 1, Math.max(1, p * h)));
  g.fillStyle = '#fff';
  g.fillRect(position() / d * w, 0, 2, h);
  document.getElementById('time').textContent =
    `${position().toFixed(2)} s / ${d.toFixed(2)} s` + (loop ? `   loop ${loop[0].toFixed(2)}–${loop[1].toFixed(2)} s` : '');
}
const timeAt = e => (e.offsetX / canvas.clientWidth) * duration();
canvas.onmousedown = e => { drag = timeAt(e); };
canvas.onmouseup = e => {
  const t = timeAt(e);
  if (drag !== null && Math.abs(t - drag) > 0.05) {
    loop = [Math.min(t, drag), Math.max(t, drag)];
    play(loop[0]);
  } else {
    if (loop && (t < loop[0] || t > loop[1])) loop = null;
    seek(t);
  }
  drag = null;
};
addEventListener('keydown', e => {
  if (e.key === ' ') { e.preventDefault(); if (playing) { offset = position(); stop(); playing = false; } else play(position()); }
  else if (e.key >= '1' && e.key <= '9') select(+e.key - 1);
  else if (e.key === 'Escape') { loop = null; if (playing) play(position()); }
  else if (e.key === 'ArrowLeft') seek(position() - 2);
  else if (e.key === 'ArrowRight') seek(position() + 2);
});
(function tick() { draw(); requestAnimationFrame(tick); })();
Promise.all(files.map(f => fetch(encodeURIComponent(f)).then(r => r.arrayBuffer()).then(a => ctx.decodeAudioData(a))))
  .then(bs => {
    buffers = bs;
    gains = bs.map(() => { const g = ctx.createGain(); g.gain.value = 0; g.connect(ctx.destination); return g; });
    computePeaks();
    select(0);
  });
addEventListener('resize', () => { if (buffers.length) computePeaks(); });
</script></body></html>
"""


def main():
    if len(sys.argv) < 2:
        sys.exit(__doc__)
    folder = os.path.abspath(sys.argv[1])
    port = int(sys.argv[2]) if len(sys.argv) > 2 else 8765
    files = sorted(f for f in os.listdir(folder) if f.lower().endswith(".wav"))
    if not files:
        sys.exit(f"no .wav files in {folder}")
    page = PAGE.replace("__FILES__", json.dumps(files)).replace("__DIR__", json.dumps(os.path.basename(folder)))

    class Handler(http.server.SimpleHTTPRequestHandler):
        def __init__(self, *a, **k):
            super().__init__(*a, directory=folder, **k)

        def do_GET(self):
            if self.path in ("/", "/index.html"):
                body = page.encode()
                self.send_response(200)
                self.send_header("Content-Type", "text/html; charset=utf-8")
                self.send_header("Content-Length", str(len(body)))
                self.end_headers()
                self.wfile.write(body)
            else:
                super().do_GET()

        def log_message(self, *a):
            pass

    server = http.server.ThreadingHTTPServer(("127.0.0.1", port), Handler)
    url = f"http://127.0.0.1:{port}/"
    print(f"A/B page for {len(files)} files at {url}  (ctrl-c to stop)")
    subprocess.run(["open", "-a", "Brave Browser", url], check=False)
    server.serve_forever()


if __name__ == "__main__":
    main()
