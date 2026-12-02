use figaro_dsp::pitch::PitchDetector;
use figaro_dsp::scale::freq_to_midi;
use figaro_dsp::{Engine, Scale, Settings, MAX_FREQ, MIN_FREQ};

const SR: f32 = 48_000.0;

/// Band-limited-ish sawtooth whose pitch follows `freq(t)`.
fn synth(len: usize, freq: impl Fn(f32) -> f32) -> Vec<f32> {
    let mut phase = 0.0f32;
    (0..len)
        .map(|i| {
            let f = freq(i as f32 / SR);
            phase = (phase + f / SR).fract();
            let mut s = 0.0;
            let mut k = 1;
            while k as f32 * f < 8000.0 {
                s += (2.0 * std::f32::consts::PI * k as f32 * phase).sin() / k as f32;
                k += 1;
            }
            0.3 * s
        })
        .collect()
}

/// Plain, full-strength pitch correction in Grain mode: no tone chain, and
/// every cent of error corrected, so tests can check for exact notes.
fn dry_settings() -> Settings {
    Settings { mode: figaro_dsp::Mode::Grain, amount: 1.0, ..Settings::default().bypass_tone() }
}

/// Pitch (MIDI) of `input` after processing with `settings`, latency skipped.
fn tuned_track(input: &[f32], settings: Settings) -> Vec<f32> {
    let mut engine = Engine::new(SR);
    engine.set_settings(settings);
    let mut output = input.to_vec();
    engine.process_block(&mut output);
    let skip = engine.latency() + (SR * 0.3) as usize;
    track(&output[skip..]).into_iter().flatten().collect()
}

fn spread_cents(p: &[f32]) -> f32 {
    let mean = p.iter().sum::<f32>() / p.len() as f32;
    (p.iter().map(|m| (m - mean).powi(2)).sum::<f32>() / p.len() as f32).sqrt() * 100.0
}

/// 30 cents sharp A3 with 40-cent, 5.5 Hz vibrato.
fn vibrato_note() -> Vec<f32> {
    synth((SR * 2.0) as usize, |t| {
        440.0 * 2f32.powf((57.3 + 0.4 * (std::f32::consts::TAU * 5.5 * t).sin() - 69.0) / 12.0)
    })
}

/// Detected pitch (MIDI) per 10 ms frame.
fn track(signal: &[f32]) -> Vec<Option<f32>> {
    let mut det = PitchDetector::new(SR, MIN_FREQ, MAX_FREQ);
    let hop = (SR * 0.01) as usize;
    let mut out = Vec::new();
    for (i, &x) in signal.iter().enumerate() {
        det.push(x);
        if i % hop == hop - 1 {
            out.push(det.analyze().map(|e| freq_to_midi(e.freq)));
        }
    }
    out
}

#[test]
fn hard_tune_snaps_glide_to_semitones() {
    // Slow glide from A3 to E4 (seven semitones over 3 s).
    let input = synth((SR * 3.0) as usize, |t| 220.0 * 2f32.powf(t * 7.0 / 3.0 / 12.0));
    let mut engine = Engine::new(SR);
    engine.set_settings(Settings { scale: Scale::Chromatic, retune_ms: 0.0, ..dry_settings() });
    let mut output = input.clone();
    engine.process_block(&mut output);

    let skip = engine.latency() + (SR * 0.1) as usize;
    let pitches: Vec<f32> = track(&output[skip..]).into_iter().flatten().collect();
    assert!(pitches.len() > 200, "output mostly unvoiced: {} frames", pitches.len());

    let on_note = pitches.iter().filter(|m| (*m - m.round()).abs() < 0.12).count();
    let ratio = on_note as f32 / pitches.len() as f32;
    // Frames straddling a note change are allowed to miss.
    assert!(ratio > 0.85, "only {:.0}% of frames on a semitone", ratio * 100.0);

    // The input itself is mostly *off* semitones, so this is a real change.
    let input_pitches: Vec<f32> = track(&input).into_iter().flatten().collect();
    let input_on = input_pitches.iter().filter(|m| (*m - m.round()).abs() < 0.12).count();
    assert!((input_on as f32 / input_pitches.len() as f32) < 0.4);
}

