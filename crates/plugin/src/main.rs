//! Figaro as a program of its own, with the plugin's window: for trying a
//! change without a DAW. Audio comes from the system's default input (or
//! `--input-device`); `--help` lists the options.

fn main() {
    nih_plug::nih_export_standalone::<figaro::Figaro>();
}
