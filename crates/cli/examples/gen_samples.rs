//! Generate synthetic dry "sung" test phrases into samples/dry/.
//!
//!   cargo run --release -p snaptune-cli --example gen_samples
//!
//! Additive source-filter voice: harmonics with a glottal-like roll-off,
//! shaped by interpolated vowel formants, plus vibrato, jitter, scoops,
//! breath noise and noise-burst consonants. Each file exercises one thing
//! we want to compare against the reference.

use std::f32::consts::TAU;

const SR: u32 = 48_000;
const SRF: f32 = SR as f32;

#[derive(Clone, Copy)]
enum Vowel {
    A,
    E,
    I,
    O,
    U,
}

impl Vowel {
    /// (formant Hz, bandwidth Hz, gain) for an adult male voice.
    fn formants(self) -> [(f32, f32, f32); 4] {
        match self {
            Vowel::A => [(730.0, 90.0, 1.0), (1090.0, 110.0, 0.5), (2440.0, 160.0, 0.25), (3400.0, 250.0, 0.1)],
            Vowel::E => [(530.0, 80.0, 1.0), (1840.0, 120.0, 0.4), (2480.0, 160.0, 0.3), (3500.0, 250.0, 0.1)],
            Vowel::I => [(270.0, 60.0, 1.0), (2290.0, 120.0, 0.3), (3010.0, 180.0, 0.25), (3700.0, 250.0, 0.1)],
            Vowel::O => [(570.0, 80.0, 1.0), (840.0, 100.0, 0.6), (2410.0, 160.0, 0.15), (3300.0, 250.0, 0.05)],
            Vowel::U => [(300.0, 60.0, 1.0), (870.0, 100.0, 0.3), (2240.0, 160.0, 0.1), (3300.0, 250.0, 0.05)],
        }
    }
}

/// One sung note: start time, duration, MIDI pitch (fractional = off-key),
/// vowel, level in dBFS (peak-ish), and a scoop (semitones below, ms).
#[derive(Clone, Copy)]
struct Note {
    start: f32,
    dur: f32,
    midi: f32,
    vowel: Vowel,
    db: f32,
    scoop: (f32, f32),
    vibrato: f32,
}

fn note(start: f32, dur: f32, midi: f32, vowel: Vowel) -> Note {
    Note { start, dur, midi, vowel, db: -12.0, scoop: (0.0, 0.0), vibrato: 0.3 }
}

/// Consonant: noise burst at `start` for `dur` seconds; `bright` = s-like.
struct Consonant {
    start: f32,
    dur: f32,
    db: f32,
    bright: bool,
}

struct Rng(u32);
impl Rng {
    fn next(&mut self) -> f32 {
        self.0 = self.0.wrapping_mul(1664525).wrapping_add(1013904223);
        (self.0 >> 8) as f32 / (1u32 << 24) as f32 * 2.0 - 1.0
    }
}

fn midi_to_hz(m: f32) -> f32 {
    440.0 * 2f32.powf((m - 69.0) / 12.0)
}

fn envelope_gain(freq: f32, formants: &[(f32, f32, f32); 4]) -> f32 {
    formants
        .iter()
        .map(|&(f, b, g)| g / (1.0 + ((freq * freq - f * f) / (freq * b)).powi(2)).sqrt())
        .sum()
}

fn render(notes: &[Note], consonants: &[Consonant], len: f32, seed: u32) -> Vec<f32> {
    let n = (len * SRF) as usize;
    let mut out = vec![0.0f32; n];
    let mut rng = Rng(seed);

    for (ni, nt) in notes.iter().enumerate() {
        let next_vowel = notes.get(ni + 1).map(|x| x.vowel).unwrap_or(nt.vowel);
        let s0 = (nt.start * SRF) as usize;
        let s1 = (((nt.start + nt.dur) * SRF) as usize).min(n);
        let mut phase = 0.0f32;
        let mut jitter = 0.0f32;
        let mut amps: Vec<f32> = Vec::new();
        let level = 10f32.powf(nt.db / 20.0);
        let vib_rate = 5.3 + rng.next() * 0.4;

        for i in s0..s1 {
            let t = (i - s0) as f32 / SRF;
            let rel = t / nt.dur;

            // Pitch: scoop into the note, delayed vibrato, slow jitter.
            let mut m = nt.midi;
            let (scoop_st, scoop_ms) = nt.scoop;
            if scoop_ms > 0.0 && t < scoop_ms * 0.001 {
                let k = t / (scoop_ms * 0.001);
                m -= scoop_st * (1.0 - k).powi(2);
            }
            let vib_depth = nt.vibrato * ((t - 0.35) / 0.4).clamp(0.0, 1.0);
            m += vib_depth * (TAU * vib_rate * t).sin();
            if i % 480 == 0 {
                jitter += (rng.next() * 0.03 - jitter * 0.1).clamp(-0.05, 0.05);
            }
            m += jitter;
            let f0 = midi_to_hz(m);

            // Vowel formants, morphing into the next note's vowel at the end.
            if (i - s0) % 64 == 0 {
                let a = nt.vowel.formants();
                let b = next_vowel.formants();
                let mix = ((rel - 0.75) / 0.25).clamp(0.0, 1.0);
                let mut f = a;
                for k in 0..4 {
                    for c in 0..3 {
                        let (x, y) = ([a[k].0, a[k].1, a[k].2][c], [b[k].0, b[k].1, b[k].2][c]);
                        let v = x + (y - x) * mix;
                        match c {
                            0 => f[k].0 = v,
                            1 => f[k].1 = v,
                            _ => f[k].2 = v,
                        }
                    }
                }
                let harmonics = (9000.0 / f0) as usize;
                amps.clear();
                amps.extend((1..=harmonics).map(|h| {
                    let hf = h as f32 * f0;
                    // Glottal source ~ -12 dB/oct, lip radiation +6 dB/oct.
                    envelope_gain(hf, &f) / h as f32
                }));
            }

            phase = (phase + f0 / SRF).fract();
            let mut s = 0.0;
            for (h, a) in amps.iter().enumerate() {
                s += a * (TAU * (h + 1) as f32 * phase).sin();
            }

            // Attack/release envelope, plus a little breath noise.
            let env = (t / 0.04).min(1.0) * ((nt.dur - t) / 0.06).clamp(0.0, 1.0);
            s += rng.next() * 0.02;
            out[i] += s * env * level * 0.5;
        }
    }

    for c in consonants {
        let s0 = (c.start * SRF) as usize;
        let s1 = (((c.start + c.dur) * SRF) as usize).min(n);
        let level = 10f32.powf(c.db / 20.0);
        let mut prev = 0.0f32;
        for i in s0..s1 {
            let t = (i - s0) as f32 / (s1 - s0) as f32;
            let w = rng.next();
            // First difference = crude high-pass for "s"; raw noise for "t/k".
            let x = if c.bright { w - prev } else { w };
            prev = w;
            let env = (t * 10.0).min(1.0) * ((1.0 - t) * 5.0).min(1.0);
            out[i] += x * env * level;
        }
    }
    out
}

