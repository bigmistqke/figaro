//! Post-processing dynamics: a compressor, a downward expander and a peak
//! limiter.

#[inline]
fn db_to_lin(db: f32) -> f32 {
    10f32.powf(db / 20.0)
}

#[inline]
fn lin_to_db(x: f32) -> f32 {
    20.0 * x.max(1e-9).log10()
}

fn coef(sample_rate: f32, ms: f32) -> f32 {
    (-1.0 / (sample_rate * ms * 0.001)).exp()
}

/// How the compressor works: a gain computer with a 6 dB soft knee, its
/// gain reduction smoothed by attack and release times.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct CompressorSettings {
    /// Level above which the gain is reduced, in dBFS.
    pub threshold_db: f32,
    /// Input dB over the threshold per output dB; 1 is off.
    pub ratio: f32,
    pub attack_ms: f32,
    pub release_ms: f32,
    /// Gain after compression, in dB.
    pub makeup_db: f32,
}

impl CompressorSettings {
    /// The reference's mastering compressor, from its saved state: gentle and slow.
    pub const REFERENCE: Self =
        Self { threshold_db: -19.0, ratio: 1.5, attack_ms: 141.0, release_ms: 345.0, makeup_db: 2.0 };
    pub const OFF: Self = Self { ratio: 1.0, makeup_db: 0.0, ..Self::REFERENCE };
}

pub struct Compressor {
    sample_rate: f32,
    /// The attack and release times the coefficients were made for.
    times: (f32, f32),
    attack: f32,
    release: f32,
    /// Smoothed gain reduction in dB (>= 0).
    reduction: f32,
}

impl Compressor {
    pub fn new(sample_rate: f32) -> Self {
        Self { sample_rate, times: (0.0, 0.0), attack: 0.0, release: 0.0, reduction: 0.0 }
    }

    pub fn reset(&mut self) {
        self.reduction = 0.0;
    }

    #[inline]
    pub fn process(&mut self, x: f32, s: &CompressorSettings) -> f32 {
        let makeup = db_to_lin(s.makeup_db);
        if s.ratio <= 1.0 {
            self.reduction = 0.0;
            return x * makeup;
        }
        if self.times != (s.attack_ms, s.release_ms) {
            self.times = (s.attack_ms, s.release_ms);
            self.attack = coef(self.sample_rate, s.attack_ms.max(0.01));
            self.release = coef(self.sample_rate, s.release_ms.max(0.01));
        }
        let knee = 6.0;
        let slope = 1.0 - 1.0 / s.ratio;
        let over = lin_to_db(x.abs()) - s.threshold_db;
        let target = if over <= -knee / 2.0 {
            0.0
        } else if over >= knee / 2.0 {
            over * slope
        } else {
            slope * (over + knee / 2.0).powi(2) / (2.0 * knee)
        };
        let c = if target > self.reduction { self.attack } else { self.release };
        self.reduction = target + c * (self.reduction - target);
        x * makeup * db_to_lin(-self.reduction)
    }
}

/// Downward expander / soft noise gate: below the threshold, every dB the
/// signal drops is turned into `ratio` dB (the reference's default is 2:1).
/// Pushes breaths, room noise and bleed down without a hard on/off gate.
pub struct Expander {
    attack: f32,
    release: f32,
    envelope_db: f32,
}

impl Expander {
    pub fn new(sample_rate: f32) -> Self {
        Self { attack: coef(sample_rate, 1.0), release: coef(sample_rate, 80.0), envelope_db: -120.0 }
    }

    pub fn reset(&mut self) {
        self.envelope_db = -120.0;
    }

    #[inline]
    pub fn process(&mut self, x: f32, threshold_db: f32, ratio: f32) -> f32 {
        let level = lin_to_db(x.abs());
        let c = if level > self.envelope_db { self.attack } else { self.release };
        self.envelope_db = level + c * (self.envelope_db - level);
        if threshold_db <= -100.0 || self.envelope_db >= threshold_db {
            return x;
        }
        let reduction = ((threshold_db - self.envelope_db) * (ratio - 1.0)).min(60.0);
        x * db_to_lin(-reduction)
    }
}

/// Instant-attack peak limiter: output never exceeds the ceiling.
pub struct Limiter {
    release: f32,
    gain: f32,
}

impl Limiter {
    pub fn new(sample_rate: f32) -> Self {
        Self { release: coef(sample_rate, 60.0), gain: 1.0 }
    }

    pub fn reset(&mut self) {
        self.gain = 1.0;
    }

    #[inline]
    pub fn process(&mut self, x: f32, ceiling_db: f32) -> f32 {
        let a = x.abs();
        let ceiling = db_to_lin(ceiling_db);
        let target = if a > ceiling { ceiling / a } else { 1.0 };
        if target < self.gain {
            self.gain = target;
        } else {
            self.gain = target + self.release * (self.gain - target);
        }
        x * self.gain
    }
}
