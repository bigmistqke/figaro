//! Harmonic resynthesis ("vocoder" mode), modelled on the reference.
//!
//! Every `hop` samples, the harmonics of the voice are measured with an FFT
//! whose window spans about four glottal cycles: the phase of each harmonic
//! of the detected pitch, and its level as the total energy within half a
//! harmonic spacing either side, so the breath around each harmonic is
//! folded into it and a band keeps its loudness while coming out cleaner. The voice is then rebuilt as a bank of
//! perfectly steady sine waves at harmonics of the *target* pitch. The level
//! of each new harmonic is read off the measured spectral envelope at its
//! new frequency, so formants stay where they were; its phase relative to
//! the fundamental is kept, so the waveform keeps its shape.
//!
//! Only harmonics below `cutoff` are rebuilt. Above it the original voice
//! passes through a high-pass filter, so the top end keeps its breath and
//! air, as the reference's does. The two halves are power complementary: a
//! fourth-order Butterworth high-pass on the original, and the matching
//! low-pass magnitude applied to the rebuilt harmonics. Unpitched sound
//! passes through dry, with a short crossfade.
//!
//! Between frames, each harmonic's level and phase are interpolated
//! separately (the phase the shorter way round): interpolating complex
//! amplitudes would dip the level whenever a harmonic's phase moves.
//!
//! Time is measured in input samples. The output is `latency` samples late;
//! the analysis window must fit in that delay (see [`Resynth::new`]).

use realfft::num_complex::Complex;
use realfft::{RealFftPlanner, RealToComplex};
use std::sync::Arc;

/// Most harmonics synthesised at once (the reference's "maxSinusoids" is 128).
const MAX_HARMONICS: usize = 128;
/// Pitch points remembered for looking up the pitch at an analysis time.
const HISTORY: usize = 512;
/// Shortest stretch of detected pitch, in seconds, that is rebuilt from harmonics.
const MIN_RUN: f32 = 0.025;

#[derive(Clone, Copy, Default)]
struct PitchPoint {
    /// Input time the estimate describes (centre of the detector window).
    time: i64,
    /// Detected and target fundamental in Hz; `f_in == 0` means unvoiced.
    f_in: f32,
    f_out: f32,
}

/// One analysis frame, ready to synthesise.
#[derive(Clone, Default)]
struct Frame {
    voiced: bool,
    f_out: f32,
    /// Amplitude and phase relative to the fundamental, per harmonic
    /// (index 0 = fundamental). Kept apart so that between frames level and
    /// phase can be interpolated separately: interpolating complex values
    /// would dip the level whenever a harmonic's phase moves.
    amps: Vec<f32>,
    phases: Vec<f32>,
    /// How many harmonics are rebuilt: `amps` is above zero for exactly
    /// these, and zero beyond.
    harmonics: usize,
}

impl Frame {
    /// Back to silence, keeping the buffers (no allocation).
    fn clear(&mut self) {
        self.amps[..self.harmonics].fill(0.0);
        self.phases[..self.harmonics].fill(0.0);
        self.voiced = false;
        self.f_out = 0.0;
        self.harmonics = 0;
    }

    fn silent() -> Self {
        Self { voiced: false, f_out: 0.0, amps: vec![0.0; MAX_HARMONICS], phases: vec![0.0; MAX_HARMONICS], harmonics: 0 }
    }
}

/// Second-order section (transposed direct form II).
#[derive(Clone, Copy, Default)]
struct Biquad {
    b: [f32; 3],
    a: [f32; 2],
    z: [f32; 2],
}

impl Biquad {
    fn highpass(sample_rate: f32, freq: f32, q: f32) -> Self {
        let w = std::f32::consts::TAU * freq / sample_rate;
        let (sin, cos) = w.sin_cos();
        let alpha = sin / (2.0 * q);
        let a0 = 1.0 + alpha;
        let b0 = (1.0 + cos) / 2.0 / a0;
        Self { b: [b0, -2.0 * b0, b0], a: [-2.0 * cos / a0, (1.0 - alpha) / a0], z: [0.0; 2] }
    }

    #[inline]
    fn process(&mut self, x: f32) -> f32 {
        let y = self.b[0] * x + self.z[0];
        self.z[0] = self.b[1] * x - self.a[0] * y + self.z[1];
        self.z[1] = self.b[2] * x - self.a[1] * y;
        y
    }
}

