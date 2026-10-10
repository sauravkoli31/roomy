use eframe::egui::{pos2, vec2, Align2, FontId, Rect, RichText, ScrollArea, Sense, Ui};

use super::Interaction;
use crate::backend::filetype::Category;
use crate::backend::model::Node;
use crate::ui::colors::CategoryColor;
use crate::ui::format::{format_date, format_size};

/// A ranked list of items below `node` (largest files, search results).
pub fn show_path_list(ui: &mut Ui, node: &Node, title: &str, items: &[(Vec<usize>, u64)], selected: Option<&[usize]>, out: &mut Interaction) {
    ui.add_space(6.0);
    ui.heading(title);
    ui.add_space(4.0);
    if items.is_empty() {
        ui.label(RichText::new("Nothing found.").color(crate::ui::theme::TEXT_3));
        return;
    }
    let max = items.first().map(|f| f.1).unwrap_or(1).max(1);
    // show_rows reads item_spacing from this ui, so zero it before the call, not inside.
    ui.scope(|ui| {
        ui.spacing_mut().item_spacing.y = 0.0;
        ScrollArea::vertical().auto_shrink(false).show_rows(ui, 26.0, items.len(), |ui, range| {
            for i in range {
                let (path, bytes) = &items[i];
                let (r, resp) = ui.allocate_exact_size(vec2(ui.available_width(), 26.0), Sense::click());
                let Some(n) = node.get(path) else { continue };
                let p = ui.painter_at(r);
                let v = ui.visuals();
                if selected == Some(path.as_slice()) {
                    p.rect_filled(r, 4, v.selection.bg_fill);
                } else if resp.hovered() {
                    p.rect_filled(r, 4, v.widgets.hovered.weak_bg_fill);
                } else if i % 2 == 1 {
                    p.rect_filled(r, 0, v.faint_bg_color);
                }
                let bar = Rect::from_min_size(pos2(r.max.x - 300.0, r.min.y + 9.0), vec2(120.0 * (*bytes as f64 / max as f64) as f32, 8.0));
                p.rect_filled(bar, 2, Category::of(&n.name, n.is_dir).color());
                let mut cur = node;
                let full: Vec<&str> = path.iter().filter_map(|&k| { cur = cur.children.get(k)?; Some(cur.name.as_str()) }).collect();
                let clip = Rect::from_min_max(pos2(r.min.x + 10.0, r.min.y), pos2(r.max.x - 310.0, r.max.y));
                let (parent, name) = full.split_at(full.len() - 1);
                let prefix = if parent.is_empty() { String::new() } else { format!("{}/", parent.join("/")) };
                let galley = p.layout_no_wrap(prefix, crate::ui::theme::regular(12.5), v.weak_text_color());
                let w = galley.size().x;
                p.with_clip_rect(clip).galley(pos2(clip.min.x, r.center().y - galley.size().y / 2.0), galley, v.weak_text_color());
                p.with_clip_rect(clip).text(pos2(clip.min.x + w, r.center().y), Align2::LEFT_CENTER, name[0], crate::ui::theme::medium(12.5), v.text_color());
                p.text(pos2(r.max.x - 100.0, r.center().y), Align2::RIGHT_CENTER, format_size(*bytes), FontId::monospace(12.0), v.strong_text_color());
                p.text(pos2(r.max.x - 10.0, r.center().y), Align2::RIGHT_CENTER, format_date(n.modified), FontId::monospace(11.0), v.weak_text_color());
                if resp.double_clicked() {
                    let target = if n.is_dir { path.clone() } else { path[..path.len() - 1].to_vec() };
                    if !target.is_empty() {
                        out.enter = Some(target);
                    }
                } else if resp.clicked() {
                    out.selected = Some(path.clone());
                }
                if resp.hovered() {
                    out.hovered = Some(path.clone());
                }
            }
        });
    });
}
