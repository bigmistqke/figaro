//! Thin nih-plug wrapper around `figaro-dsp`, with a window that has a
//! preset bar and every control (`editor.rs`).

use nih_plug::prelude::*;
use nih_plug_egui::EguiState;
use figaro_dsp::{AddedVibrato, CompressorSettings, Detail, Engine, Harmony, Mode, Scale, Settings, DEFAULT_LOOKAHEAD_MS, MAX_LOOKAHEAD_MS};
use std::num::NonZeroU32;
use std::sync::atomic::{AtomicI32, AtomicU16, Ordering};
use std::sync::{Arc, Mutex, RwLock};

mod editor;
pub mod presets;

#[derive(Enum, Debug, PartialEq, Eq, Clone, Copy)]
pub enum Key {
    C,
    #[name = "C#"]
    Cs,
    D,
    #[name = "D#"]
    Ds,
    E,
    F,
    #[name = "F#"]
    Fs,
    G,
    #[name = "G#"]
    Gs,
    A,
    #[name = "A#"]
    As,
    B,
}

#[derive(Enum, Debug, PartialEq, Eq, Clone, Copy)]
pub enum ScaleParam {
    Chromatic,
    Major,
    Minor,
    #[name = "Harmonic Minor"]
    HarmonicMinor,
    #[name = "Major Pentatonic"]
    MajorPentatonic,
    #[name = "Minor Pentatonic"]
    MinorPentatonic,
    Blues,
    /// The notes switched on with the Note parameters (the keyboard).
    Custom,
}

impl From<ScaleParam> for Scale {
    fn from(s: ScaleParam) -> Self {
        match s {
            ScaleParam::Chromatic => Scale::Chromatic,
            ScaleParam::Major => Scale::Major,
            ScaleParam::Minor => Scale::Minor,
            ScaleParam::HarmonicMinor => Scale::HarmonicMinor,
            ScaleParam::MajorPentatonic => Scale::MajorPentatonic,
            ScaleParam::MinorPentatonic => Scale::MinorPentatonic,
            ScaleParam::Blues => Scale::Blues,
            // filled in from the Note parameters by `Figaro::settings`
            ScaleParam::Custom => Scale::Custom(0),
        }
    }
}

#[derive(Enum, Debug, PartialEq, Eq, Clone, Copy)]
pub enum ModeParam {
    Grain,
    Vocoder,
}

#[derive(Enum, Debug, PartialEq, Eq, Clone, Copy)]
pub enum DetailParam {
    High,
    Medium,
    Low,
}

/// Where the harmony voices' notes come from.
#[derive(Enum, Debug, PartialEq, Eq, Clone, Copy)]
pub enum HarmonySourceParam {
    /// Steps of the scale above or below the lead.
    Scale,
    /// The notes held on a MIDI keyboard.
    #[name = "MIDI"]
    Midi,
}

impl From<DetailParam> for Detail {
    fn from(d: DetailParam) -> Self {
        match d {
            DetailParam::High => Detail::High,
            DetailParam::Medium => Detail::Medium,
            DetailParam::Low => Detail::Low,
        }
    }
}

impl From<ModeParam> for Mode {
    fn from(m: ModeParam) -> Self {
        match m {
            ModeParam::Grain => Mode::Grain,
            ModeParam::Vocoder => Mode::Vocoder,
        }
    }
}

