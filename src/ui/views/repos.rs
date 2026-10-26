//! Every git repo in the scan, sortable by name, lines of code or size.

use eframe::egui::{pos2, vec2, Align2, Color32, Rect, RichText, ScrollArea, Sense, Stroke, StrokeKind, Ui};

use super::elide::elide_all;
use crate::backend::loc::{LocResult, RepoKind};
use crate::ui::format::{cell_text, format_size, top_languages};
use crate::ui::theme;

#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub enum SortKey {
    Name,
    Lines,
    Size,
}

#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub struct Sort {
    pub key: SortKey,
    pub desc: bool,
}

impl Default for Sort {
    fn default() -> Self {
        Self { key: SortKey::Lines, desc: true }
    }
}

const ROW: f32 = 32.0;

pub struct Row<'a> {
    /// Absolute index path.
    pub path: Vec<usize>,
    /// Path relative to the scan root, e.g. `mocku/.worktrees/codex-117`.
    pub name: String,
    pub kind: RepoKind,
    pub size: u64,
    pub result: Option<&'a LocResult>,
}

pub enum Action {
    Select(Vec<usize>),
    Open(Vec<usize>),
}

fn lines(r: &Row) -> Option<u64> {
    match r.result {
        Some(LocResult::Counted(s)) => Some(s.total.code),
        _ => None,
    }
}

/// Uncounted repos always sort after counted ones when sorting by lines.
pub fn sort_rows(rows: &mut [Row], sort: Sort) {
    rows.sort_by(|a, b| {
        let ord = match sort.key {
            SortKey::Name => a.name.to_lowercase().cmp(&b.name.to_lowercase()),
            SortKey::Size => a.size.cmp(&b.size),
            SortKey::Lines => match (lines(a), lines(b)) {
                (Some(x), Some(y)) => x.cmp(&y),
                (Some(_), None) => return std::cmp::Ordering::Less,
                (None, Some(_)) => return std::cmp::Ordering::Greater,
                (None, None) => std::cmp::Ordering::Equal,
            },
        };
        if sort.desc {
            ord.reverse()
        } else {
            ord
        }
    });
}

const COLS: [(&str, f32, Option<SortKey>); 4] = [
    ("", 150.0, None),
    ("Lines of code", 110.0, Some(SortKey::Lines)),
    ("Languages", 220.0, None),
    ("Size", 100.0, Some(SortKey::Size)),
];

