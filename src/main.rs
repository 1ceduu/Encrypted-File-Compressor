#![cfg_attr(not(debug_assertions), windows_subsystem = "windows")]

use std::{
    path::PathBuf,
    sync::{Arc, atomic::Ordering, mpsc},
    thread::JoinHandle,
    time::Duration,
};

use eframe::egui::{self, Color32, FontId, RichText, Stroke, Vec2};
use secure_zip::archive::{Progress, create_archive};
use zeroize::{Zeroize, Zeroizing};

const INK: Color32 = Color32::from_rgb(34, 42, 53);
const MUTED: Color32 = Color32::from_rgb(104, 114, 126);
const BLUE: Color32 = Color32::from_rgb(48, 92, 221);
const BORDER: Color32 = Color32::from_rgb(218, 223, 230);

fn main() {
    let options = eframe::NativeOptions {
        viewport: egui::ViewportBuilder::default()
            .with_inner_size([880.0, 560.0])
            .with_min_inner_size([760.0, 520.0])
            .with_drag_and_drop(true),
        centered: true,
        renderer: eframe::Renderer::Glow,
        ..Default::default()
    };
    if let Err(error) = eframe::run_native(
        "Secure ZIP",
        options,
        Box::new(|cc| Ok(Box::new(SecureZip::new(cc)))),
    ) {
        rfd::MessageDialog::new()
            .set_title("Secure ZIP could not start")
            .set_description(error.to_string())
            .set_level(rfd::MessageLevel::Error)
            .show();
    }
}

struct Job {
    progress: Arc<Progress>,
    receiver: mpsc::Receiver<Result<PathBuf, String>>,
    handle: JoinHandle<()>,
}

#[derive(Default)]
struct SecureZip {
    files: Vec<PathBuf>,
    output: Option<PathBuf>,
    password: String,
    show_password: bool,
    job: Option<Job>,
    status: Option<(String, bool)>,
}

impl SecureZip {
    fn new(cc: &eframe::CreationContext<'_>) -> Self {
        let mut style = egui::Style {
            visuals: egui::Visuals::light(),
            ..Default::default()
        };
        style.visuals.override_text_color = Some(INK);
        style.visuals.panel_fill = Color32::from_rgb(247, 248, 250);
        style.visuals.extreme_bg_color = Color32::WHITE;
        style.visuals.selection.bg_fill = BLUE;
        style.visuals.widgets.inactive.bg_fill = Color32::WHITE;
        style.visuals.widgets.inactive.weak_bg_fill = Color32::WHITE;
        style.visuals.widgets.inactive.bg_stroke = Stroke::new(1.0, BORDER);
        style.visuals.widgets.hovered.weak_bg_fill = Color32::from_rgb(235, 240, 253);
        style.spacing.item_spacing = Vec2::new(12.0, 10.0);
        style.spacing.button_padding = Vec2::new(14.0, 10.0);
        style.spacing.interact_size.y = 34.0;
        style
            .text_styles
            .insert(egui::TextStyle::Body, FontId::proportional(15.0));
        style
            .text_styles
            .insert(egui::TextStyle::Button, FontId::proportional(15.0));
        cc.egui_ctx.set_global_style(style);
        Self::default()
    }

    fn add_files(&mut self, paths: Vec<PathBuf>) {
        self.status = None;
        let mut rejected = false;
        for path in paths {
            if std::fs::symlink_metadata(&path).is_ok_and(|m| m.is_file() && !m.is_symlink()) {
                if !self.files.contains(&path) {
                    self.files.push(path);
                }
            } else {
                rejected = true;
            }
        }
        if rejected {
            self.status = Some((
                "Please add individual files. Folders and links are not supported.".into(),
                true,
            ));
        }
    }

    fn start(&mut self, ctx: &egui::Context) {
        let Some(output) = self.output.clone() else {
            return;
        };
        let files = self.files.clone();
        let password = Zeroizing::new(std::mem::take(&mut self.password));
        self.show_password = false;
        let progress = Arc::new(Progress::default());
        let worker_progress = progress.clone();
        let (sender, receiver) = mpsc::channel();
        let repaint = ctx.clone();
        match std::thread::Builder::new()
            .name("archive-writer".into())
            .spawn(move || {
                let result = create_archive(&files, &output, &password, &worker_progress)
                    .map(|()| output)
                    .map_err(|error| format!("{error:#}"));
                let _ = sender.send(result);
                repaint.request_repaint();
            }) {
            Ok(handle) => {
                self.job = Some(Job {
                    progress,
                    receiver,
                    handle,
                });
                self.status = None;
            }
            Err(error) => {
                self.status = Some((format!("Could not start compression: {error}"), true))
            }
        }
    }