#[derive(Params)]
pub struct FigaroParams {
    #[id = "mode"]
    pub mode: EnumParam<ModeParam>,
    #[id = "key"]
    pub key: EnumParam<Key>,
    #[id = "scale"]
    pub scale: EnumParam<ScaleParam>,
    #[id = "retune"]
    pub retune_ms: FloatParam,
    #[id = "amount"]
    pub amount: FloatParam,
    #[id = "natural"]
    pub naturalness: FloatParam,
    #[id = "humanize"]
    pub humanize: FloatParam,
    #[id = "flex"]
    pub flex: FloatParam,
    /// How much of the singer's own vibrato is kept (the window's Keep).
    #[id = "vibrato"]
    pub vibrato: FloatParam,
    /// A vibrato added on top (the Vibrato column, its dot and knobs).
    #[id = "vibrato_on"]
    pub vibrato_on: BoolParam,
    #[id = "vibrato_rate"]
    pub vibrato_rate: FloatParam,
    #[id = "vibrato_depth"]
    pub vibrato_depth: FloatParam,
    #[id = "vibrato_onset"]
    pub vibrato_onset: FloatParam,
    #[id = "mix"]
    pub mix: FloatParam,
    #[id = "gate"]
    pub gate: FloatParam,
    #[id = "smooth"]
    pub smooth: FloatParam,
    #[id = "consonants"]
    pub consonants: FloatParam,
    #[id = "comp_thresh"]
    pub comp_threshold: FloatParam,
    #[id = "comp_ratio"]
    pub comp_ratio: FloatParam,
    #[id = "comp_attack"]
    pub comp_attack: FloatParam,
    #[id = "comp_release"]
    pub comp_release: FloatParam,
    #[id = "out"]
    pub output_gain: FloatParam,
    #[id = "limit"]
    pub limiter: BoolParam,
    /// The Tone and Dynamics modules on or bypassed (their dots).
    #[id = "tone"]
    pub tone: BoolParam,
    #[id = "dynamics"]
    pub dynamics: BoolParam,
    #[id = "ceiling"]
    pub ceiling: FloatParam,
    /// How far the pitch detector looks ahead. More = notes in tune from
    /// their first moment; less = lower latency. Changing it changes the
    /// plugin's latency, so it is not automatable.
    #[id = "lookahead"]
    pub lookahead: FloatParam,
    /// How often Vocoder mode measures the voice: Low costs less processor
    /// time, for tracks where that matters more than the last bit of detail.
    #[id = "detail"]
    pub detail: EnumParam<DetailParam>,
    /// The notes of a custom scale, C to B: used when Scale is Custom. The
    /// keyboard in the window sets them.
    #[id = "note_c"]
    pub note_c: BoolParam,
    #[id = "note_cs"]
    pub note_cs: BoolParam,
    #[id = "note_d"]
    pub note_d: BoolParam,
    #[id = "note_ds"]
    pub note_ds: BoolParam,
    #[id = "note_e"]
    pub note_e: BoolParam,
    #[id = "note_f"]
    pub note_f: BoolParam,
    #[id = "note_fs"]
    pub note_fs: BoolParam,
    #[id = "note_g"]
    pub note_g: BoolParam,
    #[id = "note_gs"]
    pub note_gs: BoolParam,
    #[id = "note_a"]
    pub note_a: BoolParam,
    #[id = "note_as"]
    pub note_as: BoolParam,
    #[id = "note_b"]
    pub note_b: BoolParam,

    /// Harmony: extra voices on other notes, in the bar along the window's
    /// bottom.
    #[id = "harmony"]
    pub harmony: BoolParam,
    #[id = "harmony_source"]
    pub harmony_source: EnumParam<HarmonySourceParam>,
    /// From MIDI: keep the last chord sounding after the keys are let go,
    /// until the next is played. Off, the voices stop on release.
    #[id = "harmony_latch"]
    pub harmony_latch: BoolParam,
    /// How many voices may sing at once. Past it, the steps (or MIDI
    /// notes) taken up longest ago go quiet: lit, but muted.
    #[id = "harmony_voices"]
    pub harmony_voices: IntParam,
    /// Which steps of the scale have a voice (from the scale): an octave,
    /// a 7th … a 2nd below, then a 2nd … a 7th and an octave above.
    #[id = "harm_down8"]
    pub harm_down8: BoolParam,
    #[id = "harm_down7"]
    pub harm_down7: BoolParam,
    #[id = "harm_down6"]
    pub harm_down6: BoolParam,
    #[id = "harm_down5"]
    pub harm_down5: BoolParam,
    #[id = "harm_down4"]
    pub harm_down4: BoolParam,
    #[id = "harm_down3"]
    pub harm_down3: BoolParam,
    #[id = "harm_down2"]
    pub harm_down2: BoolParam,
    #[id = "harm_up2"]
    pub harm_up2: BoolParam,
    #[id = "harm_up3"]
    pub harm_up3: BoolParam,
    #[id = "harm_up4"]
    pub harm_up4: BoolParam,
    #[id = "harm_up5"]
    pub harm_up5: BoolParam,
    #[id = "harm_up6"]
    pub harm_up6: BoolParam,
    #[id = "harm_up7"]
    pub harm_up7: BoolParam,
    #[id = "harm_up8"]
    pub harm_up8: BoolParam,
    #[id = "blend"]
    pub blend: FloatParam,
    #[id = "width"]
    pub width: FloatParam,
    #[id = "voice_humanize"]
    pub voice_humanize: FloatParam,

