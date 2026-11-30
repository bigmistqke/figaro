//! Timbral analysis of the voiced (sung) parts of WAV files.
//!
//!   cargo run --release -p snaptune-cli --example timbre -- <file.wav>...
//!
//! Prints one JSON object per file with:
//! - `envelope`: mean 1/3-octave spectral envelope (dB, normalised to the
//!   loudest band), 125 Hz .. 12.5 kHz: formants and overall colour.
//! - `harmonics`: mean level of harmonics 2..=12 relative to the fundamental
//!   (dB): the shape of the voice source, from soft to buzzy.
//! - `hnr`: harmonic-to-noise ratio (dB) in 0-1k, 1-3k, 3-6k and 6-12 kHz:
//!   how clean or breathy each region is.
//! - `clarity`: mean periodicity from the pitch detector (1 = perfectly periodic).
//! - `crest_db`: mean peak-to-RMS ratio per frame: how peaky (pulse-like) the
//!   waveform is.
//! - `flatness_4_8k`: spectral flatness 4-8 kHz (0 = tonal, 1 = noise).
//! - `level_flux_db`, `harmonic_flux_db`: mean change between consecutive
//!   10 ms frames in level and in harmonic profile: how steady the voice is.
//! - `unvoiced_envelope`: like `envelope`, but over frames with sound and no
//!   pitch (consonants, breaths), normalised to the same reference as
//!   `envelope` so the two can be compared directly.

use realfft::RealFftPlanner;
use snaptune_dsp::pitch::PitchDetector;

const FFT: usize = 4096;
const HARMONICS: usize = 12;
const THIRD_OCT: [f32; 21] = [
    125.0, 160.0, 200.0, 250.0, 315.0, 400.0, 500.0, 630.0, 800.0, 1000.0, 1250.0, 1600.0,
    2000.0, 2500.0, 3150.0, 4000.0, 5000.0, 6300.0, 8000.0, 10000.0, 12500.0,
];
const HNR_BANDS: [(f32, f32); 4] = [(80.0, 1000.0), (1000.0, 3000.0), (3000.0, 6000.0), (6000.0, 12000.0)];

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

fn db(p: f64) -> f64 {
    10.0 * p.max(1e-20).log10()
}

