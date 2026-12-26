use std::path::{Path, PathBuf};
use std::process::Command;

#[cfg(target_os = "windows")]
use std::os::windows::process::CommandExt;

pub const US: f64 = 1_000_000.0;
pub const US_I64: i64 = 1_000_000;
pub const RATE: usize = 8000;
pub const WIN: usize = 80;
pub const STEP: f64 = WIN as f64 / RATE as f64; // 0.01 s (10 ms)

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum CutMode {
    Remove,
    Split,
}

impl CutMode {
    pub fn as_str(&self) -> &'static str {
        match self {
            CutMode::Remove => "remove",
            CutMode::Split => "split",
        }
    }

    pub fn from_str(s: &str) -> Self {
        if s == "split" {
            CutMode::Split
        } else {
            CutMode::Remove
        }
    }
}

#[derive(Debug, Clone)]
pub struct Piece {
    pub a: i64, // timeline us inside the clip
    pub b: i64,
    pub keep: bool,
    pub src: Option<(f64, f64)>, // source seconds
}

#[derive(Debug, Clone)]
pub struct CutItem {
    pub seg_index: usize,
    pub seg_id: String,
    pub a: i64,
    pub b: i64,
    pub tail: i64,
}

pub fn hide_console(cmd: &mut Command) {
    #[cfg(target_os = "windows")]
    {
        const CREATE_NO_WINDOW: u32 = 0x0800_0000;
        cmd.creation_flags(CREATE_NO_WINDOW);
    }
    let _ = cmd;
}

/// Locate FFmpeg: check beside the executable first, then fall back to PATH.
pub fn ffmpeg_path() -> Result<PathBuf, String> {
    let exe_name = if cfg!(target_os = "windows") {
        "ffmpeg.exe"
    } else {
        "ffmpeg"
    };

    if let Ok(current_exe) = std::env::current_exe() {
        if let Some(dir) = current_exe.parent() {
            let local = dir.join(exe_name);
            if local.is_file() {
                return Ok(local);
            }
        }
    }

    if let Ok(path_var) = std::env::var("PATH") {
        for dir in std::env::split_paths(&path_var) {
            let candidate = dir.join(exe_name);
            if candidate.is_file() {
                return Ok(candidate);
            }
        }
    }

    Err(format!(
        "FFmpeg not found. Place {exe_name} next to capcut-cutter or add it to your PATH."
    ))
}

/// Loudness in dB per 10 ms. Returns None if the file has no audio stream.
pub fn loudness(path: &Path) -> Result<Option<Vec<f32>>, String> {
    let ffmpeg = ffmpeg_path()?;
    let mut cmd = Command::new(ffmpeg);
    cmd.args(["-v", "error", "-i"])
        .arg(path)
        .args(["-vn", "-ac", "1", "-ar", &RATE.to_string(), "-f", "s16le", "-"]);
    hide_console(&mut cmd);

    let output = cmd
        .output()
        .map_err(|e| format!("Failed to run FFmpeg: {e}"))?;
    let bytes = &output.stdout;
    let sample_count = bytes.len() / 2;
    if sample_count == 0 {
        return Ok(None);
    }

    let mut samples = Vec::with_capacity(sample_count);
    for chunk in bytes[..sample_count * 2].chunks_exact(2) {
        samples.push(i16::from_le_bytes([chunk[0], chunk[1]]) as f64);
    }

    let mut out = Vec::with_capacity((samples.len() + WIN - 1) / WIN);
    for chunk in samples.chunks(WIN) {
        let sum_sq: f64 = chunk.iter().map(|s| s * s).sum();
        let rms = (sum_sq / chunk.len() as f64).sqrt();
        let db = 20.0 * (rms.max(1.0) / 32768.0).log10();
        out.push(db as f32);
    }
    Ok(Some(out))
}

/// Split source range [start, end] (seconds) into [(a, b, is_speech)].
pub fn classify(
    db: &[f32],
    start: f64,
    end: f64,
    start_db: f32,
    end_db: f32,
    min_silence: f64,
    padding: f64,
    min_speech: f64,
) -> Vec<(f64, f64, bool)> {
    let end_db = end_db.min(start_db);
    let first = (start / STEP).max(0.0) as usize;
    let last = ((end / STEP).ceil() as usize).min(db.len());

    let mut silences: Vec<(f64, f64)> = Vec::new();
    let mut onset: Option<usize> = None;
    let mut run = first;

    let mut close = |speech_from: usize, speech_to: usize| {
        if ((speech_to - speech_from) as f64) * STEP < min_speech {
            return;
        }
        let a = start.max(run as f64 * STEP);
        let b = speech_from as f64 * STEP;
        if b - a >= min_silence {
            silences.push((a, b));
        }
        run = speech_to;
    };

    for i in first..last {
        if onset.is_none() && db[i] >= start_db {
            onset = Some(i);
        } else if let Some(from) = onset {
            if db[i] < end_db {
                close(from, i);
                onset = None;
            }
        }
    }
    if let Some(from) = onset {
        close(from, last);
    }

    let a = start.max(run as f64 * STEP);
    let b = end;
    if b - a >= min_silence {
        silences.push((a, b));
    }

    let mut parts = Vec::new();
    let mut pos = start;
    for (mut sa, mut sb) in silences {
        if sa > start + STEP {
            sa += padding;
        }
        if sb < end - STEP {
            sb -= padding;
        }
        if sb - sa <= 0.05 {
            continue;
        }
        if sa - pos > 0.001 {
            parts.push((pos, sa, true));
        }
        parts.push((sa, sb, false));
        pos = sb;
    }
    if end - pos > 0.001 {
        parts.push((pos, end, true));
    }
    parts
}

