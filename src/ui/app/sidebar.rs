use std::path::{Path, PathBuf};

use eframe::egui::{self, pos2, vec2, Align2, Color32, Rect, RichText, Sense, Stroke, StrokeKind, Ui, UiBuilder};

use super::nav::resolve_lexical;
use super::session::{open_decision, switch_navigates, OpenDecision};
use super::App;
use crate::backend::platform::{Volume, VolumeKind};
use crate::ui::format::format_size;
use crate::ui::theme::{self, Glow, Icon};

const CARD_HEIGHT: f32 = 220.0;
/// Space between the carousel's edges and the card in front.
const CARD_INSET: f32 = 18.0;
/// How much of the neighbouring disks shows inside the carousel's edges.
const PEEK: f32 = 12.0;
const CARD_RADIUS: f32 = 24.0;
/// A swipe further than this moves to the next disk.
const SWIPE: f32 = 40.0;
const TILE_HEIGHT: f32 = 64.0;
const DOCK_HEIGHT: f32 = 46.0;

impl App {
    pub(super) fn sidebar(&mut self, ui: &mut Ui) {
        let mut open_target = self.disk_carousel(ui);
        ui.add_space(18.0);
        theme::group_label(ui, "Locations");
        open_target = open_target.or(self.location_tiles(ui));

        if !self.recent.is_empty() {
            ui.add_space(16.0);
            theme::group_label(ui, "Recent");
            let room = ui.available_height() - DOCK_HEIGHT - 12.0 - if self.error.is_some() { 40.0 } else { 0.0 };
            egui::ScrollArea::vertical().max_height(room.max(0.0)).auto_shrink([false, true]).show(ui, |ui| {
                open_target = open_target.take().or(self.recent_rows(ui));
            });
        }

        let dock = Rect::from_min_max(pos2(ui.max_rect().left(), ui.max_rect().bottom() - DOCK_HEIGHT), ui.max_rect().max);
        if let Some(err) = &self.error {
            let r = Rect::from_min_max(pos2(dock.left() + 4.0, dock.top() - 40.0), pos2(dock.right() - 4.0, dock.top() - 6.0));
            ui.scope_builder(UiBuilder::new().max_rect(r), |ui| {
                ui.add(egui::Label::new(RichText::new(err).size(11.5).color(theme::WARN)).wrap());
            });
        }
        ui.painter().rect(dock, 23, Color32::from_rgb(0x14, 0x14, 0x17), Stroke::new(1.0, Color32::from_white_alpha(18)), StrokeKind::Inside);
        ui.scope_builder(UiBuilder::new().max_rect(dock.shrink(6.0)), |ui| {
            ui.horizontal(|ui| {
                ui.spacing_mut().item_spacing.x = 6.0;
                let can_rescan = self.scan.is_none() && self.s().is_some();
                if theme::circle_button(ui, Icon::Rescan, can_rescan, "Rescan  ⌘R").clicked() {
                    self.rescan(ui.ctx());
                }
                let size = vec2(ui.available_width(), 34.0);
                if theme::pill_button(ui, "Choose Folder…", size).on_hover_text("Or drop a folder anywhere in the window").clicked() {
                    self.pick_and_scan(ui.ctx());
                }
            });
        });

        if let Some(target) = open_target {
            self.open_location(target, ui.ctx());
        }
    }