    /// The window's state. Not kept with the project: the window has one
    /// fixed size, and a size saved by an older version would crop it.
    pub editor_state: Arc<EguiState>,
    /// The name of the preset last loaded or saved, kept with the project.
    #[persist = "preset"]
    pub preset_name: Arc<RwLock<String>>,
    /// The lit harmony steps (indices into `harmony_steps`), in the order
    /// they were lit, oldest first: which are muted past Voices depends on
    /// it, so it is kept with the project.
    #[persist = "harmony-order"]
    pub harmony_order: Arc<Mutex<Vec<u8>>>,
}

/// Brings `order` (step indices, oldest lit first) up to date with the
/// steps lit now (`lit`, a bit per step): unlit steps leave it, newly lit
/// ones join at the end, lowest first. Returns the newest `voices` of them.
fn sounding(order: &mut Vec<u8>, lit: u16, voices: usize) -> u16 {
    order.retain(|&i| i < 14 && lit & (1 << i) != 0);
    for i in 0..14u8 {
        if lit & (1 << i) != 0 && !order.contains(&i) {
            order.push(i);
        }
    }
    order.iter().rev().take(voices).fold(0, |m, &i| m | (1 << i))
}

impl FigaroParams {
    /// The harmony steps, in the order of `figaro_dsp::harmony::STEPS`.
    pub fn harmony_steps(&self) -> [&BoolParam; 14] {
        [
            &self.harm_down8,
            &self.harm_down7,
            &self.harm_down6,
            &self.harm_down5,
            &self.harm_down4,
            &self.harm_down3,
            &self.harm_down2,
            &self.harm_up2,
            &self.harm_up3,
            &self.harm_up4,
            &self.harm_up5,
            &self.harm_up6,
            &self.harm_up7,
            &self.harm_up8,
        ]
    }

    /// The lit harmony steps, bit `i` for `harmony_steps()[i]`.
    pub fn lit_steps(&self) -> u16 {
        self.harmony_steps().iter().enumerate().fold(0, |m, (i, b)| if b.value() { m | (1 << i) } else { m })
    }

    /// The lit harmony steps that sing: the last Voices of them to be lit.
    /// Lighting one more takes over from the one lit longest ago, which
    /// stays lit but muted. Steps lit together (by a preset, or a project
    /// from before the order was kept) count as lit lowest first. `None`
    /// while the window and the audio thread both update the order: the
    /// audio thread doesn't wait for it.
    pub fn sounding_steps(&self) -> Option<u16> {
        let mut order = self.harmony_order.try_lock().ok()?;
        Some(sounding(&mut order, self.lit_steps(), self.harmony_voices.value().max(0) as usize))
    }

    /// The Note parameters, C first.
    pub fn notes(&self) -> [&BoolParam; 12] {
        [
            &self.note_c,
            &self.note_cs,
            &self.note_d,
            &self.note_ds,
            &self.note_e,
            &self.note_f,
            &self.note_fs,
            &self.note_g,
            &self.note_gs,
            &self.note_a,
            &self.note_as,
            &self.note_b,
        ]
    }

    /// The custom scale's notes: bit 0 for C up to bit 11 for B.
    pub fn custom_notes(&self) -> u16 {
        self.notes().iter().enumerate().fold(0, |m, (i, n)| if n.value() { m | (1 << i) } else { m })
    }
}

