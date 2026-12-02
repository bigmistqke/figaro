# Figaro

An autotune plugin (VST3 + CLAP, nih-plug, with an egui window: a preset
bar and every control) made to sound like a reference plugin the user can no
longer use. They use Ableton, also Bitwig and Reaper. "Like the reference"
is the bar for every sound decision, and is checked by measuring renders
against the reference's, then by ear.

The reference's name stays out of everything tracked (code, comments, this
file, commit messages, preset names): say "the reference". Its name, where
its files are and how to render through it are in `CLAUDE.local.md`,
which is not in git.

## Layout

- `crates/dsp`: all signal processing, no plugin code. `lib.rs` has
  `Engine`, `Settings` (and its defaults) and `Mode` (`Grain`, PSOLA in
  `shifter.rs`; `Vocoder`, harmonic resynthesis in `resynth.rs`).
  `pitch.rs` is the YIN detector, `scale.rs` the note tracker,
  `dynamics.rs`/`tone.rs` the chain after it. Tests: `crates/dsp/tests/engine.rs`.
- `crates/plugin`: the nih-plug wrapper (parameters → `Settings`);
  `editor.rs` lays out the window and draws what is Figaro's own (the
  keyboard, the interval bar).
- `crates/ui` (`plugin-ui`): the window's widgets, meant for other
  plugins too: `Theme`, `Knob`, `Select`, `Stepper`, `value_field`,
  buttons and switches, each with its own keys, and Tab's focus.
- `crates/cli`: `figaro in.wav out.wav [--mode … --key … …]`, which renders
  a file through the engine; `--help` lists the flags. Its `examples/` are
  the analysis tools (below).
- `tools/auhost`: a small AU host that renders files through an Audio Unit
  (the reference, see `CLAUDE.local.md`).
- `tools/listen.py`: a plain A/B page for a folder of WAVs.
- `.workpad/`: pages for talking with the user about sound (below).

## Build, test, install

```sh
cargo test --release -p figaro-dsp       # write the output to a file; never filter it
cargo xtask bundle-universal figaro --release
cp -R target/bundled/Figaro.vst3 ~/Library/Audio/Plug-Ins/VST3/
cp -R target/bundled/Figaro.clap ~/Library/Audio/Plug-Ins/CLAP/
```

To see the window (or hear the plugin on the mic) without a DAW, run the
standalone: `cargo run --release -p figaro --features standalone --
--backend dummy` (drop `--backend dummy` for audio). Capture its window
with `screencapture -x -o -l <window id>` (the id from
`CGWindowListCopyWindowInfo`, owner `figaro-standalone`) and look at it
before handing a layout change to the user.

The plugin was first called Snaptune. Its CLAP and VST3 IDs still say so
(hosts find a plugin in a saved set by its ID); never change them. An
installed `Snaptune.vst3`/`.clap` has the same IDs as `Figaro.*`: remove
the old bundles when installing the new ones.

The universal bundle needs `lipo`, which the sandbox lacks: build it in a
session started outside the sandbox, or give the user the command. Ableton
keeps a loaded plugin in memory: after installing, the user must restart
Ableton to hear the new build (a rescan is not enough).

## Samples and the reference

`/vendor` (the reference's plugin files), the reference's renders and
`samples/{dry,figaro,real}` are not in git: real vocals are the user's,
and the reference is not ours to publish.

- `samples/dry`: synthetic sung phrases, from `cargo run -p figaro-cli
  --example gen_samples`. Those rendered by the reference, and its saved
  state: see `CLAUDE.local.md`.
- `samples/real/dry/take*.wav`: takes from the user's Ableton set
  (`sources.txt` maps them to the original `.aif`), with renders beside
  them. `samples/real/diag/`: one clip the user reported artifacts on, with
  `listen/` holding numbered renders for A/B.
- Rendering through the reference: `tools/auhost/auhost render <component>
  in.wav out.wav state=<plist>` (the component's path is in
  `CLAUDE.local.md`). It is an Intel-only AU, so `auhost` is built for
  x86_64 (the command is in `auhost.c`) and runs under Rosetta. Loading an
  AU fails inside the sandbox (error -3000): the user runs it outside, or
  the session is started outside.

## Analysis tools

All take time-aligned WAVs (`cargo run --release -p figaro-cli --example <name> -- …`):

| example | answers |
| --- | --- |
| `analyze` | levels, how snapped the pitch is, pitch classes, band balance; `--csv DIR` writes pitch tracks |
| `timbre` | spectral envelope, harmonic profile, HNR per band, voiced vs unvoiced colour (JSON) |
| `consonants` | whether consonants stay noise-like or turn tonal (flatness, peakiness 1–4 kHz) |
| `dynamics` | the compression curve (output level per input level), its slope over the loud part, crest factor and peaks: how dense the waveform is; `--band LO-HI` measures one band |
| `moments` | per 10 ms, a band's level vs the dry take: finds short local artifacts that averages hide; `--band LO-HI`, `--from/--to` |

Averages agreeing with the reference has more than once hidden an artifact the user
heard at once: when they report one, find its moment (`moments`) before
changing anything.

## Talking about sound with the user

The user listens; numbers don't settle what something sounds like. Put
renders on a workpad page (`workpad new`, then a `:::wave` block with
the WAVs, see `workpad docs wave`): the user plays them in sync,
switches between them, and puts notes on stretches of time, which arrive
through the Claude channel. Reply in the chat under each note. If notes
don't arrive, `workpad status` shows what wasn't received.

## Working agreements

- Commit atomically: one commit per change, right after it is done and
  tested. No attribution trailers.
- `CHANGELOG.md` is what users read on each GitHub release: the release
  workflow copies the version's section into it, and fails without one.
  A change a user would notice gets a line under "Unreleased", in the
  same commit, in plain words for someone who doesn't read code (what
  they see or hear, not how it's built). The release also shows
  `docs/figaro.png` as it is at the tag. To release: if the window
  changed, take a new README screenshot (standalone, default settings);
  rename "Unreleased" to the version, add a new empty "Unreleased"
  above it, bump the version, tag.
- The user's defaults: C major; settings they use live are in their
  screenshots/state (D major, Amount 90 %, Consonants −0.5 dB, Output −0.3 dB).