pub struct Resynth {
    sample_rate: f32,
    mask: usize,
    input: Vec<f32>,
    /// Number of input samples received so far.
    n: i64,
    latency: usize,
    max_latency: usize,
    hop: usize,
    /// The hop at High detail (about 3 ms), and the one asked for, which
    /// takes over at the next frame boundary so no frame is cut short.
    base_hop: usize,
    wanted_hop: usize,
    /// Samples since the current frame started.
    frame_pos: usize,
    cutoff: f32,

    history: Vec<PitchPoint>,
    history_pos: usize,

    fft_len: usize,
    fft: Arc<dyn RealToComplex<f32>>,
    fft_in: Vec<f32>,
    /// The analysis window for the last length used, and that length.
    hann: Vec<f32>,
    hann_len: usize,
    spectrum: Vec<Complex<f32>>,
    scratch: Vec<Complex<f32>>,
    /// Measured harmonics of the input: (frequency Hz, level dB, phase rad).
    measured: Vec<(f32, f32, f32)>,

    current: Frame,
    next: Frame,
    /// Fundamental phase in cycles.
    phase: f64,
    /// Per harmonic, for the current frame: unit phasor of the relative
    /// phase, and the rotation that sweeps it to the next frame's phase
    /// over one hop (the shorter way round).
    /// Real and imaginary parts apart, so the sine bank can work on four
    /// harmonics at once with vector instructions.
    rel_re: Vec<f32>,
    rel_im: Vec<f32>,
    step_re: Vec<f32>,
    step_im: Vec<f32>,
    highpass: [Biquad; 2],
    voiced_amount: f32,
    voiced_coef: f32,
}

impl Resynth {
    /// Buffers are sized for `max_latency`; [`Resynth::set_latency`] can
    /// later choose any latency up to it without allocating.
    pub fn new(sample_rate: f32, latency: usize, max_latency: usize) -> Self {
        let size = (4 * max_latency + 8192).next_power_of_two();
        let fft_len = if sample_rate > 50_000.0 { 8192 } else { 4096 };
        let fft = RealFftPlanner::<f32>::new().plan_fft_forward(fft_len);
        let cutoff = 4000.0;
        // Fourth-order Butterworth = two sections with these Qs.
        let highpass = [
            Biquad::highpass(sample_rate, cutoff, 0.541_196_1),
            Biquad::highpass(sample_rate, cutoff, 1.306_563),
        ];
        Self {
            sample_rate,
            mask: size - 1,
            input: vec![0.0; size],
            n: 0,
            latency: latency.min(max_latency),
            max_latency,
            hop: ((sample_rate / 344.0) as usize).max(16),
            base_hop: ((sample_rate / 344.0) as usize).max(16),
            wanted_hop: ((sample_rate / 344.0) as usize).max(16),
            frame_pos: 0,
            cutoff,
            history: vec![PitchPoint::default(); HISTORY],
            history_pos: 0,
            fft_len,
            fft_in: fft.make_input_vec(),
            hann: vec![0.0; fft_len],
            hann_len: 0,
            spectrum: fft.make_output_vec(),
            scratch: fft.make_scratch_vec(),
            fft,
            measured: Vec::with_capacity(MAX_HARMONICS * 2),
            current: Frame::silent(),
            next: Frame::silent(),
            phase: 0.0,
            rel_re: vec![1.0; MAX_HARMONICS],
            rel_im: vec![0.0; MAX_HARMONICS],
            step_re: vec![1.0; MAX_HARMONICS],
            step_im: vec![0.0; MAX_HARMONICS],
            highpass,
            voiced_amount: 0.0,
            voiced_coef: (-1.0 / (sample_rate * 0.005)).exp(),
        }
    }

    pub fn latency(&self) -> usize {
        self.latency
    }

    /// Measure every `factor` High-detail hops (1, 2 or 4).
    pub fn set_hop_factor(&mut self, factor: usize) {
        self.wanted_hop = self.base_hop * factor.max(1);
    }

    /// Change the latency (it must match the rest of the engine). Clears
    /// the buffers.
    pub fn set_latency(&mut self, latency: usize) {
        self.latency = latency.min(self.max_latency);
        self.reset();
    }

    pub fn reset(&mut self) {
        self.reset_at(0);
    }

    /// Start afresh at input time `n`: pitches pushed from then on are
    /// stamped with the caller's clock, so a resynth reset while that clock
    /// runs on must take its time up from there, or it finds none of them.
    pub fn reset_at(&mut self, n: i64) {
        self.input.fill(0.0);
        self.n = n;
        self.frame_pos = 0;
        self.history.fill(PitchPoint::default());
        self.history_pos = 0;
        self.current.clear();
        self.next.clear();
        self.phase = 0.0;
        for h in &mut self.highpass {
            h.z = [0.0; 2];
        }
        self.voiced_amount = 0.0;
    }

