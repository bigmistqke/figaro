//! How noise-like renders stay where the dry take is a consonant or breath.
//!
//!   cargo run --release -p snaptune-cli --example consonants -- <dry.wav> <render.wav>...
//!
//! Frames are chosen from the dry take: sound present (above -45 dBFS RMS)
//! but no pitch found, plus the frames within 30 ms of a pitched note's
//! start or end (where analysis windows straddle the consonant). For those
//! frames, each file's 1-4 kHz band is measured for spectral flatness
//! (1 = noise, 0 = pure tones) and peakiness (strongest bin over the band
//! mean, in dB). A consonant that turns into a whistle or buzz shows up as
//! lower flatness and higher peakiness than the dry take. All files must be
//! time-aligned with the dry take.
//!
//! A second set of frames is measured the same way: frames the detector
//! does call pitched but with low periodicity (clarity below 0.9), such as
//! voiced consonants (z, v, m, n) and breathy onsets, which mix a pitch
//! with noise.

use realfft::RealFftPlanner;
use snaptune_dsp::pitch::PitchDetector;

const FFT: usize = 2048;

fn read_mono(path: &str) -> (Vec<f32>, f32) {
    let mut r = hound::WavReader::open(path).unwrap_or_else(|e| panic!("{path}: {e}"));
    let spec = r.spec();
    let ch = spec.channels as usize;
    let s: Vec<f32> = match spec.sample_format {
        hound::SampleFormat::Float => r.samples::<f32>().map(Result::unwrap).collect(),
        hound::SampleFormat::Int => {
            let k = 1.0 / (1u64 << (spec.bits_per_sample - 1)) as f32;
            r.samples::<i32>().map(|v| v.unwrap() as f32 * k).collect()
        }
    };
    (s.chunks(ch).map(|f| f.iter().sum::<f32>() / ch as f32).collect(), spec.sample_rate as f32)
}

fn main() {
    let args: Vec<String> = std::env::args().skip(1).collect();
    let (dry, sr) = read_mono(&args[0]);
    let hop = (sr * 0.01) as usize;

    // Voicing per 10 ms hop of the dry take; the detector's estimate
    // describes the centre of its window, `max_period` samples back.
    let mut det = PitchDetector::new(sr, 60.0, 1000.0);
    let lag = det.max_period();
    let mut voiced = Vec::new();
    let mut noisy_voiced = Vec::new();
    for (i, &v) in dry.iter().enumerate() {
        det.push(v);
        if i % hop == hop - 1 {
            let est = det.analyze();
            voiced.push((i.saturating_sub(lag), est.is_some()));
            if let Some(e) = est {
                if e.clarity < 0.9 {
                    noisy_voiced.push(i.saturating_sub(lag));
                }
            }
        }
    }
    let near_edge = (sr * 0.03) as usize;
    let mut frames = Vec::new();
    for (k, &(centre, is_voiced)) in voiced.iter().enumerate() {
        if centre < FFT / 2 || centre + FFT / 2 > dry.len() {
            continue;
        }
        let seg = &dry[centre - FFT / 2..centre + FFT / 2];
        let rms = (seg.iter().map(|s| s * s).sum::<f32>() / FFT as f32).sqrt();
        if rms < 10f32.powf(-45.0 / 20.0) {
            continue;
        }
        let edge = (k.saturating_sub(3)..(k + 4).min(voiced.len())).any(|j| voiced[j].1 != is_voiced);
        if !is_voiced || (edge && near_edge > 0) {
            frames.push(centre);
        }
    }

    let fft = RealFftPlanner::<f32>::new().plan_fft_forward(FFT);
    let window: Vec<f32> =
        (0..FFT).map(|i| 0.5 - 0.5 * (std::f32::consts::TAU * i as f32 / FFT as f32).cos()).collect();
    let bin_hz = sr / FFT as f32;
    let (lo, hi) = ((1000.0 / bin_hz) as usize, (4000.0 / bin_hz) as usize);

    let noisy_voiced: Vec<usize> = noisy_voiced
        .into_iter()
        .filter(|&c| c >= FFT / 2 && c + FFT / 2 <= dry.len())
        .collect();
    for (label, frames) in [("unpitched consonant/edge", &frames), ("pitched but noisy", &noisy_voiced)] {
    println!("{} {label} frames from {}", frames.len(), args[0]);
    for path in &args {
        let (x, _) = read_mono(path);
        let mut buf = fft.make_input_vec();
        let mut spec = fft.make_output_vec();
        let (mut flat, mut peaky, mut n) = (0f64, 0f64, 0usize);
        for &c in frames.iter() {
            if c + FFT / 2 > x.len() {
                continue;
            }
            for ((b, s), w) in buf.iter_mut().zip(&x[c - FFT / 2..c + FFT / 2]).zip(&window) {
                *b = s * w;
            }
            fft.process(&mut buf, &mut spec).unwrap();
            let band: Vec<f64> = spec[lo..=hi].iter().map(|c| c.norm_sqr() as f64 + 1e-20).collect();
            let mean = band.iter().sum::<f64>() / band.len() as f64;
            let geo = (band.iter().map(|p| p.ln()).sum::<f64>() / band.len() as f64).exp();
            let max = band.iter().cloned().fold(0f64, f64::max);
            flat += geo / mean;
            peaky += 10.0 * (max / mean).log10();
            n += 1;
        }
        let n = n.max(1) as f64;
        println!("  {:60} flatness 1-4k {:.3}   peakiness {:.2} dB", path, flat / n, peaky / n);
    }
    }
}
