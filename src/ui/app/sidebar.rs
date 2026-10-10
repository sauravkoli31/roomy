use std::path::{Path, PathBuf};

use eframe::egui::{self, pos2, vec2, Align, Align2, Color32, Layout, Rect, RichText, Sense, Stroke, Ui};

use super::nav::resolve_lexical;
use super::session::{open_decision, switch_navigates, OpenDecision};
use super::App;
use crate::backend::platform::{Volume, VolumeKind};
use crate::ui::format::format_size;
use crate::ui::theme::{self, Icon};

impl App {
    pub(super) fn sidebar(&mut self, ui: &mut Ui) {
        ui.spacing_mut().item_spacing.y = 4.0;
        let mut open_target = None;
        for (kind, label) in [(VolumeKind::Internal, "This Mac"), (VolumeKind::External, "External"), (VolumeKind::Network, "Network")] {
            let mut group = self.volumes.iter().filter(|v| v.kind == kind).peekable();
            if group.peek().is_none() {
                continue;
            }
            theme::section_label(ui, label);
            ui.add_space(2.0);
            for vol in group {
                if disk_card(ui, vol).clicked() {
                    open_target = Some(vol.mount.clone());
                }
            }
            ui.add_space(14.0);
        }
        theme::section_label(ui, "Locations");
        ui.add_space(2.0);
        for (icon, name, path) in &self.places {
            if sidebar_row(ui, *icon, name, None, self.is_viewing(path)).clicked() {
                open_target = Some(path.clone());
            }
        }
        if !self.recent.is_empty() {
            ui.add_space(14.0);
            theme::section_label(ui, "Recent scans");
            ui.add_space(2.0);
            for (path, size) in &self.recent {
                let name = path.file_name().map(|f| f.to_string_lossy().into_owned()).unwrap_or_else(|| path.display().to_string());
                let active = self.is_viewing(path);
                let resp = sidebar_row(ui, Icon::Folder, &name, Some(&format_size(*size)), active).on_hover_text(path.display().to_string());
                if resp.clicked() && !active {
                    open_target = Some(path.clone());
                }
            }
        }

        ui.with_layout(Layout::bottom_up(Align::Min), |ui| {
            ui.label(RichText::new("or drop a folder anywhere").size(11.0).color(theme::TEXT_4));
            if theme::secondary_button(ui, "Scan folder…", vec2(ui.available_width(), 32.0)).clicked() {
                self.pick_and_scan(ui.ctx());
            }
            ui.add_space(6.0);
            let r = ui.available_rect_before_wrap();
            ui.painter().hline(r.x_range(), r.max.y, Stroke::new(1.0, theme::LINE));
            if let Some(err) = &self.error {
                ui.add_space(8.0);
                ui.add(egui::Label::new(RichText::new(err).size(11.5).color(theme::WARN)).wrap());
            }
        });

        if let Some(target) = open_target {
            self.open_location(target, ui.ctx());
        }
    }

    /// Show `path` from the session on screen or a saved one when it lies inside it, otherwise scan it.
    /// A running scan is never restarted from here: opening its path brings its progress back.
    /// Sidebar clicks, the folder picker and drag-and-drop all open folders this way.
    pub(super) fn open_location(&mut self, path: PathBuf, ctx: &egui::Context) {
        let scanning = self.scan.as_ref().map(|a| a.path.as_path());
        let current = self.s().map(|s| (s.root_path.as_path(), &*s.root));
        let saved: Vec<_> = self.saved.iter().map(|s| (s.root_path.as_path(), &*s.root)).collect();
        match open_decision(&path, scanning, current, &saved) {
            OpenDecision::NavigateCurrent(index_path) => self.navigate(index_path),
            OpenDecision::SwitchTo(index, index_path) => {
                self.switch_to(index);
                if switch_navigates(&index_path) {
                    self.navigate(index_path);
                }
            }
            OpenDecision::Scan => self.start_scan(path, ctx),
            OpenDecision::ShowProgress => {
                if self.viewing_saved {
                    self.show_progress();
                }
            }
        }
    }

    /// Whether the folder on screen is exactly `path`.
    fn is_viewing(&self, path: &Path) -> bool {
        self.s().is_some_and(|s| resolve_lexical(&s.root, &s.root_path, path).is_some_and(|p| p == s.nav))
    }
}

