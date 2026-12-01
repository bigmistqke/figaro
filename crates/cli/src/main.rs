//! Offline renderer: run a WAV file through the Snaptune engine.
//!
//!   snaptune <in.wav> <out.wav> [--mode grain|vocoder] [--detail high|medium|low] [--key C#] [--scale minor] [--retune 0] [--amount 0.9]
//!            [--naturalness 0..1] [--humanize ..] [--flex ..] [--vibrato ..]
//!            [--mix 1] [--gate -55] [--smooth 0.2] [--consonants 2]
//!            [--comp-threshold -19] [--comp-ratio 1.5] [--comp-attack 141]
//!            [--comp-release 345] [--comp-makeup 2]
//!            [--gain 3] [--no-limiter] [--ceiling dBFS] [--plain]
//!
//! Options apply in order, so `--plain --smooth 0.5` turns the tone chain
//! off except for the smoothing.
//!
//! Multi-channel input is summed to mono; output is mono, 32-bit float,
//! with the engine latency removed so it lines up with the input.

use snaptune_dsp::{Detail, Engine, Mode, Scale, Settings};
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
            "-h" | "--help" => {
                println!("usage: snaptune <in.wav> <out.wav> [--mode grain|vocoder] [--detail high|medium|low] [--key C#] [--scale major|minor|chromatic|harmonic-minor|major-pentatonic|minor-pentatonic|blues] [--retune ms] [--amount 0..1] [--naturalness|--humanize|--flex|--vibrato 0..1] [--mix 0..1] [--gate dBFS] [--smooth 0..1] [--consonants dB] [--comp-threshold dB] [--comp-ratio n (1 = off)] [--comp-attack ms] [--comp-release ms] [--comp-makeup dB] [--gain dB] [--no-limiter] [--plain (tuning only, no tone chain)] [--lookahead ms]");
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
    engine.process_block(&mut buf);

    let out_spec = hound::WavSpec {
        channels: 1,
        sample_rate: spec.sample_rate,
        bits_per_sample: 32,
        sample_format: hound::SampleFormat::Float,
    };
    let mut writer = hound::WavWriter::create(output, out_spec).map_err(|e| e.to_string())?;
    for &s in &buf[latency..] {
        writer.write_sample(s).map_err(|e| e.to_string())?;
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