#[test]
fn snaps_into_key() {
    // Steady C#4 (61) in C major must come out as C4 or D4, here 61.3 -> D4.
    let input = synth((SR * 1.0) as usize, |_| 440.0 * 2f32.powf((61.3 - 69.0) / 12.0));
    let mut engine = Engine::new(SR);
    engine.set_settings(Settings { key: 0, scale: Scale::Major, ..dry_settings() });
    let mut output = input.clone();
    engine.process_block(&mut output);

    let skip = engine.latency() + (SR * 0.1) as usize;
    let pitches: Vec<f32> = track(&output[skip..]).into_iter().flatten().collect();
    let mean = pitches.iter().sum::<f32>() / pitches.len() as f32;
    assert!((mean - 62.0).abs() < 0.05, "mean output pitch {mean}");
}

#[test]
fn in_tune_input_passes_nearly_unchanged() {
    let input = synth((SR * 1.0) as usize, |_| 440.0);
    let mut engine = Engine::new(SR);
    engine.set_settings(dry_settings());
    let mut output = input.clone();
    engine.process_block(&mut output);

    // PSOLA reads grains at a slowly drifting sub-period offset, which is
    // inaudible but breaks a naive sample comparison. Compare per 50 ms
    // block at the best lag within one period of the nominal latency.
    let lat = engine.latency() as i64;
    let period = (SR / 440.0).ceil() as i64;
    let block = (SR * 0.05) as usize;
    let mut worst = f64::INFINITY;
    let mut start = lat as usize + (SR * 0.2) as usize;
    while start + block < output.len() {
        let best = (-period..=period)
            .map(|off| {
                let (mut err, mut energy) = (0.0f64, 0.0f64);
                for i in start..start + block {
                    let x = input[(i as i64 - lat + off) as usize] as f64;
                    err += (output[i] as f64 - x).powi(2);
                    energy += x * x;
                }
                10.0 * (energy / err).log10()
            })
            .fold(f64::NEG_INFINITY, f64::max);
        worst = worst.min(best);
        start += block;
    }
    assert!(worst > 20.0, "worst block SNR {worst:.1} dB");
}

#[test]
fn silence_stays_silent_and_finite() {
    let mut engine = Engine::new(SR);
    let mut buf = vec![0.0; 48_000];
    engine.process_block(&mut buf);
    assert!(buf.iter().all(|x| *x == 0.0));
}

#[test]
fn noise_does_not_blow_up() {
    let mut seed = 1u32;
    let mut buf: Vec<f32> = (0..96_000)
        .map(|_| {
            seed = seed.wrapping_mul(1664525).wrapping_add(1013904223);
            (seed as f32 / u32::MAX as f32 - 0.5) * 0.5
        })
        .collect();
    let mut engine = Engine::new(SR);
    engine.set_settings(dry_settings());
    engine.process_block(&mut buf);
    assert!(buf.iter().all(|x| x.is_finite() && x.abs() < 2.0));
}

#[test]
fn vibrato_control_keeps_or_flattens_vibrato() {
    let input = vibrato_note();
    let flat = spread_cents(&tuned_track(&input, dry_settings()));
    let kept = spread_cents(&tuned_track(&input, Settings { vibrato: 1.0, ..dry_settings() }));
    assert!(flat < 5.0, "hard snap should flatten vibrato, spread {flat:.1}c");
    assert!(kept > 15.0, "vibrato 1.0 should keep vibrato, spread {kept:.1}c");
    // Kept vibrato is centred on the note, not on the sharp input.
    let p = tuned_track(&input, Settings { vibrato: 1.0, ..dry_settings() });
    let mean = p.iter().sum::<f32>() / p.len() as f32;
    assert!((mean - 57.0).abs() < 0.08, "vibrato centre {mean}");
}

#[test]
fn flex_lets_far_pitches_through() {
    // 40 cents off: corrected at flex 0, left alone at flex 1.
    let input = synth((SR * 1.0) as usize, |_| 440.0 * 2f32.powf((57.4 - 69.0) / 12.0));
    let mean = |p: Vec<f32>| p.iter().sum::<f32>() / p.len() as f32;
    let hard = mean(tuned_track(&input, dry_settings()));
    let flex = mean(tuned_track(&input, Settings { flex: 1.0, ..dry_settings() }));
    assert!((hard - 57.0).abs() < 0.05, "flex 0: {hard}");
    assert!((flex - 57.4).abs() < 0.05, "flex 1: {flex}");
}