    fn poll_job(&mut self, ctx: &egui::Context) {
        let Some(job) = &self.job else {
            return;
        };
        let result = match job.receiver.try_recv() {
            Ok(result) => result,
            Err(mpsc::TryRecvError::Empty) => {
                ctx.request_repaint_after(Duration::from_millis(100));
                return;
            }
            Err(mpsc::TryRecvError::Disconnected) => {
                Err("Compression stopped unexpectedly. Please try again.".into())
            }
        };
        if let Some(job) = self.job.take() {
            let _ = job.handle.join();
        }
        self.status = Some(match result {
            Ok(path) => (
                format!("Archive saved successfully.\n{}", path.display()),
                false,
            ),
            Err(message) => (message, true),
        });
    }

    fn files_panel(&mut self, ui: &mut egui::Ui, height: f32) {
        let busy = self.job.is_some();
        let hovering = !busy && ui.ctx().input(|i| !i.raw.hovered_files.is_empty());
        let fill = if hovering {
            Color32::from_rgb(235, 240, 255)
        } else {
            Color32::WHITE
        };
        egui::Frame::new()
            .fill(fill)
            .stroke(Stroke::new(
                if hovering { 2.0 } else { 1.0 },
                if hovering { BLUE } else { BORDER },
            ))
            .corner_radius(12)
            .inner_margin(20)
            .show(ui, |ui| {
                ui.set_min_height(height);
                ui.set_width(ui.available_width());
                if self.files.is_empty() {
                    ui.add_space(12.0);
                    ui.vertical_centered(|ui| {
                        let (rect, _) =
                            ui.allocate_exact_size(Vec2::new(76.0, 88.0), egui::Sense::hover());
                        let p = rect.min;
                        let points = vec![
                            p + Vec2::new(10.0, 2.0),
                            p + Vec2::new(44.0, 2.0),
                            p + Vec2::new(66.0, 24.0),
                            p + Vec2::new(66.0, 82.0),
                            p + Vec2::new(10.0, 82.0),
                            p + Vec2::new(10.0, 2.0),
                        ];
                        ui.painter()
                            .add(egui::Shape::line(points, Stroke::new(2.5, BLUE)));
                        ui.painter().add(egui::Shape::line(
                            vec![
                                p + Vec2::new(44.0, 2.0),
                                p + Vec2::new(44.0, 24.0),
                                p + Vec2::new(66.0, 24.0),
                            ],
                            Stroke::new(2.5, BLUE),
                        ));
                        for y in [43.0, 54.0, 65.0] {
                            ui.painter().line_segment(
                                [p + Vec2::new(24.0, y), p + Vec2::new(51.0, y)],
                                Stroke::new(2.0, BORDER),
                            );
                        }
                        ui.add_space(8.0);
                        ui.label(RichText::new("Drag files here").size(22.0).strong());
                        ui.label(
                            RichText::new("or select them from your computer")
                                .color(MUTED)
                                .size(13.0),
                        );
                        ui.add_space(8.0);
                        if ui
                            .add_enabled(!busy, egui::Button::new("Choose files"))
                            .clicked()
                            && let Some(paths) = rfd::FileDialog::new()
                                .set_title("Choose files to compress")
                                .pick_files()
                        {
                            self.add_files(paths);
                        }
                    });
                } else {
                    ui.horizontal(|ui| {
                        ui.label(
                            RichText::new(format!("{} files selected", self.files.len())).strong(),
                        );
                        ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
                            if ui
                                .add_enabled(!busy, egui::Button::new("Add files").small())
                                .clicked()
                                && let Some(paths) = rfd::FileDialog::new().pick_files()
                            {
                                self.add_files(paths);
                            }
                        });
                    });
                    ui.separator();
                    let mut remove = None;
                    egui::ScrollArea::vertical()
                        .max_height(height - 62.0)
                        .show(ui, |ui| {
                            for (index, path) in self.files.iter().enumerate() {
                                ui.horizontal(|ui| {
                                    if ui
                                        .add_enabled(!busy, egui::Button::new("×").small())
                                        .on_hover_text("Remove file")
                                        .clicked()
                                    {
                                        remove = Some(index);
                                    }
                                    ui.add(
                                        egui::Label::new(
                                            path.file_name().unwrap_or_default().to_string_lossy(),
                                        )
                                        .truncate(),
                                    )
                                    .on_hover_text(path.display().to_string());
                                });
                                ui.add_space(4.0);
                            }
                        });
                    if let Some(index) = remove {
                        self.files.remove(index);
                        self.status = None;
                    }
                }
            });
    }

    fn settings_panel(&mut self, ui: &mut egui::Ui) {
        let busy = self.job.is_some();
        ui.add_enabled_ui(!busy, |ui| {
            ui.label(
                RichText::new("OUTPUT ARCHIVE (.7z)")
                    .size(12.0)
                    .color(MUTED)
                    .strong(),
            );
            if ui
                .add_sized(
                    [ui.available_width(), 42.0],
                    egui::Button::new("Choose where to export…"),
                )
                .clicked()
            {
                let mut dialog = rfd::FileDialog::new()
                    .set_title("Save encrypted 7z archive as")
                    .add_filter("7z archive", &["7z"])
                    .set_file_name("Secure files.7z");
                if let Some(path) = &self.output {
                    if let Some(parent) = path.parent() {
                        dialog = dialog.set_directory(parent);
                    }
                    if let Some(name) = path.file_name() {
                        dialog = dialog.set_file_name(name.to_string_lossy());
                    }
                }
                if let Some(mut path) = dialog.save_file() {
                    if !path
                        .extension()
                        .is_some_and(|s| s.eq_ignore_ascii_case("7z"))
                    {
                        path.set_extension("7z");
                    }
                    self.output = Some(path);
                    self.status = None;
                }
            }
            let destination = self
                .output
                .as_ref()
                .map(|p| p.display().to_string())
                .unwrap_or_else(|| "Choose a folder and a name for your archive.".into());
            ui.add(
                egui::Label::new(RichText::new(&destination).size(12.0).color(MUTED)).truncate(),
            )
            .on_hover_text(&destination);
            ui.add_space(22.0);
            ui.label(RichText::new("PASSWORD").size(12.0).color(MUTED).strong());
            ui.add_sized(
                [ui.available_width(), 40.0],
                egui::TextEdit::singleline(&mut self.password)
                    .password(!self.show_password)
                    .hint_text("Enter a password")
                    .margin(Vec2::new(12.0, 10.0)),
            );
            ui.checkbox(&mut self.show_password, "Show password");
            ui.label(
                RichText::new("Use a long, unique password. Keep it somewhere safe.")
                    .size(12.0)
                    .color(MUTED),
            );
            ui.add_space(20.0);
            let ready =
                !self.files.is_empty() && self.output.is_some() && !self.password.is_empty();
            let button = egui::Button::new(
                RichText::new(if busy {
                    "Creating archive…"
                } else {
                    "Secure archive"
                })
                .strong()
                .color(Color32::WHITE),
            )
            .fill(BLUE)
            .corner_radius(8)
            .min_size(Vec2::new(ui.available_width(), 46.0));
            if ui.add_enabled(ready, button).clicked() {
                self.start(ui.ctx());
            }
        });
        ui.add_space(12.0);
        if let Some(job) = &self.job {
            let done = job.progress.bytes_done.load(Ordering::Relaxed);
            let total = job.progress.bytes_total.load(Ordering::Relaxed);
            let fraction = if total == 0 {
                0.0
            } else {
                (done as f64 / total as f64).min(1.0) as f32
            };
            ui.add(
                egui::ProgressBar::new(fraction)
                    .animate(true)
                    .text(if done >= total {
                        "Finishing encrypted archive…".into()
                    } else {
                        format!("Compressing… {:.0}%", fraction * 100.0)
                    }),
            );
        }
        if let Some((message, error)) = &self.status {
            let color = if *error {
                Color32::from_rgb(172, 47, 47)
            } else {
                Color32::from_rgb(30, 119, 78)
            };
            egui::ScrollArea::vertical()
                .id_salt("status")
                .max_height(100.0)
                .show(ui, |ui| {
                    ui.label(RichText::new(message).size(13.0).color(color));
                });
        }
    }
}

