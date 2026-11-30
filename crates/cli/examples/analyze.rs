//! Compare renders: pitch behaviour, levels and spectrum.
//!
//!   cargo run --release -p snaptune-cli --example analyze -- <file.wav>... [--csv DIR]
//!
//! For each file prints level stats, how "snapped" the pitch is, which pitch
//! classes it lands on, and the spectral balance. With --csv, writes a pitch
//! track per file (time_s, midi) for plotting.

use realfft::RealFftPlanner;
use snaptune_dsp::pitch::PitchDetector;
use snaptune_dsp::scale::freq_to_midi;

const NAMES: [&str; 12] = ["C", "C#", "D", "D#", "E", "F", "F#", "G", "G#", "A", "A#", "B"];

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

fn db(x: f32) -> f32 {
    20.0 * x.max(1e-9).log10()
}

fn main() {
    let args: Vec<String> = std::env::args().skip(1).collect();
    let mut csv_dir = None;
    let mut files = Vec::new();
    let mut it = args.iter();
    while let Some(a) = it.next() {
        if a == "--csv" {
            csv_dir = it.next().cloned();
        } else {
            files.push(a.clone());
        }
    }

    for path in &files {
        let (x, sr) = read_mono(path);
        let peak = x.iter().fold(0f32, |p, v| p.max(v.abs()));
        let rms = (x.iter().map(|v| v * v).sum::<f32>() / x.len() as f32).sqrt();

        // 50 ms RMS windows -> loudness range of the active parts.
        let win = (sr * 0.05) as usize;
        let mut blocks: Vec<f32> = x
            .chunks(win)
            .map(|c| db((c.iter().map(|v| v * v).sum::<f32>() / c.len() as f32).sqrt()))
            .filter(|d| *d > -60.0)
            .collect();
        blocks.sort_by(|a, b| a.partial_cmp(b).unwrap());
        let pct = |p: f32| blocks.get(((blocks.len() as f32 - 1.0) * p) as usize).copied().unwrap_or(-99.0);

        // Pitch track at 10 ms.
        let mut det = PitchDetector::new(sr, 60.0, 1000.0);
        let hop = (sr * 0.01) as usize;
        let mut track = Vec::new();
        for (i, &v) in x.iter().enumerate() {
            det.push(v);
            if i % hop == hop - 1 {
                let t = i as f32 / sr;
                track.push((t, det.analyze().map(|e| freq_to_midi(e.freq))));
            }
        }
        let voiced: Vec<f32> = track.iter().filter_map(|(_, m)| *m).collect();
        let dev: Vec<f32> = voiced.iter().map(|m| (m - m.round()) * 100.0).collect();
        let on = dev.iter().filter(|d| d.abs() < 10.0).count() as f32 / dev.len().max(1) as f32;
        let mean_abs = dev.iter().map(|d| d.abs()).sum::<f32>() / dev.len().max(1) as f32;
        // Frame-to-frame pitch movement within notes: wobble / vibrato left.
        let moves: Vec<f32> = track
            .windows(2)
            .filter_map(|w| match (w[0].1, w[1].1) {
                (Some(a), Some(b)) if (a - b).abs() < 0.5 => Some((a - b).abs() * 100.0),
                _ => None,
            })
            .collect();
        let wobble = moves.iter().sum::<f32>() / moves.len().max(1) as f32;
        let mut classes = [0usize; 12];
        for m in &voiced {
            classes[(m.round() as i32).rem_euclid(12) as usize] += 1;
        }
        let mut used: Vec<(usize, usize)> = classes.iter().copied().enumerate().filter(|(_, c)| *c > 3).collect();
        used.sort_by(|a, b| b.1.cmp(&a.1));
        let used: Vec<String> = used.iter().map(|(i, c)| format!("{}:{}", NAMES[*i], c)).collect();

        // Long-term spectrum in octave-ish bands, relative to total.
        let n = 4096;
        let fft = RealFftPlanner::<f32>::new().plan_fft_forward(n);
        let mut power = vec![0f64; n / 2 + 1];
        let mut buf = fft.make_input_vec();
        let mut spec = fft.make_output_vec();
        for chunk in x.chunks_exact(n).step_by(1) {
            for (i, (b, v)) in buf.iter_mut().zip(chunk).enumerate() {
                let w = 0.5 - 0.5 * (std::f32::consts::TAU * i as f32 / n as f32).cos();
                *b = v * w;
            }
            fft.process(&mut buf, &mut spec).unwrap();
            for (p, c) in power.iter_mut().zip(&spec) {
                *p += c.norm_sqr() as f64;
            }
        }
        let edges = [60.0, 250.0, 500.0, 1000.0, 2000.0, 4000.0, 8000.0, 16000.0];
        let total: f64 = power.iter().sum::<f64>().max(1e-20);
        let bands: Vec<String> = edges
            .windows(2)
            .map(|e| {
                let (lo, hi) = ((e[0] / sr * n as f32) as usize, (e[1] / sr * n as f32) as usize);
                let p: f64 = power[lo..hi.min(power.len())].iter().sum();
                format!("{:>5.1}", 10.0 * (p / total).max(1e-12).log10())
            })
            .collect();

        println!("{path}");
        println!(
            "  level: peak {:.1} dBFS, rms {:.1} dB, active 50ms-rms p10/p50/p90 {:.1}/{:.1}/{:.1} dB (range {:.1})",
            db(peak), db(rms), pct(0.1), pct(0.5), pct(0.9), pct(0.9) - pct(0.1)
        );
        println!(
            "  pitch: voiced {:.0}%, on-semitone(±10c) {:.0}%, mean |dev| {:.1}c, wobble {:.1}c/10ms",
            100.0 * voiced.len() as f32 / track.len().max(1) as f32, on * 100.0, mean_abs, wobble
        );
        println!("  notes: {}", used.join(" "));
        println!("  bands (dB rel. total) 60-250|250-500|500-1k|1-2k|2-4k|4-8k|8-16k: {}", bands.join(" "));

        if let Some(dir) = &csv_dir {
            std::fs::create_dir_all(dir).unwrap();
            let stem = path.replace('/', "_").trim_end_matches(".wav").to_string();
            let mut out = String::from("time,midi\n");
            for (t, m) in &track {
                out += &format!("{t:.3},{}\n", m.map(|m| format!("{m:.3}")).unwrap_or_default());
            }
            std::fs::write(format!("{dir}/{stem}.csv"), out).unwrap();
        }
    }
}
