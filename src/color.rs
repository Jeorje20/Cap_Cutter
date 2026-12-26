use crate::audio::{ffmpeg_path, hide_console};
use regex::Regex;
use std::fs;
use std::path::Path;
use std::process::Command;

#[derive(Debug, Clone)]
pub struct RgbFrame {
    pub width: usize,
    pub height: usize,
    pub data: Vec<[f32; 3]>, // RGB in 0.0..=1.0
}

#[derive(Debug, Clone, Copy)]
pub struct ColorStats {
    pub mean: [f32; 3],
    pub std: [f32; 3],
}

fn is_image_file(path: &Path) -> bool {
    let ext = path
        .extension()
        .and_then(|e| e.to_str())
        .unwrap_or("")
        .to_lowercase();
    matches!(ext.as_str(), "png" | "jpg" | "jpeg" | "bmp" | "webp")
}

/// Sample small frames from a video (or single image) as RGB f32 arrays 0..=1.
pub fn grab_frames(
    path: &Path,
    count: usize,
    window: Option<(f64, f64)>,
) -> Result<Vec<RgbFrame>, String> {
    let ffmpeg = ffmpeg_path()?;
    let times: Vec<Option<f64>> = if is_image_file(path) {
        vec![None]
    } else {
        let (win_start, win_len) = match window {
            Some(w) => w,
            None => {
                let mut cmd = Command::new(&ffmpeg);
                cmd.args(["-i"]).arg(path);
                hide_console(&mut cmd);
                let out = cmd.output().map_err(|e| format!("FFmpeg error: {e}"))?;
                let stderr = String::from_utf8_lossy(&out.stderr);
                let re = Regex::new(r"Duration: (\d+):(\d+):([\d.]+)").unwrap();
                let caps = re.captures(&stderr).ok_or_else(|| {
                    format!(
                        "Could not read {}",
                        path.file_name().unwrap_or_default().to_string_lossy()
                    )
                })?;
                let h: f64 = caps[1].parse().unwrap_or(0.0);
                let m: f64 = caps[2].parse().unwrap_or(0.0);
                let s: f64 = caps[3].parse().unwrap_or(0.0);
                (0.0, h * 3600.0 + m * 60.0 + s)
            }
        };
        let c = count.max(1);
        (0..c)
            .map(|i| Some(win_start + win_len * (i as f64 + 0.5) / c as f64))
            .collect()
    };

    let mut frames = Vec::new();
    for t in times {
        let mut cmd = Command::new(&ffmpeg);
        cmd.args(["-v", "error"]);
        if let Some(sec) = t {
            cmd.args(["-ss", &format!("{sec:.3}")]);
        }
        cmd.args(["-i"])
            .arg(path)
            .args([
                "-frames:v",
                "1",
                "-vf",
                "scale=360:-2",
                "-f",
                "image2pipe",
                "-vcodec",
                "png",
                "-",
            ]);
        hide_console(&mut cmd);
        let out = cmd.output().map_err(|e| format!("FFmpeg error: {e}"))?;
        if out.stdout.is_empty() {
            continue;
        }
        if let Ok(dyn_img) = image::load_from_memory_with_format(&out.stdout, image::ImageFormat::Png)
        {
            let rgb = dyn_img.to_rgb8();
            let (w, h) = (rgb.width() as usize, rgb.height() as usize);
            let data: Vec<[f32; 3]> = rgb
                .pixels()
                .map(|p| {
                    [
                        p[0] as f32 / 255.0,
                        p[1] as f32 / 255.0,
                        p[2] as f32 / 255.0,
                    ]
                })
                .collect();
            frames.push(RgbFrame {
                width: w,
                height: h,
                data,
            });
        }
    }

    if frames.is_empty() {
        return Err(format!(
            "No picture found in {}",
            path.file_name().unwrap_or_default().to_string_lossy()
        ));
    }
    Ok(frames)
}

pub fn to_lab(rgb: [f32; 3]) -> [f32; 3] {
    let lin = |c: f32| {
        if c <= 0.04045 {
            c / 12.92
        } else {
            ((c + 0.055) / 1.055).powf(2.4)
        }
    };
    let (r, g, b) = (lin(rgb[0]), lin(rgb[1]), lin(rgb[2]));
    let x = (0.4124 * r + 0.3576 * g + 0.1805 * b) / 0.9505;
    let y = 0.2126 * r + 0.7152 * g + 0.0722 * b;
    let z = (0.0193 * r + 0.1192 * g + 0.9505 * b) / 1.089;
    let f = |t: f32| {
        if t > 0.008856 {
            t.cbrt()
        } else {
            7.787 * t + 16.0 / 116.0
        }
    };
    let (fx, fy, fz) = (f(x), f(y), f(z));
    [116.0 * fy - 16.0, 500.0 * (fx - fy), 200.0 * (fy - fz)]
}