fn write(name: &str, samples: &[f32]) {
    let path = format!("samples/dry/{name}.wav");
    let spec = hound::WavSpec {
        channels: 1,
        sample_rate: SR,
        bits_per_sample: 24,
        sample_format: hound::SampleFormat::Int,
    };
    let mut w = hound::WavWriter::create(&path, spec).expect("create wav");
    // Normalise to a -6 dBFS peak (relative levels within a file are kept).
    let raw_peak = samples.iter().fold(0.0f32, |p, x| p.max(x.abs()));
    let gain = 0.5 / raw_peak;
    let peak = raw_peak * gain;
    for &s in samples {
        w.write_sample((s * gain * 8_388_607.0) as i32).unwrap();
    }
    w.finalize().unwrap();
    println!("{path}: {:.1}s, peak {:.1} dBFS", samples.len() as f32 / SRF, 20.0 * peak.log10());
}

fn main() {
    std::fs::create_dir_all("samples/dry").unwrap();
    use Vowel::*;

    // 1. A held note 30 cents sharp with natural vibrato: how hard is the
    //    snap, and does the reference keep or flatten the vibrato?
    let notes = [Note { vibrato: 0.35, ..note(0.2, 3.0, 57.3, A) }];
    write("01_sustain_sharp", &render(&notes, &[], 3.5, 1));

    // 2. Sloppy A-minor melody: off-key notes, scoops, vowel changes.
    let melody: [(f32, Vowel, f32); 8] = [
        (57.25, A, 0.5),
        (60.3, E, 0.4),
        (63.85, I, 0.6),
        (62.2, O, 0.4),
        (59.75, A, 0.4),
        (59.3, U, 0.4),
        (57.4, A, 1.2),
        (64.15, E, 0.8),
    ];
    let mut t = 0.2;
    let notes: Vec<Note> = melody
        .iter()
        .enumerate()
        .map(|(i, &(m, v, d))| {
            let n = Note { scoop: if i % 2 == 0 { (0.8, 90.0) } else { (0.0, 0.0) }, ..note(t, d, m, v) };
            t += d + 0.03;
            n
        })
        .collect();
    write("02_melody_sloppy", &render(&notes, &[], t + 0.3, 2));

    // 3. Slow glide A2 -> A3 over 4 s: shows the stepping pattern and
    //    note-change speed. Done as one long note with a huge "scoop".
    let notes = [Note { scoop: (12.0, 4000.0), vibrato: 0.0, ..note(0.2, 4.5, 57.0, A) }];
    write("03_glide_octave", &render(&notes, &[], 5.0, 3));

    // 4. Same note at six levels, quiet to loud: measures compression and
    //    limiting (input level vs output level).
    let notes: Vec<Note> = (0..6)
        .map(|i| Note { db: -36.0 + 6.0 * i as f32, vibrato: 0.0, ..note(0.2 + i as f32 * 0.8, 0.6, 57.0, A) })
        .collect();
    write("04_level_steps", &render(&notes, &[], 5.2, 4));

    // 5. Phrase with consonants between vowels: unvoiced handling.
    let notes = [
        note(0.35, 0.5, 57.2, A),
        note(1.05, 0.5, 59.8, I),
        note(1.75, 0.7, 60.3, O),
        note(2.65, 0.6, 57.1, E),
    ];
    let consonants = [
        Consonant { start: 0.15, dur: 0.18, db: -24.0, bright: true },
        Consonant { start: 0.9, dur: 0.04, db: -18.0, bright: false },
        Consonant { start: 1.58, dur: 0.15, db: -24.0, bright: true },
        Consonant { start: 2.5, dur: 0.05, db: -18.0, bright: false },
        Consonant { start: 3.3, dur: 0.2, db: -26.0, bright: true },
    ];
    write("05_consonants", &render(&notes, &consonants, 3.8, 5));
}
