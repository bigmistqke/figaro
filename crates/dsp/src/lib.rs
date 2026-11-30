//! Snaptune DSP core. Knows nothing about plugin formats or GUIs: feed it
//! mono samples and settings, get processed samples back.

pub mod dynamics;
pub mod pitch;
pub mod scale;
pub mod shifter;
pub mod tone;

pub use scale::{Scale, TuneParams};

use dynamics::{Compressor, Expander, Limiter};
use pitch::PitchDetector;
use scale::{freq_to_midi, midi_to_freq, NoteTracker};
use shifter::Shifter;
use tone::{HighShelf, Reverb};

pub const MIN_FREQ: f32 = 60.0;
pub const MAX_FREQ: f32 = 1000.0;

#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Settings {
    /// Pitch class of the key, 0 = C ... 11 = B.
    pub key: u8,
    pub scale: Scale,
    /// 0 = instant robotic snap.
    pub retune_ms: f32,
    /// Naturalness macro, 0..=1: adds to humanize, flex and vibrato.
    pub naturalness: f32,
    pub humanize: f32,
    pub flex: f32,
    pub vibrato: f32,

    /// 0..=1 dry/wet.
    pub mix: f32,
    /// Downward-expander threshold in dBFS; <= -100 turns the gate off.
    pub gate_db: f32,
    /// 0..=1: high-shelf cut above ~3.5 kHz, up to -12 dB.
    pub smooth: f32,
    /// 0..=1 compressor amount.
    pub compress: f32,
    /// 0..=1 reverb send.
    pub reverb: f32,
    /// 0..=1 reverb room size.
    pub room: f32,
    pub output_gain_db: f32,
    pub limiter: bool,
}

impl Settings {
    /// Effective tuning parameters, with the naturalness macro applied.
    pub fn tune_params(&self) -> TuneParams {
        let n = self.naturalness;
        TuneParams {
            key: self.key,
            scale: self.scale,
            retune_ms: self.retune_ms,
            humanize: (self.humanize + n).min(1.0),
            flex: (self.flex + 0.5 * n).min(1.0),
            vibrato: (self.vibrato + n).min(1.0),
        }
    }

    /// Everything after the tuner switched off: plain pitch correction.
    pub fn bypass_tone(self) -> Self {
        Self { gate_db: -120.0, smooth: 0.0, compress: 0.0, reverb: 0.0, output_gain_db: 0.0, limiter: false, ..self }
    }
}

impl Default for Settings {
    /// Reference-like defaults: hard snap, smoothed top end, soft gate, light
    /// compression and a touch of room.
    fn default() -> Self {
        Self {
            key: 0,
            scale: Scale::Chromatic,
            retune_ms: 0.0,
            naturalness: 0.0,
            humanize: 0.0,
            flex: 0.0,
            vibrato: 0.0,
            mix: 1.0,
            gate_db: -55.0,
            smooth: 0.8,
            compress: 0.3,
            reverb: 0.05,
            room: 0.62,
            output_gain_db: 3.0,
            limiter: true,
        }
    }
}

/// What the engine is currently doing; handy for a future pitch display.
#[derive(Clone, Copy, Debug, Default, PartialEq)]
pub struct Status {
    pub detected_freq: Option<f32>,
    pub target_note: Option<i32>,
}

pub struct Engine {
    sample_rate: f32,
    settings: Settings,
    detector: PitchDetector,
    tracker: NoteTracker,
    shifter: Shifter,
    compressor: Compressor,
    expander: Expander,
    shelf: HighShelf,
    reverb: Reverb,
    limiter: Limiter,
    hop: usize,
    hop_counter: usize,
    status: Status,
    /// Voicing decision per analysis hop, delayed to line up with the
    /// output (which is `latency` samples behind the analysis).
    voicing: Vec<bool>,
    voicing_pos: usize,
    /// Smoothed 0..1 voicing at the output, drives the "smooth" shelf.
    voiced_amount: f32,
    voiced_coef: f32,
    output_gain: f32,
}

impl Engine {
    pub fn new(sample_rate: f32) -> Self {
        let detector = PitchDetector::new(sample_rate, MIN_FREQ, MAX_FREQ);
        let shifter = Shifter::new(sample_rate, detector.max_period());
        // ~5 ms analysis hop.
        let hop = ((sample_rate * 0.005) as usize).max(1);
        let latency = shifter.latency();
        Self {
            sample_rate,
            settings: Settings::default(),
            tracker: NoteTracker::new(),
            shifter,
            detector,
            compressor: Compressor::new(sample_rate),
            expander: Expander::new(sample_rate),
            shelf: HighShelf::new(sample_rate, 3500.0),
            reverb: Reverb::new(sample_rate),
            limiter: Limiter::new(sample_rate, -1.0),
            hop,
            hop_counter: 0,
            status: Status::default(),
            voicing: vec![false; latency / hop + 1],
            voicing_pos: 0,
            voiced_amount: 0.0,
            voiced_coef: (-1.0 / (sample_rate * 0.015)).exp(),
            output_gain: 1.0,
        }
    }

    pub fn latency(&self) -> usize {
        self.shifter.latency()
    }

    pub fn status(&self) -> Status {
        self.status
    }

    pub fn set_settings(&mut self, settings: Settings) {
        self.settings = settings;
        self.output_gain = 10f32.powf(settings.output_gain_db / 20.0);
    }

    pub fn reset(&mut self) {
        self.detector.reset();
        self.tracker.reset();
        self.shifter.reset();
        self.compressor.reset();
        self.expander.reset();
        self.shelf.reset();
        self.reverb.reset();
        self.limiter.reset();
        self.hop_counter = 0;
        self.status = Status::default();
        self.voicing.fill(false);
        self.voiced_amount = 0.0;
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
        self.voicing[self.voicing_pos] = estimate.is_some();
        self.voicing_pos = (self.voicing_pos + 1) % self.voicing.len();
        self.status = Status {
            detected_freq: estimate.map(|e| e.freq),
            target_note: self.tracker.current_note(),
        };
    }

    #[inline]
    pub fn process_sample(&mut self, x: f32) -> f32 {
        self.detector.push(x);
        self.hop_counter += 1;
        if self.hop_counter >= self.hop {
            self.hop_counter = 0;
            self.analyse();
        }

        let wet = self.shifter.process(x);
        let dry = self.shifter.delayed_dry();
        let s = self.settings;
        let mut y = dry + (wet - dry) * s.mix;
        y = self.expander.process(y, s.gate_db, 2.0);
        // Smooth only voiced sound, like the reference's harmonic resynthesis:
        // consonants and breaths keep their top end. The oldest entry in
        // the voicing ring is the hop that lines up with this output sample.
        let voiced = self.voicing[self.voicing_pos] as u8 as f32;
        self.voiced_amount = voiced + self.voiced_coef * (self.voiced_amount - voiced);
        let shelf_db = -12.0 * s.smooth * self.voiced_amount;
        // Quantise to 0.25 dB so coefficients are only recomputed on change.
        self.shelf.set_gain((shelf_db * 4.0).round() / 4.0);
        y = self.shelf.process(y);
        y = self.compressor.process(y, s.compress);
        if s.reverb > 0.0 {
            y += s.reverb * self.reverb.process(y, s.room, 0.8);
        }
        y *= self.output_gain;
        if s.limiter {
            y = self.limiter.process(y);
        }
        y
    }

    pub fn process_block(&mut self, samples: &mut [f32]) {
        for x in samples {
            *x = self.process_sample(*x);
        }
    }
}