#[test]
fn humanize_relaxes_sustained_notes() {
    let input = vibrato_note();
    let hard = spread_cents(&tuned_track(&input, dry_settings()));
    let human = spread_cents(&tuned_track(&input, Settings { humanize: 1.0, ..dry_settings() }));
    assert!(human > hard + 5.0, "humanize should let the held note move: {hard:.1}c -> {human:.1}c");
}

#[test]
fn gate_pushes_down_quiet_noise() {
    let mut seed = 7u32;
    let noise: Vec<f32> = (0..48_000)
        .map(|_| {
            seed = seed.wrapping_mul(1664525).wrapping_add(1013904223);
            (seed as f32 / u32::MAX as f32 - 0.5) * 0.002 // about -60 dBFS
        })
        .collect();
    let rms = |v: &[f32]| (v.iter().map(|x| x * x).sum::<f32>() / v.len() as f32).sqrt();
    let run = |gate_db: f32| {
        let mut e = Engine::new(SR);
        e.set_settings(Settings { gate_db, ..dry_settings() });
        let mut b = noise.clone();
        e.process_block(&mut b);
        rms(&b[24_000..])
    };
    let open = run(-120.0);
    let gated = run(-40.0);
    assert!(20.0 * (gated / open).log10() < -15.0, "gate only reduced {:.1} dB", 20.0 * (gated / open).log10());
}

#[test]
fn default_tone_chain_is_stable() {
    let mut buf = synth((SR * 2.0) as usize, |t| 220.0 + 50.0 * t);
    let mut engine = Engine::new(SR);
    engine.process_block(&mut buf);
    assert!(buf.iter().all(|x| x.is_finite() && x.abs() <= 0.9));
}

#[test]
fn lookahead_changes_latency_and_still_snaps() {
    let input = synth((SR * 1.5) as usize, |_| 440.0 * 2f32.powf((57.3 - 69.0) / 12.0));
    let mut engine = Engine::new(SR);
    engine.set_settings(dry_settings());
    let default_latency = engine.latency();

    assert!(engine.set_lookahead_ms(0.0));
    assert!(!engine.set_lookahead_ms(0.0), "unchanged value reports no change");
    let low = engine.latency();
    assert_eq!(default_latency - low, (SR * figaro_dsp::DEFAULT_LOOKAHEAD_MS * 0.001) as usize);

    for ms in [0.0, figaro_dsp::MAX_LOOKAHEAD_MS] {
        engine.set_lookahead_ms(ms);
        let mut out = input.clone();
        engine.process_block(&mut out);
        let skip = engine.latency() + (SR * 0.3) as usize;
        let p: Vec<f32> = track(&out[skip..]).into_iter().flatten().collect();
        let mean = p.iter().sum::<f32>() / p.len() as f32;
        assert!((mean - 57.0).abs() < 0.05, "lookahead {ms} ms: mean pitch {mean}");
        engine.reset();
    }
}

#[test]
fn amount_keeps_a_share_of_the_deviation() {
    // 40 cents sharp of A3: at 90% correction, 4 cents remain.
    let input = synth((SR * 1.0) as usize, |_| 440.0 * 2f32.powf((57.4 - 69.0) / 12.0));
    let p = tuned_track(&input, Settings { amount: 0.9, ..dry_settings() });
    let mean = p.iter().sum::<f32>() / p.len() as f32;
    assert!((mean - 57.04).abs() < 0.015, "mean pitch {mean}, expected 57.04");
}

#[test]
fn resynthesis_keeps_the_top_end() {
    // An in-tune note with harmonics up to 16 kHz goes through the grain
    // resynthesis unshifted; with grains read at fractional positions, the
    // interpolation must not dull it. High-frequency energy is measured
    // through the second difference, which strongly favours the top end.
    let f = 440.0 * 2f32.powf((57.0 - 69.0) / 12.0);
    let input: Vec<f32> = (0..SR as usize)
        .map(|i| {
            let t = i as f32 / SR;
            (1..)
                .take_while(|k| *k as f32 * f < 16_000.0)
                .map(|k| (std::f32::consts::TAU * k as f32 * f * t).sin() / k as f32)
                .sum::<f32>()
                * 0.2
        })
        .collect();
    let mut engine = Engine::new(SR);
    engine.set_settings(dry_settings());
    let mut out = input.clone();
    engine.process_block(&mut out);
    let skip = engine.latency() + (SR * 0.2) as usize;
    let hf = |v: &[f32]| v.windows(3).map(|w| (w[0] - 2.0 * w[1] + w[2]).powi(2)).sum::<f32>() / v.len() as f32;
    let rms = |v: &[f32]| v.iter().map(|x| x * x).sum::<f32>() / v.len() as f32;
    let tilt_in = hf(&input[skip..]) / rms(&input[skip..]);
    let tilt_out = hf(&out[skip..]) / rms(&out[skip..]);
    let loss_db = 10.0 * (tilt_out / tilt_in).log10();
    assert!(loss_db > -0.3, "top end lost {loss_db:.2} dB relative to the whole signal");
}

