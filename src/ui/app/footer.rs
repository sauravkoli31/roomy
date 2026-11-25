use std::sync::atomic::Ordering;

use eframe::egui::{self, pos2, vec2, Align, Align2, Color32, Layout, Rect, RichText, Sense, Stroke, Ui};

use super::{sidebar, tilde, App};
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
                ui.label(dim(format!("in {} files", format_count(root.files.into()))));
            });
            ui.label(dim(format!("{} in {secs:.1} s", if s.cancelled { "Partial scan" } else { "Scanned" })))
                .on_hover_text(format_rate(root.files.into(), root.size, secs));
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
                if let Some(release) = &self.update {
                    let notice = egui::Label::new(dim(format!("Roomy {} is available", release.version)).color(theme::LIME)).sense(Sense::click());
                    if ui.add(notice).on_hover_text("Open the release page to download it").on_hover_cursor(egui::CursorIcon::PointingHand).clicked() {
                        platform::open_url(&release.url);
                    }
                }
            });
        });
    }

    pub(super) fn empty_state(&mut self, ui: &mut Ui) {
        if self.scan.is_some() {
            self.scan_progress(ui);
            return;
        }
        const WIDTH: f32 = 420.0;
        let width = ui.available_width().min(WIDTH);
        ui.vertical_centered(|ui| {
            ui.add_space((ui.available_height() * 0.5 - 190.0).max(0.0));
            ui.allocate_ui(vec2(width, ui.available_height()), |ui| {
                ui.set_width(width);
                ui.with_layout(Layout::top_down(Align::Min), |ui| self.welcome(ui));
            });
        });
    }

    /// A live measuring screen: the gigabytes found in dot-matrix digits inside a field of dots
    /// that fills as the scan advances, over a glowing panel with the counts, time left and Stop.
    fn scan_progress(&mut self, ui: &mut Ui) {
        const WIDTH: f32 = 440.0;
        const HEIGHT: f32 = 440.0;
        const FIELD_RADIUS: f32 = 104.0;
        const PANEL_HEIGHT: f32 = 118.0;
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

        let area = ui.available_rect_before_wrap();
        let w = area.width().min(WIDTH);
        let top = (area.center().y - HEIGHT / 2.0).max(area.top());
        let block = Rect::from_min_size(pos2(area.center().x - w / 2.0, top), vec2(w, HEIGHT));
        ui.allocate_rect(block, Sense::hover());
        let cx = block.center().x;
        let painter = ui.painter();
        painter.text(pos2(cx, block.top() + 10.0), Align2::CENTER_CENTER, format!("Scanning {name}"), theme::semibold(20.0), theme::TEXT);
        painter.text(pos2(cx, block.top() + 34.0), Align2::CENTER_CENTER, tilde(&active.path), theme::regular(12.0), theme::TEXT_3);

        let field = pos2(cx, block.top() + 56.0 + FIELD_RADIUS);
        let time = ui.input(|i| i.time);
        theme::dot_field(painter, field, FIELD_RADIUS, 8.0, vec2(156.0, 90.0), active.total.map(|_| a.fraction as f32), time);
        let found = format_size(bytes);
        let (number, unit) = found.split_once(' ').unwrap_or((found.as_str(), ""));
        let mut pitch = 7.0;
        if theme::dot_digits_width(number, pitch) > 140.0 {
            pitch = 140.0 / theme::dot_digits_width(number, 1.0);
        }
        let digits_w = theme::dot_digits_width(number, pitch);
        let digits_top = field.y - 3.0 * pitch - 12.0;
        theme::dot_digits(painter, pos2(cx - digits_w / 2.0, digits_top), number, pitch, Color32::WHITE, true);
        painter.text(pos2(cx, digits_top + 6.0 * pitch + 18.0), Align2::CENTER_CENTER, format!("{unit} found"), theme::regular(12.0), Color32::WHITE.gamma_multiply(0.7));

        let panel = Rect::from_min_size(pos2(block.left(), block.bottom() - PANEL_HEIGHT), vec2(w, PANEL_HEIGHT));
        theme::glow_tile(painter, panel, 26.0, theme::Glow::INDIGO, theme::INK, 1.0);
        let text_y = panel.top() + 22.0;
        let count = painter.text(pos2(panel.left() + 16.0, text_y), Align2::LEFT_CENTER, format_count(files), theme::medium(12.0), Color32::WHITE);
        painter.text(pos2(count.right() + 4.0, text_y), Align2::LEFT_CENTER, "files", theme::regular(12.0), Color32::WHITE.gamma_multiply(0.7));
        let eta = active.total.and_then(|total| eta_line(&a.eta, p.bytes.load(Ordering::Relaxed), total, active.started.elapsed().as_secs_f64()));
        if let Some(total) = active.total {
            painter.text(pos2(panel.right() - 16.0, text_y), Align2::RIGHT_CENTER, format!("of about {}", format_size(total)), theme::regular(12.0), Color32::WHITE.gamma_multiply(0.7));
            let meter = Rect::from_min_size(pos2(panel.left() + 16.0, text_y + 12.0), vec2(w - 32.0, 12.0));
            theme::dotted_meter(painter, meter, a.fraction as f32, 6.0, 3.0, Color32::WHITE.gamma_multiply(0.95), Color32::WHITE.gamma_multiply(0.2), true);
        }

        // Time left in a pill, Stop as a round × beside it.
        let row_y = panel.bottom() - 14.0 - 17.0;
        let stop = Rect::from_center_size(pos2(panel.right() - 14.0 - 17.0, row_y), vec2(34.0, 34.0));
        let pill = Rect::from_min_max(pos2(panel.left() + 14.0, row_y - 17.0), pos2(stop.left() - 8.0, row_y + 17.0));
        painter.rect(pill, 17, Color32::from_black_alpha(64), Stroke::new(1.0, Color32::from_white_alpha(14)), egui::StrokeKind::Inside);
        let left = eta.map_or_else(|| "Scanning…".to_owned(), |e| capitalize(&e));
        painter.text(pill.center(), Align2::CENTER_CENTER, left, theme::medium(13.0), theme::TEXT);
        let resp = ui.interact(stop, ui.id().with("stop_scan"), Sense::click());
        let fill = if resp.hovered() { Color32::from_white_alpha(52) } else { Color32::from_white_alpha(30) };
        ui.painter().circle_filled(stop.center(), 17.0, fill);
        theme::draw_icon(ui.painter(), Rect::from_center_size(stop.center(), vec2(12.0, 12.0)), theme::Icon::Close, Color32::WHITE);
        if resp.on_hover_text("Stop and keep what was scanned").clicked() {
            p.cancel.store(true, Ordering::Relaxed);
        }
    }

    /// The startup disk as a large glowing card, with the three ways to start.
    fn welcome(&mut self, ui: &mut Ui) {
        let disk = startup_disk(&self.volumes).cloned();
        let mut sentence = "Scan a folder to see what's using the space.".to_owned();
        if let Some(disk) = &disk {
            let (rect, _) = ui.allocate_exact_size(vec2(ui.available_width(), 260.0), Sense::hover());
            theme::glow_tile(ui.painter(), rect, 28.0, sidebar::disk_glow(disk), theme::BG, 1.0);
            sidebar::disk_card_content(ui.painter(), rect, disk, 1.0, 9.0);
            let used = disk.total.saturating_sub(disk.available);
            if used as f64 / disk.total.max(1) as f64 > 0.9 {
                sentence = format!("{} is nearly full. Scan it to find what to remove.", disk.name);
            }
            ui.add_space(16.0);
        }
        ui.horizontal(|ui| {
            ui.add_space(4.0);
            ui.label(RichText::new(sentence).color(theme::TEXT_2));
        });
        ui.add_space(14.0);
        let home = std::env::var_os("HOME").or_else(|| std::env::var_os("USERPROFILE")).map(std::path::PathBuf::from);
        ui.horizontal_wrapped(|ui| {
            ui.spacing_mut().item_spacing = vec2(8.0, 8.0);
            if theme::solid_pill_button(ui, "Scan Home", vec2(theme::pill_width(ui, "Scan Home"), 34.0)).clicked() {
                if let Some(home) = home {
                    self.open_location(home, ui.ctx());
                }
            }
            if let Some(disk) = &disk {
                let label = format!("Scan {}", disk.name);
                if theme::pill_button(ui, &label, vec2(theme::pill_width(ui, &label), 34.0)).clicked() {
                    self.open_location(disk.mount.clone(), ui.ctx());
                }
            }
            if theme::pill_button(ui, "Choose Folder…", vec2(theme::pill_width(ui, "Choose Folder…"), 34.0)).clicked() {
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
