# Changes

What changed in each version, in plain words. The newest is on top.

## Unreleased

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