fn vocoder_settings() -> Settings {
    Settings { mode: figaro_dsp::Mode::Vocoder, ..dry_settings() }
}

#[test]
fn vocoder_snaps_glide_to_semitones() {
    let input = synth((SR * 3.0) as usize, |t| 220.0 * 2f32.powf(t * 7.0 / 3.0 / 12.0));
    let p = tuned_track(&input, Settings { scale: Scale::Chromatic, ..vocoder_settings() });
    assert!(p.len() > 200, "output mostly unvoiced: {} frames", p.len());
    let on = p.iter().filter(|m| (*m - m.round()).abs() < 0.12).count() as f32 / p.len() as f32;
    assert!(on > 0.85, "only {:.0}% of frames on a semitone", on * 100.0);
}

#[test]
fn vocoder_snaps_into_key() {
    let input = synth((SR * 1.0) as usize, |_| 440.0 * 2f32.powf((61.3 - 69.0) / 12.0));
    let p = tuned_track(&input, Settings { key: 0, scale: Scale::Major, ..vocoder_settings() });
    let mean = p.iter().sum::<f32>() / p.len() as f32;
    assert!((mean - 62.0).abs() < 0.05, "mean output pitch {mean}");
}

#[test]
fn vocoder_keeps_level_and_spectrum_of_in_tune_note() {
    // Rich in-tune note: level within 1 dB, and the band below the
    // crossover (rebuilt) and above it (passed through) both preserved.
    let input = synth((SR * 1.5) as usize, |_| 220.0);
    let mut engine = Engine::new(SR);
    engine.set_settings(vocoder_settings());
    let mut out = input.clone();
    engine.process_block(&mut out);
    let lat = engine.latency();
    let a = lat + (SR * 0.3) as usize;
    let rms = |v: &[f32]| (v.iter().map(|x| x * x).sum::<f32>() / v.len() as f32).sqrt();
    let level = 20.0 * (rms(&out[a..]) / rms(&input[a - lat..input.len() - lat])).log10();
    assert!(level.abs() < 1.0, "level changed by {level:.2} dB");
    let hf = |v: &[f32]| v.windows(3).map(|w| (w[0] - 2.0 * w[1] + w[2]).powi(2)).sum::<f32>() / v.len() as f32;
    let tilt = 10.0 * ((hf(&out[a..]) / rms(&out[a..]).powi(2)) / (hf(&input[a - lat..input.len() - lat]) / rms(&input[a - lat..input.len() - lat]).powi(2))).log10();
    assert!(tilt.abs() < 1.5, "spectral tilt changed by {tilt:.2} dB");
}

#[test]
fn vocoder_is_silent_on_silence_and_stable_on_noise() {
    let mut engine = Engine::new(SR);
    engine.set_settings(vocoder_settings());
    let mut silent = vec![0.0; 48_000];
    engine.process_block(&mut silent);
    assert!(silent.iter().all(|x| *x == 0.0));

    let mut seed = 3u32;
    let mut noise: Vec<f32> = (0..96_000)
        .map(|_| {
            seed = seed.wrapping_mul(1664525).wrapping_add(1013904223);
            (seed as f32 / u32::MAX as f32 - 0.5) * 0.5
        })
        .collect();
    engine.process_block(&mut noise);
    assert!(noise.iter().all(|x| x.is_finite() && x.abs() < 2.0));
}

