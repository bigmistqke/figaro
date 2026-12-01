# Figaro

A hard-snap vocal pitch corrector, as a VST3 and CLAP plugin for macOS,
Windows and Linux. Built for the robotic, glassy, in-your-face tuned vocal:
every note snapped onto the scale, with the controls to loosen it up when
you want it more human.

<p align="center">
  <img src="docs/figaro.png" alt="Figaro's window: a preset bar, the scale on a keyboard, and the Tuning, Tone, Dynamics, Output and Limiter controls" width="685">
</p>

- **Two ways to move the voice.** *Grain* shifts the real voice in
  pitch-synchronous grains and keeps its breath and texture. *Vocoder*
  rebuilds the voice from steady harmonics below 4 kHz, with the original
  top end on top: cleaner, more synthetic.
- **A keyboard that is the scale.** Pick a key and scale, or click notes on
  and off to make your own.
- **Presets** that hold only the parts you choose: save one without the
  Key group and loading it never touches your key or scale. Presets are
  files shared by every DAW on the machine.
- **A tone and dynamics chain** after the tuning: gate, a shelf that softens
  consonants and breaths, consonant level, compressor, output gain and a
  limiter.
- **Light on the processor.** A silent track costs next to nothing, and
  *Vocoder Detail* trades a little detail for less processor time.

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
