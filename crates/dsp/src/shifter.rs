//! Streaming TD-PSOLA pitch shifter.
//!
//! Output pulses are spaced by the *target* period, so the output pitch is
//! exactly the target note no matter how accurate the detector was. Each
//! pulse is a two-period, Hann-windowed grain cut from the input around an
//! analysis mark; marks advance through the input by the *detected* period,
//! which keeps consecutive grains phase-aligned. Cutting grains at the input
//! period also keeps the spectral envelope, so formants are preserved.
//!
//! Time is measured in input samples. The synthesised signal `y` is emitted
//! `latency` samples late, which gives every grain time to be fully written.

/// Interpolator length and resolution (fractional positions per sample).
const TAPS: usize = 8;
const PHASES: usize = 512;

/// Lanczos (a = TAPS/2) weights for every fractional phase 0..=PHASES,
/// each row normalised to sum to one so DC passes unchanged.
fn interpolation_table() -> Vec<f32> {
    let a = (TAPS / 2) as f64;
    let sinc = |x: f64| if x.abs() < 1e-9 { 1.0 } else { (std::f64::consts::PI * x).sin() / (std::f64::consts::PI * x) };
    let mut table = Vec::with_capacity((PHASES + 1) * TAPS);
    for p in 0..=PHASES {
        let frac = p as f64 / PHASES as f64;
        // Tap k sits at offset (k - TAPS/2 + 1) from floor(pos).
        let row: Vec<f64> = (0..TAPS)
            .map(|k| {
                let x = k as f64 - a + 1.0 - frac;
                if x.abs() >= a { 0.0 } else { sinc(x) * sinc(x / a) }
            })
            .collect();
        let sum: f64 = row.iter().sum();
        table.extend(row.iter().map(|w| (w / sum) as f32));
    }
    table
}

pub struct Shifter {
    interp: Vec<f32>,
    mask: usize,
    input: Vec<f32>,
    output: Vec<f32>,
    /// Number of input samples received so far.
    n: i64,
    latency: usize,
    /// Pulses are only placed this many samples behind the newest input,
    /// so the pitch estimate in force describes the audio around the
    /// pulse rather than audio that is already in the past.
    lookahead: usize,
    max_lookahead: usize,
    base_latency: usize,
    max_period: f32,

    /// Centre of the next output pulse.
    pulse: f64,
    /// Current analysis mark in the input.
    mark: f64,

    voiced: bool,
    period_in: f32,
    period_out: f32,
    /// Grain spacing used for unvoiced input (plain overlap-add, ratio 1).
    unvoiced_period: f32,

    /// Scratch for `match_near`: the waveform around the previous mark, and
    /// the stretch every candidate reads from. Sized for the longest period.
    reference: Vec<f32>,
    window: Vec<f32>,
}

impl Shifter {
    /// Buffers are sized for `max_lookahead`, so the lookahead can later be
    /// changed with [`Shifter::set_lookahead`] without allocating.
    pub fn new(sample_rate: f32, max_period: usize, lookahead: usize, max_lookahead: usize) -> Self {
        let base_latency = 2 * max_period + 8;
        let lookahead = lookahead.min(max_lookahead);
        let latency = base_latency + lookahead;
        let size = (4 * (base_latency + max_lookahead)).next_power_of_two();
        let unvoiced_period = (sample_rate * 0.005).round();
        Self {
            interp: interpolation_table(),
            mask: size - 1,
            input: vec![0.0; size],
            output: vec![0.0; size],
            n: 0,
            latency,
            lookahead,
            max_lookahead,
            base_latency,
            max_period: max_period as f32,
            pulse: 0.0,
            mark: 0.0,
            voiced: false,
            period_in: unvoiced_period,
            period_out: unvoiced_period,
            unvoiced_period,
            // len <= max_period/2 + 1 (periods are clamped to max_period),
            // half <= max_period/4: n = 2*len+1, span = 2*half + 2 + n + 1.
            reference: vec![0.0; max_period + 4],
            window: vec![0.0; 2 * max_period + 16],
        }
    }

    pub fn latency(&self) -> usize {
        self.latency
    }

