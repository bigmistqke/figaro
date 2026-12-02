//! Offline renderer: run a WAV file through the Figaro engine.
//!
//!   figaro <in.wav> <out.wav> [--mode grain|vocoder] [--detail high|medium|low] [--key C#] [--scale minor] [--retune 0] [--amount 0.9]
//!            [--naturalness 0..1] [--humanize ..] [--flex ..] [--vibrato ..]
//!            [--mix 1] [--gate -55] [--smooth 0.2] [--consonants 2]
//!            [--comp-threshold -19] [--comp-ratio 1.5] [--comp-attack 141]
//!            [--comp-release 345] [--comp-makeup 2]
//!            [--gain 3] [--no-limiter] [--ceiling dBFS] [--plain]
//!            [--harmony 3,5 | --harmony-midi C4,E4] [--blend 0.5] [--width 0.5] [--voice-humanize 0.3]
//!            [--vib-rate 5.5] [--vib-depth 30] [--vib-onset 200]
//!
//! Options apply in order, so `--plain --smooth 0.5` turns the tone chain
//! off except for the smoothing.
//!
//! Multi-channel input is summed to mono; output is mono (stereo with
//! harmony), 32-bit float, with the engine latency removed so it lines up
//! with the input.
//!
//! `--harmony` takes steps of the scale for the voices, comma-separated:
//! 2 to 8 above, -2 to -8 below. `--harmony-midi` takes
//! notes (C4, F#3, …) as if held on a MIDI keyboard.

use figaro_dsp::{Detail, Engine, Mode, Scale, Settings};
use std::process::ExitCode;

fn parse_key(s: &str) -> Option<u8> {
    const NAMES: [&str; 12] = ["c", "c#", "d", "d#", "e", "f", "f#", "g", "g#", "a", "a#", "b"];
    let s = s.to_lowercase().replace("db", "c#").replace("eb", "d#").replace("gb", "f#");
    let s = s.replace("ab", "g#").replace("bb", "a#");
    NAMES.iter().position(|n| *n == s).map(|i| i as u8)
}

fn parse_scale(s: &str) -> Option<Scale> {
    Some(match s.to_lowercase().as_str() {
        "chromatic" => Scale::Chromatic,
        "major" => Scale::Major,
        "minor" => Scale::Minor,
        "harmonic-minor" => Scale::HarmonicMinor,
        "major-pentatonic" => Scale::MajorPentatonic,
        "minor-pentatonic" => Scale::MinorPentatonic,
        "blues" => Scale::Blues,
        _ => return None,
    })
}

/// "3,5,-8" to bits of `figaro_dsp::harmony::STEPS`.
fn parse_steps(s: &str) -> Option<u16> {
    const NAMES: [&str; 14] = ["-8", "-7", "-6", "-5", "-4", "-3", "-2", "2", "3", "4", "5", "6", "7", "8"];
    s.split(',').try_fold(0u16, |m, step| NAMES.iter().position(|n| *n == step.trim()).map(|i| m | (1 << i)))
}

/// "C4,F#3" to exact MIDI notes (C4 = 60).
fn parse_notes(s: &str) -> Option<u128> {
    s.split(',').try_fold(0u128, |m, note| {
        let note = note.trim();
        let split = note.find(|c: char| c.is_ascii_digit() || c == '-')?;
        let class = parse_key(&note[..split])? as i32;
        let octave: i32 = note[split..].parse().ok()?;
        let n = 12 * (octave + 1) + class;
        (0..128).contains(&n).then(|| m | (1 << n))
    })
}

