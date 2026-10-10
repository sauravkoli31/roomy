use std::sync::atomic::Ordering;

use eframe::egui::{self, vec2, Align, Layout, RichText, Sense, Stroke, Ui};

use super::{tilde, App};
use crate::backend::platform;
use crate::ui::format::{footer_text, format_count, format_rate, format_size};
use crate::ui::progress::eta_line;
use crate::ui::theme;

impl App {
    pub(super) fn footer(&mut self, ui: &mut Ui) {
        let dim = |s: String| RichText::new(s).font(theme::mono(11.0)).color(theme::TEXT_3);
        ui.horizontal_centered(|ui| {
            ui.spacing_mut().item_spacing.x = 16.0;
            if let Some(active) = &self.scan {
                let p = &active.progress;
                let a = &active.anim;
                let secs = active.started.elapsed().as_secs_f64();
                let pct = if active.total.is_some() { format!(" · {}%", a.percent()) } else { String::new() };
                ui.add(egui::Spinner::new().size(12.0).color(theme::ACCENT));
                ui.label(dim(format!(
                    "Scanning {} · {} files · {}{pct}",
                    tilde(&active.path),
                    format_count(a.files.round() as u64),
                    format_size(a.bytes.round() as u64)
                )));
                ui.label(dim(format!("{secs:.1} s")));
                ui.label(dim(format_rate(a.file_rate.round() as u64, a.byte_rate.round() as u64, 1.0)).color(theme::TEXT_2));
                ui.with_layout(Layout::right_to_left(Align::Center), |ui| {
                    let stop = ui.add(egui::Label::new(dim("Stop".into()).color(theme::TEXT)).sense(Sense::click()));
                    if stop.on_hover_text("Stop and keep what was scanned").clicked() {
                        p.cancel.store(true, Ordering::Relaxed);
                    }
                });
                return;
            }
            let Some(session) = self.s() else { return };
            let (root, s) = (&session.root, &session.summary);
            let secs = s.elapsed.as_secs_f64();
            ui.label(dim(format!("{} · {} files", format_size(root.size), format_count(root.files))));
            ui.label(dim(format!("{} in {secs:.1} s", if s.cancelled { "Partial scan" } else { "Scanned" })));
            ui.label(dim(format_rate(root.files, root.size, secs)).color(theme::TEXT_2))
                .on_hover_text("Average scan speed: files per second and bytes on disk per second");
            if let Some(state) = &session.loc {
                let finished = state.rx.is_none();
                if let Some(text) = footer_text(state.done(), state.repos.len(), state.total_code(), finished) {
                    if !finished {
                        ui.add(egui::Spinner::new().size(10.0).color(theme::TEXT_3));
                    }
                    ui.label(dim(text));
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
                                Turn on Folder Size (or your terminal, if you launch it from one),\n\
                                then quit and reopen the app and rescan.";
                    if ui.add(grant).on_hover_text(hint).clicked() {
                        platform::open_full_disk_access_settings();
                    }
                }
            }
            ui.with_layout(Layout::right_to_left(Align::Center), |ui| {
                if ui.add(egui::Label::new(dim("Rescan ⌘R".into())).sense(Sense::click())).clicked() {
                    self.rescan(ui.ctx());
                }
            });
        });
    }

    pub(super) fn empty_state(&mut self, ui: &mut Ui) {
        ui.vertical_centered(|ui| {
            ui.add_space((ui.available_height() * 0.5 - 90.0).max(0.0));
            if let Some(active) = &self.scan {
                let p = &active.progress;
                let a = &active.anim;
                let (files, bytes) = (a.files.round() as u64, a.bytes.round() as u64);
                ui.add(egui::Spinner::new().size(28.0).color(theme::ACCENT));
                ui.add_space(12.0);
                ui.label(RichText::new(format!("Scanning {}", tilde(&active.path))).font(theme::semibold(20.0)).color(theme::TEXT));
                ui.add_space(4.0);
                ui.label(RichText::new(format!("{} files · {}", format_count(files), format_size(bytes))).font(theme::mono(13.0)).color(theme::TEXT_2));
                ui.label(RichText::new(format_rate(a.file_rate.round() as u64, a.byte_rate.round() as u64, 1.0)).font(theme::mono(12.0)).color(theme::TEXT_3));
                ui.add_space(20.0);
                let width = ui.available_width().min(520.0);
                let (rect, _) = ui.allocate_exact_size(vec2(width, 8.0), Sense::hover());
                let fraction = active.total.map(|_| a.fraction as f32);
                theme::glow_progress(ui, rect, fraction, ui.input(|i| i.time));
                if let Some(total) = active.total {
                    let secs = active.started.elapsed().as_secs_f64();
                    let text = match eta_line(&a.eta, p.bytes.load(Ordering::Relaxed), total, secs) {
                        Some(eta) => format!("{}% · {eta}", a.percent()),
                        None => format!("{}%", a.percent()),
                    };
                    ui.add_space(14.0);
                    ui.label(RichText::new(text).font(theme::mono(12.0)).color(theme::TEXT_3));
                }
            } else {
                ui.label(RichText::new("See where your disk space went").font(theme::semibold(24.0)).color(theme::TEXT));
                ui.add_space(6.0);
                ui.label(RichText::new("Choose a folder or a disk on the left, or drop a folder onto this window.").color(theme::TEXT_3));
                ui.add_space(18.0);
                if theme::primary_button(ui, "Scan folder…", vec2(160.0, 36.0)).clicked() {
                    self.pick_and_scan(ui.ctx());
                }
            }
        });
    }
}