    /// Change the lookahead (and so the latency). Clears the buffers, so it
    /// causes a short dropout; meant for setup changes, not automation.
    /// Returns whether anything changed.
    pub fn set_lookahead(&mut self, lookahead: usize) -> bool {
        let lookahead = lookahead.min(self.max_lookahead);
        if lookahead == self.lookahead {
            return false;
        }
        self.lookahead = lookahead;
        self.latency = self.base_latency + lookahead;
        self.reset();
        true
    }

    pub fn reset(&mut self) {
        self.input.fill(0.0);
        self.output.fill(0.0);
        self.n = 0;
        self.pulse = 0.0;
        self.mark = 0.0;
        self.voiced = false;
        self.period_in = self.unvoiced_period;
        self.period_out = self.unvoiced_period;
    }

    /// `Some((detected_period, target_period))` in samples, or `None` for
    /// unvoiced input, which is passed through unchanged.
    pub fn set_pitch(&mut self, periods: Option<(f32, f32)>) {
        match periods {
            Some((p_in, p_out)) => {
                let p_in = p_in.clamp(2.0, self.max_period);
                // PSOLA breaks down past an octave either way.
                let p_out = p_out.clamp(p_in * 0.5, (p_in * 2.0).min(self.max_period));
                if !self.voiced {
                    self.mark = self.pulse;
                }
                self.voiced = true;
                self.period_in = p_in;
                self.period_out = p_out;
            }
            None => {
                self.voiced = false;
                self.period_in = self.unvoiced_period;
                self.period_out = self.unvoiced_period;
            }
        }
    }

    /// Input sample delayed by the shifter latency, for dry/wet mixing.
    #[inline]
    pub fn delayed_dry(&self) -> f32 {
        self.input[((self.n - 1 - self.latency as i64) as usize) & self.mask]
    }

    #[inline]
    /// Input at a fractional position, by 8-tap windowed-sinc (Lanczos)
    /// interpolation from a precomputed table. Simpler interpolators act as
    /// low-pass filters: linear dulls the top end of every grain by about
    /// 1.5 dB, cubic by about 0.5 dB.
    fn read_input(&self, pos: f64) -> f32 {
        let i = pos.floor();
        let phase = (((pos - i) * PHASES as f64).round() as usize).min(PHASES);
        let base = i as i64 - (TAPS / 2) as i64 + 1;
        let weights = &self.interp[phase * TAPS..(phase + 1) * TAPS];
        let mut acc = 0.0;
        for (k, w) in weights.iter().enumerate() {
            acc += w * self.input[((base + k as i64) as usize) & self.mask];
        }
        acc
    }

    /// Position of the largest input sample within `centre ± half`.
    fn peak_near(&self, centre: f64, half: f64) -> f64 {
        let lo = (centre - half).ceil() as i64;
        let hi = (centre + half).floor() as i64;
        let mut best = centre.round() as i64;
        let mut best_v = f32::NEG_INFINITY;
        for i in lo..=hi {
            let v = self.input[(i as usize) & self.mask];
            if v > best_v {
                best_v = v;
                best = i;
            }
        }
        best as f64
    }

