//! Musical scales, note quantisation and the retune-speed smoother.

#[derive(Clone, Copy, Debug, PartialEq, Eq, Default)]
pub enum Scale {
    #[default]
    Chromatic,
    Major,
    Minor,
    HarmonicMinor,
    MajorPentatonic,
    MinorPentatonic,
    Blues,
    /// Any set of notes: bit `i` set allows pitch class `i` (C = 0 … B = 11),
    /// whatever the key. Made on the plugin's keyboard.
    Custom(u16),
    /// Exact notes, octave included: bit `n` set allows MIDI note `n` and no
    /// other octave of it. The notes held on a MIDI keyboard.
    Exact(u128),
}

impl Scale {
    /// The allowed pitch classes for this scale in `key` (0 = C … 11 = B):
    /// bit `i` set allows pitch class `i`. An empty custom scale allows every
    /// note, so the tuner always has a target.
    pub fn notes(self, key: u8) -> u16 {
        let relative = match self {
            Scale::Custom(mask) => return if mask & 0xFFF == 0 { 0xFFF } else { mask & 0xFFF },
            Scale::Exact(0) => return 0xFFF,
            Scale::Exact(held) => return (0..128).filter(|n| held & (1 << n) != 0).fold(0, |m, n| m | (1 << (n % 12))),
            named => named.intervals(),
        };
        let key = (key % 12) as u32;
        ((relative << key) | (relative >> (12 - key))) & 0xFFF
    }

    /// Bit `i` set means the pitch class `key + i` is allowed (named scales).
    fn intervals(self) -> u16 {
        let intervals: &[u8] = match self {
            Scale::Custom(_) | Scale::Exact(_) => unreachable!("this scale has notes, not intervals"),
            Scale::Chromatic => &[0, 1, 2, 3, 4, 5, 6, 7, 8, 9, 10, 11],
            Scale::Major => &[0, 2, 4, 5, 7, 9, 11],
            Scale::Minor => &[0, 2, 3, 5, 7, 8, 10],
            Scale::HarmonicMinor => &[0, 2, 3, 5, 7, 8, 11],
            Scale::MajorPentatonic => &[0, 2, 4, 7, 9],
            Scale::MinorPentatonic => &[0, 3, 5, 7, 10],
            Scale::Blues => &[0, 3, 5, 6, 7, 10],
        };
        intervals.iter().fold(0, |m, &i| m | (1 << i))
    }

    /// Whether MIDI note `note` is in the scale in `key`.
    pub fn allows(self, key: u8, note: i32) -> bool {
        match self {
            Scale::Exact(held) if held != 0 => (0..128).contains(&note) && held & (1 << note) != 0,
            _ => allowed(note, self.notes(key)),
        }
    }
}

pub fn freq_to_midi(freq: f32) -> f32 {
    69.0 + 12.0 * (freq / 440.0).log2()
}

pub fn midi_to_freq(midi: f32) -> f32 {
    440.0 * 2f32.powf((midi - 69.0) / 12.0)
}

#[inline]
fn allowed(note: i32, notes: u16) -> bool {
    notes & (1 << note.rem_euclid(12)) != 0
}

/// Nearest allowed note to `midi`. If `current` is still allowed, it is kept
/// unless another note is closer by more than `hysteresis` semitones; this
/// stops the output flickering between two notes when the singer sits right
/// between them.
pub fn quantize(midi: f32, key: u8, scale: Scale, current: Option<i32>, hysteresis: f32) -> i32 {
    let centre = midi.round() as i32;
    // exact notes can be any distance away; a scale repeats every octave,
    // so one has a note within six semitones
    let range = match scale {
        Scale::Exact(held) if held != 0 => 0..=127,
        _ => centre - 6..=centre + 6,
    };
    let mut best = centre;
    let mut best_dist = f32::INFINITY;
    for note in range {
        if scale.allows(key, note) {
            let d = (midi - note as f32).abs();
            if d < best_dist {
                best_dist = d;
                best = note;
            }
        }
    }
    match current {
        Some(cur) if scale.allows(key, cur) => {
            if (midi - cur as f32).abs() - best_dist > hysteresis {
                best
            } else {
                cur
            }
        }
        _ => best,
    }
}

/// A vibrato of Figaro's own, added on top of the corrected pitch: the
/// usual way to make a hard-tuned held note sound sung again.
#[derive(Clone, Copy, Debug, PartialEq, Default)]
pub struct AddedVibrato {
    pub on: bool,
    /// How fast it wobbles (singers: about 5–7 Hz).
    pub rate_hz: f32,
    /// How far it swings either side of the note, in cents.
    pub depth_cents: f32,
    /// How long a note is held before the vibrato comes in; it then fades
    /// in over 150 ms, as a singer lets a long note bloom.
    pub onset_ms: f32,
}

