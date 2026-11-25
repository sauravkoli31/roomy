//! TreeSize-style expandable outline with size bars.

use std::collections::HashSet;

use eframe::egui::{pos2, vec2, Align2, Color32, CursorIcon, FontId, Rect, ScrollArea, Sense, Shape, Stroke, Ui};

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
/// Title, width and the sort a click selects. "% of parent" orders like Size, and the arrow shows on Size.
const COLS: [(&str, f32, OutlineKey); 5] = [
    ("Size", 90.0, OutlineKey::Size),
    ("% of parent", 150.0, OutlineKey::Size),
    ("Files", 80.0, OutlineKey::Files),
    ("Lines of code", 100.0, OutlineKey::Lines),
    ("Modified", 90.0, OutlineKey::Modified),
];

#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub enum OutlineKey {
    Name,
    Size,
    Files,
    Lines,
    Modified,
}

/// How the Outline orders the children of every expanded folder.
#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub struct OutlineSort {
    pub key: OutlineKey,
    pub desc: bool,
}

impl Default for OutlineSort {
    fn default() -> Self {
        Self { key: OutlineKey::Size, desc: true }
    }
}

impl OutlineSort {
    /// The sort after clicking a header: the active key reverses, a new one starts in its natural direction.
    pub fn click(self, key: OutlineKey) -> Self {
        if self.key == key {
            Self { key, desc: !self.desc }
        } else {
            Self { key, desc: key != OutlineKey::Name }
        }
    }
}

