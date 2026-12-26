use crate::audio::{classify, envelope, loudness, timeline_cuts, CutMode, Piece, US};
use chrono::Local;
use regex::Regex;
use serde_json::{json, Value};
use std::collections::HashMap;
use std::fs;
use std::path::{Path, PathBuf};
use uuid::Uuid;

/// (silence duration s, padding s, L-cut s, fade s)
pub fn pace_params(name: &str) -> (f64, f64, f64, f64) {
    match name {
        "Jump cuts" => (0.25, 0.04, 0.0, 0.01),
        _ => (0.60, 0.15, 1.00, 0.08), // Natural
    }
}

pub fn new_id() -> String {
    Uuid::new_v4().to_string().to_uppercase()
}

pub struct Project {
    pub path: PathBuf,
    pub data: Value,
    pub main_track_idx: usize,
    pub fps: f64,
    pub levels: HashMap<PathBuf, Option<Vec<f32>>>,
    pub envelopes: HashMap<PathBuf, Vec<f32>>,
    pub skipped: Vec<String>,
    pub overrides: HashMap<(String, u64), bool>, // (segment_id, source_time_us) -> keep
}

pub fn read_draft(path: &Path) -> Result<Value, String> {
    let text = fs::read_to_string(path).map_err(|e| format!("Could not read draft: {e}"))?;
    serde_json::from_str(&text)
        .map_err(|_| "This draft is not readable JSON (it may be encrypted).".to_string())
}

impl Project {
    pub fn open(path: PathBuf) -> Result<Self, String> {
        let data = read_draft(&path)?;
        let tracks = data
            .get("tracks")
            .and_then(|v| v.as_array())
            .ok_or_else(|| "No tracks found in draft.".to_string())?;

        let main_track_idx = tracks
            .iter()
            .position(|t| {
                t.get("type").and_then(|v| v.as_str()) == Some("video")
                    && t.get("segments")
                        .and_then(|v| v.as_array())
                        .map(|s| !s.is_empty())
                        .unwrap_or(false)
            })
            .ok_or_else(|| "No clips found on the main video track.".to_string())?;

        let fps = data.get("fps").and_then(|v| v.as_f64()).unwrap_or(30.0);

        Ok(Self {
            path,
            data,
            main_track_idx,
            fps,
            levels: HashMap::new(),
            envelopes: HashMap::new(),
            skipped: Vec::new(),
            overrides: HashMap::new(),
        })
    }

    pub fn main_segments(&self) -> &[Value] {
        self.data["tracks"][self.main_track_idx]["segments"]
            .as_array()
            .map(|v| v.as_slice())
            .unwrap_or(&[])
    }

    pub fn find_material(&self, id: &str) -> Option<(String, Value)> {
        let materials = self.data.get("materials")?.as_object()?;
        for (kind, items) in materials {
            if let Some(arr) = items.as_array() {
                for m in arr {
                    if m.get("id").and_then(|v| v.as_str()) == Some(id) {
                        return Some((kind.clone(), m.clone()));
                    }
                }
            }
        }
        None
    }

    pub fn media_path(&self, seg: &Value) -> PathBuf {
        let mat_id = seg
            .get("material_id")
            .and_then(|v| v.as_str())
            .unwrap_or("");
        let raw_path = self
            .find_material(mat_id)
            .and_then(|(_, m)| m.get("path").and_then(|v| v.as_str()).map(|s| s.to_string()))
            .unwrap_or_default();

        let folder = self
            .path
            .parent()
            .map(|p| p.to_string_lossy().to_string())
            .unwrap_or_default();
        let re = Regex::new(r"##_draftpath_placeholder_[^#]*_##").unwrap();
        let resolved = re.replace_all(&raw_path, folder.as_str());
        PathBuf::from(resolved.to_string())
    }

