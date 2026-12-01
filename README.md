# Figaro

Figaro is a VST3 and CLAP plugin for macOS, Windows and Linux that
corrects the pitch of a vocal. It finds the note being sung, picks the
nearest note in the chosen scale, and shifts the voice onto it. At its
default settings the correction is instant and covers 90 % of the
distance to the note, which gives the hard, robotic tuned-vocal sound; the
Tuning controls make it slower and lighter for a more natural result.

<p align="center">
  <img src="docs/figaro.png" alt="Figaro's window: a preset bar, the scale on a keyboard, and the Tuning, Tone, Dynamics, Output and Limiter controls" width="685">
</p>

## How it works

**Pitch detection.** The pitch is measured continuously with the YIN
method. Each measurement is matched to a note of the scale.

**Shifting the voice.** There are two modes:

- *Grain* cuts the voice into short pieces, one per vocal cycle, and
  overlaps them closer together or further apart to raise or lower the
  pitch. The voice keeps its own texture and breath.
- *Vocoder* analyses the voice and rebuilds everything below 4 kHz from
  pure harmonics at the target pitch, then adds the original sound above
  4 kHz back on top. The result is smoother and sounds more synthetic.

**After the tuning**, the signal passes through a gate, a high shelf that
softens consonants and breaths, a level control for consonants, a
compressor, an output gain and a limiter, in that order.

**Presets.** A preset stores groups of settings (Key, Tuning, Tone,
Dynamics, Output), and you choose which groups when saving. A preset saved
without the Key group leaves the key and scale alone when it is loaded.
Presets are files on disk, so every DAW on the computer sees the same ones.

**Processor use.** When the track is silent, Figaro stops processing until
sound returns. In Vocoder mode, the *Vocoder Detail* setting lowers the
analysis rate to use less processor time, at a small cost in detail.

## Install

Download the zip for your system from the
[latest release](https://github.com/bigmistqke/figaro/releases/latest) and
copy what's inside to your plugin folders:

| System | VST3 | CLAP |
|---|---|---|
| macOS | `~/Library/Audio/Plug-Ins/VST3/` | `~/Library/Audio/Plug-Ins/CLAP/` |
| Windows | `C:\Program Files\Common Files\VST3\` | `C:\Program Files\Common Files\CLAP\` |
| Linux | `~/.vst3/` | `~/.clap/` |

Then rescan plugins in your DAW. Ableton Live uses the VST3; Bitwig and
Reaper can use either.

**macOS:** the plugins are not notarized by Apple, so macOS may refuse to
load them after downloading. Remove the download quarantine once:

```sh
xattr -dr com.apple.quarantine ~/Library/Audio/Plug-Ins/VST3/Figaro.vst3 ~/Library/Audio/Plug-Ins/CLAP/Figaro.clap
```

**Upgrading:** some DAWs (Ableton Live among them) keep a loaded plugin in
memory, so restart the DAW to hear a new version.

## Using it

- **Scale.** Choose a key and a scale, or click keys on the keyboard to
  add or remove notes (the scale becomes *Custom*); shift-click a key to
  make it the root. The note your voice is being tuned to lights up.
- **Tuning.** *Amount* is how much of the pitch error is corrected (100 %
  is a hard snap); *Retune* how fast; *Natural*, *Humanize*, *Flex* and
  *Vibrato* let more of the singer's own movement through.
- **Tone, Dynamics, Output, Limiter** shape the sound after the tuning.
- Knobs are dragged up and down; shift-drag for fine steps, double-click
  for the default.
- The **···** menu holds settings per track that no preset changes:
  *Vocoder Detail* and *Lookahead* (which sets the plugin's latency).

## Build from source

You need [Rust](https://rustup.rs). Then:

```sh
cargo xtask bundle figaro --release            # this machine's architecture
cargo xtask bundle-universal figaro --release  # macOS: Apple Silicon and Intel in one
```

The plugins land in `target/bundled/`. `cargo test --release` runs the
tests; `crates/cli` has a command-line renderer (`figaro in.wav out.wav`,
`--help` for its options) and, in its `examples/`, the analysis tools used
to tune the sound.

## Licence

Figaro is free software under the [GNU General Public License, version 3 or
later](LICENSE). It is built with [nih-plug](https://github.com/robbert-vdh/nih-plug)
and [egui](https://github.com/emilk/egui).

The window's typeface is [Sono](https://github.com/sursly/sono), included
under the [SIL Open Font License](crates/plugin/assets/fonts/Sono-OFL.txt).