fn percent(name: &'static str, default: f32) -> FloatParam {
    FloatParam::new(name, default, FloatRange::Linear { min: 0.0, max: 1.0 })
        .with_unit("%")
        .with_value_to_string(formatters::v2s_f32_percentage(0))
        .with_string_to_value(formatters::s2v_f32_percentage())
}

impl Default for FigaroParams {
    fn default() -> Self {
        let d = Settings::default();
        Self {
            mode: EnumParam::new("Mode", ModeParam::Vocoder),
            key: EnumParam::new("Key", Key::C),
            scale: EnumParam::new("Scale", ScaleParam::Major),
            retune_ms: FloatParam::new(
                "Retune Speed",
                0.0,
                FloatRange::Skewed { min: 0.0, max: 400.0, factor: FloatRange::skew_factor(-2.0) },
            )
            .with_unit(" ms")
            .with_step_size(0.1),
            amount: percent("Amount", d.amount),
            naturalness: percent("Naturalness", d.naturalness),
            humanize: percent("Humanize", d.humanize),
            flex: percent("Flex-Tune", d.flex),
            vibrato: percent("Keep Vibrato", d.vibrato),
            vibrato_on: BoolParam::new("Vibrato", d.added_vibrato.on),
            vibrato_rate: FloatParam::new("Vibrato Rate", d.added_vibrato.rate_hz, FloatRange::Linear { min: 1.0, max: 10.0 })
                .with_unit(" Hz")
                .with_step_size(0.1),
            vibrato_depth: FloatParam::new("Vibrato Depth", d.added_vibrato.depth_cents, FloatRange::Linear { min: 0.0, max: 100.0 })
                .with_unit(" ct")
                .with_step_size(1.0),
            vibrato_onset: FloatParam::new("Vibrato Onset", d.added_vibrato.onset_ms, FloatRange::Linear { min: 0.0, max: 1000.0 })
                .with_unit(" ms")
                .with_step_size(10.0),
            mix: percent("Mix", d.mix),
            gate: FloatParam::new("Gate", d.gate_db, FloatRange::Linear { min: -100.0, max: -20.0 })
                .with_unit(" dB")
                .with_step_size(0.5)
                .with_value_to_string(Arc::new(|v| {
                    if v <= -100.0 { "Off".into() } else { format!("{v:.1}") }
                }))
                .with_string_to_value(Arc::new(|s| {
                    let s = s.trim().to_lowercase();
                    if s == "off" { Some(-100.0) } else { s.trim_end_matches("db").trim().parse().ok() }
                })),
            smooth: percent("Smooth", d.smooth),
            consonants: FloatParam::new(
                "Diction",
                d.consonants_db,
                FloatRange::Linear { min: -24.0, max: 6.0 },
            )
            .with_unit(" dB")
            .with_step_size(0.5),
            comp_threshold: FloatParam::new(
                "Comp Threshold",
                d.compressor.threshold_db,
                FloatRange::Linear { min: -48.0, max: 0.0 },
            )
            .with_unit(" dB")
            .with_step_size(0.5),
            comp_ratio: FloatParam::new(
                "Comp Ratio",
                d.compressor.ratio,
                FloatRange::Skewed { min: 1.0, max: 20.0, factor: FloatRange::skew_factor(-2.0) },
            )
            .with_step_size(0.1)
            .with_value_to_string(Arc::new(|v| if v <= 1.0 { "Off".into() } else { format!("{v:.1}:1") }))
            .with_string_to_value(Arc::new(|s| {
                let s = s.trim().to_lowercase();
                if s == "off" { Some(1.0) } else { s.trim_end_matches(":1").trim().parse().ok() }
            })),
            comp_attack: FloatParam::new(
                "Comp Attack",
                d.compressor.attack_ms,
                FloatRange::Skewed { min: 0.1, max: 500.0, factor: FloatRange::skew_factor(-2.0) },
            )
            .with_unit(" ms")
            .with_step_size(0.1),
            comp_release: FloatParam::new(
                "Comp Release",
                d.compressor.release_ms,
                FloatRange::Skewed { min: 10.0, max: 2000.0, factor: FloatRange::skew_factor(-2.0) },
            )
            .with_unit(" ms")
            .with_step_size(1.0),
            output_gain: FloatParam::new(
                "Output",
                d.output_gain_db,
                FloatRange::Linear { min: -24.0, max: 12.0 },
            )
            .with_unit(" dB")
            .with_step_size(0.1),
            limiter: BoolParam::new("Limiter", true),
            tone: BoolParam::new("Tone", true),
            dynamics: BoolParam::new("Dynamics", true),
            ceiling: FloatParam::new("Ceiling", d.limiter_db, FloatRange::Linear { min: -12.0, max: 3.0 })
                .with_unit(" dB")
                .with_step_size(0.1),
            lookahead: FloatParam::new(
                "Lookahead",
                DEFAULT_LOOKAHEAD_MS,
                FloatRange::Linear { min: 0.0, max: MAX_LOOKAHEAD_MS },
            )
            .with_unit(" ms")
            .with_step_size(1.0)
            .non_automatable(),
            detail: EnumParam::new("Vocoder Quality", DetailParam::High),
            note_c: BoolParam::new("Note C", false),
            note_cs: BoolParam::new("Note C#", false),
            note_d: BoolParam::new("Note D", false),
            note_ds: BoolParam::new("Note D#", false),
            note_e: BoolParam::new("Note E", false),
            note_f: BoolParam::new("Note F", false),
            note_fs: BoolParam::new("Note F#", false),
            note_g: BoolParam::new("Note G", false),
            note_gs: BoolParam::new("Note G#", false),
            note_a: BoolParam::new("Note A", false),
            note_as: BoolParam::new("Note A#", false),
            note_b: BoolParam::new("Note B", false),
            harmony: BoolParam::new("Harmony", false),
            harmony_source: EnumParam::new("Harmony Source", HarmonySourceParam::Scale),
            harmony_latch: BoolParam::new("Harmony Latch", false),
            harmony_voices: IntParam::new("Harmony Voices", 4, IntRange::Linear { min: 1, max: figaro_dsp::harmony::MAX_VOICES as i32 }),
            harm_down8: BoolParam::new("Harmony Octave Below", false),
            harm_down7: BoolParam::new("Harmony 7th Below", false),
            harm_down6: BoolParam::new("Harmony 6th Below", false),
            harm_down5: BoolParam::new("Harmony 5th Below", false),
            harm_down4: BoolParam::new("Harmony 4th Below", false),
            harm_down3: BoolParam::new("Harmony 3rd Below", false),
            harm_down2: BoolParam::new("Harmony 2nd Below", false),
            harm_up2: BoolParam::new("Harmony 2nd Above", false),
            harm_up3: BoolParam::new("Harmony 3rd Above", true),
            harm_up4: BoolParam::new("Harmony 4th Above", false),
            harm_up5: BoolParam::new("Harmony 5th Above", false),
            harm_up6: BoolParam::new("Harmony 6th Above", false),
            harm_up7: BoolParam::new("Harmony 7th Above", false),
            harm_up8: BoolParam::new("Harmony Octave Above", false),
            blend: percent("Blend", Harmony::default().blend),
            width: percent("Width", Harmony::default().width),
            voice_humanize: percent("Voice Humanize", Harmony::default().humanize),
            editor_state: editor::default_state(),
            preset_name: Arc::new(RwLock::new("Default".into())),
            // room for every step, so the audio thread never grows it
            harmony_order: Arc::new(Mutex::new(Vec::with_capacity(14))),
        }
    }
}

