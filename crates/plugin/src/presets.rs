//! Presets: named sets of control values. A preset holds the controls of the
//! groups it was saved with, and loading it changes only those, so a preset
//! saved without the Key group leaves the key and scale alone.
//!
//! Built-in presets come from code; the user's are JSON files in a folder
//! every host shares (`preset_dir`). Values are stored as plain values (dB,
//! ms, percent as 0..1, an enum as its index), keyed by parameter id, so a
//! preset survives a change to a control's range.

use crate::FigaroParams;
use nih_plug::prelude::{ParamPtr, Params};
use serde::{Deserialize, Serialize};
use figaro_dsp::{CompressorSettings, Mode, Settings};
use std::collections::BTreeMap;
use std::path::{Path, PathBuf};

/// The parts of the plugin a preset can hold.
#[derive(Clone, Copy, Debug, PartialEq, Eq, PartialOrd, Ord, Hash, Serialize, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum Group {
    Key,
    Tuning,
    Tone,
    Dynamics,
    Output,
    Harmony,
}

impl Group {
    pub const ALL: [Group; 6] = [Group::Key, Group::Tuning, Group::Tone, Group::Dynamics, Group::Output, Group::Harmony];

    pub fn label(self) -> &'static str {
        match self {
            Group::Key => "Key",
            Group::Tuning => "Tuning",
            Group::Tone => "Tone",
            Group::Dynamics => "Dynamics",
            Group::Output => "Output",
            Group::Harmony => "Harmony",
        }
    }

    /// The parameter ids in this group, in the order the editor shows them.
    pub fn ids(self) -> &'static [&'static str] {
        match self {
            Group::Key => &[
                "key", "scale", "note_c", "note_cs", "note_d", "note_ds", "note_e", "note_f", "note_fs", "note_g",
                "note_gs", "note_a", "note_as", "note_b",
            ],
            Group::Tuning => &[
                "mode", "retune", "amount", "natural", "humanize", "flex", "vibrato", "vibrato_on", "vibrato_rate",
                "vibrato_depth", "vibrato_onset",
            ],
            Group::Tone => &["tone", "gate", "smooth", "consonants"],
            Group::Dynamics => &["dynamics", "comp_thresh", "comp_ratio", "comp_attack", "comp_release"],
            Group::Output => &["mix", "out", "limit", "ceiling"],
            Group::Harmony => &[
                "harmony", "harmony_source", "harmony_latch", "harmony_voices", "harm_down8", "harm_down7", "harm_down6", "harm_down5", "harm_down4",
                "harm_down3", "harm_down2", "harm_up2", "harm_up3", "harm_up4", "harm_up5", "harm_up6", "harm_up7", "harm_up8", "blend",
                "width", "voice_humanize",
            ],
        }
    }

    pub fn of(id: &str) -> Option<Group> {
        Group::ALL.into_iter().find(|g| g.ids().contains(&id))
    }
}

/// Parameters no preset holds: lookahead changes the plugin's latency, which
/// a host should not see jump when a preset is picked, and Vocoder Quality
/// trades sound for processor time, a choice per track rather than a sound.
pub const NOT_IN_PRESETS: &[&str] = &["detail", "lookahead"];

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct Preset {
    pub name: String,
    /// Plain values by parameter id.
    pub values: BTreeMap<String, f32>,
    /// Built-in: comes with the plugin, can't be overwritten or deleted.
    #[serde(skip)]
    pub builtin: bool,
}

impl Preset {
    /// The groups this preset holds a value for.
    pub fn groups(&self) -> Vec<Group> {
        Group::ALL.into_iter().filter(|g| g.ids().iter().any(|id| self.values.contains_key(*id))).collect()
    }

    /// The current values of `groups`' controls.
    pub fn capture(name: &str, params: &FigaroParams, groups: &[Group]) -> Preset {
        let values = params
            .param_map()
            .into_iter()
            .filter(|(id, _, _)| Group::of(id).is_some_and(|g| groups.contains(&g)))
            .map(|(id, ptr, _)| (id, unsafe { ptr.unmodulated_plain_value() }))
            .collect();
        Preset { name: name.to_string(), values, builtin: false }
    }

    /// What loading this preset sets: each control it holds, with its new
    /// normalized value. Ids the plugin no longer has are skipped.
    pub fn changes(&self, params: &FigaroParams) -> Vec<(ParamPtr, f32)> {
        params
            .param_map()
            .into_iter()
            .filter_map(|(id, ptr, _)| {
                let plain = *self.values.get(&id)?;
                Some((ptr, unsafe { ptr.preview_normalized(plain) }))
            })
            .collect()
    }
}

// ---- built-in presets ----------------------------------------------------------------------------

fn values(pairs: &[(&str, f32)]) -> BTreeMap<String, f32> {
    pairs.iter().map(|(k, v)| (k.to_string(), *v)).collect()
}