    /// Record a pitch decision. `time` is the input time it describes, in
    /// the same count as samples given to [`Resynth::process`] (the first
    /// sample is time 0). `pitch` is `(detected Hz, target Hz)` or `None`.
    pub fn push_pitch(&mut self, time: i64, pitch: Option<(f32, f32)>) {
        let (f_in, f_out) = pitch.unwrap_or((0.0, 0.0));
        self.history[self.history_pos] = PitchPoint { time, f_in, f_out };
        self.history_pos = (self.history_pos + 1) % HISTORY;
    }

    /// The pitch point closest to input time `t`, if it is recent enough.
    fn pitch_at(&self, t: i64) -> Option<PitchPoint> {
        let mut best: Option<PitchPoint> = None;
        for k in 1..=HISTORY {
            let p = self.history[(self.history_pos + HISTORY - k) % HISTORY];
            if p.time == 0 && p.f_in == 0.0 && p.f_out == 0.0 {
                break;
            }
            if best.map_or(true, |b| (p.time - t).abs() < (b.time - t).abs()) {
                best = Some(p);
            }
            if p.time < t - 4096 {
                break;
            }
        }
        // Points are about 5 ms apart; further away means no information.
        best.filter(|p| (p.time - t).abs() < (self.sample_rate * 0.012) as i64)
    }

    /// Whether the pitch point nearest input time `t` belongs to a run of
    /// voiced points at least `MIN_RUN` seconds long. In breath and noisy
    /// consonants the detector finds a pitch now and then for a frame or
    /// two; rebuilding harmonics for those and passing dry sound between
    /// them switches back and forth every few milliseconds, which is heard
    /// as a growl. The run may reach into points newer than `t`: the delay
    /// gives about the lookahead plus the longest period of those, so a
    /// real note start is still rebuilt from its first frame.
    fn in_voiced_run(&self, t: i64) -> bool {
        let at = |k: usize| self.history[(self.history_pos + HISTORY - k) % HISTORY];
        let voiced = |p: &PitchPoint| p.f_in > 0.0 && p.f_out > 0.0;
        let gap = (self.sample_rate * 0.012) as i64;
        // k = 1 is the newest point, larger k older
        let mut nearest = None;
        for k in 1..=HISTORY {
            let p = at(k);
            if p.time == 0 && p.f_in == 0.0 && p.f_out == 0.0 {
                break;
            }
            if nearest.map_or(true, |(_, b): (usize, PitchPoint)| (p.time - t).abs() < (b.time - t).abs()) {
                nearest = Some((k, p));
            }
            if p.time < t - 4096 {
                break;
            }
        }
        let Some((k0, p0)) = nearest else { return false };
        if !voiced(&p0) {
            return false;
        }
        let (mut first, mut last) = (p0.time, p0.time);
        // older
        let mut prev = p0;
        for k in k0 + 1..=HISTORY {
            let p = at(k);
            if !voiced(&p) || prev.time - p.time > gap || p.time > prev.time {
                break;
            }
            first = p.time;
            prev = p;
        }
        // newer
        let mut prev = p0;
        for k in (1..k0).rev() {
            let p = at(k);
            if !voiced(&p) || p.time - prev.time > gap || p.time < prev.time {
                break;
            }
            last = p.time;
            prev = p;
        }
        (last - first) as f32 >= MIN_RUN * self.sample_rate
    }

    /// Input sample delayed by the latency, for dry/wet mixing.
    #[inline]
    pub fn delayed_dry(&self) -> f32 {
        self.input[((self.n - 1 - self.latency as i64) as usize) & self.mask]
    }