fn run() -> Result<(), String> {
    let args: Vec<String> = std::env::args().skip(1).collect();
    let mut positional = Vec::new();
    let mut settings = Settings::default();
    let mut lookahead_ms: Option<f32> = None;
    let mut it = args.iter();
    while let Some(arg) = it.next() {
        let mut value = |name: &str| {
            it.next().cloned().ok_or_else(|| format!("{name} needs a value"))
        };
        let num = |v: String| v.parse::<f32>().map_err(|e| format!("bad number {v}: {e}"));
        match arg.as_str() {
            "--key" => {
                let v = value("--key")?;
                settings.key = parse_key(&v).ok_or(format!("unknown key {v}"))?;
            }
            "--scale" => {
                let v = value("--scale")?;
                settings.scale = parse_scale(&v).ok_or(format!("unknown scale {v}"))?;
            }
            "--mode" => {
                let v = value("--mode")?;
                settings.mode = match v.to_lowercase().as_str() {
                    "grain" => Mode::Grain,
                    "vocoder" => Mode::Vocoder,
                    _ => return Err(format!("unknown mode {v} (grain or vocoder)")),
                };
            }
            "--detail" => {
                let v = value("--detail")?;
                settings.detail = match v.to_lowercase().as_str() {
                    "high" => Detail::High,
                    "medium" => Detail::Medium,
                    "low" => Detail::Low,
                    _ => return Err(format!("unknown detail {v} (high, medium or low)")),
                };
            }
            "--retune" => settings.retune_ms = num(value("--retune")?)?,
            "--amount" => settings.amount = num(value("--amount")?)?,
            "--naturalness" => settings.naturalness = num(value("--naturalness")?)?,
            "--humanize" => settings.humanize = num(value("--humanize")?)?,
            "--flex" => settings.flex = num(value("--flex")?)?,
            "--vibrato" => settings.vibrato = num(value("--vibrato")?)?,
            "--mix" => settings.mix = num(value("--mix")?)?,
            "--gate" => settings.gate_db = num(value("--gate")?)?,
            "--smooth" => settings.smooth = num(value("--smooth")?)?,
            "--consonants" => settings.consonants_db = num(value("--consonants")?)?,
            "--plain" => settings = settings.bypass_tone(),
            "--lookahead" => lookahead_ms = Some(num(value("--lookahead")?)?),
            "--comp-threshold" => settings.compressor.threshold_db = num(value("--comp-threshold")?)?,
            "--comp-ratio" => settings.compressor.ratio = num(value("--comp-ratio")?)?,
            "--comp-attack" => settings.compressor.attack_ms = num(value("--comp-attack")?)?,
            "--comp-release" => settings.compressor.release_ms = num(value("--comp-release")?)?,
            "--comp-makeup" => settings.compressor.makeup_db = num(value("--comp-makeup")?)?,
            "--gain" => settings.output_gain_db = num(value("--gain")?)?,
            "--no-limiter" => settings.limiter = false,
            "--ceiling" => settings.limiter_db = num(value("--ceiling")?)?,
            "--harmony" => {
                let v = value("--harmony")?;
                settings.harmony.steps = parse_steps(&v).ok_or(format!("bad steps {v} (like 3,5,-8)"))?;
                settings.harmony.on = true;
            }
            "--harmony-midi" => {
                let v = value("--harmony-midi")?;
                settings.harmony.midi = parse_notes(&v).ok_or(format!("bad notes {v} (like C4,E4)"))?;
                settings.harmony.on = true;
            }
            "--vib-rate" => {
                settings.added_vibrato.rate_hz = num(value("--vib-rate")?)?;
                settings.added_vibrato.on = true;
            }
            "--vib-depth" => {
                settings.added_vibrato.depth_cents = num(value("--vib-depth")?)?;
                settings.added_vibrato.on = true;
            }
            "--vib-onset" => {
                settings.added_vibrato.onset_ms = num(value("--vib-onset")?)?;
                settings.added_vibrato.on = true;
            }
            "--blend" => settings.harmony.blend = num(value("--blend")?)?,
            "--width" => settings.harmony.width = num(value("--width")?)?,
            "--voice-humanize" => settings.harmony.humanize = num(value("--voice-humanize")?)?,
            "-h" | "--help" => {
                println!("usage: figaro <in.wav> <out.wav> [--mode grain|vocoder] [--detail high|medium|low] [--key C#] [--scale major|minor|chromatic|harmonic-minor|major-pentatonic|minor-pentatonic|blues] [--retune ms] [--amount 0..1] [--naturalness|--humanize|--flex|--vibrato 0..1] [--mix 0..1] [--gate dBFS] [--smooth 0..1] [--consonants dB] [--comp-threshold dB] [--comp-ratio n (1 = off)] [--comp-attack ms] [--comp-release ms] [--comp-makeup dB] [--gain dB] [--no-limiter] [--plain (tuning only, no tone chain)] [--lookahead ms] [--harmony steps like 3,5,-8 | --harmony-midi notes like C4,E4] [--blend 0..1] [--width 0..1] [--voice-humanize 0..1] [--vib-rate Hz] [--vib-depth cents] [--vib-onset ms (any of these adds a vibrato)]");
                return Ok(());
            }
            _ => positional.push(arg.clone()),
        }
    }
    let [input, output] = positional.as_slice() else {
        return Err("expected <in.wav> <out.wav> (see --help)".into());
    };

    let mut reader = hound::WavReader::open(input).map_err(|e| format!("{input}: {e}"))?;
    let spec = reader.spec();
    let channels = spec.channels as usize;
    let samples: Vec<f32> = match spec.sample_format {
        hound::SampleFormat::Float => reader.samples::<f32>().collect::<Result<_, _>>(),
        hound::SampleFormat::Int => {
            let scale = 1.0 / (1u64 << (spec.bits_per_sample - 1)) as f32;
            reader.samples::<i32>().map(|s| s.map(|v| v as f32 * scale)).collect()
        }
    }
    .map_err(|e| e.to_string())?;
    let mono: Vec<f32> =
        samples.chunks(channels).map(|f| f.iter().sum::<f32>() / channels as f32).collect();

    let mut engine = match lookahead_ms {
        Some(ms) => Engine::with_lookahead(spec.sample_rate as f32, ms),
        None => Engine::new(spec.sample_rate as f32),
    };
    engine.set_settings(settings);
    let latency = engine.latency();
    let mut buf = mono;
    buf.extend(std::iter::repeat(0.0).take(latency));
    let stereo = settings.harmony.on;
    let frames: Vec<(f32, f32)> = buf.iter().map(|&x| engine.process_stereo(x)).collect();

    let out_spec = hound::WavSpec {
        channels: if stereo { 2 } else { 1 },
        sample_rate: spec.sample_rate,
        bits_per_sample: 32,
        sample_format: hound::SampleFormat::Float,
    };
    let mut writer = hound::WavWriter::create(output, out_spec).map_err(|e| e.to_string())?;
    for &(l, r) in &frames[latency..] {
        writer.write_sample(l).map_err(|e| e.to_string())?;
        if stereo {
            writer.write_sample(r).map_err(|e| e.to_string())?;
        }
    }
    writer.finalize().map_err(|e| e.to_string())?;
    eprintln!("wrote {output} ({:?}, latency {latency} samples)", settings);
    Ok(())
}

fn main() -> ExitCode {
    match run() {
        Ok(()) => ExitCode::SUCCESS,
        Err(e) => {
            eprintln!("error: {e}");
            ExitCode::FAILURE
        }
    }
}