/// How long the added vibrato takes to fade in once its onset has passed.
const VIBRATO_FADE_S: f32 = 0.15;

/// How the tracker chooses and approaches the target pitch.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct TuneParams {
    pub key: u8,
    pub scale: Scale,
    /// Base correction time constant; 0 = instant robotic snap.
    pub retune_ms: f32,
    /// 0..=1: share of the distance to the note that is corrected. 1 lands
    /// exactly on the note; the reference uses 0.9, keeping a tenth of the
    /// singer's deviation at every speed.
    pub amount: f32,
    /// 0..=1: sustained notes are corrected progressively slower (up to
    /// +400 ms), so held notes keep their natural drift. Note onsets stay fast.
    pub humanize: f32,
    /// 0..=1: only correct when the singer is already near the note. At 0
    /// everything is corrected; at 1 only pitches within ~5 cents are.
    pub flex: f32,
    /// 0..=1: how much of the singer's own vibrato is kept on top of the
    /// corrected note (0 = flat, 1 = all of it).
    pub vibrato: f32,
    /// A vibrato added on top.
    pub added: AddedVibrato,
}

impl Default for TuneParams {
    fn default() -> Self {
        Self {
            key: 0,
            scale: Scale::Chromatic,
            retune_ms: 0.0,
            amount: 1.0,
            humanize: 0.0,
            flex: 0.0,
            vibrato: 0.0,
            added: AddedVibrato::default(),
        }
    }
}

/// Tracks the target note and applies retune speed and the naturalness
/// controls.
///
/// The output pitch is `detected + smoothed(correction)`, where the
/// correction pulls the pitch to `note + vibrato * (detected - slow)`;
/// `slow` is the detected pitch with the vibrato filtered out. With every
/// control at zero this is exactly the scale note: the hard, robotic snap.
#[derive(Default)]
pub struct NoteTracker {
    note: Option<i32>,
    correction: f32,
    /// Two cascaded one-pole low-passes over the detected pitch (~2 Hz).
    slow1: f32,
    slow2: f32,
    /// Seconds since the target note last changed.
    age: f32,
    /// A different note the pitch is heading to, and for how long.
    pending: Option<(i32, f32)>,
    pub hysteresis: f32,
    /// The added vibrato's phase, in cycles.
    vibrato_phase: f32,
    /// A new note must persist this long before the output switches to it,
    /// so vibrato peaks crossing the midpoint don't flip the note.
    pub dwell: f32,
}

impl NoteTracker {
    pub fn new() -> Self {
        Self { hysteresis: 0.15, dwell: 0.06, ..Default::default() }
    }

    pub fn reset(&mut self) {
        self.note = None;
        self.correction = 0.0;
        self.age = 0.0;
        self.pending = None;
        self.vibrato_phase = 0.0;
    }

    pub fn current_note(&self) -> Option<i32> {
        self.note
    }

