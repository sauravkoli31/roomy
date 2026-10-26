use std::sync::atomic::Ordering;

use eframe::egui::{self, vec2, Align, Align2, Color32, Layout, Rect, RichText, Sense, Stroke, Ui};

use super::{tilde, App};
use crate::backend::platform::{self, Volume, VolumeKind};
use crate::ui::format::{footer_text, format_compact, format_count, format_rate, format_size};
use crate::ui::progress::eta_line;
use crate::ui::theme;

impl App {
    pub(super) fn footer(&mut self, ui: &mut Ui) {
        let dim = |s: String| RichText::new(s).font(theme::regular(12.0)).color(theme::TEXT_3);
        ui.horizontal_centered(|ui| {
            ui.spacing_mut().item_spacing.x = 22.0;
            if let Some(active) = &self.scan {
                let p = &active.progress;
                ui.label(dim(format!("Scanning {}", tilde(&active.path))));
                ui.with_layout(Layout::right_to_left(Align::Center), |ui| {
                    let stop = ui.add(egui::Label::new(dim("Stop".into()).color(theme::TEXT_2)).sense(Sense::click()));
                    if stop.on_hover_text("Stop and keep what was scanned").clicked() {
                        p.cancel.store(true, Ordering::Relaxed);
                    }
                });
                return;
            }
            let Some(session) = self.s() else { return };
            let (root, s) = (&session.root, &session.summary);
            let secs = s.elapsed.as_secs_f64();
            ui.horizontal(|ui| {
                ui.spacing_mut().item_spacing.x = 4.0;
                ui.label(RichText::new(format_size(root.size)).font(theme::medium(12.0)).color(theme::TEXT_2));
                ui.label(dim(format!("in {} files", format_count(root.files))));
            });
            ui.label(dim(format!("{} in {secs:.1} s", if s.cancelled { "Partial scan" } else { "Scanned" })))
                .on_hover_text(format_rate(root.files, root.size, secs));
            if let Some(state) = &session.loc {
                let finished = state.rx.is_none();
                if let Some(text) = footer_text(state.done(), state.repos.len(), finished) {
                    if !finished {
                        ui.add(egui::Spinner::new().size(10.0).color(theme::TEXT_3));
                    }
                    let label = ui.label(dim(text));
                    if finished {
                        label.on_hover_text(format!("{} lines of code", format_compact(state.total_code())));
                    }
                }
            }
            if s.errors > 0 {
                ui.label(dim(format!("{} items unreadable", format_count(s.errors))).color(theme::WARN));
                if platform::has_full_disk_access_settings() {
                    let grant = egui::Button::new(dim("Grant Full Disk Access".into()).color(theme::WARN))
                        .fill(theme::CONTROL)
                        .stroke(Stroke::new(1.0, theme::LINE_STRONG))
                        .corner_radius(5)
                        .min_size(vec2(0.0, 18.0));
                    let hint = "Opens System Settings › Privacy & Security › Full Disk Access.\n\
                                Turn on Roomy (or your terminal, if you launch it from one),\n\
                                then quit and reopen the app and rescan.";
                    if ui.add(grant).on_hover_text(hint).clicked() {
                        platform::open_full_disk_access_settings();
                    }
                }
            }
            ui.with_layout(Layout::right_to_left(Align::Center), |ui| {
                if ui.add(egui::Label::new(dim("Rescan ⌘R".into()).color(theme::TEXT_2)).sense(Sense::click())).clicked() {
                    self.rescan(ui.ctx());
                }
            });
        });
    }

    pub(super) fn empty_state(&mut self, ui: &mut Ui) {
        const WIDTH: f32 = 420.0;
        let width = ui.available_width().min(WIDTH);
        ui.vertical_centered(|ui| {
            ui.add_space((ui.available_height() * 0.5 - 110.0).max(0.0));
            ui.allocate_ui(vec2(width, ui.available_height()), |ui| {
                ui.set_width(width);
                ui.with_layout(Layout::top_down(Align::Min), |ui| {
                    if self.scan.is_some() {
                        self.scan_progress(ui);
                    } else {
                        self.welcome(ui);
                    }
                });
            });
        });
    }