pub fn show(ui: &mut Ui, rows: &[Row], sort: &mut Sort, selected: Option<&[usize]>) -> Option<Action> {
    ui.add_space(6.0);
    let noun = if rows.len() == 1 { "repository" } else { "repositories" };
    ui.heading(format!("{} git {noun}", rows.len()));
    ui.add_space(4.0);
    if rows.is_empty() {
        ui.label(RichText::new("No git repositories in this folder").color(theme::TEXT_3));
        return None;
    }

    let fixed: f32 = COLS.iter().map(|c| c.1).sum::<f32>() + 8.0;
    let most_lines = rows.iter().filter_map(lines).max().unwrap_or(1).max(1);
    let mut action = None;

    // Header with clickable sort columns.
    let (hrect, _) = ui.allocate_exact_size(vec2(ui.available_width(), 24.0), Sense::hover());
    ui.painter().rect_filled(hrect, 0, ui.visuals().faint_bg_color);
    let mut header = |ui: &mut Ui, r: Rect, title: &str, key: Option<SortKey>, align: Align2| {
        let sense = if key.is_some() { Sense::click() } else { Sense::hover() };
        let resp = ui.interact(r, ui.id().with(("repos-header", title)), sense);
        let arrow = match key {
            Some(k) if k == sort.key => {
                if sort.desc {
                    " ↓"
                } else {
                    " ↑"
                }
            }
            _ => "",
        };
        let color = if resp.hovered() && key.is_some() { theme::TEXT } else { theme::TEXT_3 };
        let x = if align == Align2::LEFT_CENTER { r.min.x + 10.0 } else { r.max.x - 8.0 };
        ui.painter().text(pos2(x, r.center().y), align, format!("{title}{arrow}"), theme::semibold(12.0), color);
        if let (true, Some(k)) = (resp.clicked(), key) {
            *sort = if sort.key == k { Sort { key: k, desc: !sort.desc } } else { Sort { key: k, desc: k != SortKey::Name } };
        }
    };
    let name_col = Rect::from_min_max(hrect.min, pos2(hrect.max.x - fixed, hrect.max.y));
    header(ui, name_col, "Repository", Some(SortKey::Name), Align2::LEFT_CENTER);
    let mut x = hrect.max.x - fixed;
    for (title, w, key) in COLS {
        let align = if key.is_none() { Align2::LEFT_CENTER } else { Align2::RIGHT_CENTER };
        header(ui, Rect::from_min_size(pos2(x, hrect.min.y), vec2(w, hrect.height())), title, key, align);
        x += w;
    }

    ScrollArea::vertical().auto_shrink(false).show_rows(ui, ROW, rows.len(), |ui, range| {
        ui.spacing_mut().item_spacing.y = 0.0;
        // Elide the visible names together so near-identical worktrees stay distinguishable.
        let parts: Vec<Vec<&str>> = range.clone().map(|i| rows[i].name.split('/').collect()).collect();
        let name_w = (ui.available_width() - fixed - 60.0 - 10.0).max(40.0);
        let measure = |s: &str| ui.painter().layout_no_wrap(s.to_owned(), theme::regular(13.0), theme::TEXT).size().x;
        let elided = elide_all(&parts, name_w, &measure);
        for (k, i) in range.enumerate() {
            let row = &rows[i];
            let (r, resp) = ui.allocate_exact_size(vec2(ui.available_width(), ROW), Sense::click());
            let p = ui.painter_at(r);
            let is_selected = selected == Some(row.path.as_slice());
            if is_selected {
                p.rect(r.shrink(0.5), 10, theme::TILE_HI, Stroke::new(1.0, Color32::from_white_alpha(20)), StrokeKind::Inside);
            } else if resp.hovered() {
                p.rect_filled(r, 10, theme::TILE);
            }
            let name_right = r.max.x - fixed - 60.0;
            let clip = Rect::from_min_max(r.min, pos2(name_right, r.max.y));
            let e = &elided[k];
            let dir = p.with_clip_rect(clip).text(pos2(r.min.x + 10.0, r.center().y), Align2::LEFT_CENTER, &e.dir, theme::regular(13.0), theme::TEXT_3);
            let name_x = if e.dir.is_empty() { r.min.x + 10.0 } else { dir.max.x };
            let name_rect = p.with_clip_rect(clip).text(pos2(name_x, r.center().y), Align2::LEFT_CENTER, &e.name, theme::regular(13.0), theme::TEXT);
            super::badge(&p, pos2(name_rect.max.x.min(name_right) + 6.0, 0.0), r.center().y, row.kind);

            let mut x = r.max.x - fixed;
            // Lines of code as a dotted meter against the largest repo; the selected row gets the marker.
            if let Some(n) = lines(row) {
                let meter = Rect::from_min_size(pos2(x + 10.0, r.center().y - 4.0), vec2(COLS[0].1 - 20.0, 8.0));
                let lit = if is_selected { Color32::WHITE } else { Color32::from_white_alpha(190) };
                theme::dotted_meter(&p, meter, n as f32 / most_lines as f32, 5.0, 2.5, lit, Color32::from_white_alpha(40), is_selected);
            }
            x += COLS[0].1;
            let counted = matches!(row.result, Some(LocResult::Counted(_)));
            p.text(pos2(x + COLS[1].1 - 8.0, r.center().y), Align2::RIGHT_CENTER, cell_text(row.result), theme::regular(13.0), if counted { theme::TEXT } else { theme::TEXT_4 });
            x += COLS[1].1;
            if let Some(LocResult::Counted(s)) = row.result {
                let lang_clip = Rect::from_min_max(pos2(x, r.min.y), pos2(x + COLS[2].1 - 8.0, r.max.y));
                p.with_clip_rect(lang_clip).text(pos2(x + 10.0, r.center().y), Align2::LEFT_CENTER, top_languages(s, 3), theme::regular(12.0), theme::TEXT_3);
            }
            x += COLS[2].1;
            p.text(pos2(x + COLS[3].1 - 8.0, r.center().y), Align2::RIGHT_CENTER, format_size(row.size), theme::regular(13.0), theme::TEXT_2);

            let resp = match row.result {
                Some(LocResult::Failed(reason)) => resp.on_hover_text(format!("{}\n{reason}", row.name)),
                _ => resp.on_hover_text(&row.name),
            };
            if resp.double_clicked() {
                action = Some(Action::Open(row.path.clone()));
            } else if resp.clicked() {
                action = Some(Action::Select(row.path.clone()));
            }
        }
    });
    action
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::backend::loc::{Counts, RepoStats};

    fn counted(code: u64) -> LocResult {
        LocResult::Counted(RepoStats { total: Counts { code, ..Default::default() }, languages: vec![], other: Counts::default() })
    }

    #[test]
    fn sorts_by_lines_then_pending_last() {
        let (a, b, p) = (counted(10), counted(500), LocResult::Pending);
        let mut rows = vec![
            Row { path: vec![0], name: "a".into(), kind: RepoKind::Repo, size: 3, result: Some(&a) },
            Row { path: vec![1], name: "p".into(), kind: RepoKind::Repo, size: 1, result: Some(&p) },
            Row { path: vec![2], name: "b".into(), kind: RepoKind::Linked, size: 2, result: Some(&b) },
        ];
        sort_rows(&mut rows, Sort::default());
        assert_eq!(rows.iter().map(|r| r.name.as_str()).collect::<Vec<_>>(), ["b", "a", "p"]);
        sort_rows(&mut rows, Sort { key: SortKey::Size, desc: false });
        assert_eq!(rows.iter().map(|r| r.name.as_str()).collect::<Vec<_>>(), ["p", "b", "a"]);
        sort_rows(&mut rows, Sort { key: SortKey::Name, desc: false });
        assert_eq!(rows.iter().map(|r| r.name.as_str()).collect::<Vec<_>>(), ["a", "b", "p"]);
    }
}
