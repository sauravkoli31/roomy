use eframe::egui::{pos2, vec2, Align2, Color32, CursorIcon, FontId, Grid, Rect, RichText, ScrollArea, Sense, Shape, Ui};

use crate::backend::analysis::stats::Stats;
use crate::backend::analysis::type_files::TypeFilter;
use crate::backend::filetype::Category;
use crate::ui::colors::CategoryColor;
use crate::ui::format::{format_count, format_files, format_size};
use crate::ui::theme;

/// The breakdown by type; returns the category or extension that was clicked.
pub fn show_types(ui: &mut Ui, stats: &Stats) -> Option<TypeFilter> {
    let mut clicked = None;
    let total = stats.total.max(1);
    ui.add_space(6.0);
    theme::section_label(ui, "By category");
    ui.add_space(4.0);

    // One stacked bar for the whole folder.
    let (bar, resp) = ui.allocate_exact_size(vec2(ui.available_width(), 34.0), Sense::click());
    let painter = ui.painter();
    let mut x = bar.min.x;
    let mut hovered = None;
    for (cat, bytes, files) in &stats.categories {
        let w = bar.width() * (*bytes as f64 / total as f64) as f32;
        let r = Rect::from_min_size(pos2(x, bar.min.y), vec2(w, bar.height()));
        painter.rect_filled(r, 0.0, cat.color());
        if w > 70.0 {
            painter.with_clip_rect(r.shrink(4.0)).text(r.center(), Align2::CENTER_CENTER, cat.label(), FontId::proportional(11.0), Color32::from_black_alpha(220));
        }
        if resp.hover_pos().is_some_and(|p| r.contains(p)) {
            hovered = Some((*cat, *bytes, *files));
            painter.rect_filled(r, 0.0, Color32::from_white_alpha(40));
        }
        x += w;
    }
    if let Some((cat, bytes, files)) = hovered {
        if resp.clicked() {
            clicked = Some(TypeFilter::Category(cat));
        }
        resp.on_hover_cursor(CursorIcon::PointingHand).on_hover_text_at_pointer(format!("{}\n{} in {}", cat.label(), format_size(bytes), format_files(files)));
    }

    ui.add_space(8.0);
    ui.columns(2, |cols| {
        theme::section_label(&mut cols[0], "Categories");
        cols[0].add_space(4.0);
        Grid::new("cats").striped(true).num_columns(4).spacing([12.0, 6.0]).show(&mut cols[0], |ui| {
            for title in ["Category", "Size", "Share", "Files"] {
                ui.label(RichText::new(title).font(theme::semibold(12.0)).color(theme::TEXT_3));
            }
            ui.end_row();
            for (cat, bytes, files) in &stats.categories {
                // The highlight is added first so that it sits behind the row's text.
                let highlight = ui.painter().add(Shape::Noop);
                let name = ui
                    .horizontal(|ui| {
                        let (r, _) = ui.allocate_exact_size(vec2(12.0, 12.0), Sense::hover());
                        ui.painter().rect_filled(r, 2.0, cat.color());
                        ui.label(cat.label());
                    })
                    .response;
                let size = ui.label(RichText::new(format_size(*bytes)).strong());
                ui.label(format!("{:.1}%", *bytes as f64 / total as f64 * 100.0));
                let count = ui.label(RichText::new(format_count(*files)).color(ui.visuals().weak_text_color()));
                let row = (name.rect | size.rect | count.rect).expand2(vec2(6.0, 3.0));
                let resp = ui.interact(row, ui.id().with(("category", *cat)), Sense::click()).on_hover_cursor(CursorIcon::PointingHand);
                if resp.hovered() {
                    ui.painter().set(highlight, Shape::rect_filled(row, 4.0, ui.visuals().widgets.hovered.weak_bg_fill));
                }
                if resp.clicked() {
                    clicked = Some(TypeFilter::Category(*cat));
                }
                ui.end_row();
            }
        });

        theme::section_label(&mut cols[1], "Extensions");
        cols[1].add_space(4.0);
        let (h, _) = cols[1].allocate_exact_size(vec2(cols[1].available_width(), 20.0), Sense::hover());
        let p = cols[1].painter();
        p.text(pos2(h.min.x, h.center().y), Align2::LEFT_CENTER, "Extension", theme::semibold(12.0), theme::TEXT_3);
        p.text(pos2(h.max.x - 100.0, h.center().y), Align2::RIGHT_CENTER, "Size", theme::semibold(12.0), theme::TEXT_3);
        p.text(pos2(h.max.x, h.center().y), Align2::RIGHT_CENTER, "Files", theme::semibold(12.0), theme::TEXT_3);
        ScrollArea::vertical().id_salt("exts").show(&mut cols[1], |ui| {
            let max = stats.extensions.first().map(|e| e.1).unwrap_or(1).max(1);
            for (ext, bytes, files) in stats.extensions.iter().take(300) {
                let (r, resp) = ui.allocate_exact_size(vec2(ui.available_width(), 20.0), Sense::click());
                let resp = resp.on_hover_cursor(CursorIcon::PointingHand);
                if resp.hovered() {
                    ui.painter().rect_filled(r, 4.0, ui.visuals().widgets.hovered.weak_bg_fill);
                }
                if resp.clicked() {
                    clicked = Some(TypeFilter::Extension(ext.clone()));
                }
                let p = ui.painter();
                let mut bar = Rect::from_min_size(pos2(r.min.x + 90.0, r.min.y + 4.0), vec2(r.width() - 280.0, 12.0));
                bar.set_width(bar.width() * (*bytes as f64 / max as f64) as f32);
                p.text(pos2(r.min.x, r.center().y), Align2::LEFT_CENTER, if ext.starts_with('(') { ext.clone() } else { format!(".{ext}") }, FontId::monospace(12.0), ui.visuals().strong_text_color());
                p.rect_filled(bar, 2.0, Category::of(&format!("x.{ext}"), false).color());
                p.text(pos2(r.max.x - 100.0, r.center().y), Align2::RIGHT_CENTER, format_size(*bytes), FontId::proportional(12.0), ui.visuals().text_color());
                p.text(pos2(r.max.x, r.center().y), Align2::RIGHT_CENTER, format_files(*files), FontId::proportional(11.0), ui.visuals().weak_text_color());
            }
        });
    });
    clicked
}
