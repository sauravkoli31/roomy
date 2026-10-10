use eframe::egui::{self, pos2, vec2, Align, Align2, Layout, Rect, RichText, Sense, Ui};

use super::{display_name, tilde, App};
use crate::backend::loc;
use crate::backend::platform::{reveal, reveal_label};
use crate::ui::colors::language_color;
use crate::ui::format::{format_count, format_date_long, format_size, kind_label, lines_of_code};
use crate::ui::theme;
use crate::ui::views::LocView;

impl App {
    pub(super) fn inspector(&mut self, ui: &mut Ui) {
        let target = self.selected().map(<[usize]>::to_vec).filter(|p| self.node(p).is_some()).unwrap_or_else(|| self.nav().to_vec());
        let Some(n) = self.node(&target) else { return };
        let is_current = target == self.nav();
        let path = self.full_path(&target);
        let parent = if target.is_empty() { None } else { self.node(&target[..target.len() - 1]) };
        let mut select = None;
        let repo = self.s().and_then(|s| s.loc.as_ref()).and_then(|s| Some((*s.kinds.get(&target)?, s.results.get(&target)?)));
        let lines = self.s().and_then(|s| s.loc.as_ref()).and_then(|s| LocView { results: &s.results, kinds: &s.kinds, lines: &s.lines, base: &[] }.lines(&target));

        ui.spacing_mut().item_spacing.y = 4.0;
        theme::section_label(ui, if is_current { "Current folder" } else { "Selected" });
        let name = display_name(n, self.root_path(), target.is_empty());
        ui.add(egui::Label::new(RichText::new(name).font(theme::semibold(18.0)).color(theme::TEXT)).wrap());
        ui.add(egui::Label::new(RichText::new(tilde(&path)).font(theme::mono(12.0)).color(theme::TEXT_3)).wrap());
        ui.add_space(12.0);

        ui.horizontal_wrapped(|ui| {
            ui.label(RichText::new(format_size(n.size)).font(theme::semibold(32.0)).color(theme::TEXT));
            if let Some(p) = parent {
                let pct = n.size as f64 / p.size.max(1) as f64 * 100.0;
                let pname = display_name(p, self.root_path(), target.len() == 1);
                ui.label(RichText::new(format!("{pct:.1}% of {pname}")).color(theme::TEXT_3));
            }
        });
        ui.add_space(12.0);

        // 2×2 stat grid.
        let volume = self.volumes.iter().filter(|v| self.root_path().starts_with(&v.mount)).max_by_key(|v| v.mount.as_os_str().len());
        let used = volume.map(|v| v.total.saturating_sub(v.available)).unwrap_or(0);
        let cells = [
            ("Files", format_count(n.files)),
            ("Modified", format_date_long(n.modified)),
            ("Of used disk", if used > 0 { format!("{:.1}%", n.size as f64 / used as f64 * 100.0) } else { "—".into() }),
            ("Kind", kind_label(&n.name, n.is_dir)),
        ];
        let w = ui.available_width();
        let (grid, _) = ui.allocate_exact_size(vec2(w, 104.0), Sense::hover());
        ui.painter().rect_filled(grid, 8, theme::RAISED);
        for (i, (label, value)) in cells.iter().enumerate() {
            let (cx, cy) = ((i % 2) as f32, (i / 2) as f32);
            let cell = Rect::from_min_size(grid.min + vec2(cx * (w / 2.0 + 0.5), cy * 52.5), vec2(w / 2.0 - 0.5, 51.5));
            let radius = egui::CornerRadius {
                nw: if i == 0 { 8 } else { 0 },
                ne: if i == 1 { 8 } else { 0 },
                sw: if i == 2 { 8 } else { 0 },
                se: if i == 3 { 8 } else { 0 },
            };
            ui.painter().rect_filled(cell, radius, theme::CARD);
            ui.painter().text(cell.min + vec2(10.0, 10.0), Align2::LEFT_TOP, *label, theme::regular(11.0), theme::TEXT_3);
            let font = if *label == "Kind" { theme::medium(13.0) } else { theme::mono(13.0) };
            ui.painter().with_clip_rect(cell.shrink(4.0)).text(cell.min + vec2(10.0, 27.0), Align2::LEFT_TOP, value, font, theme::TEXT);
        }

        if let Some((_, result)) = repo {
            ui.add_space(18.0);
            theme::section_label(ui, "Code");
            ui.add_space(4.0);
            code_section(ui, result);
        } else if let Some(lines) = lines {
            ui.add_space(18.0);
            theme::section_label(ui, "Code");
            ui.add_space(4.0);
            ui.label(RichText::new(lines_of_code(lines)).font(theme::semibold(20.0)).color(theme::TEXT));
        }

        if n.is_dir && !n.children.is_empty() {
            ui.add_space(18.0);
            theme::section_label(ui, "Largest inside");
            ui.add_space(4.0);
            let max = n.children[0].size.max(1);
            for (i, child) in n.children.iter().take(if repo.is_some() { 4 } else { 6 }).enumerate() {
                let (r, resp) = ui.allocate_exact_size(vec2(ui.available_width(), 30.0), Sense::click());
                if resp.hovered() {
                    ui.painter().rect_filled(r.expand2(vec2(6.0, 0.0)), 5, theme::CONTROL);
                }
                let clip = Rect::from_min_max(r.min, pos2(r.max.x - 70.0, r.min.y + 18.0));
                ui.painter().with_clip_rect(clip).text(r.min + vec2(0.0, 2.0), Align2::LEFT_TOP, &child.name, theme::regular(13.0), theme::TEXT);
                ui.painter().text(pos2(r.max.x, r.min.y + 2.0), Align2::RIGHT_TOP, format_size(child.size), theme::mono(12.0), theme::TEXT_2);
                let track = Rect::from_min_size(pos2(r.min.x, r.min.y + 21.0), vec2(r.width(), 4.0));
                theme::meter(ui.painter(), track, child.size as f32 / max as f32, theme::PALETTE[i % theme::PALETTE.len()]);
                if resp.clicked() {
                    select = Some([target.as_slice(), &[i]].concat());
                }
            }
        }

        ui.with_layout(Layout::bottom_up(Align::Min), |ui| {
            ui.horizontal(|ui| {
                let w = (ui.available_width() - 8.0) / 2.0;
                if theme::primary_button(ui, reveal_label(), vec2(w, 34.0)).on_hover_text(path.display().to_string()).clicked() {
                    reveal(&path);
                }
                if theme::secondary_button(ui, "Copy Path", vec2(w, 34.0)).clicked() {
                    ui.ctx().copy_text(path.display().to_string());
                }
            });
        });

        if let Some(s) = select {
            self.set_selected(s);
        }
    }
}