    /// One disk at a time as a glowing card; the neighbours peek in at the sides. Swipe, click a
    /// neighbour or a pager dot to switch; click the card in front to scan it.
    fn disk_carousel(&mut self, ui: &mut Ui) -> Option<PathBuf> {
        let n = self.volumes.len();
        if n == 0 {
            return None;
        }
        self.disk_index = self.disk_index.min(n - 1);
        let (area, resp) = ui.allocate_exact_size(vec2(ui.available_width(), CARD_HEIGHT), Sense::click_and_drag());
        let card_w = area.width() - 2.0 * CARD_INSET;
        let step = card_w + CARD_INSET - PEEK;

        if resp.dragged() {
            self.disk_drag += resp.drag_delta().x;
        }
        if resp.drag_stopped() {
            if self.disk_drag < -SWIPE {
                self.disk_index = (self.disk_index + 1).min(n - 1);
            } else if self.disk_drag > SWIPE {
                self.disk_index = self.disk_index.saturating_sub(1);
            }
            self.disk_drag = 0.0;
        }
        let shown = ui.ctx().animate_value_with_time(ui.id().with("disk_carousel"), self.disk_index as f32, 0.25);
        let pos = shown - self.disk_drag / step;

        // The neighbours run out to the panel's edges, past the sidebar margin.
        let painter = ui.painter_at(area.expand2(vec2(12.0, 0.0)));
        for (i, vol) in self.volumes.iter().enumerate() {
            let d = i as f32 - pos;
            if d.abs() > 1.6 {
                continue;
            }
            let near = d.abs().min(1.0);
            let h = CARD_HEIGHT * (1.0 - 0.16 * near);
            let rect = Rect::from_min_size(pos2(area.left() + CARD_INSET + d * step, area.center().y - h / 2.0), vec2(card_w, h));
            let hovered = d.abs() < 0.5 && resp.hovered() && !resp.dragged();
            let strength = (1.0 - 0.4 * near) * if hovered { 1.0 } else { 0.9 };
            theme::glow_tile(&painter, rect, CARD_RADIUS, disk_glow(vol), theme::INK, strength);
            if d.abs() < 0.5 {
                disk_card_content(&painter, rect, vol, 1.0 - 2.0 * d.abs(), 6.2);
            }
        }

        let front = Rect::from_min_size(pos2(area.left() + CARD_INSET, area.top()), vec2(card_w, CARD_HEIGHT));
        let mut open = None;
        if resp.clicked() {
            let x = resp.interact_pointer_pos().map_or(front.center().x, |p| p.x);
            if x < front.left() {
                self.disk_index = self.disk_index.saturating_sub(1);
            } else if x > front.right() {
                self.disk_index = (self.disk_index + 1).min(n - 1);
            } else {
                open = Some(self.volumes[self.disk_index].mount.clone());
            }
        }
        if resp.hovered() {
            ui.ctx().set_cursor_icon(egui::CursorIcon::PointingHand);
        }
        let vol = &self.volumes[self.disk_index];
        let tip = if vol.source.is_empty() { format!("Scan {}", vol.name) } else { format!("Scan {}\n{}", vol.name, vol.source) };
        resp.on_hover_text(tip);

        ui.add_space(8.0);
        self.disk_pager(ui);
        open
    }

    /// Dots for the disks (when there is more than one) and the kind of the one in front.
    fn disk_pager(&mut self, ui: &mut Ui) {
        const DOT: f32 = 5.0;
        const SLOT: f32 = 12.0;
        let n = self.volumes.len();
        let label = match self.volumes[self.disk_index].kind {
            VolumeKind::Internal => "This Mac",
            VolumeKind::External => "External",
            VolumeKind::Network => "Network",
        };
        let font = theme::regular(12.0);
        let label_w = ui.painter().layout_no_wrap(label.to_owned(), font.clone(), theme::TEXT_3).size().x;
        let dots_w = if n > 1 { n as f32 * SLOT + 4.0 } else { 0.0 };
        let (row, _) = ui.allocate_exact_size(vec2(ui.available_width(), 16.0), Sense::hover());
        let mut x = row.center().x - (dots_w + label_w) / 2.0;
        if n > 1 {
            for i in 0..n {
                let slot = Rect::from_min_size(pos2(x, row.top()), vec2(SLOT, row.height()));
                let resp = ui.interact(slot, ui.id().with(("disk_dot", i)), Sense::click());
                let color = if i == self.disk_index { Color32::WHITE } else if resp.hovered() { theme::TEXT_4 } else { Color32::from_rgb(0x3A, 0x3A, 0x40) };
                ui.painter().circle_filled(slot.center(), DOT / 2.0, color);
                if resp.clicked() {
                    self.disk_index = i;
                }
                x += SLOT;
            }
            x += 4.0;
        }
        ui.painter().text(pos2(x, row.center().y), Align2::LEFT_CENTER, label, font, theme::TEXT_3);
    }

