use eframe::egui::{self, vec2, Align, Color32, Layout, Margin, RichText, Sense, Stroke, Ui};

use super::{display_name, search_id, App, View};
use crate::ui::theme::{self, Icon};

impl App {
    pub(super) fn toolbar(&mut self, ui: &mut Ui) {
        // The empty toolbar area drags the window (the title bar is hidden on macOS).
        let bg = ui.interact(ui.max_rect(), ui.id().with("drag"), Sense::click_and_drag());
        if bg.drag_started_by(egui::PointerButton::Primary) {
            ui.ctx().send_viewport_cmd(egui::ViewportCommand::StartDrag);
        }
        if bg.double_clicked() {
            let maximized = ui.ctx().input(|i| i.viewport().maximized.unwrap_or(false));
            ui.ctx().send_viewport_cmd(egui::ViewportCommand::Maximized(!maximized));
        }

        ui.horizontal_centered(|ui| {
            if cfg!(target_os = "macos") {
                ui.add_space(64.0);
            }
            ui.spacing_mut().item_spacing.x = 2.0;
            if theme::icon_button(ui, Icon::Back, !self.back.is_empty(), "Back  ⌘[").clicked() {
                self.go_back();
            }
            if theme::icon_button(ui, Icon::Forward, !self.forward.is_empty(), "Forward  ⌘]").clicked() {
                self.go_forward();
            }
            if theme::icon_button(ui, Icon::Up, !self.nav.is_empty(), "Enclosing folder  ⌘↑").clicked() {
                self.go_up();
            }
            ui.add_space(12.0);
            ui.spacing_mut().item_spacing.x = 6.0;

            ui.with_layout(Layout::right_to_left(Align::Center), |ui| {
                ui.spacing_mut().item_spacing.x = 12.0;
                self.search_field(ui);
                if self.root.is_some() {
                    let current = View::ALL.iter().position(|v| *v == self.view).unwrap_or(0);
                    if let Some(i) = theme::segmented(ui, &View::LABELS, current) {
                        self.view = View::ALL[i];
                        self.search.clear();
                    }
                }
                ui.with_layout(Layout::left_to_right(Align::Center), |ui| {
                    ui.spacing_mut().item_spacing.x = 6.0;
                    self.breadcrumbs(ui);
                });
            });
        });
    }

    fn breadcrumbs(&mut self, ui: &mut Ui) {
        let sep = |ui: &mut Ui| ui.label(RichText::new("/").color(Color32::from_rgb(0x5E, 0x5E, 0x64)));
        if self.root.is_none() {
            ui.label(RichText::new("Folder Size").font(theme::semibold(13.0)).color(theme::TEXT));
            return;
        }
        // Folders above the scanned root are context only.
        let ancestors: Vec<String> = self
            .root_path
            .parent()
            .map(|p| p.components().filter_map(|c| c.as_os_str().to_str()).filter(|s| *s != "/").map(str::to_owned).collect())
            .unwrap_or_default();
        let mut jump = None;
        let mut crumbs: Vec<(String, Option<usize>)> = ancestors.into_iter().map(|a| (a, None)).collect();
        for depth in 0..=self.nav.len() {
            if let Some(n) = self.node(&self.nav[..depth]) {
                crumbs.push((display_name(n, &self.root_path, depth == 0), Some(depth)));
            }
        }
        if crumbs.len() > 6 {
            crumbs.drain(..crumbs.len() - 5);
            ui.label(RichText::new("…").color(theme::TEXT_4));
            sep(ui);
        }
        let last = crumbs.len() - 1;
        for (i, (name, depth)) in crumbs.into_iter().enumerate() {
            if i > 0 {
                sep(ui);
            }
            let font = theme::medium(13.0);
            match depth {
                Some(d) if i < last => {
                    let resp = ui.add(egui::Label::new(RichText::new(&name).font(font).color(theme::TEXT_3)).sense(Sense::click()));
                    if resp.hovered() {
                        ui.painter().hline(resp.rect.x_range(), resp.rect.max.y, Stroke::new(1.0, theme::TEXT_3));
                    }
                    if resp.clicked() {
                        jump = Some(d);
                    }
                }
                Some(_) => {
                    ui.label(RichText::new(&name).font(font).color(theme::TEXT));
                }
                None => {
                    ui.label(RichText::new(&name).font(font).color(theme::TEXT_4));
                }
            }
        }
        if let Some(d) = jump {
            self.navigate(self.nav[..d].to_vec());
        }
    }

    fn search_field(&mut self, ui: &mut Ui) {
        let enabled = self.root.is_some();
        let folder = self.node(&self.nav).map(|n| display_name(n, &self.root_path, self.nav.is_empty())).unwrap_or_default();
        egui::Frame::new()
            .fill(theme::FIELD)
            .stroke(Stroke::new(1.0, Color32::from_rgb(0x38, 0x38, 0x3B)))
            .corner_radius(8)
            .inner_margin(Margin::symmetric(8, 5))
            .show(ui, |ui| {
                ui.set_width(190.0);
                ui.horizontal(|ui| {
                    ui.spacing_mut().item_spacing.x = 6.0;
                    let (r, _) = ui.allocate_exact_size(vec2(14.0, 14.0), Sense::hover());
                    theme::draw_icon(ui.painter(), r, Icon::Search, theme::TEXT_4);
                    let hint = if enabled { format!("Find in {folder}") } else { "Find".to_owned() };
                    ui.add_enabled(
                        enabled,
                        egui::TextEdit::singleline(&mut self.search).id(search_id()).hint_text(hint).frame(false).desired_width(f32::INFINITY),
                    );
                });
            });
    }
}
