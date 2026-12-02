//! Figaro DSP core. Knows nothing about plugin formats or GUIs: feed it
//! mono samples and settings, get processed samples back.

pub mod dynamics;
pub mod harmony;
pub mod pitch;
pub mod resynth;
pub mod scale;
pub mod shifter;
pub mod tone;

pub use harmony::Harmony;
pub use scale::{AddedVibrato, Scale, TuneParams};

/// How the voice is moved to the target pitch.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Default)]
pub enum Mode {
    /// Pitch-synchronous grains cut from the real voice (PSOLA): natural,
    /// keeps the breath and texture of the recording.
    #[default]
    Grain,
    /// Harmonic resynthesis below 4 kHz, like the reference: steady, clean
    /// harmonics with the original top end on top.
    Vocoder,
}

/// How often Vocoder mode measures the voice: more often follows it more
/// closely, less often costs less processor time (the measuring is about a
/// quarter of what Vocoder mode costs at High).
#[derive(Clone, Copy, Debug, PartialEq, Eq, Default)]
pub enum Detail {
    /// About every 3 ms.
    #[default]
    High,
    /// About every 6 ms: half the measuring.
    Medium,
    /// About every 12 ms: a quarter of the measuring.
    Low,
}

impl Detail {
    /// How many of High's hops go into one hop at this detail.
    pub fn hop_factor(self) -> usize {
        match self {
            Detail::High => 1,
            Detail::Medium => 2,
            Detail::Low => 4,
        }
    }
}

use dynamics::{Compressor, Expander, Limiter};
use harmony::{voice_notes, Voices, MAX_VOICES};
pub use dynamics::CompressorSettings;
use pitch::PitchDetector;
use scale::{freq_to_midi, midi_to_freq, NoteTracker};
use resynth::Resynth;
use shifter::Shifter;
use tone::HighShelf;

pub const MIN_FREQ: f32 = 60.0;
pub const MAX_FREQ: f32 = 1000.0;
/// Matches the centre of the pitch detector's analysis window, so notes are
/// in tune from their first moment (as in the reference). Costs ~15 ms latency.
pub const DEFAULT_LOOKAHEAD_MS: f32 = 15.0;
/// Upper bound for [`Engine::set_lookahead_ms`]; buffers are sized for it.
pub const MAX_LOOKAHEAD_MS: f32 = 20.0;

#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Settings {
    pub mode: Mode,
    /// How often Vocoder mode measures the voice.
    pub detail: Detail,
    /// Pitch class of the key, 0 = C ... 11 = B.
    pub key: u8,
    pub scale: Scale,
    /// 0 = instant robotic snap.
    pub retune_ms: f32,
    /// 0..=1 share of the pitch error that is corrected (the reference: 0.9).
    pub amount: f32,
    /// Naturalness macro, 0..=1: adds to humanize, flex and vibrato.
    pub naturalness: f32,
    pub humanize: f32,
    pub flex: f32,
    pub vibrato: f32,
    /// A vibrato added on top of the corrected pitch.
    pub added_vibrato: AddedVibrato,

    /// 0..=1 dry/wet.
    pub mix: f32,
    /// Downward-expander threshold in dBFS; <= -100 turns the gate off.
    pub gate_db: f32,
    /// 0..=1: high-shelf cut above ~8 kHz on unpitched sound (consonants,
    /// breaths), up to -12 dB. The reference darkens these slightly and leaves the
    /// sung parts' tone alone.
    pub smooth: f32,
    /// Gain in dB for unpitched sound (consonants, breaths) relative to
    /// sung notes. On real vocals the reference sits around +2 dB.
    pub consonants_db: f32,
    pub compressor: CompressorSettings,
    pub output_gain_db: f32,
    pub limiter: bool,
    /// The limiter's ceiling in dBFS. The reference lets peaks reach about +1 dBFS;
    /// 0 keeps an export from clipping.
    pub limiter_db: f32,
    /// Extra voices on other notes; while on, the output is stereo
    /// ([`Engine::process_stereo`]).
    pub harmony: Harmony,
}