    /// Places as a two-column grid of tiles; the folder on screen glows.
    fn location_tiles(&mut self, ui: &mut Ui) -> Option<PathBuf> {
        const GAP: f32 = 8.0;
        let rows = self.places.len().div_ceil(2);
        if rows == 0 {
            return None;
        }
        let height = rows as f32 * TILE_HEIGHT + (rows - 1) as f32 * GAP;
        let (grid, _) = ui.allocate_exact_size(vec2(ui.available_width(), height), Sense::hover());
        let w = (grid.width() - GAP) / 2.0;
        let mut open = None;
        for (i, (icon, name, path)) in self.places.iter().enumerate() {
            let min = grid.min + vec2((i % 2) as f32 * (w + GAP), (i / 2) as f32 * (TILE_HEIGHT + GAP));
            let rect = Rect::from_min_size(min, vec2(w, TILE_HEIGHT));
            let resp = ui.interact(rect, ui.id().with(("place", i)), Sense::click());
            let active = self.is_viewing(path);
            let p = ui.painter();
            if active {
                theme::glow_tile(p, rect, 16.0, Glow::INDIGO, theme::INK, 0.6);
            } else {
                let fill = if resp.hovered() { theme::TILE_HI } else { theme::TILE };
                p.rect(rect, 16, fill, Stroke::new(1.0, Color32::from_white_alpha(18)), StrokeKind::Inside);
            }
            let circle = pos2(rect.left() + 23.0, rect.top() + 22.0);
            p.circle_filled(circle, 13.0, Color32::from_white_alpha(if active { 40 } else { 16 }));
            theme::draw_icon(p, Rect::from_center_size(circle, vec2(13.0, 13.0)), *icon, if active { Color32::WHITE } else { theme::TEXT_2 });
            p.text(pos2(rect.left() + 11.0, rect.bottom() - 14.0), Align2::LEFT_CENTER, *name, theme::medium(13.0), theme::TEXT);
            if resp.on_hover_cursor(egui::CursorIcon::PointingHand).clicked() && !active {
                open = Some(path.clone());
            }
        }
        open
    }

