//! Post-processing dynamics: a one-knob compressor and a peak limiter.
//! These are a first guess at the reference's "glued, loud" sound; tune them
//! against reference renders.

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

pub struct Compressor {
    attack: f32,
    release: f32,
    /// Smoothed gain reduction in dB (>= 0).
    reduction: f32,
}

impl Compressor {
    pub fn new(sample_rate: f32) -> Self {
        Self { attack: coef(sample_rate, 3.0), release: coef(sample_rate, 120.0), reduction: 0.0 }
    }

    pub fn reset(&mut self) {
        self.reduction = 0.0;
    }

    /// `amount` in 0..=1 sweeps threshold, ratio and make-up gain together.
    #[inline]
    pub fn process(&mut self, x: f32, amount: f32) -> f32 {
        if amount <= 0.0 {
            self.reduction = 0.0;
            return x;
        }
        let threshold = -6.0 - 24.0 * amount;
        let ratio = 1.0 + 7.0 * amount;
        let knee = 6.0;
        let slope = 1.0 - 1.0 / ratio;

        let over = lin_to_db(x.abs()) - threshold;
        let target = if over <= -knee / 2.0 {
            0.0
        } else if over >= knee / 2.0 {
            over * slope
        } else {
            slope * (over + knee / 2.0).powi(2) / (2.0 * knee)
        };
        let c = if target > self.reduction { self.attack } else { self.release };
        self.reduction = target + c * (self.reduction - target);

        let makeup = -threshold * slope * 0.5;
        x * db_to_lin(makeup - self.reduction)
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
    ceiling: f32,
}

impl Limiter {
    pub fn new(sample_rate: f32, ceiling_db: f32) -> Self {
        Self { release: coef(sample_rate, 60.0), gain: 1.0, ceiling: db_to_lin(ceiling_db) }
    }

    pub fn reset(&mut self) {
        self.gain = 1.0;
    }

    #[inline]
    pub fn process(&mut self, x: f32) -> f32 {
        let a = x.abs();
        let target = if a > self.ceiling { self.ceiling / a } else { 1.0 };
        if target < self.gain {
            self.gain = target;
        } else {
            self.gain = target + self.release * (self.gain - target);
        }
        x * self.gain
    }
}