pub struct Figaro {
    params: Arc<FigaroParams>,
    engine: Engine,
    /// The note (MIDI) the voice is being tuned to right now, or -1: written
    /// by the audio thread every block, read by the window to light the key.
    sung: Arc<AtomicI32>,
    /// MIDI notes held now, by note number.
    held: [bool; 128],
    /// The notes held now in the order they were pressed, oldest first:
    /// the newest Voices of them are the harmony voices.
    pressed: Vec<u8>,
    /// The harmony voices among the last MIDI notes held (bit `n` = note
    /// `n`), kept after they're released for the harmony's Latch.
    last_voices: u128,
    /// The harmony steps that sing, from the last time their order could
    /// be read (see `FigaroParams::sounding_steps`).
    sounding: u16,
    /// The pitch classes MIDI tunes to right now (bit 0 = C), 0 when the
    /// scale is in charge: written by the audio thread, read by the window.
    midi_notes: Arc<AtomicU16>,
    /// The harmony voices' notes as pitch classes (bit 0 = C), for the window.
    voices: Arc<AtomicU16>,
}

impl Default for Figaro {
    fn default() -> Self {
        Self {
            params: Arc::new(FigaroParams::default()),
            engine: Engine::new(48_000.0),
            sung: Arc::new(AtomicI32::new(-1)),
            held: [false; 128],
            pressed: Vec::with_capacity(128),
            last_voices: 0,
            sounding: 0,
            midi_notes: Arc::new(AtomicU16::new(0)),
            voices: Arc::new(AtomicU16::new(0)),
        }
    }
}