impl Settings {
    /// Effective tuning parameters, with the naturalness macro applied.
    pub fn tune_params(&self) -> TuneParams {
        let n = self.naturalness;
        TuneParams {
            key: self.key,
            scale: self.scale,
            retune_ms: self.retune_ms,
            amount: self.amount,
            humanize: (self.humanize + n).min(1.0),
            flex: (self.flex + 0.5 * n).min(1.0),
            vibrato: (self.vibrato + n).min(1.0),
            added: self.added_vibrato,
        }
    }

    /// Everything after the tuner switched off: plain pitch correction.
    pub fn bypass_tone(self) -> Self {
        Self { gate_db: -120.0, smooth: 0.0, compressor: CompressorSettings::OFF, consonants_db: 0.0, output_gain_db: 0.0, limiter: false, ..self }
    }
}

impl Default for Settings {
    /// Reference-like defaults: 90% snap, slightly darkened consonants, soft
    /// gate, and the reference's own gentle, slow compressor.
    fn default() -> Self {
        Self {
            mode: Mode::Vocoder,
            detail: Detail::High,
            key: 0,
            scale: Scale::Major,
            retune_ms: 0.0,
            amount: 0.9,
            naturalness: 0.0,
            humanize: 0.0,
            flex: 0.0,
            vibrato: 0.0,
            added_vibrato: AddedVibrato { on: false, rate_hz: 5.5, depth_cents: 30.0, onset_ms: 200.0 },
            mix: 1.0,
            gate_db: -55.0,
            smooth: 0.2,
            consonants_db: 2.0,
            compressor: CompressorSettings::GENTLE,
            // 1 dB, plus the reference compressor's +2 dB makeup
            output_gain_db: 3.0,
            limiter: true,
            limiter_db: 0.0,
            harmony: Harmony::default(),
        }
    }
}

/// What the engine is currently doing; handy for a future pitch display.
#[derive(Clone, Copy, Debug, Default, PartialEq)]
pub struct Status {
    pub detected_freq: Option<f32>,
    pub target_note: Option<i32>,
    /// The harmony voices' notes, while they sing.
    pub voice_notes: [Option<i32>; MAX_VOICES],
}

pub struct Engine {
    sample_rate: f32,
    settings: Settings,
    detector: PitchDetector,
    tracker: NoteTracker,
    shifter: Shifter,
    resynth: Resynth,
    /// Input samples received so far.
    samples: i64,
    compressor: Compressor,
    expander: Expander,
    shelf: HighShelf,
    limiter: Limiter,
    hop: usize,
    hop_counter: usize,
    status: Status,
    /// Voicing decision per analysis hop, delayed to line up with the
    /// output (which is `latency` samples behind the analysis).
    voicing: Vec<bool>,
    /// How much of `voicing` is in use for the current latency.
    voicing_len: usize,
    voicing_pos: usize,
    /// Smoothed 0..1 voicing at the output, drives the "smooth" shelf.
    voiced_amount: f32,
    voiced_coef: f32,
    output_gain: f32,

    /// How many samples in a row the input, and the output, have been
    /// silent (below [`QUIET`]). Once both pass the latency plus
    /// [`SLEEP_AFTER_S`], the engine sleeps: it returns silence without
    /// doing any work, until sound comes in and it wakes up fresh. Most
    /// tracks in a set are silent most of the time.
    quiet_in: usize,
    quiet_out: usize,
    asleep: bool,
    /// The consonant gain in dB last used, and its factor.
    unvoiced_gain: (f32, f32),

    /// The harmony voices, and the right channel's copy of the chain after
    /// the tuning (the fields above are the left's, and the only one while
    /// harmony is off).
    voices: Voices,
    compressor_r: Compressor,
    expander_r: Expander,
    shelf_r: HighShelf,
    limiter_r: Limiter,
}

/// Below this (−120 dBFS) a sample counts as silence for sleeping.
const QUIET: f32 = 1e-6;
/// How long input and output must stay silent, beyond the latency, before
/// the engine sleeps.
const SLEEP_AFTER_S: f32 = 0.05;

impl Engine {
    pub fn new(sample_rate: f32) -> Self {
        Self::with_lookahead(sample_rate, DEFAULT_LOOKAHEAD_MS)
    }

