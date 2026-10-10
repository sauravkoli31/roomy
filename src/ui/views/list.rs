//! TreeSize-style expandable outline with size bars.

use std::collections::HashSet;

use eframe::egui::{pos2, vec2, Align2, Color32, FontId, Rect, ScrollArea, Sense, Shape, Stroke, Ui};

use super::{Interaction, LocView};
use crate::backend::filetype::Category;
use crate::backend::loc::LocResult;
use crate::backend::model::Node;
use crate::ui::colors::CategoryColor;
use crate::ui::format::{cell_text, format_count, format_date, format_size};
use crate::ui::theme::{draw_icon, Icon};

const ROW_H: f32 = 22.0;
const INDENT: f32 = 16.0;
/// Larger directories show their biggest children followed by a summary row.
const MAX_CHILDREN: usize = 300;
const COLS: [(&str, f32); 5] = [("Size", 90.0), ("% of parent", 150.0), ("Files", 80.0), ("Lines of code", 100.0), ("Modified", 90.0)];

struct Row {
    path: Vec<usize>,
    depth: usize,
    /// Summary row: (hidden item count, hidden bytes).
    more: Option<(usize, u64)>,
}

/// `base` is the absolute path of `node`; `expanded` stores absolute paths, `selected` is relative.
#[allow(clippy::too_many_arguments)]
pub fn show(
    ui: &mut Ui,
    node: &Node,
    base: &[usize],
    expanded: &mut HashSet<Vec<usize>>,
    selected: Option<&[usize]>,
    loc: Option<LocView>,
    out: &mut Interaction,
) {
    let mut rows = Vec::new();
    flatten(node, &mut Vec::new(), 0, base, expanded, &mut rows);

    let fixed: f32 = COLS.iter().map(|c| c.1).sum();
    let header_font = FontId::proportional(12.0);
    let (hrect, _) = ui.allocate_exact_size(vec2(ui.available_width(), ROW_H), Sense::hover());
    let painter = ui.painter();
    painter.rect_filled(hrect, 0.0, ui.visuals().faint_bg_color);
    painter.text(pos2(hrect.min.x + 8.0, hrect.center().y), Align2::LEFT_CENTER, "Name", header_font.clone(), ui.visuals().strong_text_color());
    let mut x = hrect.max.x - fixed;
    for (title, w) in COLS {
        painter.text(pos2(x + w - 8.0, hrect.center().y), Align2::RIGHT_CENTER, title, header_font.clone(), ui.visuals().strong_text_color());
        x += w;
    }

    // show_rows reads item_spacing from this ui, so zero it before the call, not inside.
    ui.scope(|ui| {
        ui.spacing_mut().item_spacing.y = 0.0;
        ScrollArea::vertical().auto_shrink(false).show_rows(ui, ROW_H, rows.len(), |ui, range| {
            for idx in range {
                let row = &rows[idx];
                let (rect, mut resp) = ui.allocate_exact_size(vec2(ui.available_width(), ROW_H), Sense::click());
                let painter = ui.painter_at(rect);
                let visuals = ui.visuals();
                let is_selected = row.more.is_none() && selected == Some(row.path.as_slice());

                if is_selected {
                    painter.rect_filled(rect, 0.0, visuals.selection.bg_fill);
                } else if resp.hovered() {
                    painter.rect_filled(rect, 0.0, visuals.widgets.hovered.weak_bg_fill);
                } else if idx % 2 == 1 {
                    painter.rect_filled(rect, 0.0, visuals.faint_bg_color);
                }

                let parent = node.get(&row.path[..row.path.len().saturating_sub(1)]).unwrap_or(node);
                let indent = rect.min.x + 6.0 + row.depth as f32 * INDENT;
                let name_right = rect.max.x - fixed - 4.0;
                let text = visuals.text_color();

                if let Some((count, bytes)) = row.more {
                    painter.text(pos2(indent + 30.0, rect.center().y), Align2::LEFT_CENTER, format!("… {} more items", format_count(count as u64)), FontId::proportional(12.0), visuals.weak_text_color());
                    draw_columns(&painter, rect, fixed, None, bytes, parent.size, None, None, visuals.weak_text_color());
                    continue;
                }
                let Some(n) = node.get(&row.path) else { continue };

                let mut abs = base.to_vec();
                abs.extend_from_slice(&row.path);
                let open = expanded.contains(&abs);
                if n.is_dir && !n.children.is_empty() {
                    let c = pos2(indent + 6.0, rect.center().y);
                    let pts = if open {
                        vec![c + vec2(-4.0, -2.5), c + vec2(4.0, -2.5), c + vec2(0.0, 3.5)]
                    } else {
                        vec![c + vec2(-2.5, -4.0), c + vec2(3.5, 0.0), c + vec2(-2.5, 4.0)]
                    };
                    painter.add(Shape::convex_polygon(pts, visuals.weak_text_color(), Stroke::NONE));
                }
                let icon = Rect::from_center_size(pos2(indent + 20.0, rect.center().y), vec2(14.0, 14.0));
                if n.is_dir {
                    draw_icon(&painter, icon, Icon::FolderSolid, Category::of(&n.name, n.is_dir).color());
                } else {
                    draw_icon(&painter, icon, Icon::File, Category::of(&n.name, n.is_dir).color());
                }
                let name_clip = Rect::from_min_max(pos2(indent + 30.0, rect.min.y), pos2(name_right, rect.max.y));
                let name_rect = painter.with_clip_rect(name_clip).text(
                    pos2(name_clip.min.x, rect.center().y),
                    Align2::LEFT_CENTER,
                    &n.name,
                    FontId::proportional(13.0),
                    if n.is_dir { visuals.strong_text_color() } else { text },
                );
                let repo = loc.and_then(|l| l.get(&row.path));
                if let Some((kind, result)) = repo {
                    if name_rect.max.x + 46.0 < name_right {
                        super::badge(&painter, pos2(name_rect.max.x + 6.0, 0.0), rect.center().y, kind);
                    }
                    if let LocResult::Failed(reason) = result {
                        resp = resp.on_hover_text(reason);
                    }
                }
                let code = match repo {
                    Some((_, result)) => Some((cell_text(Some(result)), matches!(result, LocResult::Counted(_)))),
                    None => loc.and_then(|l| l.lines(&row.path)).map(|n| (format_count(n), true)),
                };
                draw_columns(&painter, rect, fixed, code, n.size, parent.size, Some(n.files), Some(n.modified), text);

                if resp.double_clicked() && n.is_dir {
                    out.enter = Some(row.path.clone());
                } else if resp.clicked() {
                    out.selected = Some(row.path.clone());
                    if n.is_dir && !n.children.is_empty() && !expanded.remove(&abs) {
                        expanded.insert(abs);
                    }
                }
                if resp.hovered() {
                    out.hovered = Some(row.path.clone());
                }
            }
        });
    });
}