    /// Recent scans with a fine dotted meter of their size against the disk they're on.
    fn recent_rows(&mut self, ui: &mut Ui) -> Option<PathBuf> {
        const ROW: f32 = 42.0;
        let largest = self.recent.iter().map(|(_, s)| *s).max().unwrap_or(1).max(1);
        let mut open = None;
        for (path, size) in &self.recent {
            let (rect, resp) = ui.allocate_exact_size(vec2(ui.available_width(), ROW), Sense::click());
            let active = self.is_viewing(path);
            let p = ui.painter();
            if active {
                p.rect(rect, 12, theme::TILE_HI, Stroke::new(1.0, Color32::from_white_alpha(18)), StrokeKind::Inside);
            } else if resp.hovered() {
                p.rect_filled(rect, 12, theme::TILE);
            }
            let name = path.file_name().map(|f| f.to_string_lossy().into_owned()).unwrap_or_else(|| path.display().to_string());
            let size_text = format_size(*size);
            let r = p.text(pos2(rect.right() - 10.0, rect.top() + 15.0), Align2::RIGHT_CENTER, &size_text, theme::regular(13.0), theme::TEXT_2);
            let clip = Rect::from_min_max(rect.min, pos2(r.left() - 8.0, rect.max.y));
            p.with_clip_rect(clip).text(pos2(rect.left() + 10.0, rect.top() + 15.0), Align2::LEFT_CENTER, &name, theme::medium(13.0), theme::TEXT);
            let disk = disk_of(&self.volumes, path).map(|v| v.total).filter(|t| *t > 0);
            let frac = *size as f32 / disk.unwrap_or(largest) as f32;
            let meter = Rect::from_min_size(pos2(rect.left() + 10.0, rect.top() + 26.0), vec2(rect.width() - 20.0, 8.0));
            theme::dotted_meter(p, meter, frac, 4.0, 2.0, Color32::from_white_alpha(200), Color32::from_white_alpha(40), true);
            if resp.on_hover_text(path.display().to_string()).clicked() && !active {
                open = Some(path.clone());
            }
            ui.add_space(2.0);
        }
        open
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

/// Disks glow by kind; any disk over 90% full glows ember.
pub(super) fn disk_glow(vol: &Volume) -> Glow {
    let used = vol.total.saturating_sub(vol.available);
    if vol.total > 0 && used as f64 / vol.total as f64 > 0.9 {
        return Glow::EMBER;
    }
    match vol.kind {
        VolumeKind::Internal => Glow::VIOLET,
        VolumeKind::External => Glow::INDIGO,
        VolumeKind::Network => Glow::EMBER,
    }
}

/// Name, free space in dot-matrix digits, and a dotted used-space meter. `alpha` fades it while
/// the card slides away; `pitch` is the digits' dot spacing, shrunk if they don't fit.
pub(super) fn disk_card_content(painter: &egui::Painter, rect: Rect, vol: &Volume, alpha: f32, pitch: f32) {
    let white = |a: f32| Color32::WHITE.gamma_multiply(a * alpha);
    let pad = 14.0;
    let circle = pos2(rect.right() - pad - 12.0, rect.top() + pad + 12.0);
    let icon = match vol.kind {
        VolumeKind::Internal => Icon::Disk,
        VolumeKind::External => Icon::External,
        VolumeKind::Network => Icon::Network,
    };
    painter.circle_filled(circle, 12.0, white(0.12));
    theme::draw_icon(painter, Rect::from_center_size(circle, vec2(13.0, 13.0)), icon, white(0.85));
    let name_clip = Rect::from_min_max(rect.min, pos2(circle.x - 18.0, rect.max.y));
    painter.with_clip_rect(name_clip).text(pos2(rect.left() + pad, circle.y), Align2::LEFT_CENTER, &vol.name, theme::medium(13.0), white(0.92));

    if vol.total == 0 {
        // Nothing known about the size (some network shares): show where it comes from.
        let clip = rect.shrink(pad);
        painter.with_clip_rect(clip).text(rect.center(), Align2::CENTER_CENTER, &vol.source, theme::regular(12.0), white(0.7));
        return;
    }
    let free = format_size(vol.available);
    let (number, unit) = free.split_once(' ').unwrap_or((free.as_str(), ""));
    let mut pitch = pitch;
    let max_w = rect.width() - 2.0 * pad;
    if theme::dot_digits_width(number, pitch) > max_w {
        pitch = max_w / theme::dot_digits_width(number, 1.0);
    }
    let w = theme::dot_digits_width(number, pitch);
    // Centre digits and unit between the header and the meter's caption.
    let (above, below) = (circle.y + 12.0, rect.bottom() - 42.0);
    let block = 6.0 * pitch + 26.0;
    let top = (above + below - block) / 2.0;
    theme::dot_digits(painter, pos2(rect.center().x - w / 2.0, top), number, pitch, white(1.0), true);
    painter.text(pos2(rect.center().x, top + 6.0 * pitch + 18.0), Align2::CENTER_CENTER, format!("{unit} free"), theme::regular(12.0), white(0.72));

    let used = vol.total.saturating_sub(vol.available);
    let meter = Rect::from_min_size(pos2(rect.left() + pad, rect.bottom() - 22.0), vec2(rect.width() - 2.0 * pad, 12.0));
    let caption_y = meter.top() - 10.0;
    painter.text(pos2(meter.left(), caption_y), Align2::LEFT_CENTER, format!("{} used", format_size(used)), theme::regular(11.0), white(0.62));
    painter.text(pos2(meter.right(), caption_y), Align2::RIGHT_CENTER, format_size(vol.total), theme::regular(11.0), white(0.62));
    theme::dotted_meter(painter, meter, used as f32 / vol.total as f32, 6.0, 3.0, white(0.95), white(0.22), true);
}

/// The disk `path` is on: the volume with the longest mount point containing it.
fn disk_of<'a>(volumes: &'a [Volume], path: &Path) -> Option<&'a Volume> {
    volumes.iter().filter(|v| path.starts_with(&v.mount)).max_by_key(|v| v.mount.as_os_str().len())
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
