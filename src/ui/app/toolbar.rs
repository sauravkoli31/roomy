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
            ui.spacing_mut().item_spacing.x = 6.0;
            if theme::icon_button(ui, Icon::Back, self.s().is_some_and(|s| !s.back.is_empty() || s.type_filter.is_some()), "Back  ⌘[").clicked() {
                self.back_or_close_type_list();
            }
            if theme::icon_button(ui, Icon::Forward, self.s().is_some_and(|s| !s.forward.is_empty()), "Forward  ⌘]").clicked() {
                self.go_forward();
            }
            if theme::icon_button(ui, Icon::Up, !self.nav().is_empty(), "Enclosing folder  ⌘↑").clicked() {
                self.go_up();
            }
            ui.add_space(12.0);
            ui.spacing_mut().item_spacing.x = 6.0;

            ui.with_layout(Layout::right_to_left(Align::Center), |ui| {
                ui.spacing_mut().item_spacing.x = 12.0;
                self.search_field(ui);
                // Shown dimmed and inert until there is a scan, so the header never reflows.
                let current = View::ALL.iter().position(|v| *v == self.view).unwrap_or(0);
                if let Some(i) = theme::segmented_enabled(ui, &View::LABELS, current, self.s().is_some()) {
                    self.view = View::ALL[i];
                    self.set_type_filter(None);
                    self.search.clear();
                }
                ui.with_layout(Layout::left_to_right(Align::Center), |ui| {
                    ui.spacing_mut().item_spacing.x = 6.0;
                    self.breadcrumbs(ui);
                });
            });
        });
    }

    fn breadcrumbs(&mut self, ui: &mut Ui) {
        let sep = |ui: &mut Ui| ui.label(RichText::new("/").font(theme::medium(12.5)).color(Color32::from_rgb(0x5E, 0x5E, 0x64)));
        if self.s().is_none() {
            let title = self.scan.as_ref().map_or_else(|| "Roomy".to_owned(), |a| super::tilde(&a.path));
            ui.label(RichText::new(title).font(theme::semibold(12.5)).color(theme::TEXT));
            return;
        }
        // Folders above the scanned root are context only.
        let ancestors: Vec<String> = self
            .root_path()
            .parent()
            .map(|p| p.components().filter_map(|c| c.as_os_str().to_str()).filter(|s| *s != "/").map(str::to_owned).collect())
            .unwrap_or_default();
        let mut jump = None;
        let mut crumbs: Vec<(String, Option<usize>)> = ancestors.into_iter().map(|a| (a, None)).collect();
        for depth in 0..=self.nav().len() {
            if let Some(n) = self.node(&self.nav()[..depth]) {
                crumbs.push((display_name(n, self.root_path(), depth == 0), Some(depth)));
            }
        }
        let font = theme::medium(12.5);
        let measure = |ui: &Ui, text: &str| ui.painter().layout_no_wrap(text.to_owned(), font.clone(), theme::TEXT).size().x;
        let spacing = ui.spacing().item_spacing.x;
        let sep_w = measure(ui, "/") + 2.0 * spacing;
        let ellipsis_w = measure(ui, "…");
        let widths: Vec<f32> = crumbs.iter().map(|(name, _)| measure(ui, name)).collect();
        let strip = ui.available_rect_before_wrap();
        let fit = fit_crumbs(&widths, sep_w, ellipsis_w, strip.width());
        // Never paint past the space left of the view tabs.
        ui.set_clip_rect(ui.clip_rect().intersect(strip));
        let tip = self.full_path(self.nav()).display().to_string();
        ui.interact(strip, ui.id().with("crumb-strip"), Sense::hover()).on_hover_text(&tip);

        if fit.first_shown > 0 {
            ui.label(RichText::new("…").font(font.clone()).color(theme::TEXT_4)).on_hover_text(&tip);
            sep(ui);
        }
        let last = crumbs.len() - 1;
        for (i, (name, depth)) in crumbs.into_iter().enumerate().skip(fit.first_shown) {
            if i > fit.first_shown {
                sep(ui);
            }
            let name = match fit.truncate_last_to {
                Some(w) if i == last => truncate_to(ui, &name, &font, w),
                _ => name,
            };
            match depth {
                Some(d) if i < last => {
                    let resp = ui.add(egui::Label::new(RichText::new(&name).font(font.clone()).color(theme::TEXT_3)).sense(Sense::click()));
                    if resp.hovered() {
                        ui.painter().hline(resp.rect.x_range(), resp.rect.max.y, Stroke::new(1.0, theme::TEXT_3));
                    }
                    if resp.clicked() {
                        jump = Some(d);
                    }
                    resp.on_hover_text(&tip);
                }
                Some(_) => {
                    ui.label(RichText::new(&name).font(font.clone()).color(theme::TEXT)).on_hover_text(&tip);
                }
                None => {
                    ui.label(RichText::new(&name).font(font.clone()).color(theme::TEXT_4)).on_hover_text(&tip);
                }
            }
        }
        if let Some(d) = jump {
            self.navigate(self.nav()[..d].to_vec());
        }
    }

    fn search_field(&mut self, ui: &mut Ui) {
        let enabled = self.s().is_some();
        let folder = self.node(self.nav()).map(|n| display_name(n, self.root_path(), self.nav().is_empty())).unwrap_or_default();
        // Slim while idle, roomier while typing; eased so the tabs slide instead of jumping.
        let active = ui.memory(|m| m.has_focus(search_id())) || !self.search.is_empty();
        let width = ui.ctx().animate_value_with_time(search_id().with("width"), if active { 200.0 } else { 140.0 }, 0.15);
        let border = if active { Color32::from_white_alpha(40) } else { Color32::from_white_alpha(16) };
        // Same fill, border, height and pill shape as the view switcher beside it.
        egui::Frame::new()
            .fill(Color32::from_rgb(0x14, 0x14, 0x17))
            .stroke(Stroke::new(1.0, border))
            .corner_radius(12)
            .inner_margin(Margin::symmetric(10, 3))
            .show(ui, |ui| {
                // One 18 pt row: left to right even though the toolbar lays out from the right (so the
                // icon leads), and no taller than the tabs despite the theme's 26 pt minimum control height.
                ui.spacing_mut().interact_size.y = 18.0;
                ui.allocate_ui_with_layout(vec2(width - 18.0, 18.0), Layout::left_to_right(Align::Center), |ui| {
                    ui.set_height(18.0);
                    ui.spacing_mut().item_spacing.x = 6.0;
                    let (r, _) = ui.allocate_exact_size(vec2(12.0, 12.0), Sense::hover());
                    theme::draw_icon(ui.painter(), r, Icon::Search, theme::TEXT_4);
                    let edit = ui.add_enabled(
                        enabled,
                        egui::TextEdit::singleline(&mut self.search)
                            .id(search_id())
                            .hint_text("Search")
                            .font(theme::regular(12.0))
                            .margin(Margin::symmetric(0, 1))
                            .frame(false)
                            .desired_width(f32::INFINITY),
                    );
                    if enabled {
                        edit.on_hover_text(format!("Search in {folder}  ⌘F"));
                    }
                });
            });
    }
}