fn sound(name: &str, s: &Settings) -> Preset {
    let c = &s.compressor;
    Preset {
        name: name.into(),
        values: values(&[
            ("mode", if s.mode == Mode::Vocoder { 1.0 } else { 0.0 }),
            ("retune", s.retune_ms),
            ("amount", s.amount),
            ("natural", s.naturalness),
            ("humanize", s.humanize),
            ("flex", s.flex),
            ("vibrato", s.vibrato),
            ("vibrato_on", if s.added_vibrato.on { 1.0 } else { 0.0 }),
            ("vibrato_rate", s.added_vibrato.rate_hz),
            ("vibrato_depth", s.added_vibrato.depth_cents),
            ("vibrato_onset", s.added_vibrato.onset_ms),
            ("tone", 1.0),
            ("gate", s.gate_db),
            ("smooth", s.smooth),
            ("consonants", s.consonants_db),
            ("dynamics", 1.0),
            ("comp_thresh", c.threshold_db),
            ("comp_ratio", c.ratio),
            ("comp_attack", c.attack_ms),
            ("comp_release", c.release_ms),
            ("mix", s.mix),
            ("out", s.output_gain_db),
            ("limit", if s.limiter { 1.0 } else { 0.0 }),
            ("ceiling", s.limiter_db),
        ]),
        builtin: true,
    }
}

/// The presets that come with the plugin. None holds the Key group.
pub fn builtin() -> Vec<Preset> {
    let default = Settings::default();
    // Denser: the compressor evens out the level from syllable to syllable.
    // its makeup, 1 dB less than the gentle one's, in the output gain
    let punchy = Settings { compressor: CompressorSettings::PUNCHY, output_gain_db: default.output_gain_db - 1.0, ..default };
    let tuning = |name: &str, pairs: &[(&str, f32)]| Preset { name: name.into(), values: values(pairs), builtin: true };
    vec![
        sound("Default", &default),
        sound("Punchy", &punchy),
        // Only the Tuning group: every note snapped at once, fully.
        tuning(
            "Hard tune",
            &[("mode", 1.0), ("retune", 0.0), ("amount", 1.0), ("natural", 0.0), ("humanize", 0.0), ("flex", 0.0), ("vibrato", 0.0)],
        ),
        // Only the Tuning group: slower and looser, slides and vibrato kept,
        // in Grain mode, which keeps the voice's own texture.
        tuning(
            "Natural",
            &[("mode", 0.0), ("retune", 60.0), ("amount", 0.75), ("natural", 0.6), ("humanize", 0.0), ("flex", 0.0), ("vibrato", 0.0)],
        ),
        epic(),
    ]
}

/// Only the Harmony group: a choir around the lead, from the scale. An
/// octave below, a 3rd and a 5th above and an octave above (four voices,
/// and room for four), spread wide and loosened so they sound like
/// several singers, as loud as the lead.
fn epic() -> Preset {
    const STEPS: [&str; 14] = [
        "harm_down8", "harm_down7", "harm_down6", "harm_down5", "harm_down4", "harm_down3", "harm_down2", "harm_up2", "harm_up3",
        "harm_up4", "harm_up5", "harm_up6", "harm_up7", "harm_up8",
    ];
    const ON: [&str; 4] = ["harm_down8", "harm_up3", "harm_up5", "harm_up8"];
    let mut values = values(&[
        ("harmony", 1.0),
        ("harmony_source", 0.0),
        ("harmony_latch", 0.0),
        ("harmony_voices", 4.0),
        ("blend", 0.5),
        ("width", 1.0),
        ("voice_humanize", 0.6),
    ]);
    for id in STEPS {
        values.insert(id.to_string(), if ON.contains(&id) { 1.0 } else { 0.0 });
    }
    Preset { name: "Epic".into(), values, builtin: true }
}

// ---- the user's presets --------------------------------------------------------------------------

/// Where the user's presets live, shared by every host: the system's
/// place for application data.
pub fn preset_dir() -> Option<PathBuf> {
    if cfg!(target_os = "windows") {
        return Some(PathBuf::from(std::env::var_os("APPDATA")?).join("Figaro").join("Presets"));
    }
    let home = PathBuf::from(std::env::var_os("HOME")?);
    Some(if cfg!(target_os = "macos") {
        home.join("Library/Application Support/Figaro/Presets")
    } else {
        home.join(".config/figaro/presets")
    })
}

/// A file name for a preset name: letters, digits, spaces, `-` and `_` kept.
fn file_name(name: &str) -> String {
    let clean: String =
        name.chars().map(|c| if c.is_alphanumeric() || matches!(c, ' ' | '-' | '_') { c } else { '_' }).collect();
    format!("{}.json", clean.trim())
}

/// The user's presets in `dir`, by name. Files that don't parse are skipped.
pub fn load_user(dir: &Path) -> Vec<Preset> {
    let mut presets: Vec<Preset> = std::fs::read_dir(dir)
        .into_iter()
        .flatten()
        .flatten()
        .filter(|e| e.path().extension().is_some_and(|x| x == "json"))
        .filter_map(|e| serde_json::from_str(&std::fs::read_to_string(e.path()).ok()?).ok())
        .collect();
    presets.sort_by_key(|p: &Preset| p.name.to_lowercase());
    presets
}

