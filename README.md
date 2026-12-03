# Figaro

Figaro is a vocal pitch corrector for macOS, Windows and Linux (VST3 and
CLAP). By default it snaps every note hard onto the scale, for the robotic
tuned sound; the Tuning controls loosen it up.

<p align="center">
  <img src="docs/figaro.png" alt="Figaro's window: a preset bar, the scale and mode menus, the keyboard, and the Tuning, Vibrato, Tone, Dynamics, Output and Limit controls, and the Harmony bar" width="667">
</p>

## How it works

- **Two modes.** *Grain* shifts the real voice and keeps its breath and
  texture. *Vocoder* rebuilds it from pure harmonics: smoother, more
  synthetic.
- **Harmony.** Extra voices that sing along on other notes: steps of the
  scale around the sung note, or the notes held on a MIDI keyboard.
- **After the tuning:** gate, consonant softener, compressor, output gain
  and limiter.
- **Presets** save only the groups you pick, so one without Key leaves
  your key and scale alone. They're files, shared by every DAW.
- **Light on CPU.** A silent track costs next to nothing; in Vocoder
  mode, a lower *Quality* trades a little detail for less.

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
- **MIDI.** Play notes into Figaro and the voice tunes to the notes held
  instead of the scale, at exactly the pitch played (octave included); the
  keyboard shows them. Let go and it goes back to the scale. In Ableton
  Live, set a MIDI track's *MIDI To* to the vocal track and choose Figaro.
- **Harmony** (the bar along the bottom, switched by its title). With
  *Scale*, click the steps that get a voice: a 2nd up to an octave, below
  or above the sung note, following the scale. With *MIDI*, the notes
  held sing (routed as for MIDI above), and the lead keeps to the scale;
  the voices stop when you let go, unless *Latch* is on, which keeps the
  last chord until the next. The box beside the steps sets how many
  voices sing at once (1 to 8, 4 to start): light more steps, or hold
  more notes, and the ones taken up longest ago go quiet, their steps lit
  dimmer. *Blend* sets the lead against the voices, *Width* spreads them
  left and right, *Human* makes them sound like several singers.
- **Tuning.** *Amount* is how much of the pitch error is corrected (100 %
  is a hard snap); *Retune* how fast; *Natural*, *Humanize* and *Flex* let
  more of the singer's own movement through.
- **Vibrato.** Its dot adds a vibrato of Figaro's own: *Rate* (how fast),
  *Depth* (how wide) and *Onset* (how long a note is held before it
  starts). *Keep* is how much of the singer's own vibrato survives.
- **Tone, Dynamics, Output, Limit** shape the sound after the tuning
  (*Diction* is the level of consonants and breaths). Vibrato, Tone,
  Dynamics and Limit each have a dot before their title: click
  either to switch the module on or off.
- Knobs are dragged up and down; shift-drag for fine steps, double-click
  for the default. Click a knob's value to type one, and Enter to set it.
- **The keyboard.** In an open menu, type to find an entry (the letters
  in order: `hrd` finds Hard tune; `fs` finds F#), ↑ ↓ to move, Enter to
  pick, Esc to close. Tab and Shift-Tab reach every control: the top of
  the window, then one module at a time, then the Harmony bar. On a menu,
  type to search it or Enter to open it; on a button, switch, key or
  step, Enter or Space presses it; on a knob, type a number or Enter to
  type its value. Esc closes the ··· menu or the Save dialog and returns
  you to its button. The arrow keys
  step the menu or turn the knob that Tab is on or the pointer is over
  (Shift for fine steps on a knob).
- The **···** menu holds *Lookahead*, which sets the plugin's latency;
  like *Quality* (next to Mode in Vocoder mode), no preset changes it.

## Build from source

You need [Rust](https://rustup.rs). Then:

```sh
cargo xtask bundle figaro --release            # this machine's architecture
cargo xtask bundle-universal figaro --release  # macOS: Apple Silicon and Intel in one
```

The plugins land in `target/bundled/`. To try a change without a DAW,
`cargo run --release -p figaro --features standalone` opens Figaro as a
program of its own, on your default audio input and output. `cargo test --release` runs the
tests; `crates/cli` has a command-line renderer (`figaro in.wav out.wav`,
`--help` for its options) and, in its `examples/`, the analysis tools used
to tune the sound.

## Licence

Figaro is free software under the [GNU General Public License, version 3 or
later](LICENSE). It is built with [nih-plug](https://github.com/robbert-vdh/nih-plug)
and [egui](https://github.com/emilk/egui).

The window's typeface is [Sono](https://github.com/sursly/sono), included
under the [SIL Open Font License](crates/plugin/assets/fonts/Sono-OFL.txt).