/// `name` cut with a trailing "…" so it measures at most `width`.
fn truncate_to(ui: &Ui, name: &str, font: &egui::FontId, width: f32) -> String {
    let measure = |text: &str| ui.painter().layout_no_wrap(text.to_owned(), font.clone(), theme::TEXT).size().x;
    if measure(name) <= width {
        return name.to_owned();
    }
    let mut kept: Vec<char> = name.chars().collect();
    while !kept.is_empty() {
        kept.pop();
        let candidate: String = kept.iter().collect::<String>() + "…";
        if measure(&candidate) <= width {
            return candidate;
        }
    }
    "…".to_owned()
}

/// How much of the breadcrumb trail is shown.
#[derive(Debug, PartialEq)]
struct Fit {
    /// Index of the first crumb shown; anything before it is folded into "…".
    first_shown: usize,
    /// Width the last crumb's name must be cut to (with a trailing "…"), if even "… / last" overflows.
    truncate_last_to: Option<f32>,
}

/// Decides which crumbs fit in `available` width. `sep` is the full width a separator takes
/// including the spacing around it; `ellipsis` is the width of the folded "…" crumb.
fn fit_crumbs(widths: &[f32], sep: f32, ellipsis: f32, available: f32) -> Fit {
    let Some(last) = widths.len().checked_sub(1) else {
        return Fit { first_shown: 0, truncate_last_to: None };
    };
    let width_from = |first: usize| -> f32 {
        let shown = &widths[first..];
        let gaps = sep * (shown.len() - 1) as f32;
        let fold = if first > 0 { ellipsis + sep } else { 0.0 };
        fold + shown.iter().sum::<f32>() + gaps
    };
    if let Some(first_shown) = (0..=last).find(|&first| width_from(first) <= available) {
        return Fit { first_shown, truncate_last_to: None };
    }
    // Even "… / current" overflows: cut the current name.
    let room = if last == 0 { available } else { available - ellipsis - sep };
    Fit { first_shown: last, truncate_last_to: Some(room.max(0.0)) }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn everything_fits() {
        let fit = fit_crumbs(&[40.0, 50.0, 60.0], 10.0, 12.0, 200.0);
        assert_eq!(fit, Fit { first_shown: 0, truncate_last_to: None });
        // Exactly 40 + 50 + 60 + 2 * 10.
        assert_eq!(fit_crumbs(&[40.0, 50.0, 60.0], 10.0, 12.0, 170.0).first_shown, 0);
    }

    #[test]
    fn folds_from_the_left_and_keeps_current() {
        // Full trail is 170; folding one gives 12 + 10 + 50 + 10 + 60 = 142.
        let fit = fit_crumbs(&[40.0, 50.0, 60.0], 10.0, 12.0, 150.0);
        assert_eq!(fit, Fit { first_shown: 1, truncate_last_to: None });
        // Folding two gives 12 + 10 + 60 = 82.
        let fit = fit_crumbs(&[40.0, 50.0, 60.0], 10.0, 12.0, 100.0);
        assert_eq!(fit, Fit { first_shown: 2, truncate_last_to: None });
    }

    #[test]
    fn truncates_a_very_long_current_name() {
        let fit = fit_crumbs(&[40.0, 50.0, 300.0], 10.0, 12.0, 100.0);
        assert_eq!(fit, Fit { first_shown: 2, truncate_last_to: Some(78.0) });
        // A lone crumb has nothing to fold into.
        let fit = fit_crumbs(&[300.0], 10.0, 12.0, 100.0);
        assert_eq!(fit, Fit { first_shown: 0, truncate_last_to: Some(100.0) });
    }

    #[test]
    fn no_room_does_not_panic() {
        for available in [0.0, -5.0, f32::NAN] {
            let fit = fit_crumbs(&[40.0, 50.0], 10.0, 12.0, available);
            assert_eq!(fit.first_shown, 1);
            assert!(fit.truncate_last_to.is_none_or(|w| w >= 0.0));
        }
        assert_eq!(fit_crumbs(&[], 10.0, 12.0, 100.0), Fit { first_shown: 0, truncate_last_to: None });
    }
}
