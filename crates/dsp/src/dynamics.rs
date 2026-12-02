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
    /// The default: the compressor the reference's saved state lists, gentle
    /// and slow, so the level still moves from syllable to syllable. It is
    /// what the user's sets run on. Its +2 dB makeup is in the default
    /// output gain instead (`Settings::default`): one gain fewer to set.
    pub const GENTLE: Self =
        Self { threshold_db: -19.0, ratio: 1.5, attack_ms: 141.0, release_ms: 345.0, makeup_db: 0.0 };
    /// Denser, opt-in: fitted to the reference's renders of the user's takes
    /// (output level per input level, per 20 ms window). The gentle numbers
    /// in this compressor barely touch syllable-scale level changes, which
    /// the reference evens out on loud takes; this faster, high-threshold
    /// compressor with +1 dB makeup (1 dB less than the gentle one's, now in
    /// the output gain) lands 0.1-0.6 dB closer on every take.
    pub const PUNCHY: Self =
        Self { threshold_db: -6.0, ratio: 5.0, attack_ms: 20.0, release_ms: 80.0, makeup_db: 0.0 };
    pub const OFF: Self = Self { ratio: 1.0, makeup_db: 0.0, ..Self::GENTLE };
}

pub struct Compressor {
    sample_rate: f32,
    /// The attack and release times the coefficients were made for.
    times: (f32, f32),
    attack: f32,
    release: f32,
    /// Smoothed gain reduction in dB (>= 0).
    reduction: f32,
    /// The makeup gain as a factor, for the makeup in dB it was made from.
    makeup: (f32, f32),
    /// For the threshold it was made from: an input level safely below the
    /// knee, under which the target reduction is zero without taking a
    /// logarithm.
    below_knee: (f32, f32),
}

impl Compressor {
    pub fn new(sample_rate: f32) -> Self {
        Self {
            sample_rate,
            times: (0.0, 0.0),
            attack: 0.0,
            release: 0.0,
            reduction: 0.0,
            makeup: (f32::NAN, 1.0),
            below_knee: (f32::NAN, 0.0),
        }
    }

    pub fn reset(&mut self) {
        self.reduction = 0.0;
    }

    #[inline]
    pub fn process(&mut self, x: f32, s: &CompressorSettings) -> f32 {
        // Conversions from dB are cached for the settings they were made
        // for, so the result is the same as converting on every sample.
        if self.makeup.0 != s.makeup_db {
            self.makeup = (s.makeup_db, db_to_lin(s.makeup_db));
        }
        let makeup = self.makeup.1;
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
        if self.below_knee.0 != s.threshold_db {
            // 1 % under the knee's foot: far outside any rounding of the
            // logarithm, so these samples would get a zero target anyway.
            self.below_knee = (s.threshold_db, db_to_lin(s.threshold_db - knee / 2.0) * 0.99);
        }
        let target = if x.abs() < self.below_knee.1 {
            0.0
        } else {
            let slope = 1.0 - 1.0 / s.ratio;
            let over = lin_to_db(x.abs()) - s.threshold_db;
            if over <= -knee / 2.0 {
                0.0
            } else if over >= knee / 2.0 {
                over * slope
            } else {
                slope * (over + knee / 2.0).powi(2) / (2.0 * knee)
            }
        };
        let c = if target > self.reduction { self.attack } else { self.release };
        self.reduction = target + c * (self.reduction - target);
        if self.reduction == 0.0 {
            // db_to_lin(-0.0) is exactly 1
            return x * makeup;
        }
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

#[cfg(test)]
mod tests {
    use super::*;

    /// RMS of the last second of a sine at `rms_db` dBFS RMS, after two
    /// seconds through a compressor with the given settings.
    fn settled_rms_db(rms_db: f32, s: &CompressorSettings) -> f32 {
        let sr = 48_000.0;
        let amp = db_to_lin(rms_db) * 2f32.sqrt();
        let mut c = Compressor::new(sr);
        let n = 3 * sr as usize;
        let mut sum = 0.0f64;
        for i in 0..n {
            let x = amp * (std::f32::consts::TAU * 220.0 * i as f32 / sr).sin();
            let y = c.process(x, s);
            if i >= 2 * sr as usize {
                sum += (y as f64).powi(2);
            }
        }
        10.0 * (sum / sr as f64).log10() as f32
    }

    #[test]
    fn steady_tone_settles_on_the_static_curve_with_slow_times() {
        // 10 dB over the threshold at 2:1 leaves 5 dB over it, whatever the
        // attack and release: they set how fast it gets there, not where.
        let s = CompressorSettings { threshold_db: -20.0, ratio: 2.0, attack_ms: 141.0, release_ms: 345.0, makeup_db: 0.0 };
        let out = settled_rms_db(-10.0, &s);
        assert!((out - -15.0).abs() < 0.5, "settled at {out:.2} dBFS RMS, want -15");
    }

    #[test]
    fn tone_under_the_threshold_is_untouched() {
        let s = CompressorSettings { threshold_db: -20.0, ratio: 4.0, makeup_db: 0.0, ..CompressorSettings::GENTLE };
        let out = settled_rms_db(-30.0, &s);
        assert!((out - -30.0).abs() < 0.2, "settled at {out:.2} dBFS RMS, want -30");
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
