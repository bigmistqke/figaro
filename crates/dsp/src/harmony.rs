//! Harmony: extra voices that sing along with the tuned lead, each on its
//! own note. Every voice is a shifter of its own (Grain or Vocoder, as the
//! lead), fed the same input and steered by the same pitch detection; only
//! its target note differs. The notes come from the scale (steps above or
//! below the lead's note) or from MIDI (the notes held).

use crate::resynth::Resynth;
use crate::scale::Scale;
use crate::shifter::Shifter;

/// Most harmony voices at once. The plugin's Voices setting chooses how
/// many of them may sing; this is its top.
pub const MAX_VOICES: usize = 8;

/// The steps a voice can sit at, relative to the lead, as bits of
/// [`Harmony::steps`]: an octave, a 7th … a 2nd below, then a 2nd … a 7th
/// and an octave above.
pub const STEPS: [Step; 14] = [
    Step::Octave(-1),
    Step::Degrees(-6),
    Step::Degrees(-5),
    Step::Degrees(-4),
    Step::Degrees(-3),
    Step::Degrees(-2),
    Step::Degrees(-1),
    Step::Degrees(1),
    Step::Degrees(2),
    Step::Degrees(3),
    Step::Degrees(4),
    Step::Degrees(5),
    Step::Degrees(6),
    Step::Octave(1),
];

/// How far a harmony voice sits from the lead.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Step {
    /// This many notes of the scale up (or down, negative): 2 is a 3rd,
    /// 4 a 5th, 5 a 6th.
    Degrees(i32),
    /// Whole octaves.
    Octave(i32),
}

#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Harmony {
    pub on: bool,
    /// Which of [`STEPS`] have a voice (bit `i` for `STEPS[i]`), when the
    /// notes come from the scale.
    pub steps: u16,
    /// The exact MIDI notes held (bit `n` = note `n`); when non-zero, these
    /// are the voices instead of `steps`.
    pub midi: u128,
    /// 0..=1: 0 is the lead alone, 1 the voices alone, both full at 0.5.
    pub blend: f32,
    /// 0..=1: how far the voices spread left and right.
    pub width: f32,
    /// 0..=1: per-voice detune, drift and delay, so the voices sound like
    /// several singers rather than one copied.
    pub humanize: f32,
}

impl Default for Harmony {
    fn default() -> Self {
        // a 3rd above
        Self { on: false, steps: 1 << 8, midi: 0, blend: 0.5, width: 0.5, humanize: 0.3 }
    }
}

/// The note `step` away from `note` in `scale` (in `key`).
pub fn step_from(note: i32, step: Step, key: u8, scale: Scale) -> i32 {
    match step {
        Step::Octave(n) => note + 12 * n,
        Step::Degrees(n) => {
            let notes = scale.notes(key);
            if notes.count_ones() >= 12 {
                // chromatic: no steps to count, so the major intervals
                let semitones = match n.abs() {
                    1 => 2,
                    2 => 4,
                    3 => 5,
                    4 => 7,
                    5 => 9,
                    6 => 11,
                    k => k,
                };
                return note + n.signum() * semitones;
            }
            let mut at = note;
            for _ in 0..n.abs() {
                loop {
                    at += n.signum();
                    if notes & (1 << at.rem_euclid(12)) != 0 {
                        break;
                    }
                }
            }
            at
        }
    }
}

/// The voices' notes for a lead on `lead`: up to [`MAX_VOICES`], lowest
/// first. A held MIDI note the lead is singing gets no voice: it would only
/// double the lead (it comes back once the lead moves off it).
pub fn voice_notes(h: &Harmony, lead: i32, key: u8, scale: Scale) -> ([i32; MAX_VOICES], usize) {
    let mut notes = [0; MAX_VOICES];
    let mut n = 0;
    if h.midi != 0 {
        for note in 0..128 {
            if h.midi & (1 << note) != 0 && note != lead && n < MAX_VOICES {
                notes[n] = note;
                n += 1;
            }
        }
    } else {
        for (i, step) in STEPS.iter().enumerate() {
            if h.steps & (1 << i) != 0 && n < MAX_VOICES {
                notes[n] = step_from(lead, *step, key, scale);
                n += 1;
            }
        }
    }
    (notes, n)
}

