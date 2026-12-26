use crate::looks::app_folder;
use serde::{Deserialize, Serialize};
use std::collections::BTreeMap;
use std::fs;

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct Preset {
    pub sliders: BTreeMap<String, f64>,
    pub pace: String,
    pub mode: String,
    pub two_voices: bool,
}

fn presets_path() -> std::path::PathBuf {
    app_folder("").join("presets.json")
}

pub fn load_presets() -> BTreeMap<String, Preset> {
    let path = presets_path();
    let Ok(text) = fs::read_to_string(path) else {
        return BTreeMap::new();
    };
    serde_json::from_str(&text).unwrap_or_default()
}

pub fn save_presets(presets: &BTreeMap<String, Preset>) -> Result<(), String> {
    let text = serde_json::to_string_pretty(presets).map_err(|e| e.to_string())?;
    fs::write(presets_path(), text).map_err(|e| e.to_string())
}
