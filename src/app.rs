use crate::audio::{
    auto_thresholds, timeline_cuts, two_voice_thresholds, CutItem, CutMode, Piece, STEP, US,
};
use crate::color::{color_stats, grab_frames, match_frame, write_cube, ColorStats, RgbFrame};
use crate::looks::{add_look, delete_look_file, list_looks, load_look_file, read_looks, save_look_file};
use crate::presets::{load_presets, save_presets, Preset};
use crate::project::{pace_params, Project};
use eframe::egui::{
    self, Color32, ColorImage, Pos2, Rect, Rounding, Sense, Stroke, TextureHandle, TextureOptions,
    Vec2,
};
use std::collections::BTreeMap;
use std::fs;
use std::path::PathBuf;

const BG_DARK: Color32 = Color32::from_rgb(0x14, 0x15, 0x19);
const PANEL_BG: Color32 = Color32::from_rgb(0x1d, 0x1f, 0x25);
const WAVE_BG: Color32 = Color32::from_rgb(0x15, 0x16, 0x1a);
const BORDER: Color32 = Color32::from_rgb(0x2a, 0x2d, 0x36);
const TEXT_MAIN: Color32 = Color32::from_rgb(0xe8, 0xe9, 0xee);
const TEXT_MUTED: Color32 = Color32::from_rgb(0x92, 0x96, 0xa3);
const ACCENT_BLUE: Color32 = Color32::from_rgb(0x4a, 0x7d, 0xff);
const TITLE_BLUE: Color32 = Color32::from_rgb(0x9f, 0xb6, 0xff);
const KEEP_GREEN: Color32 = Color32::from_rgb(0x35, 0xc4, 0x6a);
const CUT_RED: Color32 = Color32::from_rgb(0xd9, 0x53, 0x4f);
const OPEN_YELLOW: Color32 = Color32::from_rgb(0xff, 0xd2, 0x3f);
const CLOSE_CYAN: Color32 = Color32::from_rgb(0x4c, 0xc3, 0xff);

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum SidebarTab {
    File,
    Cut,
    Detect,
    Color,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum DragThreshold {
    Start,
    End,
}

struct ColorMatchDialog {
    mine_frame: RgbFrame,
    ref_frame: RgbFrame,
    source_stats: ColorStats,
    target_stats: ColorStats,
    strength: i32,
    tex_mine: Option<TextureHandle>,
    tex_ref: Option<TextureHandle>,
    tex_matched: Option<TextureHandle>,
    last_rendered_strength: i32,
}

pub struct CapCutCutterApp {
    project: Option<Project>,
    backup: Option<(PathBuf, PathBuf)>,
    plan: Vec<(usize, String, Vec<Piece>)>,
    cuts: Vec<CutItem>,

    tab: SidebarTab,
    status: String,
    project_name: String,

    // Cut settings
    presets: BTreeMap<String, Preset>,
    selected_preset: String,
    new_preset_name: String,
    pace: String,
    mode: CutMode,
    silence_s: f64,
    padding_s: f64,
    lcut_s: f64,
    min_speech_s: f64,

    // Detect settings
    start_db: i32,
    end_db: i32,
    two_voices: bool,

    // Color looks
    looks: Vec<String>,
    selected_look: String,
    look_save_name: String,
    pending_look_choices: Option<Vec<(String, serde_json::Value)>>,
    chosen_look_index: usize,
    match_dialog: Option<ColorMatchDialog>,

    // Waveform & playhead
    zoom: f32,
    playhead: f64,
    playing: bool,
    dragging_threshold: Option<DragThreshold>,
    show_help: bool,
    confirm_apply: bool,
    confirm_look_apply: bool,
}

impl CapCutCutterApp {
    pub fn new(cc: &eframe::CreationContext<'_>, initial_path: Option<PathBuf>) -> Self {
        Self::apply_theme(&cc.egui_ctx);

        let presets = load_presets();
        let looks = list_looks();
        let selected_look = looks.first().cloned().unwrap_or_default();

        let (silence_s, padding_s, lcut_s, _) = pace_params("Natural");

        let mut app = Self {
            project: None,
            backup: None,
            plan: Vec::new(),
            cuts: Vec::new(),
            tab: SidebarTab::File,
            status: "Close the project in CapCut, then click Open project.".to_string(),
            project_name: "No project open".to_string(),
            presets,
            selected_preset: "No preset".to_string(),
            new_preset_name: String::new(),
            pace: "Natural".to_string(),
            mode: CutMode::Remove,
            silence_s,
            padding_s,
            lcut_s,
            min_speech_s: 0.10,
            start_db: -30,
            end_db: -40,
            two_voices: false,
            looks,
            selected_look,
            look_save_name: String::new(),
            pending_look_choices: None,
            chosen_look_index: 0,
            match_dialog: None,
            zoom: 60.0,
            playhead: 0.0,
            playing: false,
            dragging_threshold: None,
            show_help: false,
            confirm_apply: false,
            confirm_look_apply: false,
        };

        if let Some(path) = initial_path {
            app.load_project(path);
            app.auto_detect();
        }
        app
    }

    fn apply_theme(ctx: &egui::Context) {
        let mut visuals = egui::Visuals::dark();
        visuals.panel_fill = BG_DARK;
        visuals.window_fill = PANEL_BG;
        visuals.extreme_bg_color = WAVE_BG;
        visuals.widgets.noninteractive.bg_fill = PANEL_BG;
        visuals.widgets.noninteractive.bg_stroke = Stroke::new(1.0, BORDER);
        visuals.widgets.noninteractive.fg_stroke = Stroke::new(1.0, TEXT_MAIN);
        visuals.widgets.inactive.bg_fill = Color32::from_rgb(0x2a, 0x2d, 0x36);
        visuals.widgets.inactive.bg_stroke = Stroke::new(1.0, Color32::from_rgb(0x47, 0x4c, 0x5a));
        visuals.widgets.inactive.rounding = Rounding::same(6.0);
        visuals.widgets.hovered.bg_fill = Color32::from_rgb(0x34, 0x38, 0x45);
        visuals.widgets.hovered.bg_stroke = Stroke::new(1.0, Color32::from_rgb(0x6f, 0x95, 0xff));
        visuals.widgets.active.bg_fill = ACCENT_BLUE;
        visuals.selection.bg_fill = ACCENT_BLUE;
        ctx.set_visuals(visuals);
    }

    fn open_project_dialog(&mut self) {
        if let Some(path) = rfd::FileDialog::new()
            .set_title("Open CapCut draft")
            .add_filter("CapCut draft", &["json"])
            .pick_file()
        {
            self.load_project(path);
            if self.selected_preset == "No preset" {
                self.auto_detect();
            }
            if self.project.is_some() {
                self.tab = SidebarTab::Cut;
            }
        }
    }

    fn load_project(&mut self, path: PathBuf) {
        self.playing = false;
        self.playhead = 0.0;
        self.status = "Reading audio, please wait...".to_string();

        match Project::open(path.clone()).and_then(|mut p| {
            p.analyze()?;
            Ok(p)
        }) {
            Ok(project) => {
                self.project_name = path
                    .parent()
                    .and_then(|p| p.file_name())
                    .map(|n| n.to_string_lossy().to_string())
                    .unwrap_or_else(|| path.to_string_lossy().to_string());
                self.project = Some(project);
                self.recalculate();
            }
            Err(err) => {
                self.project = None;
                self.plan.clear();
                self.cuts.clear();
                self.project_name = "No project open".to_string();
                self.status = format!("Could not open: {err}");
            }
        }
    }

    fn recalculate(&mut self) {
        if self.end_db > self.start_db {
            self.end_db = self.start_db;
        }
        let Some(project) = self.project.as_mut() else {
            self.plan.clear();
            self.cuts.clear();
            return;
        };

        let plan = project.plan(
            self.start_db as f32,
            self.end_db as f32,
            self.silence_s,
            self.padding_s,
            self.min_speech_s,
            self.two_voices,
        );
        let cuts = timeline_cuts(&plan, self.mode, self.lcut_s, project.fps);
        let piece_count: usize = plan.iter().map(|(_, _, ps)| ps.len()).sum();

        self.status = if self.mode == CutMode::Split {
            format!("Split only: silences stay on the timeline. {piece_count} pieces.")
        } else {
            "Click waveform to seek, drag dashed lines for thresholds, click bottom bar to toggle Keep/Remove.".to_string()
        };
        if !project.skipped.is_empty() {
            self.status.push_str("  Left whole: ");
            self.status.push_str(&project.skipped.join("; "));
        }

        self.plan = plan;
        self.cuts = cuts;
    }

    fn auto_detect(&mut self) {
        let Some(project) = self.project.as_mut() else {
            self.status = "Open a project first.".to_string();
            return;
        };
        let mut levels: Vec<f32> = Vec::new();
        let segs = project.main_segments().to_vec();
        for seg in &segs {
            let path = project.media_path(seg);
            if let Some(db) = project.detection_levels(&path, self.two_voices) {
                let src_start = seg["source_timerange"]["start"].as_f64().unwrap_or(0.0);
                let src_dur = seg["source_timerange"]["duration"].as_f64().unwrap_or(0.0);
                let a = (src_start / US / STEP) as usize;
                let len = (src_dur / US / STEP) as usize;
                let b = (a + len).min(db.len());
                if a < b {
                    levels.extend_from_slice(&db[a..b]);
                }
            }
        }
        if levels.is_empty() {
            return;
        }
        if self.two_voices {
            let (s, e, gap) = two_voice_thresholds(&levels);
            self.start_db = s;
            self.end_db = e;
            if gap < 8.0 {
                self.status = format!(
                    "The two voices are only {gap:.0} dB apart, so check the cuts carefully."
                );
            }
        } else {
            let (s, e) = auto_thresholds(&levels);
            self.start_db = s;
            self.end_db = e;
        }
        self.recalculate();
    }

    fn apply_cuts(&mut self) {
        let Some(project) = self.project.as_mut() else {
            return;
        };
        let path = project.path.clone();
        let fade = pace_params(&self.pace).3;
        match project.apply(&self.plan, self.mode, self.lcut_s, fade) {
            Ok(backup_path) => {
                self.backup = Some((path.clone(), backup_path));
                self.load_project(path);
                self.status = "Done! Open the project in CapCut to check it.".to_string();
            }
            Err(e) => {
                self.status = format!("Apply failed: {e}");
            }
        }
    }

    fn undo_last(&mut self) {
        let Some((path, backup_path)) = self.backup.take() else {
            self.status = "Nothing to undo in this session.".to_string();
            return;
        };
        if let Err(e) = fs::copy(&backup_path, &path) {
            self.status = format!("Undo failed: {e}");
            return;
        }
        self.load_project(path);
        self.status = "Restored the project as it was before the last apply.".to_string();
    }

    fn save_current_preset(&mut self) {
        let name = self.new_preset_name.trim().to_string();
        if name.is_empty() || name == "No preset" {
            return;
        }
        let mut sliders = BTreeMap::new();
        sliders.insert("start".to_string(), self.start_db as f64);
        sliders.insert("end".to_string(), self.end_db as f64);
        sliders.insert("silence".to_string(), self.silence_s);
        sliders.insert("padding".to_string(), self.padding_s);
        sliders.insert("lcut".to_string(), self.lcut_s);
        sliders.insert("speech".to_string(), self.min_speech_s);
        self.presets.insert(
            name.clone(),
            Preset {
                sliders,
                pace: self.pace.clone(),
                mode: self.mode.as_str().to_string(),
                two_voices: self.two_voices,
            },
        );
        let _ = save_presets(&self.presets);
        self.selected_preset = name;
        self.new_preset_name.clear();
        self.status = format!("Saved preset '{}'.", self.selected_preset);
    }

    fn apply_preset(&mut self, name: &str) {
        let Some(p) = self.presets.get(name).cloned() else {
            return;
        };
        self.pace = p.pace;
        self.mode = CutMode::from_str(&p.mode);
        self.two_voices = p.two_voices;
        if let Some(&v) = p.sliders.get("start") {
            self.start_db = v.round() as i32;
        }
        if let Some(&v) = p.sliders.get("end") {
            self.end_db = v.round() as i32;
        }
        if let Some(&v) = p.sliders.get("silence") {
            self.silence_s = v;
        }
        if let Some(&v) = p.sliders.get("padding") {
            self.padding_s = v;
        }
        if let Some(&v) = p.sliders.get("lcut") {
            self.lcut_s = v;
        }
        if let Some(&v) = p.sliders.get("speech") {
            self.min_speech_s = v;
        }
        self.recalculate();
    }

    fn quick_match_color(&mut self) {
        let Some(project) = self.project.as_ref() else {
            self.status = "Open the project you want to color first.".to_string();
            return;
        };
        let Some(ref_path) = rfd::FileDialog::new()
            .set_title("Pick a picture or video with the colors you like")
            .add_filter("Media", &["png", "jpg", "jpeg", "mp4", "mov", "mkv"])
            .pick_file()
        else {
            return;
        };

        let mut mine_frames = Vec::new();
        for seg in project.main_segments().iter().take(6) {
            if project.protected(seg).is_some() {
                continue;
            }
            let media = project.media_path(seg);
            if media.is_file() {
                let s = seg["source_timerange"]["start"].as_f64().unwrap_or(0.0) / US;
                let d = seg["source_timerange"]["duration"].as_f64().unwrap_or(0.0) / US;
                if let Ok(mut f) = grab_frames(&media, 3, Some((s, d))) {
                    mine_frames.append(&mut f);
                }
            }
        }
        if mine_frames.is_empty() {
            self.status = "No video footage found in the open project.".to_string();
            return;
        }
        let ref_frames = match grab_frames(&ref_path, 20, None) {
            Ok(f) => f,
            Err(e) => {
                self.status = format!("Color match failed: {e}");
                return;
            }
        };

        let source_stats = color_stats(&mine_frames);
        let target_stats = color_stats(&ref_frames);
        let mine_frame = mine_frames[mine_frames.len() / 2].clone();
        let ref_frame = ref_frames[ref_frames.len() / 2].clone();

        self.match_dialog = Some(ColorMatchDialog {
            mine_frame,
            ref_frame,
            source_stats,
            target_stats,
            strength: 70,
            tex_mine: None,
            tex_ref: None,
            tex_matched: None,
            last_rendered_strength: -1,
        });
        self.status = "Color match ready.".to_string();
    }

    fn frame_to_color_image(frame: &RgbFrame) -> ColorImage {
        let mut bytes = Vec::with_capacity(frame.width * frame.height * 3);
        for px in &frame.data {
            bytes.push((px[0].clamp(0.0, 1.0) * 255.0).round() as u8);
            bytes.push((px[1].clamp(0.0, 1.0) * 255.0).round() as u8);
            bytes.push((px[2].clamp(0.0, 1.0) * 255.0).round() as u8);
        }
        ColorImage::from_rgb([frame.width, frame.height], &bytes)
    }

    fn total_duration_s(&self) -> f64 {
        let Some(project) = self.project.as_ref() else {
            return 0.0;
        };
        project
            .main_segments()
            .iter()
            .map(|s| s["target_timerange"]["duration"].as_f64().unwrap_or(0.0) / US)
            .sum()
    }

    fn kept_duration_s(&self) -> f64 {
        self.cuts
            .iter()
            .map(|c| (c.b - c.a) as f64 / US)
            .sum()
    }

    fn render_sidebar(&mut self, ui: &mut egui::Ui) {
        ui.horizontal(|ui| {
            for (t, label) in [
                (SidebarTab::File, "File"),
                (SidebarTab::Cut, "Cut"),
                (SidebarTab::Detect, "Detect"),
                (SidebarTab::Color, "Color"),
            ] {
                let selected = self.tab == t;
                let btn = egui::Button::new(
                    egui::RichText::new(label)
                        .color(if selected { Color32::WHITE } else { TEXT_MAIN })
                        .strong(),
                )
                .fill(if selected { ACCENT_BLUE } else { PANEL_BG });
                if ui.add_sized([62.0, 30.0], btn).clicked() {
                    self.tab = t;
                }
            }
        });
        ui.add_space(8.0);

        egui::ScrollArea::vertical().show(ui, |ui| match self.tab {
            SidebarTab::File => self.render_file_tab(ui),
            SidebarTab::Cut => self.render_cut_tab(ui),
            SidebarTab::Detect => self.render_detect_tab(ui),
            SidebarTab::Color => self.render_color_tab(ui),
        });

        ui.with_layout(egui::Layout::bottom_up(egui::Align::LEFT), |ui| {
            ui.add_space(4.0);
            ui.label(egui::RichText::new(&self.status).color(TEXT_MUTED).small());
        });
    }

    fn section_box(ui: &mut egui::Ui, title: &str, add_contents: impl FnOnce(&mut egui::Ui)) {
        egui::Frame::none()
            .fill(PANEL_BG)
            .stroke(Stroke::new(1.0, BORDER))
            .rounding(Rounding::same(8.0))
            .inner_margin(egui::Margin::same(10.0))
            .show(ui, |ui| {
                ui.set_width(ui.available_width());
                ui.label(egui::RichText::new(title).color(TITLE_BLUE).strong());
                ui.add_space(4.0);
                add_contents(ui);
            });
        ui.add_space(8.0);
    }

    fn render_file_tab(&mut self, ui: &mut egui::Ui) {
        Self::section_box(ui, "Project", |ui| {
            ui.label(egui::RichText::new(&self.project_name).color(TEXT_MUTED));
            ui.add_space(4.0);
            let open_btn = egui::Button::new(
                egui::RichText::new("Open project").color(Color32::WHITE).strong(),
            )
            .fill(ACCENT_BLUE);
            if ui
                .add_sized([ui.available_width(), 32.0], open_btn)
                .on_hover_text("Close your project in CapCut first, then pick its draft_content.json file.")
                .clicked()
            {
                self.open_project_dialog();
            }
        });

        Self::section_box(ui, "Finish", |ui| {
            let apply_btn = egui::Button::new(
                egui::RichText::new("Apply cuts to CapCut")
                    .color(Color32::WHITE)
                    .strong(),
            )
            .fill(ACCENT_BLUE);
            if ui
                .add_enabled(self.project.is_some(), apply_btn)
                .on_hover_text("Write the cuts into your project. A backup is saved first. CapCut must be closed.")
                .clicked()
            {
                self.confirm_apply = true;
            }
            if ui
                .add_enabled(self.backup.is_some(), egui::Button::new("Undo last change"))
                .on_hover_text("Put the project file back as it was before the last change.")
                .clicked()
            {
                self.undo_last();
            }
            if ui
                .add_enabled(self.project.is_some(), egui::Button::new("Reset clicks"))
                .on_hover_text("Forget the pieces you switched by clicking.")
                .clicked()
            {
                if let Some(p) = self.project.as_mut() {
                    p.overrides.clear();
                }
                self.recalculate();
            }
        });

        if ui
            .add_sized([ui.available_width(), 28.0], egui::Button::new("Help"))
            .clicked()
        {
            self.show_help = true;
        }
    }

    fn render_cut_tab(&mut self, ui: &mut egui::Ui) {
        let mut changed = false;

        Self::section_box(ui, "Preset", |ui| {
            let names: Vec<String> = self.presets.keys().cloned().collect();
            let mut picked = None;
            egui::ComboBox::from_id_salt("preset_combo")
                .width(ui.available_width())
                .selected_text(&self.selected_preset)
                .show_ui(ui, |ui| {
                    if ui
                        .selectable_label(self.selected_preset == "No preset", "No preset")
                        .clicked()
                    {
                        self.selected_preset = "No preset".to_string();
                    }
                    for name in &names {
                        if ui
                            .selectable_label(&self.selected_preset == name, name)
                            .clicked()
                        {
                            picked = Some(name.clone());
                        }
                    }
                });
            if let Some(name) = picked {
                self.selected_preset = name.clone();
                self.apply_preset(&name);
            }
            ui.horizontal(|ui| {
                ui.add(
                    egui::TextEdit::singleline(&mut self.new_preset_name)
                        .hint_text("New preset name")
                        .desired_width(135.0),
                );
                if ui.button("Save").clicked() {
                    self.save_current_preset();
                }
                if ui.button("Del").clicked() && self.presets.remove(&self.selected_preset).is_some()
                {
                    let _ = save_presets(&self.presets);
                    self.selected_preset = "No preset".to_string();
                }
            });
        });

        Self::section_box(ui, "Style", |ui| {
            let mut pace_changed = false;
            egui::ComboBox::from_id_salt("pace_combo")
                .width(ui.available_width())
                .selected_text(&self.pace)
                .show_ui(ui, |ui| {
                    for p in ["Jump cuts", "Natural"] {
                        if ui.selectable_label(self.pace == p, p).clicked() {
                            self.pace = p.to_string();
                            pace_changed = true;
                        }
                    }
                });
            if pace_changed {
                let (s, pad, lcut, _) = pace_params(&self.pace);
                self.silence_s = s;
                self.padding_s = pad;
                self.lcut_s = lcut;
                changed = true;
            }

            let mode_label = match self.mode {
                CutMode::Remove => "Cut and remove silences",
                CutMode::Split => "Split only (keep silences)",
            };
            egui::ComboBox::from_id_salt("mode_combo")
                .width(ui.available_width())
                .selected_text(mode_label)
                .show_ui(ui, |ui| {
                    if ui
                        .selectable_label(self.mode == CutMode::Remove, "Cut and remove silences")
                        .clicked()
                    {
                        self.mode = CutMode::Remove;
                        changed = true;
                    }
                    if ui
                        .selectable_label(self.mode == CutMode::Split, "Split only (keep silences)")
                        .clicked()
                    {
                        self.mode = CutMode::Split;
                        changed = true;
                    }
                });
        });

        Self::section_box(ui, "Timing", |ui| {
            ui.label("Silence duration (s)");
            changed |= ui
                .add(egui::Slider::new(&mut self.silence_s, 0.05..=3.0).step_by(0.05))
                .changed();
            ui.label("Keep around speech (s)");
            changed |= ui
                .add(egui::Slider::new(&mut self.padding_s, 0.0..=0.5).step_by(0.01))
                .changed();
            ui.label("L-cut length (s)");
            changed |= ui
                .add(egui::Slider::new(&mut self.lcut_s, 0.0..=2.0).step_by(0.05))
                .changed();
            ui.label("Ignore sounds under (s)");
            changed |= ui
                .add(egui::Slider::new(&mut self.min_speech_s, 0.0..=1.0).step_by(0.01))
                .changed();
        });

        if changed {
            self.recalculate();
        }
    }

    fn render_detect_tab(&mut self, ui: &mut egui::Ui) {
        let mut changed = false;
        let mut auto_clicked = false;
        let mut two_voice_toggled = false;

        Self::section_box(ui, "By volume", |ui| {
            ui.label("Opening threshold (dB)");
            if ui
                .add(egui::Slider::new(&mut self.start_db, -60..=0))
                .on_hover_text("Sound must get louder than this to start a clip.")
                .changed()
            {
                if self.end_db > self.start_db {
                    self.end_db = self.start_db;
                }
                changed = true;
            }

            ui.label("Closing threshold (dB)");
            if ui
                .add(egui::Slider::new(&mut self.end_db, -60..=0))
                .on_hover_text("A clip ends when sound drops below this.")
                .changed()
            {
                if self.end_db > self.start_db {
                    self.start_db = self.end_db;
                }
                changed = true;
            }

            if ui
                .checkbox(&mut self.two_voices, "Ignore background voice")
                .on_hover_text("Uses volume clustering to drop a quieter voice, such as someone reading a script.")
                .changed()
            {
                two_voice_toggled = true;
            }

            if ui
                .add_sized([ui.available_width(), 28.0], egui::Button::new("Auto detect"))
                .clicked()
            {
                auto_clicked = true;
            }
        });

        if two_voice_toggled || auto_clicked {
            if self.project.is_some() {
                self.auto_detect();
            } else {
                changed = true;
            }
        } else if changed {
            self.recalculate();
        }
    }

    fn render_color_tab(&mut self, ui: &mut egui::Ui) {
        Self::section_box(ui, "Match colors (makes a LUT)", |ui| {
            if ui
                .add_sized([ui.available_width(), 28.0], egui::Button::new("Quick match..."))
                .on_hover_text("Pick any picture or video with colors you like to generate a .cube LUT.")
                .clicked()
            {
                self.quick_match_color();
            }
        });

        Self::section_box(ui, "Saved color layer", |ui| {
            egui::ComboBox::from_id_salt("looks_combo")
                .width(ui.available_width())
                .selected_text(if self.selected_look.is_empty() {
                    "(none)"
                } else {
                    &self.selected_look
                })
                .show_ui(ui, |ui| {
                    for l in &self.looks {
                        if ui.selectable_label(&self.selected_look == l, l).clicked() {
                            self.selected_look = l.clone();
                        }
                    }
                });

            if ui
                .add_enabled(
                    self.project.is_some() && !self.selected_look.is_empty(),
                    egui::Button::new("Add to open project"),
                )
                .clicked()
            {
                self.confirm_look_apply = true;
            }

            if ui
                .add_sized([ui.available_width(), 26.0], egui::Button::new("Save from a project..."))
                .clicked()
            {
                if let Some(path) = rfd::FileDialog::new()
                    .set_title("Pick a project that has your coloring")
                    .add_filter("CapCut draft", &["json"])
                    .pick_file()
                {
                    match read_looks(&path) {
                        Ok(found) if !found.is_empty() => {
                            self.chosen_look_index = 0;
                            self.look_save_name.clear();
                            self.pending_look_choices = Some(found);
                        }
                        Ok(_) => self.status = "This project has no adjustment layer.".to_string(),
                        Err(e) => self.status = format!("Could not read color: {e}"),
                    }
                }
            }

            if ui
                .add_enabled(!self.selected_look.is_empty(), egui::Button::new("Delete"))
                .clicked()
            {
                let _ = delete_look_file(&self.selected_look);
                self.looks = list_looks();
                self.selected_look = self.looks.first().cloned().unwrap_or_default();
            }
        });
    }

    fn render_waveform(&mut self, ui: &mut egui::Ui) {
        let total = self.total_duration_s();
        let kept = self.kept_duration_s();

        ui.horizontal(|ui| {
            let stats = if self.project.is_some() {
                format!("{total:.1}s  →  {kept:.1}s   ({:.1}s shorter)", total - kept)
            } else {
                "Open a project to begin".to_string()
            };
            ui.label(egui::RichText::new(stats).size(18.0).strong());
        });
        ui.add_space(6.0);

        let wave_h = (ui.available_height() - 48.0).max(200.0);
        let zoom = self.zoom;

        // Ctrl + scroll zoom
        let scroll_delta = ui.input(|i| {
            if i.modifiers.ctrl {
                i.raw_scroll_delta.y
            } else {
                0.0
            }
        });
        if scroll_delta.abs() > 0.0 {
            let factor = 1.2_f32.powf((scroll_delta / 50.0).clamp(-2.0, 2.0));
            self.zoom = (self.zoom * factor).clamp(5.0, 300.0);
        }

        let mut toggle_request: Option<(String, f64, f64, bool)> = None;

        egui::ScrollArea::horizontal()
            .id_salt("waveform_scroll")
            .show(ui, |ui| {
                let desired_w = (total as f32 * zoom + 20.0).max(ui.available_width());
                let (rect, response) =
                    ui.allocate_exact_size(Vec2::new(desired_w, wave_h), Sense::click_and_drag());
                let painter = ui.painter_at(rect);
                painter.rect_filled(rect, Rounding::same(6.0), WAVE_BG);

                let bottom = rect.bottom() - 26.0;
                let db_to_y = |db: f32| -> f32 {
                    let clamped = db.clamp(-60.0, 0.0);
                    rect.top() + 8.0 + (-clamped / 60.0) * (bottom - rect.top() - 12.0)
                };
                let y_to_db = |y: f32| -> i32 {
                    let span = (bottom - rect.top() - 12.0).max(1.0);
                    (-((y - rect.top() - 8.0) / span) * 60.0).round().clamp(-60.0, 0.0) as i32
                };

                // Draw waveform bars & color strips
                if let Some(project) = self.project.as_ref() {
                    let segs = project.main_segments();
                    let mut offset_s = 0.0_f64;

                    for (seg_idx, seg_id, pieces) in &self.plan {
                        let seg = &segs[*seg_idx];
                        let media = project.media_path(seg);
                        let db_opt = project.detection_levels_ref(&media, self.two_voices);
                        let speed = seg.get("speed").and_then(|v| v.as_f64()).unwrap_or(1.0);
                        let src_start_s =
                            seg["source_timerange"]["start"].as_f64().unwrap_or(0.0) / US;
                        let x0 = rect.left() + offset_s as f32 * zoom;

                        for piece in pieces {
                            let left = x0 + (piece.a as f64 / US) as f32 * zoom;
                            let right = x0 + (piece.b as f64 / US) as f32 * zoom;
                            let color = if piece.keep { KEEP_GREEN } else { CUT_RED };

                            // Bottom keep/remove bar
                            let bar_rect = Rect::from_min_max(
                                Pos2::new(left, bottom + 6.0),
                                Pos2::new((right - 1.0).max(left + 1.0), bottom + 20.0),
                            );
                            painter.rect_filled(bar_rect, Rounding::same(2.0), color);

                            // Waveform peaks
                            if let Some(db) = db_opt {
                                let px_start = left.max(rect.left()) as i32;
                                let px_end = right.min(rect.right()) as i32;
                                for px in px_start..=px_end {
                                    let t = (px as f32 - x0) as f64 / zoom as f64;
                                    let src_t = src_start_s + t * speed;
                                    let i0 = (src_t / STEP).max(0.0) as usize;
                                    let i1 = ((src_t + speed / zoom as f64) / STEP).max((i0 + 1) as f64) as usize;
                                    let i1 = i1.min(db.len());
                                    let peak = if i0 < i1 {
                                        db[i0..i1].iter().copied().fold(-60.0_f32, f32::max)
                                    } else {
                                        -60.0
                                    };
                                    let y_top = db_to_y(peak);
                                    painter.line_segment(
                                        [Pos2::new(px as f32, bottom), Pos2::new(px as f32, y_top)],
                                        Stroke::new(1.0, color),
                                    );
                                }
                            }
                        }

                        // L-cut blue audio tails
                        for cut in &self.cuts {
                            if &cut.seg_id == seg_id && cut.tail > 0 {
                                let tl = x0 + (cut.b as f64 / US) as f32 * zoom;
                                let tr = x0 + ((cut.b + cut.tail) as f64 / US) as f32 * zoom;
                                let tail_rect = Rect::from_min_max(
                                    Pos2::new(tl, bottom + 6.0),
                                    Pos2::new(tr.max(tl + 1.0), bottom + 20.0),
                                );
                                painter.rect_filled(tail_rect, Rounding::same(2.0), ACCENT_BLUE);
                            }
                        }

                        offset_s += seg["target_timerange"]["duration"].as_f64().unwrap_or(0.0) / US;
                    }
                }

                // Threshold lines
                let y_start = db_to_y(self.start_db as f32);
                let y_end = db_to_y(self.end_db as f32);
                Self::draw_dashed_line(&painter, rect.left(), rect.right(), y_start, OPEN_YELLOW);
                painter.text(
                    Pos2::new(rect.left() + 8.0, y_start - 16.0),
                    egui::Align2::LEFT_TOP,
                    format!("open {} dB", self.start_db),
                    egui::FontId::proportional(12.0),
                    OPEN_YELLOW,
                );
                Self::draw_dashed_line(&painter, rect.left(), rect.right(), y_end, CLOSE_CYAN);
                painter.text(
                    Pos2::new(rect.left() + 8.0, y_end - 16.0),
                    egui::Align2::LEFT_TOP,
                    format!("close {} dB", self.end_db),
                    egui::FontId::proportional(12.0),
                    CLOSE_CYAN,
                );

                // Playhead
                let px = rect.left() + self.playhead as f32 * zoom;
                painter.line_segment(
                    [Pos2::new(px, rect.top()), Pos2::new(px, rect.bottom())],
                    Stroke::new(2.0, Color32::WHITE),
                );

                // Interactions
                if response.drag_started() {
                    if let Some(pos) = response.interact_pointer_pos() {
                        if (pos.y - y_start).abs() <= 8.0 {
                            self.dragging_threshold = Some(DragThreshold::Start);
                        } else if (pos.y - y_end).abs() <= 8.0 {
                            self.dragging_threshold = Some(DragThreshold::End);
                        }
                    }
                }
                if response.dragged() {
                    if let (Some(which), Some(pos)) =
                        (self.dragging_threshold, response.interact_pointer_pos())
                    {
                        let db = y_to_db(pos.y);
                        match which {
                            DragThreshold::Start => {
                                self.start_db = db;
                                if self.end_db > self.start_db {
                                    self.end_db = self.start_db;
                                }
                            }
                            DragThreshold::End => {
                                self.end_db = db;
                                if self.end_db > self.start_db {
                                    self.start_db = self.end_db;
                                }
                            }
                        }
                        self.recalculate();
                    }
                }
                if response.drag_stopped() {
                    self.dragging_threshold = None;
                }
                if response.clicked() {
                    if let Some(pos) = response.interact_pointer_pos() {
                        if pos.y < bottom + 2.0 {
                            self.playhead = ((pos.x - rect.left()) / zoom).max(0.0) as f64;
                        } else if let Some(project) = self.project.as_ref() {
                            let click_t = ((pos.x - rect.left()) / zoom) as f64;
                            let mut offset_s = 0.0;
                            let segs = project.main_segments();
                            'search: for (seg_idx, seg_id, pieces) in &self.plan {
                                let local_us = ((click_t - offset_s) * US) as i64;
                                for p in pieces {
                                    if local_us >= p.a && local_us < p.b {
                                        if let Some((sa, sb)) = p.src {
                                            toggle_request =
                                                Some((seg_id.clone(), sa, sb, !p.keep));
                                            break 'search;
                                        }
                                    }
                                }
                                offset_s += segs[*seg_idx]["target_timerange"]["duration"]
                                    .as_f64()
                                    .unwrap_or(0.0)
                                    / US;
                            }
                        }
                    }
                }
            });

        if let Some((seg_id, sa, sb, keep)) = toggle_request {
            if let Some(project) = self.project.as_mut() {
                project.toggle_override(&seg_id, sa, sb, keep);
            }
            self.recalculate();
        }

        ui.add_space(6.0);
        ui.horizontal(|ui| {
            let play_label = if self.playing { "Pause" } else { "Play" };
            if ui.button(play_label).clicked() {
                self.playing = !self.playing;
            }
            let mins = (self.playhead / 60.0).floor() as i32;
            let secs = self.playhead % 60.0;
            ui.label(format!("{mins}:{secs:04.1}"));
            ui.separator();
            ui.colored_label(KEEP_GREEN, "■ Keep");
            ui.colored_label(CUT_RED, "■ Remove");
            ui.colored_label(ACCENT_BLUE, "■ L-cut audio");
            ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
                ui.add(egui::Slider::new(&mut self.zoom, 5.0..=300.0).show_value(false));
                ui.label(egui::RichText::new("Zoom").color(TEXT_MUTED));
            });
        });
    }

    fn draw_dashed_line(painter: &egui::Painter, x0: f32, x1: f32, y: f32, color: Color32) {
        let mut x = x0;
        while x < x1 {
            let end = (x + 10.0).min(x1);
            painter.line_segment(
                [Pos2::new(x, y), Pos2::new(end, y)],
                Stroke::new(1.5, color),
            );
            x += 16.0;
        }
    }

    fn render_dialogs(&mut self, ctx: &egui::Context) {
        if self.show_help {
            egui::Window::new("How to use")
                .collapsible(false)
                .resizable(false)
                .show(ctx, |ui| {
                    ui.label("1. Open a project (close it in CapCut first).");
                    ui.label("2. Cut tab: pick a style (Jump cuts or Natural).");
                    ui.label("3. Detect tab: adjust thresholds or click Auto detect.");
                    ui.label("4. Click the color bar under the waveform to keep or remove any piece.");
                    ui.label("   Ctrl + mouse wheel zooms the waveform.");
                    ui.label("5. File tab: Apply cuts to CapCut, then reopen in CapCut.");
                    ui.label("Color tab: generate a .cube LUT or copy an adjustment layer.");
                    ui.add_space(6.0);
                    if ui.button("Close").clicked() {
                        self.show_help = false;
                    }
                });
        }

        if self.confirm_apply {
            egui::Window::new("Apply cuts")
                .collapsible(false)
                .resizable(false)
                .show(ctx, |ui| {
                    ui.label("Is CapCut fully closed? A timestamped backup will be saved first.");
                    ui.horizontal(|ui| {
                        if ui.button("Yes, apply cuts").clicked() {
                            self.confirm_apply = false;
                            self.apply_cuts();
                        }
                        if ui.button("Cancel").clicked() {
                            self.confirm_apply = false;
                        }
                    });
                });
        }

        if self.confirm_look_apply {
            egui::Window::new("Add color layer")
                .collapsible(false)
                .resizable(false)
                .show(ctx, |ui| {
                    ui.label("Is CapCut fully closed? A backup will be saved first.");
                    ui.horizontal(|ui| {
                        if ui.button("Yes, add color").clicked() {
                            self.confirm_look_apply = false;
                            if let Some(proj) = self.project.as_ref() {
                                let path = proj.path.clone();
                                match load_look_file(&self.selected_look)
                                    .and_then(|look| add_look(&path, &look))
                                {
                                    Ok(bak) => {
                                        self.backup = Some((path.clone(), bak));
                                        self.load_project(path);
                                        self.status = "Color added. Open in CapCut to check it.".to_string();
                                    }
                                    Err(e) => self.status = format!("Could not add color: {e}"),
                                }
                            }
                        }
                        if ui.button("Cancel").clicked() {
                            self.confirm_look_apply = false;
                        }
                    });
                });
        }

        let mut close_pending = false;
        if let Some(choices) = self.pending_look_choices.clone() {
            egui::Window::new("Save color look")
                .collapsible(false)
                .resizable(false)
                .show(ctx, |ui| {
                    egui::ComboBox::from_id_salt("look_pick")
                        .selected_text(&choices[self.chosen_look_index].0)
                        .show_ui(ui, |ui| {
                            for (i, (label, _)) in choices.iter().enumerate() {
                                ui.selectable_value(&mut self.chosen_look_index, i, label);
                            }
                        });
                    ui.add(
                        egui::TextEdit::singleline(&mut self.look_save_name)
                            .hint_text("Look name"),
                    );
                    ui.horizontal(|ui| {
                        if ui.button("Save").clicked() {
                            let clean: String = self
                                .look_save_name
                                .chars()
                                .filter(|c| !matches!(c, '\\' | '/' | ':' | '*' | '?' | '"' | '<' | '>' | '|'))
                                .collect();
                            let clean = clean.trim().to_string();
                            if !clean.is_empty() {
                                if let Ok(()) = save_look_file(&clean, &choices[self.chosen_look_index].1) {
                                    self.looks = list_looks();
                                    self.selected_look = clean.clone();
                                    self.status = format!("Color look '{clean}' saved.");
                                }
                                close_pending = true;
                            }
                        }
                        if ui.button("Cancel").clicked() {
                            close_pending = true;
                        }
                    });
                });
        }
        if close_pending {
            self.pending_look_choices = None;
        }

        let mut close_match = false;
        if let Some(dlg) = self.match_dialog.as_mut() {
            if dlg.tex_mine.is_none() {
                dlg.tex_mine = Some(ctx.load_texture(
                    "cm_mine",
                    Self::frame_to_color_image(&dlg.mine_frame),
                    TextureOptions::LINEAR,
                ));
            }
            if dlg.tex_ref.is_none() {
                dlg.tex_ref = Some(ctx.load_texture(
                    "cm_ref",
                    Self::frame_to_color_image(&dlg.ref_frame),
                    TextureOptions::LINEAR,
                ));
            }
            if dlg.last_rendered_strength != dlg.strength {
                let matched = match_frame(
                    &dlg.mine_frame,
                    dlg.source_stats,
                    dlg.target_stats,
                    dlg.strength as f32 / 100.0,
                );
                dlg.tex_matched = Some(ctx.load_texture(
                    "cm_matched",
                    Self::frame_to_color_image(&matched),
                    TextureOptions::LINEAR,
                ));
                dlg.last_rendered_strength = dlg.strength;
            }

            egui::Window::new("Color match")
                .collapsible(false)
                .resizable(false)
                .show(ctx, |ui| {
                    ui.horizontal(|ui| {
                        for (title, tex) in [
                            ("Your footage", &dlg.tex_mine),
                            ("Matched", &dlg.tex_matched),
                            ("Reference", &dlg.tex_ref),
                        ] {
                            ui.vertical(|ui| {
                                ui.label(title);
                                if let Some(t) = tex {
                                    ui.add(
                                        egui::Image::new(t).max_size(Vec2::new(260.0, 260.0)),
                                    );
                                }
                            });
                        }
                    });
                    ui.add_space(6.0);
                    ui.add(egui::Slider::new(&mut dlg.strength, 0..=100).text("Strength %"));
                    ui.horizontal(|ui| {
                        if ui.button("Save LUT file...").clicked() {
                            if let Some(save_path) = rfd::FileDialog::new()
                                .set_file_name("my_match.cube")
                                .add_filter("LUT", &["cube"])
                                .save_file()
                            {
                                match write_cube(
                                    &save_path,
                                    dlg.source_stats,
                                    dlg.target_stats,
                                    dlg.strength as f32 / 100.0,
                                    33,
                                ) {
                                    Ok(()) => {
                                        self.status = "Saved .cube LUT! Import it in CapCut on your adjustment layer.".to_string();
                                        close_match = true;
                                    }
                                    Err(e) => self.status = format!("LUT save failed: {e}"),
                                }
                            }
                        }
                        if ui.button("Close").clicked() {
                            close_match = true;
                        }
                    });
                });
        }
        if close_match {
            self.match_dialog = None;
        }
    }
}

impl eframe::App for CapCutCutterApp {
    fn update(&mut self, ctx: &egui::Context, _frame: &mut eframe::Frame) {
        if ctx.input(|i| i.key_pressed(egui::Key::Space)) && !ctx.wants_keyboard_input() {
            self.playing = !self.playing;
        }

        if self.playing {
            let dt = ctx.input(|i| i.unstable_dt) as f64;
            let total = self.total_duration_s();
            self.playhead += dt;
            if self.playhead >= total {
                self.playhead = 0.0;
                self.playing = false;
            }
            ctx.request_repaint();
        }

        egui::SidePanel::left("sidebar")
            .resizable(true)
            .default_width(290.0)
            .min_width(260.0)
            .show(ctx, |ui| {
                self.render_sidebar(ui);
            });

        egui::CentralPanel::default().show(ctx, |ui| {
            self.render_waveform(ui);
        });

        self.render_dialogs(ctx);
    }
}