/// Per voice: a fixed detune (cents), drift rate (Hz), delay (ms) and
/// place (−1 left … 1 right) at full Humanize and Width.
/// Voices alternate sides, the first four widest; with more, the rest
/// fill in between.
const DETUNE: [f32; MAX_VOICES] = [7.0, -6.0, 4.0, -9.0, 5.0, -4.0, 8.0, -7.0];
const DRIFT_HZ: [f32; MAX_VOICES] = [0.21, 0.17, 0.25, 0.19, 0.23, 0.15, 0.27, 0.18];
const DELAY_MS: [f32; MAX_VOICES] = [12.0, 18.0, 8.0, 22.0, 15.0, 10.0, 20.0, 6.0];
const PLACE: [f32; MAX_VOICES] = [-1.0, 1.0, -0.5, 0.5, -0.75, 0.75, -0.25, 0.25];
const MAX_DELAY_MS: f32 = 25.0;
/// Each voice's level against the lead's.
const VOICE_LEVEL: f32 = 0.7;

/// The harmony voices' own engines and state.
pub struct Voices {
    pub shifters: Vec<Shifter>,
    pub resynths: Vec<Resynth>,
    /// Each voice's note now, if it sings.
    pub notes: [Option<i32>; MAX_VOICES],
    gains: [f32; MAX_VOICES],
    gain_step: f32,
    delays: Vec<Vec<f32>>,
    delay_pos: usize,
    /// Seconds of drift, for the per-voice detune wobble.
    time: f32,
    sample_rate: f32,
}

impl Voices {
    pub fn new(sample_rate: f32, shifter: impl Fn() -> Shifter, resynth: impl Fn() -> Resynth) -> Self {
        let delay_len = (sample_rate * MAX_DELAY_MS * 0.001) as usize + 1;
        Self {
            shifters: (0..MAX_VOICES).map(|_| shifter()).collect(),
            resynths: (0..MAX_VOICES).map(|_| resynth()).collect(),
            notes: [None; MAX_VOICES],
            gains: [0.0; MAX_VOICES],
            // in and out over 10 ms, so notes don't click
            gain_step: 1.0 / (sample_rate * 0.01),
            delays: (0..MAX_VOICES).map(|_| vec![0.0; delay_len]).collect(),
            delay_pos: 0,
            time: 0.0,
            sample_rate,
        }
    }

    pub fn reset(&mut self) {
        self.shifters.iter_mut().for_each(Shifter::reset);
        self.resynths.iter_mut().for_each(Resynth::reset);
        self.notes = [None; MAX_VOICES];
        self.gains = [0.0; MAX_VOICES];
        self.delays.iter_mut().for_each(|d| d.fill(0.0));
        self.delay_pos = 0;
        self.time = 0.0;
    }

    /// Voice `i`'s target, in (fractional) MIDI notes, for a lead whose
    /// target is `lead_target` on note `lead_note`: the voice's note plus
    /// the lead's own deviation from its note, plus its detune.
    pub fn target(&self, i: usize, lead_target: f32, lead_note: i32, humanize: f32) -> Option<f32> {
        let note = self.notes[i]?;
        let wobble = (std::f32::consts::TAU * DRIFT_HZ[i] * self.time).sin() * 3.0;
        let cents = humanize.clamp(0.0, 1.0) * (DETUNE[i] + wobble);
        Some(lead_target + (note - lead_note) as f32 + cents * 0.01)
    }

    pub fn advance_time(&mut self, seconds: f32) {
        self.time = (self.time + seconds) % 1000.0;
    }