    /// `lookahead_ms` delays synthesis so the pitch detector can look
    /// ahead of the grain being written: more lookahead means notes are in
    /// tune from their first moment, at the cost of extra latency.
    pub fn with_lookahead(sample_rate: f32, lookahead_ms: f32) -> Self {
        let detector = PitchDetector::new(sample_rate, MIN_FREQ, MAX_FREQ);
        let to_samples = |ms: f32| (sample_rate * ms.clamp(0.0, MAX_LOOKAHEAD_MS) * 0.001) as usize;
        let shifter = Shifter::new(
            sample_rate,
            detector.max_period(),
            to_samples(lookahead_ms),
            to_samples(MAX_LOOKAHEAD_MS),
        );
        // ~5 ms analysis hop.
        let hop = ((sample_rate * 0.005) as usize).max(1);
        let max_period = detector.max_period();
        let max_latency = shifter.latency() - to_samples(lookahead_ms) + to_samples(MAX_LOOKAHEAD_MS);
        let resynth = Resynth::new(sample_rate, shifter.latency(), max_latency);
        let (max_period_, lookahead_, max_lookahead_, latency_) =
            (detector.max_period(), to_samples(lookahead_ms), to_samples(MAX_LOOKAHEAD_MS), shifter.latency());
        let voices = Voices::new(
            sample_rate,
            || Shifter::new(sample_rate, max_period_, lookahead_, max_lookahead_),
            || Resynth::new(sample_rate, latency_, max_latency),
        );
        let mut engine = Self {
            resynth,
            samples: 0,
            sample_rate,
            settings: Settings::default(),
            tracker: NoteTracker::new(),
            shifter,
            detector,
            compressor: Compressor::new(sample_rate),
            expander: Expander::new(sample_rate),
            shelf: HighShelf::new(sample_rate, 8000.0),
            limiter: Limiter::new(sample_rate),
            hop,
            hop_counter: 0,
            status: Status::default(),
            // Each voicing decision describes the centre of the detector's
            // window (`max_period` samples back), so delay it by the rest.
            voicing: vec![false; max_latency.saturating_sub(max_period) / hop + 1],
            voicing_len: 1,
            voicing_pos: 0,
            voiced_amount: 0.0,
            voiced_coef: (-1.0 / (sample_rate * 0.015)).exp(),
            output_gain: 1.0,
            quiet_in: 0,
            quiet_out: 0,
            asleep: false,
            unvoiced_gain: (0.0, 1.0),
            voices,
            compressor_r: Compressor::new(sample_rate),
            expander_r: Expander::new(sample_rate),
            shelf_r: HighShelf::new(sample_rate, 8000.0),
            limiter_r: Limiter::new(sample_rate),
        };
        engine.update_voicing_len();
        engine
    }

    pub fn latency(&self) -> usize {
        self.shifter.latency()
    }

    /// Change the synthesis lookahead (0..=[`MAX_LOOKAHEAD_MS`]). Returns
    /// whether the latency changed, in which case the host must be told.
    /// Clears internal buffers; does not allocate.
    pub fn set_lookahead_ms(&mut self, ms: f32) -> bool {
        let samples = (self.sample_rate * ms.clamp(0.0, MAX_LOOKAHEAD_MS) * 0.001) as usize;
        if !self.shifter.set_lookahead(samples) {
            return false;
        }
        self.resynth.set_latency(self.shifter.latency());
        for (shifter, resynth) in self.voices.shifters.iter_mut().zip(&mut self.voices.resynths) {
            shifter.set_lookahead(samples);
            resynth.set_latency(self.shifter.latency());
        }
        self.reset();
        true
    }

    fn update_voicing_len(&mut self) {
        let delay = self.shifter.latency().saturating_sub(self.detector.max_period());
        self.voicing_len = (delay / self.hop + 1).min(self.voicing.len());
        self.voicing_pos = 0;
    }

    pub fn status(&self) -> Status {
        self.status
    }

    pub fn set_settings(&mut self, settings: Settings) {
        let mode_changed = settings.mode != self.settings.mode;
        let harmony_on = settings.harmony.on && !self.settings.harmony.on;
        self.settings = settings;
        self.resynth.set_hop_factor(settings.detail.hop_factor());
        for resynth in &mut self.voices.resynths {
            resynth.set_hop_factor(settings.detail.hop_factor());
        }
        if mode_changed {
            // The inactive mode's buffers are stale: start both afresh.
            self.reset();
        } else if harmony_on {
            // The voices and the right channel haven't run while harmony was
            // off: start them afresh (the voices fade in).
            self.reset_harmony();
        }
        self.output_gain = 10f32.powf(settings.output_gain_db / 20.0);
    }