#[allow(clippy::too_many_arguments)]
fn draw_columns(
    painter: &eframe::egui::Painter,
    rect: Rect,
    fixed: f32,
    code: Option<(String, bool)>,
    size: u64,
    parent: u64,
    files: Option<u64>,
    modified: Option<i64>,
    text: Color32,
) {
    let font = FontId::monospace(12.0);
    let mut x = rect.max.x - fixed;
    let y = rect.center().y;

    let w = COLS[0].1;
    painter.text(pos2(x + w - 8.0, y), Align2::RIGHT_CENTER, format_size(size), font.clone(), text);
    x += w;

    let w = COLS[1].1;
    let frac = (size as f64 / parent.max(1) as f64) as f32;
    let track = Rect::from_min_size(pos2(x + 8.0, y - 5.0), vec2(w - 64.0, 10.0));
    painter.rect_filled(track, 2.0, crate::ui::theme::RAISED);
    let mut bar = track;
    bar.set_width(track.width() * frac.clamp(0.0, 1.0));
    painter.rect_filled(bar, 2.0, crate::ui::theme::ACCENT);
    painter.text(pos2(x + w - 8.0, y), Align2::RIGHT_CENTER, format!("{:.1}%", frac * 100.0), font.clone(), text);
    x += w;

    let w = COLS[2].1;
    if let Some(f) = files {
        painter.text(pos2(x + w - 8.0, y), Align2::RIGHT_CENTER, format_count(f), font.clone(), text);
    }
    x += w;

    let w = COLS[3].1;
    if let Some((cell, counted)) = code {
        let color = if counted { text } else { crate::ui::theme::TEXT_4 };
        painter.text(pos2(x + w - 8.0, y), Align2::RIGHT_CENTER, cell, font.clone(), color);
    }
    x += w;

    let w = COLS[4].1;
    if let Some(m) = modified {
        painter.text(pos2(x + w - 8.0, y), Align2::RIGHT_CENTER, format_date(m), font, text);
    }
}

fn flatten(node: &Node, path: &mut Vec<usize>, depth: usize, base: &[usize], expanded: &HashSet<Vec<usize>>, rows: &mut Vec<Row>) {
    for (i, child) in node.children.iter().enumerate().take(MAX_CHILDREN) {
        path.push(i);
        rows.push(Row { path: path.clone(), depth, more: None });
        if child.is_dir {
            let mut abs = base.to_vec();
            abs.extend_from_slice(path);
            if expanded.contains(&abs) {
                flatten(child, path, depth + 1, base, expanded, rows);
            }
        }
        path.pop();
    }
    if node.children.len() > MAX_CHILDREN {
        let hidden = &node.children[MAX_CHILDREN..];
        let mut p = path.clone();
        p.push(MAX_CHILDREN);
        rows.push(Row { path: p, depth, more: Some((hidden.len(), hidden.iter().map(|c| c.size).sum())) });
    }
}