    pub fn protected(&self, seg: &Value) -> Option<&'static str> {
        let mat_id = seg
            .get("material_id")
            .and_then(|v| v.as_str())
            .unwrap_or("");
        if let Some((_, m)) = self.find_material(mat_id) {
            if m.get("type").and_then(|v| v.as_str()) == Some("photo") {
                return Some("photo");
            }
        }
        if seg.get("reverse").and_then(|v| v.as_bool()) == Some(true) {
            return Some("reversed");
        }
        if seg
            .get("common_keyframes")
            .and_then(|v| v.as_array())
            .map(|a| !a.is_empty())
            .unwrap_or(false)
        {
            return Some("has keyframes");
        }
        if let Some(refs) = seg.get("extra_material_refs").and_then(|v| v.as_array()) {
            for r in refs {
                if let Some(rid) = r.as_str() {
                    if let Some((kind, m)) = self.find_material(rid) {
                        if kind == "speeds"
                            && m.get("curve_speed")
                                .map(|cs| !cs.is_null())
                                .unwrap_or(false)
                        {
                            return Some("curve speed");
                        }
                    }
                }
            }
        }
        None
    }

    pub fn analyze(&mut self) -> Result<(), String> {
        self.skipped.clear();
        let segs = self.main_segments().to_vec();
        for seg in &segs {
            let path = self.media_path(seg);
            let mut reason = self.protected(seg).map(|s| s.to_string());
            if reason.is_none() && !path.is_file() {
                reason = Some("media file not found".to_string());
            }
            if reason.is_none() && !self.levels.contains_key(&path) {
                let db = loudness(&path)?;
                self.levels.insert(path.clone(), db);
            }
            if reason.is_none() {
                if let Some(None) = self.levels.get(&path) {
                    reason = Some("no audio".to_string());
                }
            }
            if let Some(r) = reason {
                let name = path
                    .file_name()
                    .map(|n| n.to_string_lossy().to_string())
                    .filter(|s| !s.is_empty())
                    .unwrap_or_else(|| "clip".to_string());
                self.skipped.push(format!("{name}: {r}"));
            }
        }
        Ok(())
    }

    pub fn detection_levels(&mut self, path: &Path, two_voices: bool) -> Option<&[f32]> {
        if !two_voices {
            return self.levels.get(path).and_then(|o| o.as_deref());
        }
        if !self.envelopes.contains_key(path) {
            if let Some(Some(db)) = self.levels.get(path) {
                let env = envelope(db, 10);
                self.envelopes.insert(path.to_path_buf(), env);
            }
        }
        self.envelopes.get(path).map(|v| v.as_slice())
    }

    pub fn detection_levels_ref(&self, path: &Path, two_voices: bool) -> Option<&[f32]> {
        if two_voices {
            self.envelopes
                .get(path)
                .map(|v| v.as_slice())
                .or_else(|| self.levels.get(path).and_then(|o| o.as_deref()))
        } else {
            self.levels.get(path).and_then(|o| o.as_deref())
        }
    }

    pub fn plan(
        &mut self,
        start_db: f32,
        end_db: f32,
        min_silence: f64,
        padding: f64,
        min_speech: f64,
        two_voices: bool,
    ) -> Vec<(usize, String, Vec<Piece>)> {
        let frame = US / self.fps.max(1.0);
        let segs = self.main_segments().to_vec();
        let mut result = Vec::with_capacity(segs.len());

        for (idx, seg) in segs.iter().enumerate() {
            let seg_id = seg
                .get("id")
                .and_then(|v| v.as_str())
                .unwrap_or("")
                .to_string();
            let length = seg["target_timerange"]["duration"].as_i64().unwrap_or(0);
            let path = self.media_path(seg);
            let db_opt = self
                .detection_levels(&path, two_voices)
                .map(|s| s.to_vec());

            if self.protected(seg).is_some() || db_opt.is_none() {
                result.push((
                    idx,
                    seg_id,
                    vec![Piece {
                        a: 0,
                        b: length,
                        keep: true,
                        src: None,
                    }],
                ));
                continue;
            }

            let db = db_opt.unwrap();
            let src_start = seg["source_timerange"]["start"].as_f64().unwrap_or(0.0);
            let src_dur = seg["source_timerange"]["duration"].as_f64().unwrap_or(0.0);
            let speed = seg.get("speed").and_then(|v| v.as_f64()).unwrap_or(1.0);
            let s0 = src_start / US;
            let s1 = (src_start + src_dur) / US;

            let raw_parts = classify(
                &db,
                s0,
                s1,
                start_db,
                end_db,
                min_silence * speed,
                padding * speed,
                min_speech * speed,
            );

            let mut pieces = Vec::new();
            for (a, b, speech) in raw_parts {
                let mut keep = speech;
                for ((sid, t_us), &val) in &self.overrides {
                    let t_s = *t_us as f64 / US;
                    if sid == &seg_id && t_s >= a && t_s < b {
                        keep = val;
                    }
                }
                let ta = (((a - s0) / speed * US / frame).round() * frame).round() as i64;
                let tb = if b >= s1 - 1e-6 {
                    length
                } else {
                    (((b - s0) / speed * US / frame).round() * frame).round() as i64
                };
                if tb > ta {
                    pieces.push(Piece {
                        a: ta,
                        b: tb,
                        keep,
                        src: Some((a, b)),
                    });
                }
            }
            result.push((idx, seg_id, pieces));
        }

        result
    }

    pub fn toggle_override(&mut self, seg_id: &str, src_a: f64, src_b: f64, keep: bool) {
        let keys_to_remove: Vec<(String, u64)> = self
            .overrides
            .keys()
            .filter(|(sid, t_us)| {
                let t_s = *t_us as f64 / US;
                sid == seg_id && t_s >= src_a && t_s < src_b
            })
            .cloned()
            .collect();
        for k in keys_to_remove {
            self.overrides.remove(&k);
        }
        let mid_us = ((src_a + src_b) * 0.5 * US).round().max(0.0) as u64;
        self.overrides.insert((seg_id.to_string(), mid_us), keep);
    }

    fn add_material(&mut self, kind: &str, mat: Value) -> String {
        let id = mat
            .get("id")
            .and_then(|v| v.as_str())
            .unwrap_or("")
            .to_string();
        if let Some(mats) = self
            .data
            .get_mut("materials")
            .and_then(|v| v.as_object_mut())
        {
            mats.entry(kind.to_string())
                .or_insert_with(|| json!([]))
                .as_array_mut()
                .unwrap()
                .push(mat);
        }
        id
    }

    fn add_fade(&mut self, fade_in: i64, fade_out: i64) -> String {
        let id = new_id();
        self.add_material(
            "audio_fades",
            json!({
                "id": id,
                "type": "audio_fade",
                "fade_type": 0,
                "fade_in_duration": fade_in,
                "fade_out_duration": fade_out
            }),
        )
    }

    fn clone_refs(&mut self, seg: &Value, first: bool, last: bool, fade_in: i64, fade_out: i64) -> Vec<Value> {
        let mut refs = Vec::new();
        if let Some(arr) = seg.get("extra_material_refs").and_then(|v| v.as_array()) {
            for r in arr {
                let rid = match r.as_str() {
                    Some(s) => s,
                    None => continue,
                };
                match self.find_material(rid) {
                    None => refs.push(json!(rid)),
                    Some((kind, mut mat)) => {
                        if (kind == "transitions" && !last)
                            || (kind == "material_animations" && !first)
                        {
                            continue;
                        }
                        if kind == "audio_fades" && (fade_in > 0 || fade_out > 0) {
                            continue;
                        }
                        let new_mat_id = new_id();
                        mat["id"] = json!(new_mat_id);
                        self.add_material(&kind, mat);
                        refs.push(json!(new_mat_id));
                    }
                }
            }
        }
        if fade_in > 0 || fade_out > 0 {
            refs.push(json!(self.add_fade(fade_in, fade_out)));
        }
        refs
    }

    fn build_tail_audio(
        &mut self,
        seg: &Value,
        src_start: i64,
        src_len: i64,
        at: i64,
        length: i64,
        material_id: &str,
    ) -> Value {
        let mut tail = seg.clone();
        let speed = seg.get("speed").and_then(|v| v.as_f64()).unwrap_or(1.0);
        let speed_id = new_id();
        self.add_material(
            "speeds",
            json!({
                "id": speed_id,
                "type": "speed",
                "speed": speed,
                "mode": 0,
                "curve_speed": null
            }),
        );
        let fade_id = self.add_fade(0, length / 2);

        if let Some(obj) = tail.as_object_mut() {
            obj.insert("id".to_string(), json!(new_id()));
            obj.insert("material_id".to_string(), json!(material_id));
            obj.insert("clip".to_string(), Value::Null);
            obj.insert("common_keyframes".to_string(), json!([]));
            obj.insert(
                "source_timerange".to_string(),
                json!({"start": src_start, "duration": src_len}),
            );
            obj.insert(
                "target_timerange".to_string(),
                json!({"start": at, "duration": length}),
            );
            obj.insert(
                "extra_material_refs".to_string(),
                json!([speed_id, fade_id]),
            );
            obj.remove("uniform_scale");
        }
        tail
    }

    pub fn apply(
        &mut self,
        plan: &[(usize, String, Vec<Piece>)],
        mode: CutMode,
        l_cut: f64,
        fade: f64,
    ) -> Result<PathBuf, String> {
        let remove = mode == CutMode::Remove;
        let fade_us = if remove { (fade * US) as i64 } else { 0 };
        let cuts = timeline_cuts(plan, mode, l_cut, self.fps);
        if cuts.is_empty() {
            return Err("These settings would remove everything. Lower the thresholds.".to_string());
        }

        let orig_segs = self.main_segments().to_vec();
        let mut clips: Vec<Value> = Vec::new();
        let mut spans: Vec<(i64, i64, i64)> = Vec::new();
        let mut tails: Vec<Value> = Vec::new();
        let mut audio_materials: HashMap<String, String> = HashMap::new();
        let mut cursor: i64 = 0;

        for (n, cut) in cuts.iter().enumerate() {
            let seg = &orig_segs[cut.seg_index];
            let old = seg["target_timerange"]["start"].as_i64().unwrap_or(0);
            let length = seg["target_timerange"]["duration"].as_i64().unwrap_or(0);
            let speed = seg.get("speed").and_then(|v| v.as_f64()).unwrap_or(1.0);
            let first = n == 0 || cuts[n - 1].seg_index != cut.seg_index;
            let last = n + 1 == cuts.len() || cuts[n + 1].seg_index != cut.seg_index;

            let mut clip = seg.clone();
            if !(cut.a == 0 && cut.b == length) {
                clip["id"] = json!(new_id());
                let src_start = seg["source_timerange"]["start"].as_i64().unwrap_or(0);
                clip["source_timerange"] = json!({
                    "start": src_start + (cut.a as f64 * speed).round() as i64,
                    "duration": ((cut.b - cut.a) as f64 * speed).round() as i64
                });
                let f = fade_us.min((cut.b - cut.a) / 3);
                let fi = if cut.a > 0 { f } else { 0 };
                let fo = if cut.b < length && cut.tail == 0 {
                    f
                } else {
                    0
                };
                let new_refs = self.clone_refs(seg, first, last, fi, fo);
                clip["extra_material_refs"] = json!(new_refs);
            }
            clip["target_timerange"] = json!({"start": cursor, "duration": cut.b - cut.a});
            clips.push(clip);
            spans.push((old + cut.a, old + cut.b, cursor));
            cursor += cut.b - cut.a;

            if cut.tail > 0 {
                let mat_id_orig = seg["material_id"].as_str().unwrap_or("");
                let mat_val = self.find_material(mat_id_orig).map(|(_, m)| m);
                let raw_path = mat_val
                    .as_ref()
                    .and_then(|m| m.get("path").and_then(|v| v.as_str()))
                    .unwrap_or("")
                    .to_string();
                let mat_dur = mat_val
                    .as_ref()
                    .and_then(|m| m.get("duration").and_then(|v| v.as_i64()))
                    .unwrap_or(0);

                let audio_id = if let Some(existing) = audio_materials.get(&raw_path) {
                    existing.clone()
                } else {
                    let aid = new_id();
                    let name = Path::new(&raw_path)
                        .file_name()
                        .map(|n| n.to_string_lossy().to_string())
                        .unwrap_or_default();
                    self.add_material(
                        "audios",
                        json!({
                            "id": aid,
                            "type": "extract_music",
                            "path": raw_path,
                            "name": name,
                            "duration": mat_dur
                        }),
                    );
                    audio_materials.insert(raw_path, aid.clone());
                    aid
                };

                let src_start = seg["source_timerange"]["start"].as_i64().unwrap_or(0);
                let tail_seg = self.build_tail_audio(
                    seg,
                    src_start + (cut.b as f64 * speed).round() as i64,
                    (cut.tail as f64 * speed).round() as i64,
                    cursor,
                    cut.tail,
                    &audio_id,
                );
                tails.push(tail_seg);
            }
        }

        let remap = |t: i64| -> i64 {
            let mut done = 0;
            for &(a, b, new_pos) in &spans {
                if t < a {
                    return done;
                }
                if t <= b {
                    return new_pos + (t - a);
                }
                done = new_pos + (b - a);
            }
            done
        };

        self.data["tracks"][self.main_track_idx]["segments"] = json!(clips);

        if let Some(tracks) = self.data["tracks"].as_array_mut() {
            for (t_idx, track) in tracks.iter_mut().enumerate() {
                if t_idx == self.main_track_idx || !(remove || !tails.is_empty()) {
                    continue;
                }
                let mut kept = Vec::new();
                if let Some(segs) = track.get("segments").and_then(|v| v.as_array()) {
                    for s in segs {
                        let mut s = s.clone();
                        let t_start = s["target_timerange"]["start"].as_i64().unwrap_or(0);
                        let t_dur = s["target_timerange"]["duration"].as_i64().unwrap_or(0);
                        let start = remap(t_start);
                        let end = remap(t_start + t_dur);
                        if end <= start {
                            continue;
                        }
                        if t_dur > 0 {
                            if let Some(sr) = s.get_mut("source_timerange").and_then(|v| v.as_object_mut()) {
                                if let Some(sd) = sr.get("duration").and_then(|v| v.as_f64()) {
                                    let ratio = sd / t_dur as f64;
                                    sr.insert(
                                        "duration".to_string(),
                                        json!(((end - start) as f64 * ratio).round() as i64),
                                    );
                                }
                            }
                        }
                        s["target_timerange"] = json!({"start": start, "duration": end - start});
                        kept.push(s);
                    }
                }
                track["segments"] = json!(kept);
            }
            if !tails.is_empty() {
                tracks.push(json!({
                    "id": new_id(),
                    "type": "audio",
                    "attribute": 0,
                    "flag": 0,
                    "segments": tails
                }));
            }
        }

        let max_dur = self.data["tracks"]
            .as_array()
            .map(|tracks| {
                tracks
                    .iter()
                    .filter_map(|t| t.get("segments").and_then(|s| s.as_array()))
                    .flatten()
                    .map(|s| {
                        s["target_timerange"]["start"].as_i64().unwrap_or(0)
                            + s["target_timerange"]["duration"].as_i64().unwrap_or(0)
                    })
                    .max()
                    .unwrap_or(0)
            })
            .unwrap_or(0);
        self.data["duration"] = json!(max_dur);

        write_with_backup(&self.path, &self.data)
    }
}

pub fn write_with_backup(path: &Path, data: &Value) -> Result<PathBuf, String> {
    let stamp = Local::now().format("%Y%m%d-%H%M%S").to_string();
    let backup = PathBuf::from(format!("{}.{}.bak", path.to_string_lossy(), stamp));
    fs::copy(path, &backup).map_err(|e| format!("Failed to create backup: {e}"))?;

    let tmp = PathBuf::from(format!("{}.tmp-cutter", path.to_string_lossy()));
    let json_text = serde_json::to_string(data).map_err(|e| format!("JSON encode error: {e}"))?;
    fs::write(&tmp, json_text).map_err(|e| format!("Failed to write temp file: {e}"))?;
    fs::rename(&tmp, path).map_err(|e| format!("Failed to replace draft file: {e}"))?;
    Ok(backup)
}