    pub fn reset(&mut self) {
        self.detector.reset();
        self.tracker.reset();
        self.shifter.reset();
        self.resynth.reset();
        self.samples = 0;
        self.compressor.reset();
        self.expander.reset();
        self.shelf.reset();
        self.limiter.reset();
        self.hop_counter = 0;
        self.status = Status::default();
        self.voicing.fill(false);
        self.update_voicing_len();
        self.voiced_amount = 0.0;
        self.quiet_in = 0;
        self.quiet_out = 0;
        self.asleep = false;
        self.reset_harmony();
    }

    fn reset_harmony(&mut self) {
        self.voices.reset();
        // The voices' pitches are stamped with this engine's time, which
        // runs on when only the harmony starts afresh.
        for resynth in &mut self.voices.resynths {
            resynth.reset_at(self.samples);
        }
        self.compressor_r.reset();
        self.expander_r.reset();
        self.shelf_r.reset();
        self.limiter_r.reset();
    }

    fn analyse(&mut self) {
        let estimate = self.detector.analyze();
        let params = self.settings.tune_params();
        let dt = self.hop as f32 / self.sample_rate;
        let target = self.tracker.update(estimate.map(|e| freq_to_midi(e.freq)), &params, dt);
        let periods = estimate
            .zip(target)
            .map(|(e, t)| (e.period, self.sample_rate / midi_to_freq(t)));
        self.shifter.set_pitch(periods);
        // The estimate describes the centre of the detector's window.
        let centre = self.samples - 1 - self.detector.max_period() as i64;
        self.resynth.push_pitch(centre, estimate.zip(target).map(|(e, t)| (e.freq, midi_to_freq(t))));
        self.voicing[self.voicing_pos] = estimate.is_some();
        self.voicing_pos = (self.voicing_pos + 1) % self.voicing_len;

        let h = self.settings.harmony;
        if h.on {
            // The voices: their notes from the lead's, their targets carrying
            // the lead's own movement, steered by the same detection.
            let lead_note = self.tracker.current_note();
            let (notes, n) = match lead_note {
                Some(note) => voice_notes(&h, note, self.settings.key, self.settings.scale),
                None => ([0; MAX_VOICES], 0),
            };
            for i in 0..MAX_VOICES {
                self.voices.notes[i] = (i < n).then(|| notes[i]);
                let voice = target.zip(lead_note).and_then(|(t, note)| self.voices.target(i, t, note, h.humanize));
                let pitch = estimate.zip(voice);
                self.voices.shifters[i].set_pitch(pitch.map(|(e, t)| (e.period, self.sample_rate / midi_to_freq(t))));
                self.voices.resynths[i].push_pitch(centre, pitch.map(|(e, t)| (e.freq, midi_to_freq(t))));
            }
            self.voices.advance_time(dt);
        } else {
            self.voices.notes = [None; MAX_VOICES];
        }

        self.status = Status {
            detected_freq: estimate.map(|e| e.freq),
            target_note: self.tracker.current_note(),
            voice_notes: self.voices.notes,
        };
    }

    #[inline]
    pub fn process_sample(&mut self, x: f32) -> f32 {
        if self.asleep_for(x) {
            return 0.0;
        }
        let y = self.process_awake(x);
        self.settle(y.abs());
        y
    }

    /// One input sample to a left and a right output. With harmony off
    /// both are [`Engine::process_sample`]'s; with it on, the voices are
    /// spread between them.
    #[inline]
    pub fn process_stereo(&mut self, x: f32) -> (f32, f32) {
        if !self.settings.harmony.on {
            let y = self.process_sample(x);
            return (y, y);
        }
        if self.asleep_for(x) {
            return (0.0, 0.0);
        }
        let (l, r) = self.process_awake_stereo(x);
        self.settle(l.abs().max(r.abs()));
        (l, r)
    }

    /// Counts silent input; true when asleep and staying so (output silence).
    #[inline]
    fn asleep_for(&mut self, x: f32) -> bool {
        if x.abs() < QUIET {
            if self.asleep {
                return true;
            }
            self.quiet_in += 1;
        } else {
            if self.asleep {
                // Everything in the buffers is silence by now: start afresh.
                self.reset();
            }
            self.quiet_in = 0;
        }
        false
    }