    /// Folder name, a plain bar when the total is known, the facts so far and Stop.
    fn scan_progress(&mut self, ui: &mut Ui) {
        let Some(active) = &self.scan else { return };
        let p = &active.progress;
        let a = &active.anim;
        let (files, bytes) = (a.files.round() as u64, a.bytes.round() as u64);
        // A whole disk goes by its name ("Macintosh HD"), not its mount point ("/").
        let name = self
            .volumes
            .iter()
            .find(|v| v.mount == active.path)
            .map(|v| v.name.clone())
            .or_else(|| active.path.file_name().map(|f| f.to_string_lossy().into_owned()))
            .unwrap_or_else(|| tilde(&active.path));
        ui.label(RichText::new(format!("Scanning {name}")).font(theme::semibold(17.0)).color(theme::TEXT));
        ui.label(RichText::new(tilde(&active.path)).size(12.0).color(theme::TEXT_3));
        ui.add_space(12.0);
        let facts = match active.total {
            Some(total) => format!("{} of about {}, {} files", format_size(bytes), format_size(total), format_count(files)),
            None => format!("{}, {} files", format_size(bytes), format_count(files)),
        };
        if let Some(total) = active.total {
            let (rect, _) = ui.allocate_exact_size(vec2(ui.available_width(), 4.0), Sense::hover());
            theme::meter(ui.painter(), rect, a.fraction as f32, theme::ACCENT);
            ui.add_space(4.0);
            let secs = active.started.elapsed().as_secs_f64();
            let eta = eta_line(&a.eta, p.bytes.load(Ordering::Relaxed), total, secs);
            let (row, _) = ui.allocate_exact_size(vec2(ui.available_width(), 18.0), Sense::hover());
            let font = theme::regular(12.0);
            ui.painter().text(row.left_center(), Align2::LEFT_CENTER, facts, font.clone(), theme::TEXT_3);
            if let Some(eta) = eta {
                ui.painter().text(row.right_center(), Align2::RIGHT_CENTER, capitalize(&eta), font, theme::TEXT_3);
            }
        } else {
            ui.label(RichText::new(facts).size(12.0).color(theme::TEXT_3));
        }
        ui.add_space(18.0);
        if theme::secondary_button(ui, "Stop", vec2(72.0, 30.0)).on_hover_text("Stop and keep what was scanned").clicked() {
            p.cancel.store(true, Ordering::Relaxed);
        }
    }

    /// The startup disk and how full it is, with the three ways to start.
    fn welcome(&mut self, ui: &mut Ui) {
        let disk = startup_disk(&self.volumes).cloned();
        if let Some(disk) = &disk {
            let used = disk.total.saturating_sub(disk.available);
            let frac = used as f32 / disk.total.max(1) as f32;
            ui.label(RichText::new(&disk.name).font(theme::semibold(17.0)).color(theme::TEXT));
            ui.label(
                RichText::new(format!("{} used of {}, {} free", format_size(used), format_size(disk.total), format_size(disk.available)))
                    .color(theme::TEXT_3),
            );
            ui.add_space(12.0);
            let (rect, _) = ui.allocate_exact_size(vec2(ui.available_width(), 22.0), Sense::hover());
            ui.painter().rect_filled(rect, 4, theme::RAISED);
            let mut fill = rect;
            fill.set_width(rect.width() * frac.clamp(0.0, 1.0));
            ui.painter().rect_filled(fill, 4, if frac > 0.9 { theme::WARN } else { theme::TEXT_4 });
            ui.add_space(10.0);
        }
        ui.label(RichText::new("Scan a folder to see what's using the space.").color(theme::TEXT_2));
        ui.add_space(20.0);
        let home = std::env::var_os("HOME").or_else(|| std::env::var_os("USERPROFILE")).map(std::path::PathBuf::from);
        ui.horizontal_wrapped(|ui| {
            ui.spacing_mut().item_spacing = vec2(8.0, 8.0);
            let fit = |ui: &Ui, text: &str| ui.painter().layout_no_wrap(text.to_owned(), theme::medium(13.0), Color32::WHITE).size().x + 32.0;
            if theme::primary_button(ui, "Scan Home", vec2(fit(ui, "Scan Home"), 32.0)).clicked() {
                if let Some(home) = home {
                    self.open_location(home, ui.ctx());
                }
            }
            if let Some(disk) = &disk {
                let label = format!("Scan {}", disk.name);
                if theme::secondary_button(ui, &label, vec2(fit(ui, &label), 32.0)).clicked() {
                    self.open_location(disk.mount.clone(), ui.ctx());
                }
            }
            if theme::secondary_button(ui, "Choose Folder…", vec2(fit(ui, "Choose Folder…"), 32.0)).clicked() {
                self.pick_and_scan(ui.ctx());
            }
        });
    }
}

/// While files are dragged over the window, outline it and say what a drop does.
pub(super) fn drop_highlight(ctx: &egui::Context) {
    if ctx.input(|i| i.raw.hovered_files.is_empty()) {
        return;
    }
    let painter = ctx.layer_painter(egui::LayerId::new(egui::Order::Foreground, egui::Id::new("drop_highlight")));
    let screen: Rect = ctx.screen_rect();
    painter.rect_filled(screen, 0, Color32::from_black_alpha(140));
    painter.rect_stroke(screen.shrink(8.0), 12, Stroke::new(2.0, theme::ACCENT), egui::StrokeKind::Inside);
    painter.text(screen.center(), Align2::CENTER_CENTER, "Drop to scan", theme::semibold(20.0), theme::TEXT);
}

/// The disk the system boots from, else the first internal disk.
fn startup_disk(volumes: &[Volume]) -> Option<&Volume> {
    volumes
        .iter()
        .find(|v| v.mount == std::path::Path::new("/"))
        .or_else(|| volumes.iter().find(|v| v.kind == VolumeKind::Internal))
        .filter(|v| v.total > 0)
}

fn capitalize(s: &str) -> String {
    let mut chars = s.chars();
    chars.next().map(|c| c.to_uppercase().chain(chars).collect()).unwrap_or_default()
}