/// Child indices of `node` in display order. `lines` gives a child's code lines; children without
/// any always come last. Ties fall back to size (largest first), then name.
fn sorted_children(node: &Node, sort: OutlineSort, lines: impl Fn(usize) -> Option<u64>) -> Vec<usize> {
    use std::cmp::Ordering;
    let mut order: Vec<usize> = (0..node.children.len()).collect();
    let lines: Vec<Option<u64>> = order.iter().map(|&i| lines(i)).collect();
    let name = |i: usize| node.children[i].name.to_lowercase();
    order.sort_by(|&a, &b| {
        let (ca, cb) = (&node.children[a], &node.children[b]);
        let ord = match sort.key {
            OutlineKey::Name => name(a).cmp(&name(b)),
            OutlineKey::Size => ca.size.cmp(&cb.size),
            OutlineKey::Files => ca.files.cmp(&cb.files),
            OutlineKey::Modified => ca.modified.cmp(&cb.modified),
            OutlineKey::Lines => match (lines[a], lines[b]) {
                (Some(x), Some(y)) => x.cmp(&y),
                (Some(_), None) => return Ordering::Less,
                (None, Some(_)) => return Ordering::Greater,
                (None, None) => Ordering::Equal,
            },
        };
        let ord = if sort.desc { ord.reverse() } else { ord };
        ord.then_with(|| cb.size.cmp(&ca.size)).then_with(|| name(a).cmp(&name(b)))
    });
    order
}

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
    sort: &mut OutlineSort,
    out: &mut Interaction,
) {
    let fixed: f32 = COLS.iter().map(|c| c.1).sum();
    let (hrect, _) = ui.allocate_exact_size(vec2(ui.available_width(), ROW_H), Sense::hover());
    ui.painter().rect_filled(hrect, 0.0, ui.visuals().faint_bg_color);
    let mut clicked = None;
    let mut header = |ui: &mut Ui, r: Rect, title: &str, key: OutlineKey, left: bool| {
        let resp = ui.interact(r, ui.id().with(("outline-header", title)), Sense::click()).on_hover_cursor(CursorIcon::PointingHand);
        let arrow = match (sort.key == key && title != "% of parent", sort.desc) {
            (true, true) => " ↓",
            (true, false) => " ↑",
            _ => "",
        };
        let color = if resp.hovered() { crate::ui::theme::TEXT } else { crate::ui::theme::TEXT_3 };
        let (x, align) = if left { (r.min.x + 8.0, Align2::LEFT_CENTER) } else { (r.max.x - 8.0, Align2::RIGHT_CENTER) };
        ui.painter().text(pos2(x, r.center().y), align, format!("{title}{arrow}"), crate::ui::theme::semibold(12.0), color);
        if resp.clicked() {
            clicked = Some(key);
        }
    };
    header(ui, Rect::from_min_max(hrect.min, pos2(hrect.max.x - fixed, hrect.max.y)), "Name", OutlineKey::Name, true);
    let mut x = hrect.max.x - fixed;
    for (title, w, key) in COLS {
        header(ui, Rect::from_min_size(pos2(x, hrect.min.y), vec2(w, hrect.height())), title, key, false);
        x += w;
    }
    if let Some(key) = clicked {
        *sort = sort.click(key);
    }

    let mut rows = Vec::new();
    flatten(node, &mut Vec::new(), 0, base, expanded, *sort, loc, &mut rows);
    let more_word = if *sort == OutlineSort::default() { "smaller" } else { "more" };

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
                    painter.text(pos2(indent + 30.0, rect.center().y), Align2::LEFT_CENTER, format!("… {} {more_word} items", format_count(count as u64)), FontId::proportional(12.0), visuals.weak_text_color());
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
                draw_columns(&painter, rect, fixed, code, n.size, parent.size, Some(n.files.into()), Some(n.modified), text);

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

/// Code lines of the item at `rel`: a repo root's counted total, else what the repo's line map holds.
fn item_lines(loc: Option<LocView>, rel: &[usize]) -> Option<u64> {
    let loc = loc?;
    match loc.get(rel) {
        Some((_, LocResult::Counted(s))) => Some(s.total.code),
        Some(_) => None,
        None => loc.lines(rel),
    }
}

#[allow(clippy::too_many_arguments)]
fn flatten(node: &Node, path: &mut Vec<usize>, depth: usize, base: &[usize], expanded: &HashSet<Vec<usize>>, sort: OutlineSort, loc: Option<LocView>, rows: &mut Vec<Row>) {
    let order = sorted_children(node, sort, |i| item_lines(loc, &[path.as_slice(), &[i]].concat()));
    for &i in order.iter().take(MAX_CHILDREN) {
        let child = &node.children[i];
        path.push(i);
        rows.push(Row { path: path.clone(), depth, more: None });
        if child.is_dir {
            let mut abs = base.to_vec();
            abs.extend_from_slice(path);
            if expanded.contains(&abs) {
                flatten(child, path, depth + 1, base, expanded, sort, loc, rows);
            }
        }
        path.pop();
    }
    if node.children.len() > MAX_CHILDREN {
        let hidden = &order[MAX_CHILDREN..];
        let mut p = path.clone();
        p.push(hidden[0]);
        rows.push(Row { path: p, depth, more: Some((hidden.len(), hidden.iter().map(|&i| node.children[i].size).sum())) });
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn dir(children: Vec<Node>) -> Node {
        Node { name: "root".into(), size: 0, files: 0, is_dir: true, modified: 0, children: children.into() }
    }

    /// name, size, files, modified, lines
    fn sample() -> (Node, Vec<Option<u64>>) {
        let mk = |name: &str, size: u64, files: u32, modified: i64| Node { name: name.into(), size, files, is_dir: false, modified, children: Box::default() };
        let node = dir(vec![mk("b", 50, 5, 300), mk("A", 90, 1, 100), mk("c", 70, 9, 200), mk("d", 10, 3, 400)]);
        (node, vec![Some(7), None, Some(30), Some(7)])
    }

    fn order(sort: OutlineSort) -> Vec<usize> {
        let (node, lines) = sample();
        sorted_children(&node, sort, |i| lines[i])
    }

    fn s(key: OutlineKey, desc: bool) -> OutlineSort {
        OutlineSort { key, desc }
    }

    #[test]
    fn default_is_size_descending() {
        assert_eq!(OutlineSort::default(), s(OutlineKey::Size, true));
        assert_eq!(order(OutlineSort::default()), vec![1, 2, 0, 3]);
    }

    #[test]
    fn name_is_case_insensitive() {
        assert_eq!(order(s(OutlineKey::Name, false)), vec![1, 0, 2, 3]);
        assert_eq!(order(s(OutlineKey::Name, true)), vec![3, 2, 0, 1]);
    }

    #[test]
    fn size_files_and_modified_both_directions() {
        assert_eq!(order(s(OutlineKey::Size, false)), vec![3, 0, 2, 1]);
        assert_eq!(order(s(OutlineKey::Files, true)), vec![2, 0, 3, 1]);
        assert_eq!(order(s(OutlineKey::Files, false)), vec![1, 3, 0, 2]);
        assert_eq!(order(s(OutlineKey::Modified, true)), vec![3, 0, 2, 1]);
        assert_eq!(order(s(OutlineKey::Modified, false)), vec![1, 2, 0, 3]);
    }

    #[test]
    fn missing_lines_come_last_in_both_directions() {
        // 30 lines, then the two 7s by size (50 before 10), then the uncounted one.
        assert_eq!(order(s(OutlineKey::Lines, true)), vec![2, 0, 3, 1]);
        // Ascending: the 7s (ties by size descending), then 30, still uncounted last.
        assert_eq!(order(s(OutlineKey::Lines, false)), vec![0, 3, 2, 1]);
    }

    #[test]
    fn ties_break_by_size_then_name() {
        let mk = |name: &str, size: u64| Node { name: name.into(), size, files: 1, is_dir: false, modified: 5, children: Box::default() };
        let node = dir(vec![mk("z", 1), mk("b", 2), mk("a", 2)]);
        assert_eq!(sorted_children(&node, s(OutlineKey::Modified, true), |_| None), vec![2, 1, 0]);
        assert_eq!(sorted_children(&node, s(OutlineKey::Modified, false), |_| None), vec![2, 1, 0]);
    }

    #[test]
    fn clicking_a_header() {
        let d = OutlineSort::default();
        assert_eq!(d.click(OutlineKey::Size), s(OutlineKey::Size, false));
        assert_eq!(d.click(OutlineKey::Name), s(OutlineKey::Name, false));
        assert_eq!(d.click(OutlineKey::Lines), s(OutlineKey::Lines, true));
        assert_eq!(d.click(OutlineKey::Name).click(OutlineKey::Name), s(OutlineKey::Name, true));
    }
}
