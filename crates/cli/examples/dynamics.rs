//! How renders squash the dynamics of a dry take: the compression curve and
//! how dense the waveform is.
//!
//!   cargo run --release -p snaptune-cli --example dynamics -- [--band LO-HI] <dry.wav> <render.wav>...
//!
//! For every 20 ms window with sound, the dry take's RMS level against each
//! render's (renders must be time-aligned with the dry take; the best lag
//! up to 100 ms is found first). Prints, per 3 dB step of input level, the
//! mean output level: a flat curve is heavy compression, a 1:1 curve none.
//! Also the slope of that curve over the loud part (above the dry take's
//! median), and the crest factor (peak over RMS within each window, median
//! and 10th percentile): a waveform that looks like "fat sausages" has a
//! low crest factor.
//!
//! With `--band LO-HI` (Hz), every file is band-passed (24 dB/octave on each
//! side) before the levels are measured, so the curves of a few bands show
//! whether a render compresses some frequencies harder than others.

const WIN_S: f32 = 0.02;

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

/// Second-order Butterworth section (RBJ cookbook), run over the whole signal.
fn biquad(x: &[f32], sr: f32, hz: f32, high: bool) -> Vec<f32> {
    let w = std::f32::consts::TAU * hz / sr;
    let (cw, alpha) = (w.cos(), w.sin() / std::f32::consts::SQRT_2);
    let (b0, b1) = if high { ((1.0 + cw) / 2.0, -(1.0 + cw)) } else { ((1.0 - cw) / 2.0, 1.0 - cw) };
    let (a0, a1, a2) = (1.0 + alpha, -2.0 * cw, 1.0 - alpha);
    let (b0, b1, b2, a1, a2) = (b0 / a0, b1 / a0, b0 / a0, a1 / a0, a2 / a0);
    let (mut x1, mut x2, mut y1, mut y2) = (0f32, 0f32, 0f32, 0f32);
    x.iter()
        .map(|&v| {
            let y = b0 * v + b1 * x1 + b2 * x2 - a1 * y1 - a2 * y2;
            (x2, x1, y2, y1) = (x1, v, y1, y);
            y
        })
        .collect()
}

/// Band-pass between `lo` and `hi` Hz, each side two sections deep.
fn band(x: &[f32], sr: f32, (lo, hi): (f32, f32)) -> Vec<f32> {
    let mut y = x.to_vec();
    for _ in 0..2 {
        if lo > 0.0 {
            y = biquad(&y, sr, lo, true);
        }
        if hi < sr / 2.0 {
            y = biquad(&y, sr, hi, false);
        }
    }
    y
}

fn db(x: f32) -> f32 {
    20.0 * x.max(1e-9).log10()
}

/// RMS and peak per window.
fn windows(x: &[f32], win: usize) -> Vec<(f32, f32)> {
    x.chunks_exact(win)
        .map(|w| {
            let rms = (w.iter().map(|s| s * s).sum::<f32>() / win as f32).sqrt();
            let peak = w.iter().fold(0f32, |p, s| p.max(s.abs()));
            (rms, peak)
        })
        .collect()
}

/// The lag (samples) at which `y` best matches the envelope of `x`.
fn best_lag(x: &[f32], y: &[f32], sr: f32) -> usize {
    let env = |v: &[f32]| -> Vec<f32> { v.chunks(64).map(|c| c.iter().map(|s| s.abs()).sum::<f32>()).collect() };
    let (ex, ey) = (env(x), env(y));
    let max = (sr * 0.1 / 64.0) as usize;
    (0..max)
        .max_by(|&a, &b| {
            let c = |l: usize| ex.iter().zip(ey.iter().skip(l)).map(|(p, q)| p * q).sum::<f32>();
            c(a).partial_cmp(&c(b)).unwrap()
        })
        .unwrap_or(0)
        * 64
}

fn median(mut v: Vec<f32>, q: f32) -> f32 {
    v.sort_by(|a, b| a.partial_cmp(b).unwrap());
    v[((v.len() - 1) as f32 * q) as usize]
}

fn main() {
    let mut args: Vec<String> = std::env::args().skip(1).collect();
    let range = args.iter().position(|a| a == "--band").map(|i| {
        let v = args.remove(i + 1);
        args.remove(i);
        let (a, b) = v.split_once('-').expect("--band LO-HI");
        (a.parse::<f32>().expect("--band LO"), b.parse::<f32>().expect("--band HI"))
    });
    let (dry, sr) = read_mono(&args[0]);
    let filt = |x: &[f32]| match range {
        Some(r) => band(x, sr, r),
        None => x.to_vec(),
    };
    let win = (sr * WIN_S) as usize;
    let dry_band = filt(&dry);
    let dw = windows(&dry_band, win);
    let active: Vec<usize> = (0..dw.len()).filter(|&i| db(dw[i].0) > -45.0).collect();
    let dry_median = median(active.iter().map(|&i| db(dw[i].0)).collect(), 0.5);
    if let Some((a, b)) = range {
        println!("band {a}-{b} Hz");
    }
    println!("dry median level {dry_median:.1} dB over {} windows of {} ms", active.len(), WIN_S * 1000.0);

    let lo = (dry_median - 24.0).floor() as i32 / 3 * 3;
    let steps: Vec<i32> = (lo..=0).step_by(3).collect();
    print!("{:<28}", "input dB ->");
    for s in &steps {
        print!("{:>6}", s);
    }
    println!("   slope>med  crest p50/p10  peak");
    for path in &args {
        let (y, _) = read_mono(path);
        let lag = if path == &args[0] { 0 } else { best_lag(&dry, &y, sr) };
        let yb = filt(&y[lag..]);
        let yw = windows(&yb, win);
        let mut sums = vec![(0f32, 0usize); steps.len()];
        let (mut xs, mut ys) = (Vec::new(), Vec::new());
        let mut crest = Vec::new();
        for &i in &active {
            if i >= yw.len() {
                continue;
            }
            let (din, dout) = (db(dw[i].0), db(yw[i].0));
            let k = ((din - lo as f32) / 3.0).round();
            if k >= 0.0 && (k as usize) < steps.len() {
                sums[k as usize].0 += dout;
                sums[k as usize].1 += 1;
            }
            if din > dry_median {
                xs.push(din);
                ys.push(dout);
            }
            crest.push(db(yw[i].1) - db(yw[i].0));
        }
        let n = xs.len() as f32;
        let (mx, my) = (xs.iter().sum::<f32>() / n, ys.iter().sum::<f32>() / n);
        let slope = xs.iter().zip(&ys).map(|(x, y)| (x - mx) * (y - my)).sum::<f32>()
            / xs.iter().map(|x| (x - mx).powi(2)).sum::<f32>();
        let peak = db(yb.iter().fold(0f32, |p, s| p.max(s.abs())));
        print!("{:<28}", path.rsplit('/').take(2).collect::<Vec<_>>().into_iter().rev().collect::<Vec<_>>().join("/"));
        for (s, c) in &sums {
            if *c >= 5 {
                print!("{:>6.1}", s / *c as f32);
            } else {
                print!("{:>6}", "");
            }
        }
        println!("   {slope:>8.2}   {:>5.1}/{:<5.1} {peak:>+5.1}", median(crest.clone(), 0.5), median(crest, 0.1));
    }
}
