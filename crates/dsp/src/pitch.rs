//! YIN pitch detection (de Cheveigné & Kawahara, 2002), with the difference
//! function computed through an FFT cross-correlation so it stays cheap even
//! for low voices at high sample rates.

use realfft::num_complex::Complex;
use realfft::{ComplexToReal, RealFftPlanner, RealToComplex};
use std::sync::Arc;

#[derive(Clone, Copy, Debug, PartialEq)]
pub struct PitchEstimate {
    /// Fundamental frequency in Hz.
    pub freq: f32,
    /// Period in samples (fractional).
    pub period: f32,
    /// 1 - aperiodicity; close to 1 for clean periodic signals.
    pub clarity: f32,
}

pub struct PitchDetector {
    sample_rate: f32,
    tau_min: usize,
    tau_max: usize,
    /// Integration window length.
    window: usize,
    /// Analysis frame length (window + tau_max).
    frame_len: usize,
    threshold: f32,
    /// Below this RMS the frame is treated as silence (unvoiced).
    silence_rms: f32,

    ring: Vec<f32>,
    ring_pos: usize,

    frame: Vec<f32>,
    prefix: Vec<f32>,
    cmndf: Vec<f32>,

    fft_len: usize,
    forward: Arc<dyn RealToComplex<f32>>,
    inverse: Arc<dyn ComplexToReal<f32>>,
    a_time: Vec<f32>,
    x_time: Vec<f32>,
    a_spec: Vec<Complex<f32>>,
    x_spec: Vec<Complex<f32>>,
    corr: Vec<f32>,
    scratch_fwd: Vec<Complex<f32>>,
    scratch_inv: Vec<Complex<f32>>,
}

impl PitchDetector {
    pub fn new(sample_rate: f32, min_freq: f32, max_freq: f32) -> Self {
        let tau_max = (sample_rate / min_freq).ceil() as usize;
        let tau_min = ((sample_rate / max_freq).floor() as usize).max(2);
        let window = tau_max;
        let frame_len = window + tau_max + 1;
        let fft_len = frame_len.next_power_of_two();

        let mut planner = RealFftPlanner::<f32>::new();
        let forward = planner.plan_fft_forward(fft_len);
        let inverse = planner.plan_fft_inverse(fft_len);

        Self {
            sample_rate,
            tau_min,
            tau_max,
            window,
            frame_len,
            threshold: 0.2,
            silence_rms: 10f32.powf(-50.0 / 20.0),
            ring: vec![0.0; frame_len],
            ring_pos: 0,
            frame: vec![0.0; frame_len],
            prefix: vec![0.0; frame_len + 1],
            cmndf: vec![0.0; tau_max + 2],
            fft_len,
            a_time: forward.make_input_vec(),
            x_time: forward.make_input_vec(),
            a_spec: forward.make_output_vec(),
            x_spec: forward.make_output_vec(),
            corr: inverse.make_output_vec(),
            scratch_fwd: forward.make_scratch_vec(),
            scratch_inv: inverse.make_scratch_vec(),
            forward,
            inverse,
        }
    }

    /// Longest period (in samples) this detector can report.
    pub fn max_period(&self) -> usize {
        self.tau_max
    }

    pub fn reset(&mut self) {
        self.ring.fill(0.0);
        self.ring_pos = 0;
    }

    #[inline]
    pub fn push(&mut self, x: f32) {
        self.ring[self.ring_pos] = x;
        self.ring_pos += 1;
        if self.ring_pos == self.frame_len {
            self.ring_pos = 0;
        }
    }

    /// Analyse the most recent `frame_len` samples. Returns `None` for
    /// silence or unvoiced/aperiodic input.
    pub fn analyze(&mut self) -> Option<PitchEstimate> {
        // Linearise the ring, oldest sample first.
        let (tail, head) = self.ring.split_at(self.ring_pos);
        self.frame[..head.len()].copy_from_slice(head);
        self.frame[head.len()..].copy_from_slice(tail);

        self.prefix[0] = 0.0;
        for (i, &x) in self.frame.iter().enumerate() {
            self.prefix[i + 1] = self.prefix[i] + x * x;
        }
        let rms = (self.prefix[self.frame_len] / self.frame_len as f32).sqrt();
        if rms < self.silence_rms {
            return None;
        }

        // r(tau) = sum_{j<W} x[j] * x[j + tau], via FFT.
        self.a_time.fill(0.0);
        self.a_time[..self.window].copy_from_slice(&self.frame[..self.window]);
        self.x_time.fill(0.0);
        self.x_time[..self.frame_len].copy_from_slice(&self.frame);
        self.forward
            .process_with_scratch(&mut self.a_time, &mut self.a_spec, &mut self.scratch_fwd)
            .ok()?;
        self.forward
            .process_with_scratch(&mut self.x_time, &mut self.x_spec, &mut self.scratch_fwd)
            .ok()?;
        for (a, x) in self.a_spec.iter_mut().zip(self.x_spec.iter()) {
            *a = a.conj() * x;
        }
        let last = self.a_spec.len() - 1;
        self.a_spec[0].im = 0.0;
        self.a_spec[last].im = 0.0;
        self.inverse
            .process_with_scratch(&mut self.a_spec, &mut self.corr, &mut self.scratch_inv)
            .ok()?;
        let norm = 1.0 / self.fft_len as f32;

        // Difference function and its cumulative-mean-normalised form.
        let w = self.window;
        let e1 = self.prefix[w];
        self.cmndf[0] = 1.0;
        let mut running = 0.0f32;
        for tau in 1..=self.tau_max {
            let e2 = self.prefix[tau + w] - self.prefix[tau];
            let d = (e1 + e2 - 2.0 * self.corr[tau] * norm).max(0.0);
            running += d;
            self.cmndf[tau] = if running > 0.0 { d * tau as f32 / running } else { 1.0 };
        }

        // First dip under the threshold, then walk down to its minimum.
        let mut tau = self.tau_min;
        let mut found = None;
        while tau <= self.tau_max {
            if self.cmndf[tau] < self.threshold {
                while tau < self.tau_max && self.cmndf[tau + 1] < self.cmndf[tau] {
                    tau += 1;
                }
                found = Some(tau);
                break;
            }
            tau += 1;
        }
        let tau = found?;

        let shift = if tau > self.tau_min && tau < self.tau_max {
            let (a, b, c) = (self.cmndf[tau - 1], self.cmndf[tau], self.cmndf[tau + 1]);
            let denom = a - 2.0 * b + c;
            if denom.abs() > 1e-9 {
                (0.5 * (a - c) / denom).clamp(-0.5, 0.5)
            } else {
                0.0
            }
        } else {
            0.0
        };
        let period = tau as f32 + shift;
        Some(PitchEstimate {
            freq: self.sample_rate / period,
            period,
            clarity: 1.0 - self.cmndf[tau],
        })
    }
}