// ── Details panel: lines of code ──────────────────────────────────────────

fn code_section(ui: &mut Ui, result: &loc::LocResult) {
    match result {
        loc::LocResult::Pending => {
            ui.horizontal(|ui| {
                ui.add(egui::Spinner::new().size(12.0).color(theme::TEXT_3));
                ui.label(RichText::new("Counting lines of code…").color(theme::TEXT_3));
            });
        }
        loc::LocResult::Failed(reason) => {
            ui.add(egui::Label::new(RichText::new(format!("Couldn't count: {reason}")).color(theme::WARN)).wrap());
        }
        loc::LocResult::Counted(s) => {
            ui.label(RichText::new(format!("{} lines", format_count(s.total.code))).font(theme::semibold(20.0)).color(theme::TEXT));
            let mut detail = format!(
                "{} source files · {} comments · {} blank",
                format_count(s.total.files),
                format_count(s.total.comments),
                format_count(s.total.blanks)
            );
            if s.other.code > 0 {
                detail.push_str(&format!(" · {} lines of data & docs", format_count(s.other.code)));
            }
            ui.add(egui::Label::new(RichText::new(detail).size(11.5).color(theme::TEXT_3)).wrap());
            if s.languages.is_empty() {
                return;
            }
            ui.add_space(6.0);

            // Stacked bar: top 5 languages; the remainder shows as the track colour ("Other").
            let (bar, _) = ui.allocate_exact_size(vec2(ui.available_width(), 8.0), Sense::hover());
            ui.painter().rect_filled(bar, 4, theme::RAISED);
            let total = s.total.code.max(1) as f32;
            let mut x = bar.min.x;
            for (name, c) in s.languages.iter().take(5) {
                let w = bar.width() * c.code as f32 / total;
                ui.painter().rect_filled(Rect::from_min_size(pos2(x, bar.min.y), vec2(w, bar.height())), 0, language_color(name));
                x += w;
            }
            ui.add_space(6.0);

            for (name, c) in s.languages.iter().take(6) {
                ui.horizontal(|ui| {
                    let (sw, _) = ui.allocate_exact_size(vec2(8.0, 8.0), Sense::hover());
                    ui.painter().rect_filled(sw, 2, language_color(name));
                    ui.label(RichText::new(name).color(theme::TEXT));
                    ui.with_layout(Layout::right_to_left(Align::Center), |ui| {
                        ui.label(RichText::new(format!("{:.0}%", c.code as f32 / total * 100.0)).font(theme::mono(11.0)).color(theme::TEXT_3));
                        ui.label(RichText::new(format_count(c.code)).font(theme::mono(12.0)).color(theme::TEXT_2));
                    });
                });
            }
        }
    }
}
