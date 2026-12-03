# Changes

What changed in each version, in plain words. The newest is on top.

## Unreleased

## 0.4.0

### New

- **Choose how many harmony voices sing**, from 1 to 8, in the box next
  to the steps (it was always up to four). It works for Scale and MIDI.
  Light more steps, or hold more notes, than it allows, and the ones you
  took up longest ago go quiet. Their steps stay lit, in a dimmer blue,
  so you can see they're chosen but muted. Click the number to pick from
  a list, or, with the pointer on the box, press a key from 1 to 8 (the
  arrow keys step it up and down).
- **Use the menus from the keyboard.** In an open menu (Preset, Key,
  Scale, Quality, Mode, or Scale/MIDI next to Harmony), type to find an
  entry: what you type shows in the menu's box, and the letters only need
  to come in order, so `hrd` finds Hard tune. In Key, `fs` and `gb` both
  find F#. The up and down arrows move, Enter picks, Esc closes. With the
  pointer on a closed menu, the arrow keys step it to the next entry.
  In the ··· menu, type a Lookahead in ms on its box and press Enter.
- **Move through the window with Tab.** Tab and Shift-Tab reach every
  control, outlined as you reach them: the header's buttons, the menus,
  the keys of the keyboard, each module's on/off switch and knobs, and
  the Harmony bar's steps, Latch and Voices. They go through the top of
  the window first, then one module at a time (Tuning, Vibrato, Tone,
  Dynamics, Output, Limit), then the Harmony bar. On a menu, start typing
  to search it, or press Enter to open it. On a button, a switch, a key
  or a step, Enter or Space presses it. On a knob, the arrow keys turn it
  (hold Shift for fine steps), and typing a number or pressing Enter lets
  you type its value, with its unit shown beside it. A value you type is
  kept when you press Enter or Tab or click elsewhere; Esc cancels it.
  In the ··· menu and the Save dialog, Tab goes through what's in them,
  and Esc closes them and puts you back on the button that opened them.
  Esc or a click elsewhere lets go; the next Tab picks up where you
  were, or after what you clicked. The arrow keys also turn a knob under
  the pointer.

### Changed

- The interval bar is a little narrower, to make room for the Voices
  box.
- The line marking your sung note on the interval bar stays visible when
  the steps on both sides of it are lit.
- The Save dialog is tidier: its text is the size of the rest of the
  window, and the six groups sit in two rows of three. Tab goes round
  its fields without leaving it.
- The titles without an on/off dot (Figaro, Scale, Tuning, Output) sit a
  little further from the window's edge.
- The outline around what's under the pointer, or what Tab is on, is
  thinner and a softer blue.
- The Scale menu is wide enough for Major and Minor Pentatonic, whose
  names ran into its arrow, and the Key menu for a sharp key like F#.

## 0.3.0

### New

- **Harmony.** Up to four extra voices sing along with your tuned voice.
  Choose which notes they sing on the bar at the bottom of the window: a
  2nd up to an octave, above or below the note you sing, always in the
  scale. Or choose MIDI in the menu next to Harmony, and the voices sing
  the notes you hold on a MIDI keyboard. Turn on Latch to keep the last
  chord after you let go.
  - **Blend** sets how loud the voices are against your own voice: at
    50 % both are at full level, at 100 % you hear only the voices.
  - **Width** spreads the voices from left to right.
  - **Human** makes them slightly out of time and tune with each other,
    like real singers.
  - On the keyboard, the voices' notes are striped, and they fade as
    Blend turns them down. The note you sing fades the same way.
- **Vibrato.** Figaro can add a vibrato of its own, on top of the tuned
  note: switch on Vibrato and set its Rate, Depth, and Onset (how long
  a note is held before the vibrato starts).
- **Epic preset.** A wide choir of four voices around your own: an
  octave below, a 3rd and a 5th above, and an octave above.
- **Switch modules off.** Tone and Dynamics can now be switched off, like
  Vibrato, Limit and Harmony. Click the dot or the module's name.
- **Type a value.** Click a knob, type a number, and press Enter.

### Changed

- **A new window layout.** All the controls now line up on one grid,
  with room for the Vibrato column, a larger keyboard and the Harmony
  bar.
- **Makeup is gone** from Dynamics. It only added a fixed amount of
  volume after the compressor; Output's Gain does the same. The default
  sound is as loud as before.
- **Renamed:** Vibrato (how much of your own vibrato stays) is now
  **Keep**, and Consonants is now **Diction**. Saved sets keep their
  values.
- **MIDI notes and release.** MIDI notes that tune your voice now do so
  only while you hold them; on release your voice goes back to the
  scale, as in other tuners. MIDI Release in the ··· menu is gone.
- Menus, buttons and knobs all light up the same way under the pointer,
  and many small spacing and drawing fixes.

## 0.2.0

### New

- **Tune to MIDI notes.** Play MIDI into Figaro and, while you hold
  notes, your voice is tuned to them instead of the scale. The keyboard
  shows the held notes. MIDI Release in the ··· menu chooses what
  happens when you let go: keep the last notes, or go back to the
  scale.
- **A standalone app**, for trying Figaro without a DAW (when building
  it yourself).

### Changed

- **Vocoder is the default mode** for new instances and the Default,
  Punchy and Hard tune presets. Natural keeps Grain.
- **Mode moved** to a menu on the scale row. Next to it, a **Quality**
  menu (High, Medium, Low) sets the Vocoder's detail; it shows only in
  Vocoder mode. It used to be Vocoder Detail in the ··· menu; saved sets
  keep their value.
- When the scale changes, a held note that's no longer in it moves to
  the new scale at once, instead of a moment later.
- The ··· menu and the menus that open near the window's right edge are
  redrawn to fit the window.

## 0.1.0

The first release: a hard-snap vocal pitch corrector, as a VST3 and CLAP
plugin for macOS, Windows and Linux.

- **Two ways to move the voice.** Grain shifts your real voice and keeps
  its breath and texture. Vocoder rebuilds it from steady harmonics:
  cleaner and more synthetic.
- **A keyboard that is the scale.** Pick a key and scale, or click notes
  on and off to make your own. The note your voice is tuned to lights
  up.
- **Tuning controls:** Amount (how hard it snaps), Retune (how fast), and
  Natural, Humanize, Flex and Vibrato to let more of your own movement
  through.
- **Tone and dynamics** after the tuning: gate, softer consonants and
  breaths, compressor, output gain and a limiter.
- **Presets:** Default, Punchy, Hard tune and Natural. Save your own,
  with only the parts you choose: one saved without the Key group never
  changes your key or scale. Every DAW on the computer shares them.