    /// `dt` is the time in seconds since the previous update. Returns the
    /// target pitch as a (fractional) MIDI note, or `None` when unvoiced.
    pub fn update(&mut self, detected_midi: Option<f32>, p: &TuneParams, dt: f32) -> Option<f32> {
        let Some(midi) = detected_midi else {
            self.reset();
            return None;
        };
        let was_voiced = self.note.is_some();

        let a = 1.0 - (-dt / 0.07).exp();
        if was_voiced {
            self.slow1 += (midi - self.slow1) * a;
            self.slow2 += (self.slow1 - self.slow2) * a;
        } else {
            self.slow1 = midi;
            self.slow2 = midi;
        }
        let slow = self.slow2;

        let candidate = quantize(midi, p.key, p.scale, self.note, self.hysteresis);
        // A note the scale no longer has (the scale changed, as when MIDI
        // notes are played) is left at once, without the dwell.
        let note = match self.note {
            Some(cur) if cur != candidate && (midi - cur as f32).abs() <= 1.0 && p.scale.allows(p.key, cur) => {
                let waited = match self.pending {
                    Some((n, t)) if n == candidate => t + dt,
                    _ => 0.0,
                };
                if waited >= self.dwell {
                    self.pending = None;
                    candidate
                } else {
                    self.pending = Some((candidate, waited));
                    cur
                }
            }
            _ => {
                self.pending = None;
                candidate
            }
        };
        if self.note == Some(note) {
            self.age += dt;
        } else {
            self.age = 0.0;
        }
        self.note = Some(note);

        // A note more than half an octave away (exact notes, from MIDI): the
        // whole octaves of the jump are made in full, and the controls below
        // act on what's left, as they do with a scale's nearest note.
        // Measured from the sung pitch: a scale's note is never more than
        // 6.15 semitones from it (six, plus the hysteresis), so this never
        // happens with a scale.
        let away = note as f32 - midi;
        let octaves = if away.abs() > 6.5 { (away / 12.0).round() * 12.0 } else { 0.0 };

        // Flex-tune: fade correction out as the (vibrato-free) pitch moves
        // away from the note.
        let weight = if p.flex > 0.0 {
            let zone = 0.5 - 0.45 * p.flex.clamp(0.0, 1.0);
            (1.0 - ((slow + octaves - note as f32).abs() - zone) / 0.15).clamp(0.0, 1.0)
        } else {
            1.0
        };
        let target = note as f32 + p.vibrato.clamp(0.0, 1.0) * (midi - slow);
        let wanted = octaves + p.amount.clamp(0.0, 1.0) * weight * (target - octaves - midi);

        let held = ((self.age - 0.12) / 0.25).clamp(0.0, 1.0);
        let retune_ms = p.retune_ms + p.humanize.clamp(0.0, 1.0) * 400.0 * held;
        if retune_ms <= 0.0 {
            self.correction = wanted;
        } else {
            if !was_voiced {
                self.correction = 0.0;
            }
            let alpha = 1.0 - (-dt / (retune_ms * 0.001)).exp();
            self.correction += (wanted - self.correction) * alpha;
        }

        // The added vibrato, on top of everything (not slowed by Retune):
        // it waits for the onset after each new note, then fades in.
        let mut added = 0.0;
        let v = p.added;
        if v.on && v.depth_cents > 0.0 {
            self.vibrato_phase = (self.vibrato_phase + v.rate_hz.max(0.0) * dt).fract();
            let bloom = ((self.age - v.onset_ms.max(0.0) * 0.001) / VIBRATO_FADE_S).clamp(0.0, 1.0);
            added = v.depth_cents * 0.01 * bloom * (std::f32::consts::TAU * self.vibrato_phase).sin();
        }
        Some(midi + self.correction + added)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn snaps_to_scale() {
        // C major: C#4 (61.0) is not in scale; 61.2 is nearer D (62) than C (60).
        assert_eq!(quantize(61.2, 0, Scale::Major, None, 0.0), 62);
        assert_eq!(quantize(60.4, 0, Scale::Major, None, 0.0), 60);
        // A minor = key 9.
        // A minor (key 9): G#4 (68) is out of scale, A4 (69) is nearer than G4 (67).
        assert_eq!(quantize(68.4, 9, Scale::Minor, None, 0.0), 69);
    }

    #[test]
    fn hysteresis_holds_note() {
        // 61 is only 0.1 st closer than the held 60: keep 60.
        assert_eq!(quantize(60.55, 0, Scale::Chromatic, Some(60), 0.15), 60);
        assert_eq!(quantize(60.7, 0, Scale::Chromatic, Some(60), 0.15), 61);
    }

    /// The notes as pitch classes, C = 0: a custom scale's mask.
    fn notes(classes: &[u8]) -> u16 {
        classes.iter().fold(0, |m, &c| m | (1 << c))
    }

    #[test]
    fn a_custom_scale_with_d_majors_notes_is_d_major() {
        // D E F# G A B C#; the key no longer matters for a custom scale.
        let d_major = Scale::Custom(notes(&[2, 4, 6, 7, 9, 11, 1]));
        for i in 0..=240 {
            let midi = 55.0 + i as f32 * 0.05;
            for key in [0, 2, 7] {
                assert_eq!(quantize(midi, key, d_major, None, 0.0), quantize(midi, 2, Scale::Major, None, 0.0), "at {midi}");
            }
        }
    }

    #[test]
    fn a_one_note_scale_snaps_everything_to_that_note() {
        let only_a = Scale::Custom(notes(&[9]));
        assert_eq!(quantize(66.0, 0, only_a, None, 0.0), 69);
        assert_eq!(quantize(62.9, 0, only_a, None, 0.0), 57);
        assert_eq!(quantize(71.0, 0, only_a, None, 0.0), 69);
    }

    #[test]
    fn an_empty_custom_scale_lets_every_note_through() {
        // Nothing selected on the keyboard must not leave the tuner without
        // a target: treat it as chromatic.
        assert_eq!(quantize(61.2, 0, Scale::Custom(0), None, 0.0), 61);
    }

    #[test]
    fn named_scales_give_their_notes_from_the_key() {
        assert_eq!(Scale::Major.notes(2), notes(&[2, 4, 6, 7, 9, 11, 1]));
        assert_eq!(Scale::Minor.notes(9), notes(&[9, 11, 0, 2, 4, 5, 7]));
        assert_eq!(Scale::Custom(notes(&[3])).notes(5), notes(&[3]));
    }

    #[test]
    fn a_note_dropped_from_the_scale_is_left_at_once() {
        // Singing between C and C#, held on C; then the scale becomes only
        // C# (a MIDI note played): the next update must already be on C#,
        // not wait out the dwell that guards against vibrato.
        let mut t = NoteTracker::new();
        let only = |c: &[u8]| TuneParams { scale: Scale::Custom(notes(c)), ..Default::default() };
        for _ in 0..10 {
            t.update(Some(60.4), &only(&[0, 1]), 0.01);
        }
        assert_eq!(t.current_note(), Some(60));
        t.update(Some(60.4), &only(&[1]), 0.01);
        assert_eq!(t.current_note(), Some(61));
    }

    #[test]
    fn exact_notes_keep_their_octave() {
        // C4 held: a voice singing around C5 or G3 still goes to C4, not to
        // the nearest C.
        let c4 = Scale::Exact(1 << 60);
        assert_eq!(quantize(72.3, 0, c4, None, 0.0), 60);
        assert_eq!(quantize(55.0, 0, c4, None, 0.0), 60);
        // C4 and E5 held: the nearer of the two exact notes
        let two = Scale::Exact((1 << 60) | (1 << 76));
        assert_eq!(quantize(66.0, 0, two, None, 0.0), 60);
        assert_eq!(quantize(70.0, 0, two, None, 0.0), 76);
        assert!(!two.allows(0, 72), "C5 is not held, only C4");
        // nothing held: every note, like an empty custom scale
        assert_eq!(quantize(61.2, 0, Scale::Exact(0), None, 0.0), 61);
    }

    #[test]
    fn a_note_octaves_away_is_reached_in_whole_octaves_then_by_amount() {
        // Singing E4 (64) with only C3 (48) held, at 90 %: the octave down is
        // made in full and 90 % of the remaining 4 semitones, so the output is
        // 0.4 semitones above C3, as it would be singing E3 towards C3.
        let mut t = NoteTracker::new();
        let p = TuneParams { scale: Scale::Exact(1 << 48), amount: 0.9, ..Default::default() };
        let mut out = 0.0;
        for _ in 0..20 {
            out = t.update(Some(64.0), &p, 0.01).unwrap();
        }
        assert!((out - 48.4).abs() < 1e-3, "{out}");
    }

    #[test]
    fn the_added_vibrato_waits_for_its_onset_then_swings_by_its_depth() {
        // a steady C4, hard tuned: flat until 200 ms in, then ±0.4 semitones
        let mut t = NoteTracker::new();
        let added = AddedVibrato { on: true, rate_hz: 5.0, depth_cents: 40.0, onset_ms: 200.0 };
        let p = TuneParams { added, ..Default::default() };
        let out: Vec<f32> = (0..200).map(|_| t.update(Some(60.0), &p, 0.005).unwrap()).collect();
        // before the onset (the first 200 ms): on the note
        assert!(out[..39].iter().all(|m| (m - 60.0).abs() < 1e-4), "vibrato before its onset");
        // after it has bloomed (from 350 ms): swinging by the depth
        let late = &out[75..];
        let (lo, hi) = late.iter().fold((f32::MAX, f32::MIN), |(lo, hi), &m| (lo.min(m), hi.max(m)));
        assert!((hi - 60.4).abs() < 0.02 && (lo - 59.6).abs() < 0.02, "swings {lo}..{hi}");
    }

    #[test]
    fn the_added_vibrato_off_changes_nothing() {
        let mut a = NoteTracker::new();
        let mut b = NoteTracker::new();
        let off = TuneParams { added: AddedVibrato { on: false, rate_hz: 6.0, depth_cents: 50.0, onset_ms: 0.0 }, ..Default::default() };
        for i in 0..100 {
            let m = 60.0 + 0.3 * (i as f32 * 0.1).sin();
            assert_eq!(a.update(Some(m), &TuneParams::default(), 0.005), b.update(Some(m), &off, 0.005));
        }
    }
}
