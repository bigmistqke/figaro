//! Find the moments where renders depart most from the dry take.
//!
//!   cargo run --release -p snaptune-cli --example moments -- <dry.wav> <suspect.wav> [<other.wav>...]
//!
//! For every 10 ms frame, measures the 500 Hz - 3 kHz energy of each file
//! relative to the dry take (dB), and the dry take's voicing. Prints the
//! frames where the suspect file departs most from the dry take, with the
//! other files' values at the same moments for comparison. Short, local
//! artifacts (flams, dropouts, swooshes at transitions) hide in averages
//! but stand out here. All files must be time-aligned with the dry take.

use realfft::RealFftPlanner;
use snaptune_dsp::pitch::PitchDetector;

const FFT: usize = 1024;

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
    let files: Vec<(Vec<f32>, f32)> = args.iter().map(|p| read_mono(p)).collect();
    let (dry, sr) = (&files[0].0, files[0].1);
    let hop = (sr * 0.01) as usize;
    let fft = RealFftPlanner::<f32>::new().plan_fft_forward(FFT);
    let window: Vec<f32> =
        (0..FFT).map(|i| 0.5 - 0.5 * (std::f32::consts::TAU * i as f32 / FFT as f32).cos()).collect();
    let bin_hz = sr / FFT as f32;
    let (lo, hi) = ((500.0 / bin_hz) as usize, (3000.0 / bin_hz) as usize);
    let mut buf = fft.make_input_vec();
    let mut spec = fft.make_output_vec();
    let mut band = |x: &[f32], c: usize| -> f64 {
        for ((b, s), w) in buf.iter_mut().zip(&x[c - FFT / 2..c + FFT / 2]).zip(&window) {
            *b = s * w;
        }
        fft.process(&mut buf, &mut spec).unwrap();
        10.0 * (spec[lo..=hi].iter().map(|c| c.norm_sqr() as f64).sum::<f64>() + 1e-20).log10()
    };

    // Dry voicing per frame (the estimate describes the window centre).
    let mut det = PitchDetector::new(sr, 60.0, 1000.0);
    let lag = det.max_period();
    let mut voiced = std::collections::HashMap::new();
    for (i, &v) in dry.iter().enumerate() {
        det.push(v);
        if i % hop == hop - 1 && i >= lag {
            let c = (i - lag) / hop;
            voiced.insert(c, det.analyze().map(|e| e.clarity));
        }
    }

    let n = files.iter().map(|f| f.0.len()).min().unwrap();
    let mut rows = Vec::new();
    for k in 0.. {
        let c = k * hop + FFT / 2;
        if c + FFT / 2 > n {
            break;
        }
        let d = band(dry, c);
        if d < -60.0 {
            continue; // near silence: ratios are meaningless
        }
        let rel: Vec<f64> = files[1..].iter().map(|f| band(&f.0, c) - d).collect();
        rows.push((c as f32 / sr, d, voiced.get(&(c / hop)).copied().flatten(), rel));
    }
    let suspect_mean = rows.iter().map(|r| r.3[0]).sum::<f64>() / rows.len() as f64;
    print!("mean 500-3k level vs dry:");
    for (j, p) in args[1..].iter().enumerate() {
        let m = rows.iter().map(|r| r.3[j]).sum::<f64>() / rows.len() as f64;
        let sd = (rows.iter().map(|r| (r.3[j] - m).powi(2)).sum::<f64>() / rows.len() as f64).sqrt();
        print!("  {} {:+.1} dB (spread {:.1})", p.rsplit('/').next().unwrap(), m, sd);
    }
    println!();
    rows.sort_by(|a, b| (b.3[0] - suspect_mean).abs().partial_cmp(&(a.3[0] - suspect_mean).abs()).unwrap());
    println!("  time    dry dB  dry voicing   {}", args[1..].iter().map(|p| format!("{:>12}", p.rsplit('/').next().unwrap())).collect::<String>());
    for (t, d, v, rel) in rows.iter().take(20) {
        let vs = match v {
            Some(c) => format!("pitched {c:.2}"),
            None => "unpitched   ".into(),
        };
        println!("  {t:5.2}s  {d:6.1}   {vs}  {}", rel.iter().map(|r| format!("{r:+12.1}")).collect::<String>());
    }
}