/// Loudest value within 0.1 s either side: follows the voice, not each syllable.
pub fn envelope(db: &[f32], reach: usize) -> Vec<f32> {
    let n = db.len();
    (0..n)
        .map(|i| {
            let lo = i.saturating_sub(reach);
            let hi = (i + reach + 1).min(n);
            db[lo..hi].iter().copied().fold(-60.0_f32, f32::max)
        })
        .collect()
}

/// Sort levels into room noise, background voice and main voice.
/// Returns (start_db, end_db, gap_db).
pub fn two_voice_thresholds(levels: &[f32]) -> (i32, i32, f32) {
    if levels.is_empty() {
        return (-30, -40, 0.0);
    }
    let mut ordered: Vec<f32> = levels.iter().map(|v| v.max(-60.0)).collect();
    ordered.sort_by(|a, b| a.partial_cmp(b).unwrap_or(std::cmp::Ordering::Equal));
    let n = ordered.len();
    let mut centres = [
        ordered[((n - 1) as f64 * 0.10) as usize],
        ordered[((n - 1) as f64 * 0.55) as usize],
        ordered[((n - 1) as f64 * 0.90) as usize],
    ];

    for _ in 0..40 {
        let mut sums = [0.0_f64; 3];
        let mut counts = [0_usize; 3];
        for &v in &ordered {
            let mut best_k = 0;
            let mut best_d = (v - centres[0]).abs();
            for k in 1..3 {
                let d = (v - centres[k]).abs();
                if d < best_d {
                    best_d = d;
                    best_k = k;
                }
            }
            sums[best_k] += v as f64;
            counts[best_k] += 1;
        }
        for k in 0..3 {
            if counts[k] > 0 {
                centres[k] = (sums[k] / counts[k] as f64) as f32;
            }
        }
    }

    centres.sort_by(|a, b| a.partial_cmp(b).unwrap_or(std::cmp::Ordering::Equal));
    let back = centres[1];
    let main = centres[2];
    let gap = main - back;
    let start_db = (back + gap * 0.65).round() as i32;
    let end_db = (back + gap * 0.40).round() as i32;
    (start_db.clamp(-60, 0), end_db.clamp(-60, 0), gap)
}

/// Suggest (start_db, end_db) from background noise and speaking level.
pub fn auto_thresholds(levels: &[f32]) -> (i32, i32) {
    if levels.is_empty() {
        return (-30, -40);
    }
    let mut ordered = levels.to_vec();
    ordered.sort_by(|a, b| a.partial_cmp(b).unwrap_or(std::cmp::Ordering::Equal));
    let n = ordered.len();
    let noise = ordered[(n as f64 * 0.10) as usize].max(-60.0);
    let voice = ordered[((n as f64 * 0.90) as usize).min(n - 1)];
    let spread = (voice - noise).max(0.0);
    let end = noise + 4.0_f32.max(spread * 0.25);
    let start = end + 10.0_f32.min((voice - end).max(0.0) * 0.5);
    let clamp = |v: f32| v.round().clamp(-60.0, 0.0) as i32;
    (clamp(start), clamp(end))
}

/// Build final clip pieces with optional L-cut audio tails.
pub fn timeline_cuts(
    plan: &[(usize, String, Vec<Piece>)],
    mode: CutMode,
    l_cut: f64,
    fps: f64,
) -> Vec<CutItem> {
    let frame = US / fps.max(1.0);
    let mut out: Vec<CutItem> = Vec::new();

    for (seg_idx, seg_id, pieces) in plan {
        let mut chosen: Vec<CutItem> = Vec::new();
        for p in pieces {
            if mode == CutMode::Remove && !p.keep {
                continue;
            }
            if mode == CutMode::Remove {
                if let Some(last) = chosen.last_mut() {
                    if last.b == p.a {
                        last.b = p.b;
                        continue;
                    }
                }
            }
            chosen.push(CutItem {
                seg_index: *seg_idx,
                seg_id: seg_id.clone(),
                a: p.a,
                b: p.b,
                tail: 0,
            });
        }
        out.extend(chosen);
    }

    if l_cut > 0.0 && !out.is_empty() {
        let kept: Vec<bool> = if mode == CutMode::Split {
            out.iter()
                .map(|c| {
                    plan.iter()
                        .find(|(idx, _, _)| *idx == c.seg_index)
                        .map(|(_, _, ps)| ps.iter().any(|p| p.keep && p.a == c.a))
                        .unwrap_or(false)
                })
                .collect()
        } else {
            vec![true; out.len()]
        };

        let lengths: Vec<i64> = out.iter().map(|c| c.b - c.a).collect();
        for i in 0..out.len().saturating_sub(1) {
            let following = ((i + 1)..out.len()).find(|&j| kept[j]);
            if !kept[i] || following.is_none() {
                continue;
            }
            if mode == CutMode::Split && kept[i + 1] {
                continue;
            }
            let f_idx = following.unwrap();
            let raw_size = (l_cut * US)
                .min(lengths[i] as f64 - 0.3 * US)
                .min(lengths[f_idx] as f64 - 0.3 * US);
            if raw_size > 0.0 {
                let snapped = ((raw_size / frame + 1e-6).floor() * frame).round() as i64;
                if snapped > 0 {
                    out[i].b -= snapped;
                    out[i].tail = snapped;
                }
            }
        }
    }

    out
}