impl eframe::App for SecureZip {
    fn ui(&mut self, ui: &mut egui::Ui, _frame: &mut eframe::Frame) {
        self.poll_job(ui.ctx());
        if self.job.is_none() {
            let dropped = ui.ctx().input(|i| {
                i.raw
                    .dropped_files
                    .iter()
                    .map(|f| f.path().to_path_buf())
                    .collect::<Vec<_>>()
            });
            if !dropped.is_empty() {
                self.add_files(dropped);
            }
        }
        egui::CentralPanel::default().frame(egui::Frame::new().fill(Color32::from_rgb(247, 248, 250)).inner_margin(28)).show(ui, |ui| {
            let height = (ui.available_height() - 160.0).max(330.0);
            egui::ScrollArea::vertical().auto_shrink([false, false]).show(ui, |ui| {
            ui.label(RichText::new("Secure ZIP").size(28.0).strong());
            ui.label(RichText::new("Your files. One private, password-protected 7z archive.").color(MUTED));
            ui.add_space(24.0);
            ui.spacing_mut().item_spacing.x = 28.0;
            ui.columns(2, |columns| {
                self.files_panel(&mut columns[0], height - 40.0);
                self.settings_panel(&mut columns[1]);
            });
            ui.add_space(18.0);
            ui.label(RichText::new("AES-256 encryption  ·  Files stay on your computer").size(12.0).color(MUTED));
            ui.label(RichText::new("Filenames and contents are encrypted. Open the .7z file with 7-Zip.").size(11.0).color(MUTED));
            });
        });
    }
}

impl Drop for SecureZip {
    fn drop(&mut self) {
        self.password.zeroize();
        if let Some(job) = self.job.take() {
            job.progress.cancelled.store(true, Ordering::Relaxed);
            let _ = job.handle.join();
        }
    }
}
