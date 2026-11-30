// The browser part of :::wave: all tracks play in sync through one gain each, and switching only
// moves which gain is open, so the position never jumps. Notes are events on the page.

const fmt = t => t.toFixed(2)
const el = (tag, props = {}, ...children) => {
  const e = Object.assign(document.createElement(tag), props)
  e.append(...children.filter(c => c != null))
  return e
}

let shared // one AudioContext per page
const audio = () => (shared ??= new AudioContext())

export default function mount(root, { name, tracks, view: initialView }, api) {
  const ctx = audio()
  let buffers = [], gains = [], sources = []
  let active = 0, playing = false, startedAt = 0, offset = 0
  let selection = null // [start, end] in seconds
  let view = null // [start, end] shown
  let drag = null
  let cache = null // { key, image } of the drawn waveform
  let alive = true

  const canvas = el('canvas', { className: 'wave-canvas' })
  const time = el('span', { className: 'wave-time' }, 'loading…')
  const playButton = el('button', { type: 'button', className: 'wave-play' }, '▶ Play')
  const list = el('div', { className: 'wave-tracks' })
  const noteText = el('textarea', { className: 'wave-note-text', rows: 2, placeholder: 'What do you hear here?' })
  const noteButton = el('button', { type: 'button' }, 'Add note')
  const noteBar = el('div', { className: 'wave-notebar', hidden: true },
    el('div', { className: 'wave-notebar-head' }), noteText, noteButton)
  const notesEl = el('div', { className: 'wave-notes' })
  const help = el('div', { className: 'wave-help' },
    'space play/pause · 1–9 switch · drag to select (plays in a loop) · z zoom to selection, x zoom out · ⌘/ctrl+scroll zoom · esc clear')
  const block = el('div', { className: 'wave-block', tabIndex: 0 },
    list, canvas, el('div', { className: 'wave-bar' }, playButton, time), noteBar, notesEl, help)
  root.replaceChildren(block)

  tracks.forEach((t, i) => {
    const b = el('button', { type: 'button', className: 'wave-track' }, el('kbd', {}, String(i + 1)), t.label)
    b.addEventListener('click', () => select(i))
    list.append(b)
  })

  const duration = () => (buffers.length ? Math.min(...buffers.map(b => b.duration)) : 0)
  const loopOf = () => (selection && selection[1] - selection[0] > 0.01 ? selection : null)

  function position() {
    if (!playing) return offset
    let t = offset + ctx.currentTime - startedAt
    const loop = loopOf()
    if (loop && t > loop[1]) t = loop[0] + ((t - loop[0]) % (loop[1] - loop[0]))
    return Math.max(0, t)
  }
  function select(i) {
    if (i >= tracks.length || !gains.length) return
    active = i
    gains.forEach((g, j) => g.gain.setTargetAtTime(j === i ? 1 : 0, ctx.currentTime, 0.004))
    ;[...list.children].forEach((b, j) => b.classList.toggle('on', j === i))
    cache = null
  }
  function stop() {
    for (const s of sources) {
      s.onended = null
      try { s.stop() } catch {}
    }
    sources = []
  }
  function play(at) {
    stop()
    ctx.resume()
    const loop = loopOf()
    if (loop && (at < loop[0] || at >= loop[1])) at = loop[0]
    offset = at
    startedAt = ctx.currentTime + 0.02
    sources = buffers.map((b, i) => {
      const s = ctx.createBufferSource()
      s.buffer = b
      if (loop) Object.assign(s, { loop: true, loopStart: loop[0], loopEnd: loop[1] })
      s.connect(gains[i])
      s.start(startedAt, at)
      return s
    })
    sources[0].onended = () => { playing = false; offset = 0; playButton.textContent = '▶ Play' }
    playing = true
    playButton.textContent = '❚❚ Pause'
  }
  function pause() {
    offset = position()
    stop()
    playing = false
    playButton.textContent = '▶ Play'
  }
  function seek(t) {
    t = Math.max(0, Math.min(t, duration() - 0.01))
    if (playing) play(t)
    else offset = t
  }
  function setSelection(s) {
    selection = s
    noteBar.hidden = !s
    if (s) noteBar.firstChild.textContent = `Note on ${fmt(s[0])}–${fmt(s[1])} s, while listening to ${tracks[active].label}`
    if (playing) play(s ? s[0] : position())
    else if (s) offset = s[0]
  }
  function zoom(a, b) {
    const d = duration()
    const w = Math.max(0.02, b - a)
    a = Math.max(0, Math.min(a, d - w))
    view = [a, Math.min(d, a + w)]
    cache = null
  }

  playButton.addEventListener('click', () => {
    block.focus()
    playing ? pause() : play(position())
  })

  // ---- notes ------------------------------------------------------------------------------------
  const notes = () =>
    api.events()
      .filter(e => e.type === 'wave:note' && e.data.wave === name)
      .map((e, i) => ({ e, n: i + 1 }))
  const who = e => (e.from === 'cli' ? 'agent' : 'you')
  // each note's thread is a whiteboard chat of its own, named after the note
  const chatOf = e => `note-${e.id}`
  let shownIds = null
  const threads = new Map() // note id → its element, kept across redraws so the chat stays mounted

  function drawNotes() {
    const all = notes()
    const ids = all.map(({ e }) => e.id).join()
    if (ids === shownIds) return
    shownIds = ids
    for (const id of threads.keys()) if (!all.some(({ e }) => e.id === id)) threads.delete(id)
    notesEl.replaceChildren(...all.map(({ e, n }) => {
      let thread = threads.get(e.id)
      if (!thread) {
        const { start, end, file } = e.data
        const head = el('button', { type: 'button', className: 'wave-note-head' },
          el('span', { className: `wave-num ${who(e)}` }, String(n)),
          `${fmt(+start)}–${fmt(+end)} s`, file ? el('span', { className: 'wave-file' }, ` · ${file}`) : null,
          el('span', { className: 'wave-who' }, ` · ${who(e)}`))
        head.addEventListener('click', () => {
          const i = tracks.findIndex(t => t.label === file)
          if (i >= 0) select(i)
          const pad = Math.max(0.15, (end - start) * 0.5)
          zoom(start - pad, +end + pad)
          setSelection([+start, +end])
          play(+start)
          block.focus()
        })
        const text = el('div', { className: 'wave-msg-text' }, String(e.data.text ?? ''))
        api.markdown(String(e.data.text ?? '')).then(h => { text.innerHTML = h })
        if (e.from === 'cli') text.dataset.wbMessage = e.id
        const chat = el('div', { className: 'wave-chat' })
        api.blocks(`::chat{name="${chatOf(e)}"}`).then(h => { chat.innerHTML = h })
        thread = el('div', { className: 'wave-note' }, head, text, chat)
        threads.set(e.id, thread)
      }
      return thread
    }))
  }

  noteButton.addEventListener('click', () => {
    const text = noteText.value.trim()
    if (!text || !selection) return
    api.append('wave:note', { wave: name, start: +fmt(selection[0]), end: +fmt(selection[1]), file: tracks[active].label, text })
    noteText.value = ''
  })

  // ---- drawing ----------------------------------------------------------------------------------
  // a colour variable as the canvas can use it: the page's colours are light-dark(), which only
  // a CSS property resolves, so one is resolved through a probe's `color`
  const probe = el('span', { hidden: true })
  block.append(probe)
  const css = v => {
    probe.style.color = `var(${v})`
    return getComputedStyle(probe).color
  }
  const xOf = t => ((t - view[0]) / (view[1] - view[0])) * canvas.width
  const tOf = px => view[0] + (px / canvas.clientWidth) * (view[1] - view[0])

  function waveform() {
    const w = (canvas.width = Math.round(canvas.clientWidth * devicePixelRatio))
    const h = (canvas.height = Math.round(canvas.clientHeight * devicePixelRatio))
    const key = `${active} ${view} ${w} ${h} ${css('--wave-fg')}`
    if (cache?.key === key) return cache.image
    const g = canvas.getContext('2d')
    g.clearRect(0, 0, w, h)
    const b = buffers[active]
    const data = b.getChannelData(0)
    const sr = b.sampleRate
    const a = view[0] * sr, perPx = ((view[1] - view[0]) * sr) / w
    g.fillStyle = css('--wave-fg')
    for (let x = 0; x < w; x++) {
      let lo = 1, hi = -1
      const i0 = Math.floor(a + x * perPx), i1 = Math.max(i0 + 1, Math.floor(a + (x + 1) * perPx))
      for (let i = i0; i < i1 && i < data.length; i++) {
        const v = data[i]
        if (v < lo) lo = v
        if (v > hi) hi = v
      }
      if (hi < lo) continue
      g.fillRect(x, (0.5 - hi * 0.48) * h, 1, Math.max(1, (hi - lo) * 0.48 * h))
    }
    cache = { key, image: g.getImageData(0, 0, w, h) }
    return cache.image
  }

  function draw() {
    if (!alive) return
    requestAnimationFrame(draw)
    if (!buffers.length || !canvas.clientWidth) return
    const image = waveform()
    const g = canvas.getContext('2d')
    const { width: w, height: h } = canvas
    g.putImageData(image, 0, 0)
    // time ticks
    const span = view[1] - view[0]
    const step = [0.01, 0.02, 0.05, 0.1, 0.2, 0.5, 1, 2, 5, 10, 30].find(s => span / s <= 12) ?? 60
    g.fillStyle = css('--wave-muted')
    g.font = `${11 * devicePixelRatio}px system-ui`
    for (let t = Math.ceil(view[0] / step) * step; t < view[1]; t += step) {
      const x = xOf(t)
      g.fillRect(x, h - 6 * devicePixelRatio, 1, 6 * devicePixelRatio)
      g.fillText(step < 0.1 ? t.toFixed(2) : step < 1 ? t.toFixed(1) : t.toFixed(0), x + 3, h - 3)
    }
    // notes
    g.font = `bold ${11 * devicePixelRatio}px system-ui`
    for (const { e, n } of notes()) {
      const x0 = xOf(+e.data.start), x1 = xOf(+e.data.end)
      if (x1 < 0 || x0 > w) continue
      const color = e.from === 'cli' ? css('--wave-agent') : css('--wave-reader')
      g.globalAlpha = 0.18
      g.fillStyle = color
      g.fillRect(x0, 0, Math.max(2, x1 - x0), h)
      g.globalAlpha = 1
      g.fillRect(x0, 0, Math.max(2, x1 - x0), 3 * devicePixelRatio)
      g.fillText(String(n), x0 + 3, 15 * devicePixelRatio)
    }
    // selection
    if (selection) {
      g.globalAlpha = 0.25
      g.fillStyle = css('--wave-sel')
      g.fillRect(xOf(selection[0]), 0, xOf(selection[1]) - xOf(selection[0]), h)
      g.globalAlpha = 1
    }
    // playhead
    g.fillStyle = css('--wave-head')
    g.fillRect(xOf(position()), 0, 2 * devicePixelRatio, h)
    time.textContent = `${fmt(position())} s / ${fmt(duration())} s` +
      (view[0] > 0 || view[1] < duration() ? `   view ${fmt(view[0])}–${fmt(view[1])} s` : '') +
      (selection ? `   selected ${fmt(selection[0])}–${fmt(selection[1])} s` : '')
  }

  // ---- input ------------------------------------------------------------------------------------
  canvas.addEventListener('pointerdown', e => {
    block.focus()
    canvas.setPointerCapture(e.pointerId)
    drag = { t: tOf(e.offsetX), moved: false }
  })
  canvas.addEventListener('pointermove', e => {
    if (!drag) return
    const t = tOf(e.offsetX)
    if (Math.abs(e.offsetX - (drag.x ??= e.offsetX)) > 3) drag.moved = true
    if (drag.moved) {
      selection = [Math.min(t, drag.t), Math.max(t, drag.t)]
      noteBar.hidden = true
    }
  })
  canvas.addEventListener('pointerup', e => {
    if (!drag) return
    const t = tOf(e.offsetX)
    if (drag.moved) setSelection([Math.max(0, Math.min(t, drag.t)), Math.min(duration(), Math.max(t, drag.t))])
    else {
      if (selection && (t < selection[0] || t > selection[1])) setSelection(null)
      seek(t)
    }
    drag = null
  })
  canvas.addEventListener('wheel', e => {
    if (!buffers.length) return
    if (e.ctrlKey || e.metaKey) {
      e.preventDefault()
      const t = tOf(e.offsetX), k = Math.exp(e.deltaY * 0.01)
      zoom(t - (t - view[0]) * k, t + (view[1] - t) * k)
    } else if (Math.abs(e.deltaX) > Math.abs(e.deltaY)) {
      e.preventDefault()
      const dt = (e.deltaX / canvas.clientWidth) * (view[1] - view[0])
      zoom(view[0] + dt, view[1] + dt)
    }
  }, { passive: false })
  block.addEventListener('keydown', e => {
    if (e.target instanceof HTMLTextAreaElement || e.target instanceof HTMLInputElement) {
      if (e.key === 'Enter' && (e.metaKey || e.ctrlKey) && e.target === noteText) noteButton.click()
      return
    }
    if (e.key === ' ') {
      e.preventDefault()
      playing ? pause() : play(position())
    } else if (e.key >= '1' && e.key <= '9') select(+e.key - 1)
    else if (e.key === 'Escape') setSelection(null)
    else if (e.key === 'z' && selection) {
      const pad = (selection[1] - selection[0]) * 0.25
      zoom(selection[0] - pad, selection[1] + pad)
    } else if (e.key === 'x') zoom(0, duration())
    else if (e.key === 'ArrowLeft') seek(position() - 1)
    else if (e.key === 'ArrowRight') seek(position() + 1)
    else return
    e.preventDefault()
  })

  // ---- load -------------------------------------------------------------------------------------
  Promise.all(tracks.map(t => fetch(t.url).then(r => {
    if (!r.ok) throw new Error(`${t.label}: ${r.status} ${r.statusText} (${t.url})`)
    return r.arrayBuffer()
  }).then(a => ctx.decodeAudioData(a))))
    .then(bs => {
      if (!alive) return
      buffers = bs
      gains = bs.map(() => {
        const g = ctx.createGain()
        g.gain.value = 0
        g.connect(ctx.destination)
        return g
      })
      if (initialView) zoom(initialView[0], initialView[1])
      else view = [0, duration()]
      select(0)
      drawNotes()
      draw()
    })
    .catch(err => { time.textContent = String(err.message ?? err) })

  const off = api.events.on(drawNotes)
  return () => {
    alive = false
    off()
    stop()
    gains.forEach(g => g.disconnect())
  }
}