impl Figaro {
    /// `midi`: the exact notes MIDI tunes the lead to (bit `n` = note `n`),
    /// or 0 for the scale; `voices`: the notes MIDI gives the harmony voices.
    fn settings(&self, midi: u128, voices: u128) -> Settings {
        let p = &self.params;
        Settings {
            mode: p.mode.value().into(),
            detail: p.detail.value().into(),
            key: p.key.value() as u8,
            scale: match p.scale.value() {
                _ if midi != 0 => Scale::Exact(midi),
                ScaleParam::Custom => Scale::Custom(self.params.custom_notes()),
                named => named.into(),
            },
            retune_ms: p.retune_ms.value(),
            amount: p.amount.value(),
            naturalness: p.naturalness.value(),
            humanize: p.humanize.value(),
            flex: p.flex.value(),
            vibrato: p.vibrato.value(),
            added_vibrato: AddedVibrato {
                on: p.vibrato_on.value(),
                rate_hz: p.vibrato_rate.value(),
                depth_cents: p.vibrato_depth.value(),
                onset_ms: p.vibrato_onset.value(),
            },
            mix: p.mix.value(),
            // Tone bypassed: gate open, no smoothing, consonants as they are
            gate_db: if !p.tone.value() || p.gate.value() <= -100.0 { -120.0 } else { p.gate.value() },
            smooth: if p.tone.value() { p.smooth.value() } else { 0.0 },
            consonants_db: if p.tone.value() { p.consonants.value() } else { 0.0 },
            // Dynamics bypassed: no compression
            compressor: if p.dynamics.value() {
                CompressorSettings {
                    threshold_db: p.comp_threshold.value(),
                    ratio: p.comp_ratio.value(),
                    attack_ms: p.comp_attack.value(),
                    release_ms: p.comp_release.value(),
                    makeup_db: 0.0,
                }
            } else {
                CompressorSettings::OFF
            },
            output_gain_db: p.output_gain.value(),
            limiter: p.limiter.value(),
            limiter_db: p.ceiling.value(),
            harmony: {
                let from_midi = p.harmony_source.value() == HarmonySourceParam::Midi;
                let steps = self.sounding;
                Harmony {
                    on: p.harmony.value(),
                    // from MIDI with nothing held: no voices
                    steps: if from_midi { 0 } else { steps },
                    midi: if from_midi { voices } else { 0 },
                    blend: p.blend.value(),
                    width: p.width.value(),
                    humanize: p.voice_humanize.value(),
                }
            },
        }
    }
}

/// nih-plug's standalone hands a stereo input over wrongly: the device's
/// interleaved samples (L R L R …) are poured into the first channel and
/// then the second, so each channel holds both sides' samples one after
/// another and the voice plays at half speed, an octave down. Put them
/// back: read in that order, the two channels are the interleaved input.
/// The whole period comes in one call (Figaro has no sample-accurate
/// automation to split it), so the order holds within a buffer.
#[cfg(feature = "standalone")]
fn undo_standalone_input_order(buffer: &mut Buffer) {
    let channels = buffer.as_slice();
    if let [left, right] = channels {
        let interleaved: Vec<f32> = left.iter().chain(right.iter()).copied().collect();
        for (i, pair) in interleaved.chunks_exact(2).enumerate() {
            left[i] = pair[0];
            right[i] = pair[1];
        }
    }
}