    /// Position within `centre ± half` whose surrounding waveform best
    /// matches the waveform around `prev` (normalised cross-correlation).
    /// Tracks the same point of the cycle far more stably than peak picking.
    ///
    /// The hot spot of the shifter: about half a period of candidates, each a
    /// sum over a period. The waveforms are copied out of the ring buffer
    /// first, so the sums read contiguous memory, and four candidates are
    /// summed side by side so the processor can overlap them. Each sum still
    /// adds in the same order, so the result is exactly what one at a time
    /// gives.
    fn match_near(&mut self, prev: f64, centre: f64, half: f64, period: f64) -> f64 {
        let len = (period * 0.5).round().max(4.0) as i64;
        let p = prev.round() as i64;
        let lo = (centre - half).ceil() as i64;
        let hi = (centre + half).floor() as i64;
        let n = (2 * len + 1) as usize;
        // Candidates lo-1..=hi+1 (the ends for the parabolic fit), each
        // reading `n` samples from c-len.
        let first = lo - 1 - len;
        let span = (hi + 1 + len - first + 1) as usize;
        for k in 0..n {
            self.reference[k] = self.input[((p - len + k as i64) as usize) & self.mask];
        }
        for j in 0..span {
            self.window[j] = self.input[((first + j as i64) as usize) & self.mask];
        }
        let (reference, window) = (&self.reference[..n], &self.window[..span]);
        let offset = |c: i64| (c - len - first) as usize;
        let score = |c: i64| {
            let y = &window[offset(c)..offset(c) + n];
            let (mut dot, mut energy) = (0.0f32, 1e-12f32);
            for k in 0..n {
                dot += reference[k] * y[k];
                energy += y[k] * y[k];
            }
            dot / energy.sqrt()
        };
        let mut best = centre.round() as i64;
        let mut best_score = f32::NEG_INFINITY;
        let mut consider = |c: i64, s: f32| {
            if s > best_score {
                best_score = s;
                best = c;
            }
        };
        let mut c = lo;
        while c + 3 <= hi {
            let o = offset(c);
            let (y0, y1, y2, y3) =
                (&window[o..o + n], &window[o + 1..o + 1 + n], &window[o + 2..o + 2 + n], &window[o + 3..o + 3 + n]);
            let mut dot = [0.0f32; 4];
            let mut energy = [1e-12f32; 4];
            for k in 0..n {
                let r = reference[k];
                dot[0] += r * y0[k];
                energy[0] += y0[k] * y0[k];
                dot[1] += r * y1[k];
                energy[1] += y1[k] * y1[k];
                dot[2] += r * y2[k];
                energy[2] += y2[k] * y2[k];
                dot[3] += r * y3[k];
                energy[3] += y3[k] * y3[k];
            }
            for j in 0..4 {
                consider(c + j as i64, dot[j] / energy[j].sqrt());
            }
            c += 4;
        }
        while c <= hi {
            consider(c, score(c));
            c += 1;
        }
        // Parabolic interpolation for a sub-sample position.
        let (a, b) = (score(best - 1), score(best + 1));
        let denom = a - 2.0 * best_score + b;
        let shift = if denom < -1e-9 { (0.5 * (a - b) / denom).clamp(-0.5, 0.5) } else { 0.0 };
        // Keep the fractional part of `prev` so marks don't drift to integers.
        best as f64 + shift as f64 + (prev - p as f64)
    }

    pub fn process(&mut self, x: f32) -> f32 {
        self.input[(self.n as usize) & self.mask] = x;
        self.n += 1;
        let newest = (self.n - 1 - self.lookahead as i64) as f64;

        loop {
            let p_in = self.period_in as f64;
            // The grain needs input up to mark + p_in (+TAPS/2 for the
            // interpolator), and mark <= pulse.
            if self.pulse + p_in + (TAPS / 2) as f64 > newest {
                break;
            }

            if self.voiced {
                // Step the mark epoch-by-epoch: predict one period ahead,
                // then move to where the waveform best matches the previous
                // mark, so each grain is centred on the same point of the
                // glottal cycle. Only advance while the search window stays
                // at or before the pulse (later input may not exist yet).
                let half = 0.25 * p_in;
                while self.mark + p_in + half <= self.pulse {
                    self.mark = self.match_near(self.mark, self.mark + p_in, half, p_in);
                }
                if self.mark < self.pulse - 1.5 * p_in {
                    // Lost track (e.g. a big period change): re-anchor.
                    self.mark = self.peak_near(self.pulse - half, half);
                }
            } else {
                self.mark = self.pulse;
            }

            let start = (self.pulse - p_in).ceil() as i64;
            let end = (self.pulse + p_in).floor() as i64;
            let scale = std::f64::consts::PI / p_in;
            for i in start..=end {
                let t = i as f64 - self.pulse;
                let w = (0.5 + 0.5 * (t * scale).cos()) as f32;
                let s = self.read_input(self.mark + t);
                self.output[(i as usize) & self.mask] += w * s;
            }

            self.pulse += if self.voiced { self.period_out as f64 } else { p_in };
        }

        let idx = ((self.n - 1 - self.latency as i64) as usize) & self.mask;
        let y = self.output[idx];
        self.output[idx] = 0.0;
        y
    }
}