    /// Counts silent output, and falls asleep once both have been silent long enough.
    #[inline]
    fn settle(&mut self, out: f32) {
        self.quiet_out = if out < QUIET { self.quiet_out + 1 } else { 0 };
        let settle = self.latency() + (self.sample_rate * SLEEP_AFTER_S) as usize;
        if self.quiet_in > settle && self.quiet_out > settle {
            self.asleep = true;
        }
    }

    /// Whether the engine is asleep: silent input for a while, no work done.
    pub fn is_asleep(&self) -> bool {
        self.asleep
    }

    #[inline]
    fn process_awake(&mut self, x: f32) -> f32 {
        let y = self.lead(x);
        self.update_voiced();
        self.chain(y, false)
    }

    #[inline]
    fn process_awake_stereo(&mut self, x: f32) -> (f32, f32) {
        let lead = self.lead(x);
        let mut outs = [0.0; MAX_VOICES];
        for (i, out) in outs.iter_mut().enumerate() {
            *out = match self.settings.mode {
                Mode::Grain => self.voices.shifters[i].process(x),
                Mode::Vocoder => self.voices.resynths[i].process(x),
            };
        }
        self.update_voiced();
        let h = self.settings.harmony;
        // voices only where the lead is sung: copies of consonants would
        // only blur them
        let (l, r) = self.voices.mix(outs, &h, self.voiced_amount);
        let lead = lead * Voices::lead_level(&h);
        (self.chain(lead + l, false), self.chain(lead + r, true))
    }

    /// Analysis, and the lead voice tuned and mixed with the dry signal.
    #[inline]
    fn lead(&mut self, x: f32) -> f32 {
        self.detector.push(x);
        self.samples += 1;
        self.hop_counter += 1;
        if self.hop_counter >= self.hop {
            self.hop_counter = 0;
            self.analyse();
        }

        let (wet, dry) = match self.settings.mode {
            Mode::Grain => (self.shifter.process(x), self.shifter.delayed_dry()),
            Mode::Vocoder => (self.resynth.process(x), self.resynth.delayed_dry()),
        };
        dry + (wet - dry) * self.settings.mix
    }

    #[inline]
    fn update_voiced(&mut self) {
        // The oldest entry in the voicing ring is the hop that lines up
        // with this output sample.
        let voiced = self.voicing[self.voicing_pos] as u8 as f32;
        self.voiced_amount = voiced + self.voiced_coef * (self.voiced_amount - voiced);
    }

    /// The chain after the tuning, on the left channel (the only one with
    /// harmony off) or the right.
    #[inline]
    fn chain(&mut self, mut y: f32, right: bool) -> f32 {
        let s = self.settings;
        let unvoiced_db = s.consonants_db * (1.0 - self.voiced_amount);
        if unvoiced_db != 0.0 {
            // The voicing settles on exactly 0 or 1 within a held note or a
            // pause, so the last gain usually still holds.
            if self.unvoiced_gain.0 != unvoiced_db {
                self.unvoiced_gain = (unvoiced_db, 10f32.powf(unvoiced_db / 20.0));
            }
            y *= self.unvoiced_gain.1;
        }

        let (expander, shelf, compressor, limiter) = if right {
            (&mut self.expander_r, &mut self.shelf_r, &mut self.compressor_r, &mut self.limiter_r)
        } else {
            (&mut self.expander, &mut self.shelf, &mut self.compressor, &mut self.limiter)
        };
        y = expander.process(y, s.gate_db, 2.0);
        // Smooth only unpitched sound: on real vocals the reference leaves the
        // tone of sung notes alone but darkens consonants and breaths.
        let shelf_db = -12.0 * s.smooth * (1.0 - self.voiced_amount);
        // Quantise to 0.25 dB so coefficients are only recomputed on change.
        shelf.set_gain((shelf_db * 4.0).round() / 4.0);
        y = shelf.process(y);
        y = compressor.process(y, &s.compressor);
        y *= self.output_gain;
        if s.limiter {
            y = limiter.process(y, s.limiter_db);
        }
        y
    }

    pub fn process_block(&mut self, samples: &mut [f32]) {
        for x in samples {
            *x = self.process_sample(*x);
        }
    }
}