impl Plugin for Figaro {
    const NAME: &'static str = "Figaro";
    const VENDOR: &'static str = "bigmistqke";
    const URL: &'static str = "https://github.com/bigmistqke/figaro";
    const EMAIL: &'static str = "";
    const VERSION: &'static str = env!("CARGO_PKG_VERSION");

    const AUDIO_IO_LAYOUTS: &'static [AudioIOLayout] = &[
        AudioIOLayout {
            main_input_channels: NonZeroU32::new(2),
            main_output_channels: NonZeroU32::new(2),
            ..AudioIOLayout::const_default()
        },
        AudioIOLayout {
            main_input_channels: NonZeroU32::new(1),
            main_output_channels: NonZeroU32::new(1),
            ..AudioIOLayout::const_default()
        },
    ];

    const MIDI_INPUT: MidiConfig = MidiConfig::Basic;

    type SysExMessage = ();
    type BackgroundTask = ();

    fn params(&self) -> Arc<dyn Params> {
        self.params.clone()
    }

    fn editor(&mut self, _async_executor: AsyncExecutor<Self>) -> Option<Box<dyn Editor>> {
        editor::create(self.params.clone(), self.sung.clone(), self.midi_notes.clone(), self.voices.clone())
    }

    fn initialize(
        &mut self,
        _layout: &AudioIOLayout,
        config: &BufferConfig,
        context: &mut impl InitContext<Self>,
    ) -> bool {
        self.engine = Engine::with_lookahead(config.sample_rate, self.params.lookahead.value());
        context.set_latency_samples(self.engine.latency() as u32);
        true
    }

    fn reset(&mut self) {
        self.engine.reset();
        self.held = [false; 128];
        self.pressed.clear();
        self.last_voices = 0;
    }

    fn process(
        &mut self,
        buffer: &mut Buffer,
        _aux: &mut AuxiliaryBuffers,
        context: &mut impl ProcessContext<Self>,
    ) -> ProcessStatus {
        if self.engine.set_lookahead_ms(self.params.lookahead.value()) {
            context.set_latency_samples(self.engine.latency() as u32);
        }
        // MIDI notes, read once per block: the held notes, octave and all,
        // become the scale while held, or the harmony voices.
        while let Some(event) = context.next_event() {
            let (note, down) = match event {
                NoteEvent::NoteOn { note, velocity, .. } => (note, velocity > 0.0),
                NoteEvent::NoteOff { note, .. } | NoteEvent::Choke { note, .. } => (note, false),
                _ => continue,
            };
            self.held[note as usize] = down;
            self.pressed.retain(|&n| n != note);
            if down {
                self.pressed.push(note);
            }
        }
        let held = (0..128).filter(|&n| self.held[n]).fold(0u128, |m, n| m | (1 << n));
        // the harmony voices: the newest Voices of the notes held
        let voices = self.params.harmony_voices.value().max(0) as usize;
        let newest = self.pressed.iter().rev().take(voices).fold(0u128, |m, &n| m | (1 << n));
        if held != 0 {
            self.last_voices = newest;
        }
        // With harmony from MIDI, the notes are the voices' (kept after
        // release with Latch) and the lead keeps to the scale; otherwise
        // they tune the lead while held, which goes back to the scale on
        // release, as other tuners do.
        let to_voices = self.params.harmony.value() && self.params.harmony_source.value() == HarmonySourceParam::Midi;
        let latched = if held == 0 && self.params.harmony_latch.value() { self.last_voices } else { newest };
        let (lead_midi, voice_midi) = if to_voices { (0, latched) } else { (held, 0) };
        if let Some(sounding) = self.params.sounding_steps() {
            self.sounding = sounding;
        }
        self.midi_notes.store(if lead_midi == 0 { 0 } else { Scale::Exact(lead_midi).notes(0) }, Ordering::Relaxed);

        let settings = self.settings(lead_midi, voice_midi);
        self.engine.set_settings(settings);

        #[cfg(feature = "standalone")]
        undo_standalone_input_order(buffer);

        // Vocals are mono: sum the input and process once. The output is the
        // same on every channel, unless harmony spreads voices left and right.
        for mut frame in buffer.iter_samples() {
            let channels = frame.len();
            let x = frame.iter_mut().map(|s| *s).sum::<f32>() / channels as f32;
            let (l, r) = self.engine.process_stereo(x);
            if channels == 1 {
                *frame.get_mut(0).unwrap() = 0.5 * (l + r);
            } else {
                for (i, s) in frame.iter_mut().enumerate() {
                    *s = if i == 1 { r } else { l };
                }
            }
        }
        let status = self.engine.status();
        let awake = !self.engine.is_asleep();
        let note = status.target_note.filter(|_| awake);
        self.sung.store(note.unwrap_or(-1), Ordering::Relaxed);
        let voices = status.voice_notes.iter().flatten().filter(|_| awake).fold(0u16, |m, n| m | (1 << n.rem_euclid(12)));
        self.voices.store(voices, Ordering::Relaxed);
        ProcessStatus::Normal
    }
}