#[test]
fn vocoder_passes_brief_pitch_blips_in_noise_dry() {
    // Breath with a pitch now and then for a few milliseconds, as in a
    // breathy consonant. Rebuilding harmonics for each blip and passing
    // dry sound between them is heard as a growl: those blips stay dry.
    let mut seed = 7u32;
    let blip = (SR * 0.016) as usize;
    let every = (SR * 0.08) as usize;
    let input: Vec<f32> = (0..(SR * 1.5) as usize)
        .map(|i| {
            seed = seed.wrapping_mul(1664525).wrapping_add(1013904223);
            let noise = (seed as f32 / u32::MAX as f32 - 0.5) * 0.1;
            let tone = if i % every < blip {
                0.4 * (std::f32::consts::TAU * 233.0 * i as f32 / SR).sin()
            } else {
                0.0
            };
            noise + tone
        })
        .collect();
    let mut engine = Engine::new(SR);
    engine.set_settings(vocoder_settings());
    let mut out = input.clone();
    engine.process_block(&mut out);
    let lat = engine.latency();
    let a = (SR * 0.2) as usize;
    let (mut diff, mut total) = (0f64, 0f64);
    for i in a..input.len() - lat {
        diff += ((out[i + lat] - input[i]) as f64).powi(2);
        total += (input[i] as f64).powi(2);
    }
    let residual = 10.0 * (diff / total).log10();
    assert!(residual < -30.0, "blips were rebuilt: output departs from dry by {residual:.1} dB");
}

/// A note that starts at full level on its first sample (a sawtooth starts at
/// zero, which would count as silence for one more sample).
fn note_from_first_sample(len: usize) -> Vec<f32> {
    let mut x = synth(len + 100, |_| 220.0);
    x.drain(..100);
    x[0] = x[0].abs().max(0.1);
    x
}

#[test]
fn after_long_silence_the_engine_sleeps_and_wakes_up_fresh() {
    // A note after two seconds of silence comes out exactly as from a fresh
    // engine: asleep, the engine skips all work, and it wakes in the state it
    // started in. Both modes, with the default tone chain.
    for settings in [Settings { mode: figaro_dsp::Mode::Grain, ..Settings::default() }, Settings::default()] {
        let note = note_from_first_sample(SR as usize);
        let silence = 2 * SR as usize;

        let mut fresh = Engine::new(SR);
        fresh.set_settings(settings);
        let mut expected = note.clone();
        fresh.process_block(&mut expected);

        let mut engine = Engine::new(SR);
        engine.set_settings(settings);
        let mut signal = vec![0.0; silence];
        signal.extend_from_slice(&note);
        engine.process_block(&mut signal);

        assert!(signal[..silence].iter().all(|&y| y == 0.0), "silence came out as sound");
        let differs = signal[silence..].iter().zip(&expected).position(|(a, b)| a != b);
        assert_eq!(differs, None, "{:?}: woke up in another state (first differing sample)", settings.mode);
    }
}

#[test]
fn a_tail_is_not_cut_off_by_sleep() {
    // The output keeps going for the latency after the input stops: the
    // engine must not fall asleep while it still has sound to give.
    let mut engine = Engine::new(SR);
    let mut signal = note_from_first_sample(SR as usize / 2);
    let sung = signal.len();
    signal.extend(vec![0.0; SR as usize]);
    engine.process_block(&mut signal);
    let tail = &signal[sung..sung + engine.latency()];
    let level = (tail.iter().map(|y| y * y).sum::<f32>() / tail.len() as f32).sqrt();
    assert!(level > 0.01, "the last {} samples of the note are missing (rms {level})", engine.latency());
}

#[test]
fn every_vocoder_detail_snaps_and_keeps_the_level() {
    // Medium and Low measure the voice less often: they must still put a
    // note in key, follow a glide onto semitones, and keep the level of an
    // in-tune note, like High.
    use figaro_dsp::Detail;
    for detail in [Detail::High, Detail::Medium, Detail::Low] {
        let settings = Settings { detail, ..vocoder_settings() };

        let input = synth(SR as usize, |_| 440.0 * 2f32.powf((61.3 - 69.0) / 12.0));
        let p = tuned_track(&input, Settings { key: 0, scale: Scale::Major, ..settings });
        let mean = p.iter().sum::<f32>() / p.len() as f32;
        assert!((mean - 62.0).abs() < 0.05, "{detail:?}: mean output pitch {mean}");

        let glide = synth((SR * 3.0) as usize, |t| 220.0 * 2f32.powf(t * 7.0 / 3.0 / 12.0));
        let p = tuned_track(&glide, Settings { scale: Scale::Chromatic, ..settings });
        let on = p.iter().filter(|m| (*m - m.round()).abs() < 0.12).count() as f32 / p.len() as f32;
        assert!(on > 0.85, "{detail:?}: only {:.0}% of frames on a semitone", on * 100.0);

        let note = synth((SR * 1.5) as usize, |_| 220.0);
        let mut engine = Engine::new(SR);
        engine.set_settings(settings);
        let mut out = note.clone();
        engine.process_block(&mut out);
        let (lat, a) = (engine.latency(), engine.latency() + (SR * 0.3) as usize);
        let rms = |v: &[f32]| (v.iter().map(|x| x * x).sum::<f32>() / v.len() as f32).sqrt();
        let level = 20.0 * (rms(&out[a..]) / rms(&note[a - lat..note.len() - lat])).log10();
        assert!(level.abs() < 1.0, "{detail:?}: level changed by {level:.2} dB");
    }
}