fn main() {
    let files: Vec<String> = std::env::args().skip(1).collect();
    let fft = RealFftPlanner::<f32>::new().plan_fft_forward(FFT);
    let window: Vec<f32> = (0..FFT)
        .map(|i| 0.5 - 0.5 * (std::f32::consts::TAU * i as f32 / FFT as f32).cos())
        .collect();

    for path in &files {
        let (x, sr) = read_mono(path);
        let bin_hz = sr / FFT as f32;
        let mut det = PitchDetector::new(sr, 60.0, 1000.0);
        let hop = (sr * 0.01) as usize;
        let mut buf = fft.make_input_vec();
        let mut spec = fft.make_output_vec();
        let mut power = vec![0f64; FFT / 2 + 1];

        let mut frames = 0usize;
        let mut envelope = [0f64; 21];
        let mut unvoiced = [0f64; 21];
        let mut unvoiced_frames = 0usize;
        let mut harm_sum = [0f64; HARMONICS - 1];
        let mut harm_n = [0usize; HARMONICS - 1];
        let mut hnr_h = [0f64; 4];
        let mut hnr_n = [0f64; 4];
        let (mut clarity, mut crest, mut flat) = (0f64, 0f64, 0f64);
        let (mut level_flux, mut harm_flux, mut flux_n) = (0f64, 0f64, 0usize);
        let mut prev: Option<(f64, [f64; HARMONICS - 1])> = None;

        for (i, &v) in x.iter().enumerate() {
            det.push(v);
            if i % hop != hop - 1 || i + 1 < FFT {
                continue;
            }
            let Some(est) = det.analyze() else {
                prev = None;
                let frame = &x[i + 1 - FFT..=i];
                let rms = (frame.iter().map(|s| (s * s) as f64).sum::<f64>() / FFT as f64).sqrt();
                if rms >= 1e-3 {
                    for ((b, s), w) in buf.iter_mut().zip(frame).zip(&window) {
                        *b = s * w;
                    }
                    fft.process(&mut buf, &mut spec).unwrap();
                    let pw: Vec<f64> = spec.iter().map(|c| c.norm_sqr() as f64).collect();
                    let total: f64 = pw.iter().sum::<f64>().max(1e-20);
                    for (k, &fc) in THIRD_OCT.iter().enumerate() {
                        let (lo, hi) = (fc / 2f32.powf(1.0 / 6.0), fc * 2f32.powf(1.0 / 6.0));
                        let (a, b) = ((lo / bin_hz) as usize, ((hi / bin_hz) as usize).min(FFT / 2));
                        unvoiced[k] += pw[a..=b].iter().sum::<f64>() / total;
                    }
                    unvoiced_frames += 1;
                }
                continue;
            };
            let f0 = est.freq;
            let frame = &x[i + 1 - FFT..=i];
            let rms = (frame.iter().map(|s| (s * s) as f64).sum::<f64>() / FFT as f64).sqrt();
            if rms < 1e-3 {
                prev = None;
                continue;
            }
            frames += 1;
            clarity += est.clarity as f64;
            let peak = frame.iter().fold(0f32, |p, s| p.max(s.abs())) as f64;
            crest += 20.0 * (peak / rms).log10();

            for ((b, s), w) in buf.iter_mut().zip(frame).zip(&window) {
                *b = s * w;
            }
            fft.process(&mut buf, &mut spec).unwrap();
            for (p, c) in power.iter_mut().zip(&spec) {
                *p = c.norm_sqr() as f64;
            }
            let total: f64 = power.iter().sum::<f64>().max(1e-20);

            // 1/3-octave envelope, normalised per frame so loudness doesn't weigh in.
            for (k, &fc) in THIRD_OCT.iter().enumerate() {
                let (lo, hi) = (fc / 2f32.powf(1.0 / 6.0), fc * 2f32.powf(1.0 / 6.0));
                let (a, b) = ((lo / bin_hz) as usize, ((hi / bin_hz) as usize).min(FFT / 2));
                envelope[k] += power[a..=b].iter().sum::<f64>() / total;
            }

            // Harmonic levels relative to the fundamental.
            let peak_near = |f: f32| {
                let c = f / bin_hz;
                let w = (0.1 * f0 / bin_hz).max(1.5);
                let (a, b) = ((c - w).max(1.0) as usize, ((c + w) as usize).min(FFT / 2));
                power[a..=b].iter().cloned().fold(0f64, f64::max)
            };
            let h1 = peak_near(f0);
            let mut profile = [0f64; HARMONICS - 1];
            for h in 2..=HARMONICS {
                if h as f32 * f0 > 8000.0 {
                    break;
                }
                let rel = db(peak_near(h as f32 * f0)) - db(h1);
                profile[h - 2] = rel;
                harm_sum[h - 2] += rel;
                harm_n[h - 2] += 1;
            }

            // Harmonic vs. in-between energy per band.
            for (k, &(lo, hi)) in HNR_BANDS.iter().enumerate() {
                let (a, b) = ((lo / bin_hz) as usize, ((hi / bin_hz) as usize).min(FFT / 2));
                for bin in a..=b {
                    let f = bin as f32 * bin_hz;
                    let d = (f / f0 - (f / f0).round()).abs();
                    if d < 0.15 {
                        hnr_h[k] += power[bin];
                    } else if d > 0.3 {
                        hnr_n[k] += power[bin];
                    }
                }
            }

            // Spectral flatness 4-8 kHz.
            let (a, b) = ((4000.0 / bin_hz) as usize, (8000.0 / bin_hz) as usize);
            let band = &power[a..=b];
            let geo = (band.iter().map(|p| p.max(1e-20).ln()).sum::<f64>() / band.len() as f64).exp();
            let arith = band.iter().sum::<f64>() / band.len() as f64;
            flat += geo / arith.max(1e-20);

            // Steadiness between consecutive voiced frames.
            let level = 20.0 * rms.log10();
            if let Some((pl, pp)) = prev {
                level_flux += (level - pl).abs();
                let n = (2..=HARMONICS).take_while(|h| *h as f32 * f0 <= 8000.0).count().max(1);
                harm_flux += profile.iter().zip(&pp).take(n).map(|(a, b)| (a - b).abs()).sum::<f64>() / n as f64;
                flux_n += 1;
            }
            prev = Some((level, profile));
        }

        let n = frames.max(1) as f64;
        let emax = envelope.iter().cloned().fold(0f64, f64::max);
        let env: Vec<String> = envelope.iter().map(|e| format!("{:.2}", db(e / emax))).collect();
        let un = unvoiced_frames.max(1) as f64;
        let uenv: Vec<String> =
            unvoiced.iter().map(|e| format!("{:.2}", db((e / un) / (emax / n)))).collect();
        let harm: Vec<String> = harm_sum
            .iter()
            .zip(&harm_n)
            .map(|(s, c)| format!("{:.2}", if *c > 0 { s / *c as f64 } else { 0.0 }))
            .collect();
        let hnr: Vec<String> = hnr_h.iter().zip(&hnr_n).map(|(h, n)| format!("{:.2}", db(h / n))).collect();
        let fl = flux_n.max(1) as f64;
        println!(
            "{{\"file\":\"{path}\",\"frames\":{frames},\"clarity\":{:.4},\"crest_db\":{:.2},\"flatness_4_8k\":{:.4},\"level_flux_db\":{:.3},\"harmonic_flux_db\":{:.3},\"hnr\":[{}],\"harmonics\":[{}],\"envelope\":[{}],\"unvoiced_frames\":{},\"unvoiced_envelope\":[{}]}}",
            clarity / n,
            crest / n,
            flat / n,
            level_flux / fl,
            harm_flux / fl,
            hnr.join(","),
            harm.join(","),
            env.join(","),
            unvoiced_frames,
            uenv.join(","),
        );
    }
}