impl ClapPlugin for Figaro {
    // The plugin was first called Snaptune. Hosts find a plugin in a saved
    // set by these IDs, so they keep that name: changing them would leave
    // every existing instance unable to load.
    const CLAP_ID: &'static str = "com.bigmistqke.snaptune";
    const CLAP_DESCRIPTION: Option<&'static str> = Some("Hard-snap vocal pitch correction");
    const CLAP_MANUAL_URL: Option<&'static str> = None;
    const CLAP_SUPPORT_URL: Option<&'static str> = None;
    const CLAP_FEATURES: &'static [ClapFeature] =
        &[ClapFeature::AudioEffect, ClapFeature::PitchCorrection, ClapFeature::Mono, ClapFeature::Stereo];
}

impl Vst3Plugin for Figaro {
    // Kept from the first name, like CLAP_ID: sets find the plugin by it.
    const VST3_CLASS_ID: [u8; 16] = *b"SnaptuneVocalFx1";
    const VST3_SUBCATEGORIES: &'static [Vst3SubCategory] =
        &[Vst3SubCategory::Fx, Vst3SubCategory::PitchShift];
}

nih_export_clap!(Figaro);
nih_export_vst3!(Figaro);

#[cfg(test)]
mod tests {
    use super::sounding;

    // steps by index: 0 = an octave below, 8 = a 3rd above, 10 = a 5th
    // above, 13 = an octave above
    const DOWN8: u16 = 1 << 0;
    const UP3: u16 = 1 << 8;
    const UP5: u16 = 1 << 10;
    const UP8: u16 = 1 << 13;

    #[test]
    fn past_voices_the_step_lit_longest_ago_is_muted() {
        let mut order = Vec::new();
        // lit one by one: the 5th, the octave below, the 3rd
        let mut lit = 0;
        for step in [UP5, DOWN8, UP3] {
            lit |= step;
            sounding(&mut order, lit, 2);
        }
        // three lit, two may sing: the 5th, lit first, is muted
        assert_eq!(sounding(&mut order, lit, 2), DOWN8 | UP3);
        // unlit and lit again, the 5th is the newest: the octave below goes
        sounding(&mut order, lit & !UP5, 2);
        assert_eq!(sounding(&mut order, lit, 2), UP3 | UP5);
        // one voice: only the newest; room for all: all sing
        assert_eq!(sounding(&mut order, lit, 1), UP5);
        assert_eq!(sounding(&mut order, lit, 8), lit);
    }

    #[test]
    fn steps_lit_together_count_as_lit_lowest_first() {
        // as when a preset lights them all at once
        let mut order = Vec::new();
        assert_eq!(sounding(&mut order, DOWN8 | UP3 | UP5 | UP8, 2), UP5 | UP8);
    }
}