/// Pitch (MIDI) of the left and right outputs, with harmony on.
fn harmony_tracks(input: &[f32], settings: Settings) -> (Vec<f32>, Vec<f32>) {
    let mut engine = Engine::new(SR);
    engine.set_settings(settings);
    let (l, r): (Vec<f32>, Vec<f32>) = input.iter().map(|&x| engine.process_stereo(x)).unzip();
    let skip = engine.latency() + (SR * 0.3) as usize;
    let tracked = |s: &[f32]| track(&s[skip..]).into_iter().flatten().collect::<Vec<_>>();
    (tracked(&l), tracked(&r))
}

fn median(mut p: Vec<f32>) -> f32 {
    assert!(!p.is_empty(), "no pitch detected");
    p.sort_by(|a, b| a.partial_cmp(b).unwrap());
    p[p.len() / 2]
}

#[test]
fn a_harmony_voice_sings_on_its_step_of_the_scale() {
    // A3 (57) sung, C major: the lead stays on A3; a voice a 3rd above,
    // alone (blend 1) and in the centre, sings C4 (60). Both modes.
    let input = synth((SR * 1.5) as usize, |_| 220.0);
    for mode in [figaro_dsp::Mode::Grain, figaro_dsp::Mode::Vocoder] {
        let harmony = figaro_dsp::Harmony { on: true, steps: 1 << 8, blend: 1.0, width: 0.0, humanize: 0.0, midi: 0 };
        let (l, r) = harmony_tracks(&input, Settings { mode, harmony, ..dry_settings() });
        for side in [l, r] {
            let m = median(side);
            assert!((m - 60.0).abs() < 0.1, "{mode:?}: the voice sings {m}, not C4 (60)");
        }
    }
}

/// Runs the engine as a host does: 512-sample blocks, with the settings
/// handed over before every block, as the plugin does, and changed while
/// it runs. `changes` are (from which second, settings), in order; the
/// first applies from the start. Returns the left and right outputs.
fn host(input: &[f32], changes: &[(f32, Settings)]) -> (Vec<f32>, Vec<f32>) {
    let mut engine = Engine::new(SR);
    let (mut l, mut r) = (Vec::new(), Vec::new());
    for (b, block) in input.chunks(512).enumerate() {
        let t = (b * 512) as f32 / SR;
        let settings = changes.iter().rev().find(|(from, _)| *from <= t).expect("settings from the start").1;
        engine.set_settings(settings);
        for &x in block {
            let (a, c) = engine.process_stereo(x);
            l.push(a);
            r.push(c);
        }
    }
    (l, r)
}

/// The median pitch (MIDI) of `out` from `from` to `to` seconds.
fn pitch_between(out: &[f32], from: f32, to: f32) -> f32 {
    median(track(&out[(from * SR) as usize..(to * SR) as usize]).into_iter().flatten().collect())
}

/// A3 sung, C major; harmony voices a 3rd above (C4, 60), alone.
fn third_above(mode: figaro_dsp::Mode) -> Settings {
    let harmony = figaro_dsp::Harmony { on: true, steps: 1 << 8, blend: 1.0, width: 0.0, humanize: 0.0, midi: 0 };
    Settings { mode, harmony, ..dry_settings() }
}

const MODES: [figaro_dsp::Mode; 2] = [figaro_dsp::Mode::Grain, figaro_dsp::Mode::Vocoder];

#[test]
fn harmony_switched_on_while_singing_has_its_voice() {
    // In a host Harmony is switched on while the engine runs, and off and
    // on again.
    let input = synth((SR * 4.0) as usize, |_| 220.0);
    for mode in MODES {
        let on = third_above(mode);
        let off = Settings { harmony: figaro_dsp::Harmony { on: false, ..on.harmony }, ..on };
        let (l, _) = host(&input, &[(0.0, off), (1.0, on), (2.0, off), (2.5, on)]);
        for (from, to) in [(1.4, 2.0), (2.9, 4.0)] {
            let m = pitch_between(&l, from, to);
            assert!((m - 60.0).abs() < 0.1, "{mode:?}: from {from} s the voice sings {m}, not C4 (60)");
        }
    }
}

