use crate::audio::US;
use crate::project::{new_id, read_draft, write_with_backup};
use serde_json::{json, Value};
use std::collections::HashMap;
use std::fs;
use std::path::{Path, PathBuf};

pub fn app_folder(name: &str) -> PathBuf {
    let base = dirs::data_local_dir()
        .or_else(dirs::home_dir)
        .unwrap_or_else(|| PathBuf::from("."))
        .join("CapCutCutter");
    let folder = if name.is_empty() {
        base
    } else {
        base.join(name)
    };
    let _ = fs::create_dir_all(&folder);
    folder
}

/// Every adjustment layer in a draft as (label, look JSON), longest first.
pub fn read_looks(path: &Path) -> Result<Vec<(String, Value)>, String> {
    let data = read_draft(path)?;
    let mut index: HashMap<String, (String, Value)> = HashMap::new();
    if let Some(mats) = data.get("materials").and_then(|v| v.as_object()) {
        for (kind, items) in mats {
            if let Some(arr) = items.as_array() {
                for m in arr {
                    if let Some(id) = m.get("id").and_then(|v| v.as_str()) {
                        index.insert(id.to_string(), (kind.clone(), m.clone()));
                    }
                }
            }
        }
    }

    let mut looks: Vec<(f64, String, Value)> = Vec::new();
    if let Some(tracks) = data.get("tracks").and_then(|v| v.as_array()) {
        for track in tracks {
            if track.get("type").and_then(|v| v.as_str()) != Some("adjust") {
                continue;
            }
            if let Some(segs) = track.get("segments").and_then(|v| v.as_array()) {
                for seg in segs {
                    let mut refs: Vec<String> = Vec::new();
                    if let Some(mid) = seg.get("material_id").and_then(|v| v.as_str()) {
                        refs.push(mid.to_string());
                    }
                    if let Some(extra) = seg.get("extra_material_refs").and_then(|v| v.as_array()) {
                        for r in extra {
                            if let Some(s) = r.as_str() {
                                refs.push(s.to_string());
                            }
                        }
                    }
                    let materials: Vec<Value> = refs
                        .iter()
                        .filter_map(|r| index.get(r).map(|(k, m)| json!([k, m])))
                        .collect();

                    let name = seg
                        .get("material_id")
                        .and_then(|v| v.as_str())
                        .and_then(|id| index.get(id))
                        .and_then(|(_, m)| m.get("name").and_then(|v| v.as_str()))
                        .unwrap_or("Adjustment");

                    let seconds = seg["target_timerange"]["duration"].as_f64().unwrap_or(0.0) / US;
                    looks.push((
                        seconds,
                        format!("{name} ({seconds:.0} s long)"),
                        json!({"segment": seg, "materials": materials}),
                    ));
                }
            }
        }
    }

    looks.sort_by(|a, b| b.0.partial_cmp(&a.0).unwrap_or(std::cmp::Ordering::Equal));
    Ok(looks.into_iter().map(|(_, label, val)| (label, val)).collect())
}

/// Apply a saved adjustment layer across the entire open project duration.
pub fn add_look(path: &Path, look: &Value) -> Result<PathBuf, String> {
    let mut data = read_draft(path)?;
    let mut ids: HashMap<String, String> = HashMap::new();

    if let Some(materials) = look.get("materials").and_then(|v| v.as_array()) {
        for pair in materials {
            if let Some(arr) = pair.as_array() {
                if arr.len() == 2 {
                    let kind = arr[0].as_str().unwrap_or("");
                    let mut clone = arr[1].clone();
                    let old_id = clone["id"].as_str().unwrap_or("").to_string();
                    let nid = new_id();
                    clone["id"] = json!(nid);
                    ids.insert(old_id, nid);
                    data.get_mut("materials")
                        .and_then(|m| m.as_object_mut())
                        .map(|m| {
                            m.entry(kind.to_string())
                                .or_insert_with(|| json!([]))
                                .as_array_mut()
                                .unwrap()
                                .push(clone);
                        });
                }
            }
        }
    }

    let mut seg = look["segment"].clone();
    seg["id"] = json!(new_id());
    if let Some(old_mid) = seg.get("material_id").and_then(|v| v.as_str()) {
        let mapped = ids
            .get(old_mid)
            .cloned()
            .unwrap_or_else(|| old_mid.to_string());
        seg["material_id"] = json!(mapped);
    }
    let new_refs: Vec<Value> = seg
        .get("extra_material_refs")
        .and_then(|v| v.as_array())
        .map(|arr| {
            arr.iter()
                .filter_map(|r| r.as_str())
                .filter_map(|r| ids.get(r).map(|s| json!(s)))
                .collect()
        })
        .unwrap_or_default();
    seg["extra_material_refs"] = json!(new_refs);
    let dur = data.get("duration").and_then(|v| v.as_i64()).unwrap_or(0);
    seg["target_timerange"] = json!({"start": 0, "duration": dur});
    seg["keyframe_refs"] = json!([]);
    seg["common_keyframes"] = json!([]);

    let top = data
        .get("tracks")
        .and_then(|t| t.as_array())
        .map(|tracks| {
            tracks
                .iter()
                .filter_map(|t| t.get("segments").and_then(|s| s.as_array()))
                .flatten()
                .filter_map(|s| s.get("track_render_index").and_then(|v| v.as_i64()))
                .max()
                .unwrap_or(0)
        })
        .unwrap_or(0);
    seg["track_render_index"] = json!(top + 1);

    if let Some(tracks) = data.get_mut("tracks").and_then(|t| t.as_array_mut()) {
        tracks.push(json!({
            "id": new_id(),
            "type": "adjust",
            "attribute": 0,
            "flag": 0,
            "segments": [seg]
        }));
    }

    write_with_backup(path, &data)
}

pub fn list_looks() -> Vec<String> {
    let dir = app_folder("looks");
    let mut names: Vec<String> = fs::read_dir(dir)
        .ok()
        .into_iter()
        .flatten()
        .filter_map(|e| e.ok())
        .filter_map(|e| {
            let name = e.file_name().to_string_lossy().to_string();
            name.strip_suffix(".json").map(|s| s.to_string())
        })
        .collect();
    names.sort();
    names
}

pub fn save_look_file(name: &str, look: &Value) -> Result<(), String> {
    let target = app_folder("looks").join(format!("{name}.json"));
    let text = serde_json::to_string_pretty(look).map_err(|e| e.to_string())?;
    fs::write(target, text).map_err(|e| e.to_string())
}

pub fn load_look_file(name: &str) -> Result<Value, String> {
    let target = app_folder("looks").join(format!("{name}.json"));
    let text = fs::read_to_string(target).map_err(|e| e.to_string())?;
    serde_json::from_str(&text).map_err(|e| e.to_string())
}

pub fn delete_look_file(name: &str) -> Result<(), String> {
    let target = app_folder("looks").join(format!("{name}.json"));
    if target.exists() {
        fs::remove_file(target).map_err(|e| e.to_string())?;
    }
    Ok(())
}