pub fn save_user(dir: &Path, preset: &Preset) -> std::io::Result<PathBuf> {
    std::fs::create_dir_all(dir)?;
    let path = dir.join(file_name(&preset.name));
    let json = serde_json::to_string_pretty(preset).map_err(std::io::Error::other)?;
    std::fs::write(&path, json + "\n")?;
    Ok(path)
}

pub fn delete_user(dir: &Path, name: &str) -> std::io::Result<()> {
    std::fs::remove_file(dir.join(file_name(name)))
}

/// Built-in presets first, then the user's; a user preset named like a
/// built-in one is left out, since saving under those names is refused.
pub fn all(dir: Option<&Path>) -> Vec<Preset> {
    let mut presets = builtin();
    let user = dir.map(load_user).unwrap_or_default();
    presets.extend(user.into_iter().filter(|p| !builtin().iter().any(|b| b.name.eq_ignore_ascii_case(&p.name))));
    presets
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn every_parameter_is_in_one_group_or_kept_out_on_purpose() {
        let params = FigaroParams::default();
        for (id, _, _) in params.param_map() {
            let groups = Group::ALL.iter().filter(|g| g.ids().contains(&id.as_str())).count();
            if NOT_IN_PRESETS.contains(&id.as_str()) {
                assert_eq!(groups, 0, "{id} is kept out of presets but sits in a group");
            } else {
                assert_eq!(groups, 1, "{id} is in {groups} groups: add it to exactly one, or to NOT_IN_PRESETS");
            }
        }
        // and no group names an id the plugin doesn't have
        let ids: Vec<String> = params.param_map().into_iter().map(|(id, _, _)| id).collect();
        for g in Group::ALL {
            for id in g.ids() {
                assert!(ids.iter().any(|i| i == id), "group {g:?} names {id}, which no parameter has");
            }
        }
    }

    #[test]
    fn builtin_presets_hold_valid_values_and_never_the_key() {
        let params = FigaroParams::default();
        for p in builtin() {
            assert!(!p.groups().contains(&Group::Key), "{} changes the key", p.name);
            let changes = p.changes(&params);
            assert_eq!(changes.len(), p.values.len(), "{} names an unknown parameter", p.name);
            for (ptr, normalized) in changes {
                let name = unsafe { ptr.name() }.to_string();
                assert!((0.0..=1.0).contains(&normalized), "{}: {name} out of range", p.name);
                let back = unsafe { ptr.preview_plain(normalized) };
                let id = params.param_map().into_iter().find(|(_, q, _)| *q == ptr).unwrap().0;
                let want = p.values[&id];
                assert!((back - want).abs() <= 0.05 * want.abs().max(1.0), "{}: {name} {want} comes back as {back}", p.name);
            }
        }
    }

    #[test]
    fn epic_sets_the_whole_harmony_group_and_nothing_else() {
        let epic = builtin().into_iter().find(|p| p.name == "Epic").unwrap();
        assert_eq!(epic.groups(), vec![Group::Harmony]);
        assert_eq!(epic.values.len(), Group::Harmony.ids().len());
    }

    #[test]
    fn the_default_preset_is_the_default_sound() {
        let params = FigaroParams::default();
        let current = Preset::capture("now", &params, &[Group::Tuning, Group::Tone, Group::Dynamics, Group::Output]);
        let default = builtin().into_iter().find(|p| p.name == "Default").unwrap();
        for (id, v) in &default.values {
            assert!((current.values[id] - v).abs() < 1e-3, "{id}: default {} but Default preset {v}", current.values[id]);
        }
    }

    #[test]
    fn capture_holds_only_the_chosen_groups() {
        let params = FigaroParams::default();
        let p = Preset::capture("x", &params, &[Group::Dynamics]);
        assert_eq!(p.groups(), vec![Group::Dynamics]);
        assert_eq!(p.values.len(), Group::Dynamics.ids().len());
    }

    #[test]
    fn user_presets_round_trip_through_files() {
        let dir = std::env::temp_dir().join(format!("figaro-presets-test-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        let params = FigaroParams::default();
        let p = Preset::capture("My: ambient/1", &params, &[Group::Tone, Group::Output]);
        let path = save_user(&dir, &p).unwrap();
        assert_eq!(path.file_name().unwrap(), "My_ ambient_1.json");
        let loaded = load_user(&dir);
        assert_eq!(loaded, vec![p.clone()]);
        // a user file with a built-in name doesn't shadow the built-in one
        save_user(&dir, &Preset { name: "punchy".into(), ..p.clone() }).unwrap();
        let names: Vec<String> = all(Some(&dir)).into_iter().map(|p| p.name).collect();
        assert_eq!(names, vec!["Default", "Punchy", "Hard tune", "Natural", "Epic", "My: ambient/1"]);
        delete_user(&dir, "My: ambient/1").unwrap();
        delete_user(&dir, "punchy").unwrap();
        assert!(load_user(&dir).is_empty());
        let _ = std::fs::remove_dir_all(&dir);
    }
}
