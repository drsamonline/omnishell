use crate::core::theme::{card_frame, OmniTheme};
use crate::services::http_media::{start_audio_server, MediaServerHandle};
use crate::win32::capture;
use egui::{ColorImage, RichText, TextureHandle, TextureOptions};
use std::path::PathBuf;
use std::sync::atomic::Ordering;

pub struct MediaState {
    pub capture_dir: String,
    pub burst_frames: u32,
    pub photo_path: String,
    pub photo_img: Option<image::DynamicImage>,
    pub photo_tex: Option<TextureHandle>,
    pub photo_zoom: f32,
    pub audio_folder: String,
    pub audio_port: u16,
    pub server: Option<MediaServerHandle>,
}

impl Default for MediaState {
    fn default() -> Self {
        Self {
            capture_dir: std::env::temp_dir().to_string_lossy().to_string(),
            burst_frames: 5,
            photo_path: String::new(),
            photo_img: None,
            photo_tex: None,
            photo_zoom: 1.0,
            audio_folder: std::env::var("USERPROFILE").unwrap_or_else(|_| "C:\\".into()),
            audio_port: 8787,
            server: None,
        }
    }
}

pub fn ui(ui: &mut egui::Ui, state: &mut MediaState, status: &mut String, theme: &OmniTheme) {
    ui.label(RichText::new("Capture, Photos & Audio").size(19.0).strong().color(theme.text));
    ui.label(RichText::new("Screen capture & frame recorder, PhotoView image viewer, and AjooBlast LAN audio server.").size(12.0).color(theme.muted));
    ui.add_space(6.0);

    ui.columns(2, |cols| {
        card_frame(theme).show(&mut cols[0], |ui| {
            ui.label(RichText::new("Screen Capture & Frame Recorder").strong().color(theme.accent2));
            ui.horizontal(|ui| {
                ui.label("Save Dir:");
                ui.add(egui::TextEdit::singleline(&mut state.capture_dir).desired_width(200.0));
            });
            ui.horizontal(|ui| {
                if ui.button("Snap PNG").clicked() {
                    let out = PathBuf::from(&state.capture_dir).join("omnishell_snap.png");
                    match capture::capture_screen_png(&out) {
                        Ok((w, h)) => *status = format!("Saved {w}x{h} PNG -> {}", out.display()),
                        Err(e) => *status = format!("Capture error: {e}"),
                    }
                }
                ui.add(egui::DragValue::new(&mut state.burst_frames).range(2..=30).suffix(" frames"));
                if ui.button("Record GIF").clicked() {
                    let out = PathBuf::from(&state.capture_dir).join("omnishell_rec.gif");
                    match capture::record_gif(&out, state.burst_frames, 180) {
                        Ok(n) => *status = format!("Recorded {n}-frame GIF -> {}", out.display()),
                        Err(e) => *status = format!("GIF error: {e}"),
                    }
                }
            });
        });

        card_frame(theme).show(&mut cols[1], |ui| {
            ui.label(RichText::new("AjooBlast Audio Stream Server").strong().color(theme.accent2));
            ui.horizontal(|ui| {
                ui.label("Music Dir:");
                ui.add(egui::TextEdit::singleline(&mut state.audio_folder).desired_width(170.0));
                ui.add(egui::DragValue::new(&mut state.audio_port).range(1024..=65535));
            });
            ui.horizontal(|ui| {
                if state.server.is_none() {
                    if ui.button("Start Audio Server").clicked() {
                        match start_audio_server(PathBuf::from(&state.audio_folder), state.audio_port) {
                            Ok(h) => {
                                *status = format!("Audio server live at http://127.0.0.1:{}", h.port);
                                state.server = Some(h);
                            }
                            Err(e) => *status = format!("Server error: {e}"),
                        }
                    }
                } else {
                    if ui.button("Stop Server").clicked() {
                        if let Some(h) = state.server.take() {
                            h.running.store(false, Ordering::Relaxed);
                        }
                        *status = "Audio server stopped".into();
                    }
                    if ui.button("Open Stream URL").clicked() {
                        let url = format!("http://127.0.0.1:{}", state.audio_port);
                        let _ = crate::win32::hotkeys::launch_target(&url, "");
                    }
                }
            });
        });
    });

    ui.add_space(8.0);
    card_frame(theme).show(ui, |ui| {
        ui.label(RichText::new("PhotoView Native Image Viewer").strong().color(theme.accent2));
        ui.horizontal(|ui| {
            ui.add(egui::TextEdit::singleline(&mut state.photo_path).desired_width(300.0).hint_text("Path to PNG/JPG/BMP..."));
            if ui.button("Load").clicked() {
                match image::open(&state.photo_path) {
                    Ok(img) => {
                        upload_tex(ui.ctx(), &img, &mut state.photo_tex);
                        *status = format!("Loaded {}x{}", img.width(), img.height());
                        state.photo_img = Some(img);
                    }
                    Err(e) => *status = format!("Image load error: {e}"),
                }
            }
            if state.photo_img.is_some() && ui.button("Rotate 90").clicked() {
                if let Some(img) = state.photo_img.take() {
                    let rot = img.rotate90();
                    upload_tex(ui.ctx(), &rot, &mut state.photo_tex);
                    state.photo_img = Some(rot);
                }
            }
            ui.add(egui::Slider::new(&mut state.photo_zoom, 0.2..=3.0).text("Zoom"));
        });
        if let Some(ref tex) = state.photo_tex {
            egui::ScrollArea::both().max_height(280.0).show(ui, |ui| {
                ui.image((tex.id(), tex.size_vec2() * state.photo_zoom));
            });
        }
    });
}

fn upload_tex(ctx: &egui::Context, img: &image::DynamicImage, tex: &mut Option<TextureHandle>) {
    let rgba = img.to_rgba8();
    let sz = [rgba.width() as usize, rgba.height() as usize];
    let ci = ColorImage::from_rgba_unmultiplied(sz, rgba.as_raw());
    *tex = Some(ctx.load_texture("photoview", ci, TextureOptions::LINEAR));
}