pub fn from_lab(lab: [f32; 3]) -> [f32; 3] {
    let fy = (lab[0] + 16.0) / 116.0;
    let fx = fy + lab[1] / 500.0;
    let fz = fy - lab[2] / 200.0;
    let finv = |t: f32| {
        if t > 0.2069 {
            t * t * t
        } else {
            (t - 16.0 / 116.0) / 7.787
        }
    };
    let x = finv(fx) * 0.9505;
    let y = finv(fy);
    let z = finv(fz) * 1.089;

    let srgb = |c: f32| {
        let c = c.clamp(0.0, 1.0);
        if c <= 0.0031308 {
            c * 12.92
        } else {
            1.055 * c.powf(1.0 / 2.4) - 0.055
        }
    };
    let lr = 3.2406 * x - 1.5372 * y - 0.4986 * z;
    let lg = -0.9689 * x + 1.8758 * y + 0.0415 * z;
    let lb = 0.0557 * x - 0.2040 * y + 1.0570 * z;
    [srgb(lr), srgb(lg), srgb(lb)]
}

/// Mean and standard deviation in Lab, ignoring pure black bars and pure white text.
pub fn color_stats(frames: &[RgbFrame]) -> ColorStats {
    let mut useful: Vec<[f32; 3]> = Vec::new();
    let mut all: Vec<[f32; 3]> = Vec::new();
    for frame in frames {
        for &px in &frame.data {
            let lab = to_lab(px);
            if lab[0] > 4.0 && lab[0] < 97.0 {
                useful.push(lab);
            }
            all.push(lab);
        }
    }
    let pixels = if useful.len() > 100 { &useful } else { &all };
    if pixels.is_empty() {
        return ColorStats {
            mean: [50.0, 0.0, 0.0],
            std: [1.0, 1.0, 1.0],
        };
    }

    let n = pixels.len() as f64;
    let mut sum = [0.0_f64; 3];
    for p in pixels {
        sum[0] += p[0] as f64;
        sum[1] += p[1] as f64;
        sum[2] += p[2] as f64;
    }
    let mean = [
        (sum[0] / n) as f32,
        (sum[1] / n) as f32,
        (sum[2] / n) as f32,
    ];
    let mut var = [0.0_f64; 3];
    for p in pixels {
        var[0] += (p[0] as f64 - mean[0] as f64).powi(2);
        var[1] += (p[1] as f64 - mean[1] as f64).powi(2);
        var[2] += (p[2] as f64 - mean[2] as f64).powi(2);
    }
    let std = [
        (var[0] / n).sqrt() as f32,
        (var[1] / n).sqrt() as f32,
        (var[2] / n).sqrt() as f32,
    ];
    ColorStats { mean, std }
}

pub fn match_pixel(rgb: [f32; 3], source: ColorStats, target: ColorStats, strength: f32) -> [f32; 3] {
    let lab = to_lab(rgb);
    let mut shifted = [0.0_f32; 3];
    for c in 0..3 {
        let ratio = (target.std[c] / source.std[c].max(1e-3)).clamp(0.7, 1.4);
        shifted[c] = (lab[c] - source.mean[c]) * ratio + target.mean[c];
    }
    let moved = from_lab(shifted);
    let light = lab[0];
    let protect = (light / 30.0).clamp(0.0, 1.0) * ((100.0 - light) / 15.0).clamp(0.0, 1.0);
    let w = strength * protect;
    [
        (rgb[0] + (moved[0] - rgb[0]) * w).clamp(0.0, 1.0),
        (rgb[1] + (moved[1] - rgb[1]) * w).clamp(0.0, 1.0),
        (rgb[2] + (moved[2] - rgb[2]) * w).clamp(0.0, 1.0),
    ]
}

pub fn match_frame(frame: &RgbFrame, source: ColorStats, target: ColorStats, strength: f32) -> RgbFrame {
    let data = frame
        .data
        .iter()
        .map(|&px| match_pixel(px, source, target, strength))
        .collect();
    RgbFrame {
        width: frame.width,
        height: frame.height,
        data,
    }
}

/// Write a 33x33x33 .cube 3D LUT file (red changes fastest).
pub fn write_cube(
    path: &Path,
    source: ColorStats,
    target: ColorStats,
    strength: f32,
    size: usize,
) -> Result<(), String> {
    let mut out = String::with_capacity(size * size * size * 28 + 32);
    out.push_str(&format!("LUT_3D_SIZE {size}\n"));
    let denom = (size - 1).max(1) as f32;
    for bi in 0..size {
        for gi in 0..size {
            for ri in 0..size {
                let rgb = [ri as f32 / denom, gi as f32 / denom, bi as f32 / denom];
                let mapped = match_pixel(rgb, source, target, strength);
                out.push_str(&format!(
                    "{:.6} {:.6} {:.6}\n",
                    mapped[0], mapped[1], mapped[2]
                ));
            }
        }
    }
    fs::write(path, out).map_err(|e| format!("Could not save LUT: {e}"))
}