    /// Mix one sample of every voice (`outs`, from their shifters) into
    /// left and right, after their fades, delays and places.
    pub fn mix(&mut self, outs: [f32; MAX_VOICES], h: &Harmony, voiced: f32) -> (f32, f32) {
        let len = self.delays[0].len();
        let level = (2.0 * h.blend.clamp(0.0, 1.0)).min(1.0) * VOICE_LEVEL * voiced;
        for i in 0..MAX_VOICES {
            let wanted = if self.notes[i].is_some() { 1.0 } else { 0.0 };
            let g = &mut self.gains[i];
            *g = if *g < wanted { (*g + self.gain_step).min(wanted) } else { (*g - self.gain_step).max(wanted) };
        }
        // More voices, a little louder: unrelated voices add up in power
        // (n of them √n as loud as one, four +6 dB), which crowds the lead
        // and the limiter. Turned down by ∛n, the choir grows by n^(1/6)
        // instead: two voices +1 dB over one, four +2 dB. Taken from the
        // fading gains, so a voice joining or leaving moves it smoothly.
        let level = level / self.gains.iter().sum::<f32>().max(1.0).cbrt();
        let (mut l, mut r) = (0.0, 0.0);
        for i in 0..MAX_VOICES {
            let g = &self.gains[i];
            self.delays[i][self.delay_pos] = outs[i];
            let delay = (h.humanize.clamp(0.0, 1.0) * DELAY_MS[i] * 0.001 * self.sample_rate) as usize;
            let y = self.delays[i][(self.delay_pos + len - delay.min(len - 1)) % len] * *g * level;
            // equal power, the centre at full level on both sides
            let angle = (PLACE[i] * h.width.clamp(0.0, 1.0) + 1.0) * std::f32::consts::FRAC_PI_4;
            l += y * angle.cos() * std::f32::consts::SQRT_2;
            r += y * angle.sin() * std::f32::consts::SQRT_2;
        }
        self.delay_pos = (self.delay_pos + 1) % len;
        (l, r)
    }

    /// The lead's level for this blend.
    pub fn lead_level(h: &Harmony) -> f32 {
        (2.0 * (1.0 - h.blend.clamp(0.0, 1.0))).min(1.0)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn steps_follow_the_scale() {
        // D major (key 2), lead on F#4 (66): a 3rd up is A (69), a 5th up C#5
        // (73), a 6th up D5 (74), a 3rd down D4 (62), an octave up F#5 (78).
        let at = |s| step_from(66, s, 2, Scale::Major);
        assert_eq!(at(Step::Degrees(2)), 69);
        assert_eq!(at(Step::Degrees(4)), 73);
        assert_eq!(at(Step::Degrees(5)), 74);
        assert_eq!(at(Step::Degrees(-2)), 62);
        assert_eq!(at(Step::Octave(1)), 78);
        // chromatic: the major intervals
        assert_eq!(step_from(60, Step::Degrees(2), 0, Scale::Chromatic), 64);
        assert_eq!(step_from(60, Step::Degrees(-4), 0, Scale::Chromatic), 53);
    }

    #[test]
    fn voices_come_from_the_steps_or_from_midi() {
        // a 3rd and a 4th above
        let h = Harmony { steps: (1 << 8) | (1 << 9), ..Default::default() };
        let (notes, n) = voice_notes(&h, 60, 0, Scale::Major);
        assert_eq!(&notes[..n], &[64, 65]);
        // MIDI held: those notes, whatever the steps
        let h = Harmony { midi: (1 << 50) | (1 << 72), ..h };
        let (notes, n) = voice_notes(&h, 60, 0, Scale::Major);
        assert_eq!(&notes[..n], &[50, 72]);
    }

    #[test]
    fn four_voices_together_are_only_a_little_louder_than_one() {
        // a voice's level in the mix, alone and with three others singing
        let level = |n: usize| {
            let mut v = Voices::new(48000.0, || Shifter::new(48000.0, 1024, 0, 0), || Resynth::new(48000.0, 1024, 1024));
            for i in 0..n {
                v.notes[i] = Some(60 + i as i32);
            }
            let h = Harmony { width: 0.0, humanize: 0.0, ..Default::default() };
            let mut l = 0.0;
            let mut outs = [0.0; MAX_VOICES];
            outs[0] = 1.0;
            for _ in 0..4800 {
                l = v.mix(outs, &h, 1.0).0;
            }
            l
        };
        // each of four at 1/∛4 of one voice's level: in power, the four
        // together 2 dB over one
        assert!((level(4) - level(1) / 4f32.cbrt()).abs() < 1e-4, "{} vs {}", level(4), level(1));
    }

    #[test]
    fn a_held_note_the_lead_sings_gets_no_voice() {
        // C4 and E4 held, the lead on C4: only E4 sings; C5 would (another octave)
        let h = Harmony { midi: (1 << 60) | (1 << 64), ..Default::default() };
        let (notes, n) = voice_notes(&h, 60, 0, Scale::Major);
        assert_eq!(&notes[..n], &[64]);
        let h = Harmony { midi: (1 << 72) | (1 << 64), ..Default::default() };
        let (notes, n) = voice_notes(&h, 60, 0, Scale::Major);
        assert_eq!(&notes[..n], &[64, 72]);
    }
}