    /// Measure the input's harmonics around input time `centre` and build
    /// the frame to synthesise there, in `frame` (cleared first; its buffers
    /// are reused, so nothing is allocated on the audio thread).
    fn analyse(&mut self, centre: i64, frame: &mut Frame) {
        frame.clear();
        let Some(p) = self.pitch_at(centre) else { return };
        if p.f_in <= 0.0 || p.f_out <= 0.0 || !self.in_voiced_run(centre) {
            return;
        }

        // Window of about four cycles, as long as the latency allows.
        let period = self.sample_rate / p.f_in;
        let max_window = (2 * self.latency.saturating_sub(self.hop + 16)).min(self.fft_len);
        let window = ((4.0 * period) as usize).clamp(256, max_window.max(256)) & !1;
        let half = (window / 2) as i64;
        let start = centre - half;

        // Zero-phase windowing: the window centre goes to index 0, so the
        // measured phases are relative to `centre`.
        // The Hann window is only recomputed when its length changes, which
        // within a held note it mostly doesn't.
        if self.hann_len != window {
            let scale = std::f32::consts::TAU / window as f32;
            for i in 0..window {
                self.hann[i] = 0.5 - 0.5 * (scale * i as f32).cos();
            }
            self.hann_len = window;
        }
        self.fft_in.fill(0.0);
        let half = half as usize;
        let tail = self.fft_len - half;
        for i in 0..window {
            let x = self.input[((start + i as i64) as usize) & self.mask];
            // i < half wraps round to the end of the buffer, the rest from 0
            let idx = if i < half { tail + i } else { i - half };
            self.fft_in[idx] = x * self.hann[i];
        }
        if self.fft.process_with_scratch(&mut self.fft_in, &mut self.spectrum, &mut self.scratch).is_err() {
            return;
        }

        // Each harmonic of the detected pitch: its phase from the spectral
        // peak, its level from the total energy within half a harmonic
        // spacing either side. Measuring energy rather than peak height
        // folds the breath noise around each harmonic into it, so a band
        // keeps its loudness while coming out cleaner, as in the reference.
        let bin_hz = self.sample_rate / self.fft_len as f32;
        // A sinusoid of amplitude A puts energy A^2 * N * sum(w^2) / 4 into
        // the positive-frequency bins; for a Hann window sum(w^2) = 3W/8.
        let energy_to_amp = 4.0 / (self.fft_len as f32 * 3.0 * window as f32 / 8.0);
        let top = (self.cutoff * 1.6).min(self.sample_rate * 0.45);
        self.measured.clear();
        let mut k = 1;
        while (k as f32 * p.f_in) < top + p.f_in && self.measured.len() < 2 * MAX_HARMONICS {
            let f = k as f32 * p.f_in;
            let centre_bin = f / bin_hz;
            let reach = (0.3 * p.f_in / bin_hz).max(1.0);
            let lo = ((centre_bin - reach).floor().max(1.0)) as usize;
            let hi = ((centre_bin + reach).ceil() as usize).min(self.spectrum.len() - 2);
            if lo >= hi {
                break;
            }
            let (mut peak, mut peak_power) = (lo, self.spectrum[lo].norm_sqr());
            for b in lo..=hi {
                let power = self.spectrum[b].norm_sqr();
                if power > peak_power {
                    (peak, peak_power) = (b, power);
                }
            }
            let band_lo = (((k as f32 - 0.5) * p.f_in / bin_hz).ceil().max(1.0)) as usize;
            let band_hi = (((k as f32 + 0.5) * p.f_in / bin_hz).floor() as usize).min(self.spectrum.len() - 1);
            let energy: f32 = self.spectrum[band_lo..=band_hi.max(band_lo)].iter().map(|c| c.norm_sqr()).sum();
            let level = 10.0 * (energy * energy_to_amp).max(1e-24).log10();
            self.measured.push((f, level, self.spectrum[peak].arg()));
            k += 1;
        }
        if self.measured.is_empty() {
            return;
        }

        // Rebuild at the target pitch: level from the envelope at the new
        // frequency, phase relative to the fundamental kept per harmonic.
        let fund_phase = self.measured[0].2;
        let count = ((top / p.f_out) as usize).min(MAX_HARMONICS);
        let mut j = 0;
        for h in 0..count {
            let f = (h + 1) as f32 * p.f_out;
            while j + 1 < self.measured.len() && self.measured[j + 1].0 < f {
                j += 1;
            }
            let level = if f <= self.measured[0].0 {
                self.measured[0].1
            } else if j + 1 >= self.measured.len() {
                let (lf, ll, _) = self.measured[self.measured.len() - 1];
                ll - 12.0 * (f / lf).log2()
            } else {
                let (f0, l0, _) = self.measured[j];
                let (f1, l1, _) = self.measured[j + 1];
                l0 + (l1 - l0) * (f - f0) / (f1 - f0)
            };
            let src = h.min(self.measured.len() - 1);
            let rel = self.measured[src].2 - (src + 1) as f32 * fund_phase;
            let lowpass = 1.0 / (1.0 + (f / self.cutoff).powi(8)).sqrt();
            let amp = 10f32.powf(level / 20.0) * lowpass;
            frame.amps[h] = amp;
            frame.phases[h] = rel;
        }
        frame.voiced = true;
        frame.f_out = p.f_out;
        frame.harmonics = count;
    }

