// :::wave — time-aligned audio files on a page: play them in sync, switch between them at the same
// position, and put notes on stretches of time, which the agent reads and answers.
//
//   :::wave{name=consonants}
//   - [dry](../../samples/real/diag/listen/1_dry.wav)
//   - [vocoder](../../samples/real/diag/listen/3_vocoder_after.wav)
//   :::
//
// A note is a `wave:note` event `{ wave, start, end, file, text }` (seconds; `file` is the label of
// the file that was playing), from the reader or from the agent (to point the reader at a moment).
// Each note has a whiteboard chat under it, named `note-<the note's event id>`.
import { definePlugin, html, type DirectiveContext } from '@bigmistqke/whiteboard'

interface Track {
  label: string
  url: string
}

const textOf = (node: any): string => node.value ?? (node.children ?? []).map(textOf).join('')

function tracks(ctx: DirectiveContext): Track[] {
  const out: Track[] = []
  const walk = (node: any) => {
    if (node.type === 'listItem') {
      let link: any = null
      const find = (n: any) => {
        if (link) return
        if (n.type === 'link') link = n
        else n.children?.forEach(find)
      }
      find(node)
      if (link) out.push({ label: textOf(link).trim() || link.url, url: link.url })
      else {
        const path = textOf(node).trim()
        if (path) out.push({ label: path.split('/').pop()!.replace(/\.wav$/i, ''), url: ctx.fileUrl(path) })
      }
      return
    }
    node.children?.forEach(walk)
  }
  ctx.children.forEach(walk)
  return out
}

const DOCS = `Time-aligned audio files (renders of one take) in one player: they play in sync, and the
reader switches between them at the same position (keys 1-9) to hear what differs. The reader
drags across the waveform to select a stretch, and puts a note on it.

    :::wave{name=consonants}
    - [dry](../../samples/real/diag/listen/1_dry.wav)
    - [after](../../samples/real/diag/listen/3_vocoder_after.wav)
    :::

Each list item is a file, relative to the page: a link (its text is the label) or a bare path
(its file name is the label). \`name\` tells the waves on a page apart (default \`wave\`).
\`view=0.4-1.2\` opens zoomed in on that stretch (seconds).

## Events

- \`wave:note\` \`{ wave, start, end, file, text }\`: a note on the stretch \`start\`-\`end\`
  (seconds), made while \`file\` (a label) was playing. Handed out to a \`listen\` on the page.
  The agent can make one too, to point the reader at a moment:
  \`whiteboard append --page <p> --type wave:note --data '{"wave":"consonants","start":0.57,"end":0.68,"text":"listen here"}'\`
- Under each note is a chat named \`note-<the note's event id>\`: the talk about that moment.
  Answer a reader's note there: \`whiteboard append --page <p> --type chat:message --data '{"chat":"note-<id>","text":"…"}'\`
`

export default function wave() {
  return definePlugin({
    name: 'wave',
    blocks: {
      wave: {
        menu: { group: 'show', summary: 'audio files in sync, switch between them, notes on stretches of time' },
        attrs: ['name', 'view'],
        props: ctx => {
          const c = ctx as DirectiveContext
          const view = /^([\d.]+)\s*-\s*([\d.]+)$/.exec(c.attrs.view ?? '')
          return {
            name: c.attrs.name || 'wave',
            tracks: tracks(c),
            view: view ? [Number(view[1]), Number(view[2])] : null,
          }
        },
        html: () => html`<div class="wave-block">loading audio…</div>`,
        client: 'client.js',
        style: 'style.css',
      },
    },
    events: {
      'wave:note': {
        handOut: true,
        forReader: true,
        description: 'a note on a stretch of time: `{ wave, start, end, file, text }`; its id is the thread\'s',
      },
    },
    docs: () => DOCS,
  })
}