fn disk_card(ui: &mut Ui, vol: &Volume) -> egui::Response {
    let (rect, resp) = ui.allocate_exact_size(vec2(ui.available_width(), 66.0), Sense::click());
    let fill = if resp.hovered() { Color32::from_rgb(0x34, 0x34, 0x38) } else { theme::CONTROL };
    let p = ui.painter();
    p.rect_filled(rect, 8, fill);
    let icon = match vol.kind {
        VolumeKind::Internal => Icon::Disk,
        VolumeKind::External => Icon::External,
        VolumeKind::Network => Icon::Network,
    };
    theme::draw_icon(p, Rect::from_min_size(rect.min + vec2(10.0, 10.0), vec2(16.0, 16.0)), icon, theme::TEXT_2);
    let clip = Rect::from_min_max(rect.min, pos2(rect.max.x - 8.0, rect.max.y));
    p.with_clip_rect(clip).text(rect.min + vec2(34.0, 18.0), Align2::LEFT_CENTER, &vol.name, theme::medium(13.0), theme::TEXT);
    let used = vol.total.saturating_sub(vol.available);
    let frac = used as f32 / vol.total.max(1) as f32;
    let color = if frac > 0.9 { theme::WARN } else { theme::ACCENT };
    let detail = match (vol.source.is_empty(), vol.total > 0) {
        (true, _) => format!("{} of {} · {} free", format_size(used), format_size(vol.total), format_size(vol.available)),
        (false, true) => format!("{} · {} free", vol.source, format_size(vol.available)),
        (false, false) => vol.source.clone(),
    };
    if vol.total > 0 {
        theme::meter(p, Rect::from_min_size(rect.min + vec2(10.0, 32.0), vec2(rect.width() - 20.0, 4.0)), frac, color);
    }
    p.with_clip_rect(clip).text(rect.min + vec2(10.0, 50.0), Align2::LEFT_CENTER, detail, theme::mono(10.5), theme::TEXT_3);
    if resp.hovered() {
        let button = Rect::from_min_size(pos2(rect.max.x - 52.0, rect.min.y + 8.0), vec2(44.0, 20.0));
        p.rect(button, 5, theme::ACCENT, Stroke::NONE, egui::StrokeKind::Inside);
        p.text(button.center(), Align2::CENTER_CENTER, "Scan", theme::medium(11.0), Color32::WHITE);
    }
    resp.on_hover_text(format!("Scan {}", vol.mount.display()))
}

fn sidebar_row(ui: &mut Ui, icon: Icon, label: &str, trailing: Option<&str>, active: bool) -> egui::Response {
    let (rect, resp) = ui.allocate_exact_size(vec2(ui.available_width(), 30.0), Sense::click());
    let p = ui.painter();
    if active {
        p.rect_filled(rect, 6, theme::RAISED);
    } else if resp.hovered() {
        p.rect_filled(rect, 6, theme::CONTROL);
    }
    let (fg, fg2) = if active { (theme::TEXT, theme::TEXT_3) } else { (Color32::from_rgb(0xD4, 0xD4, 0xD8), theme::TEXT_4) };
    let icon_rect = Rect::from_min_size(pos2(rect.min.x + 10.0, rect.center().y - 8.0), vec2(16.0, 16.0));
    theme::draw_icon(p, icon_rect, icon, if active { theme::ACCENT } else { theme::TEXT_4 });
    let mut right = rect.max.x - 10.0;
    if let Some(t) = trailing {
        let r = p.text(pos2(right, rect.center().y), Align2::RIGHT_CENTER, t, theme::mono(11.0), fg2);
        right = r.min.x - 8.0;
    }
    let clip = Rect::from_min_max(rect.min, pos2(right, rect.max.y));
    p.with_clip_rect(clip).text(pos2(rect.min.x + 34.0, rect.center().y), Align2::LEFT_CENTER, label, theme::regular(13.0), fg);
    resp
}

pub(super) fn load_places() -> Vec<(Icon, &'static str, PathBuf)> {
    let home = std::env::var_os("HOME").or_else(|| std::env::var_os("USERPROFILE")).map(PathBuf::from);
    let mut places = Vec::new();
    if let Some(home) = home {
        places.push((Icon::Home, "Home", home.clone()));
        for (icon, name) in [(Icon::Folder, "Documents"), (Icon::Download, "Downloads"), (Icon::Desktop, "Desktop")] {
            places.push((icon, name, home.join(name)));
        }
    }
    if cfg!(target_os = "macos") {
        places.push((Icon::Apps, "Applications", PathBuf::from("/Applications")));
    }
    places.retain(|(_, _, p)| p.is_dir());
    places
}