    pub fn process(&mut self, x: f32) -> f32 {
        self.input[(self.n as usize) & self.mask] = x;
        self.n += 1;
        let t = self.n - 1 - self.latency as i64;

        if self.frame_pos == 0 {
            self.hop = self.wanted_hop;
            std::mem::swap(&mut self.current, &mut self.next);
            let mut next = std::mem::take(&mut self.next);
            self.analyse(t + self.hop as i64, &mut next);
            self.next = next;
            let hop = self.hop as f32;
            for h in 0..MAX_HARMONICS {
                let (a0, a1) = (self.current.amps[h], self.next.amps[h]);
                if a0 == 0.0 && a1 == 0.0 {
                    break;
                }
                // A silent side has no phase of its own: hold the other's.
                let p0 = if a0 > 0.0 { self.current.phases[h] } else { self.next.phases[h] };
                let p1 = if a1 > 0.0 { self.next.phases[h] } else { p0 };
                let delta = (p1 - p0 + std::f32::consts::PI).rem_euclid(std::f32::consts::TAU) - std::f32::consts::PI;
                let (u, r) = (Complex::from_polar(1.0, p0), Complex::from_polar(1.0, delta / hop));
                (self.rel_re[h], self.rel_im[h]) = (u.re, u.im);
                (self.step_re[h], self.step_im[h]) = (r.re, r.im);
            }
        }
        let alpha = self.frame_pos as f32 / self.hop as f32;
        self.frame_pos = (self.frame_pos + 1) % self.hop;

        let dry = self.delayed_dry();
        let stage = self.highpass[0].process(dry);
        let high = self.highpass[1].process(stage);

        // Steady sine bank at the (interpolated) target pitch.
        let (cur, next) = (&self.current, &self.next);
        let f_out = match (cur.voiced, next.voiced) {
            (true, true) => cur.f_out + (next.f_out - cur.f_out) * alpha,
            (true, false) => cur.f_out,
            (false, true) => next.f_out,
            (false, false) => 0.0,
        };
        let mut harmonic = 0.0;
        if f_out > 0.0 {
            self.phase = (self.phase + (f_out / self.sample_rate) as f64).fract();
            let theta = std::f64::consts::TAU * self.phase;
            let step = Complex::new(theta.cos() as f32, theta.sin() as f32);
            // Harmonic h's phasor is step^(h+1). Built as one chain, each
            // multiplication waits for the one before; four chains a quarter
            // as long (h, h+4, h+8, …, each stepping by step^4) let the
            // processor work on four at once.
            let step2 = step * step;
            let step4 = step2 * step2;
            let step3 = step2 * step;
            let (mut zr, mut zi) = ([step.re, step2.re, step3.re, step4.re], [step.im, step2.im, step3.im, step4.im]);
            let (s4r, s4i) = (step4.re, step4.im);
            // Whole blocks of four: amplitudes past the frame's harmonics are
            // zero, so the padding adds nothing, and no branch is needed.
            let count = (cur.harmonics.max(next.harmonics) + 3) & !3;
            let mut sums = [0.0f32; 4];
            for b in (0..count).step_by(4) {
                let (a0, a1) = (&cur.amps[b..b + 4], &next.amps[b..b + 4]);
                let (ur, ui) = (&mut self.rel_re[b..b + 4], &mut self.rel_im[b..b + 4]);
                let (sr, si) = (&self.step_re[b..b + 4], &self.step_im[b..b + 4]);
                for l in 0..4 {
                    let amp = a0[l] + (a1[l] - a0[l]) * alpha;
                    let (re, im) = (ur[l], ui[l]);
                    sums[l] += amp * (re * zr[l] - im * zi[l]);
                    ur[l] = re * sr[l] - im * si[l];
                    ui[l] = re * si[l] + im * sr[l];
                    let (r, i) = (zr[l], zi[l]);
                    zr[l] = r * s4r - i * s4i;
                    zi[l] = r * s4i + i * s4r;
                }
            }
            harmonic = (sums[0] + sums[1]) + (sums[2] + sums[3]);
        }

        let target = match (cur.voiced, next.voiced) {
            (true, true) => 1.0,
            (true, false) => 1.0 - alpha,
            (false, true) => alpha,
            (false, false) => 0.0,
        };
        self.voiced_amount = target + self.voiced_coef * (self.voiced_amount - target);
        let v = self.voiced_amount;

        v * (harmonic + high) + (1.0 - v) * dry
    }
}