#[test]
fn six_lit_steps_give_six_voices() {
    // A3 sung, C major. An octave and a 3rd below, a 2nd, 3rd and 5th
    // above and an octave above: A2, F3, B3, C4, E4 and A4.
    let input = synth((SR * 1.0) as usize, |_| 220.0);
    let steps = 1 << 0 | 1 << 5 | 1 << 7 | 1 << 8 | 1 << 10 | 1 << 13;
    for mode in MODES {
        let harmony = figaro_dsp::Harmony { steps, ..third_above(mode).harmony };
        let mut engine = Engine::new(SR);
        for block in input.chunks(512) {
            engine.set_settings(Settings { harmony, ..third_above(mode) });
            for &x in block {
                engine.process_stereo(x);
            }
        }
        let notes: Vec<i32> = engine.status().voice_notes.iter().flatten().copied().collect();
        assert_eq!(notes, [45, 53, 59, 60, 64, 69], "{mode:?}");
    }
}

#[test]
fn harmony_voices_sing_after_the_mode_is_switched() {
    let input = synth((SR * 3.0) as usize, |_| 220.0);
    for (a, b) in [(MODES[0], MODES[1]), (MODES[1], MODES[0])] {
        let (l, _) = host(&input, &[(0.0, third_above(a)), (1.5, third_above(b))]);
        let m = pitch_between(&l, 1.9, 3.0);
        assert!((m - 60.0).abs() < 0.1, "{a:?} to {b:?}: the voice sings {m}, not C4 (60)");
    }
}

#[test]
fn harmony_voices_sing_after_the_lookahead_changes() {
    let input = synth((SR * 3.0) as usize, |_| 220.0);
    for mode in MODES {
        let mut engine = Engine::new(SR);
        engine.set_settings(third_above(mode));
        let mut l = Vec::new();
        for (b, block) in input.chunks(512).enumerate() {
            if b * 512 >= (SR * 1.5) as usize {
                engine.set_lookahead_ms(5.0);
            }
            engine.set_settings(third_above(mode));
            l.extend(block.iter().map(|&x| engine.process_stereo(x).0));
        }
        let m = pitch_between(&l, 1.9, 3.0);
        assert!((m - 60.0).abs() < 0.1, "{mode:?}: the voice sings {m}, not C4 (60)");
    }
}

#[test]
fn harmony_voices_sing_again_after_a_pause() {
    // A pause long enough for the engine to sleep, then the note again.
    let note = synth((SR * 1.0) as usize, |_| 220.0);
    let input: Vec<f32> = note.iter().copied().chain(std::iter::repeat(0.0).take((SR * 0.5) as usize)).chain(note.iter().copied()).collect();
    for mode in MODES {
        let (l, _) = host(&input, &[(0.0, third_above(mode))]);
        let m = pitch_between(&l, 1.9, 2.5);
        assert!((m - 60.0).abs() < 0.1, "{mode:?}: after the pause the voice sings {m}, not C4 (60)");
    }
}

#[test]
fn harmony_voices_from_midi_sing_the_held_notes() {
    // A3 sung; MIDI holds E4 (64), the only voice, alone.
    let input = synth((SR * 1.5) as usize, |_| 220.0);
    let harmony = figaro_dsp::Harmony { on: true, midi: 1 << 64, blend: 1.0, width: 0.0, humanize: 0.0, steps: 0 };
    let (l, _) = harmony_tracks(&input, Settings { mode: figaro_dsp::Mode::Vocoder, harmony, ..dry_settings() });
    let m = median(l);
    assert!((m - 64.0).abs() < 0.1, "the voice sings {m}, not E4 (64)");
}

#[test]
fn with_harmony_off_stereo_is_the_mono_output_twice() {
    let input = vibrato_note();
    let settings = Settings::default();
    let mut mono = Engine::new(SR);
    mono.set_settings(settings);
    let mut stereo = Engine::new(SR);
    stereo.set_settings(settings);
    for &x in &input {
        let y = mono.process_sample(x);
        assert_eq!(stereo.process_stereo(x), (y, y));
    }
}
