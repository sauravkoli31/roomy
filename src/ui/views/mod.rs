use std::collections::HashMap;

use eframe::egui::{vec2, Painter, Pos2, Rect, Stroke, StrokeKind};

use crate::backend::loc::{Lines, LocResult, RepoKind};

pub mod list;
pub mod path_list;
pub mod repos;
pub mod sunburst;
pub mod treemap;
pub mod types;

/// What the user did inside a view. Paths are relative to the node the view displays.
#[derive(Default)]
pub struct Interaction {
    pub hovered: Option<Vec<usize>>,
    pub selected: Option<Vec<usize>>,
    /// Navigate into this directory.
    pub enter: Option<Vec<usize>>,
    pub go_up: bool,
}

/// An in-progress zoom from the displayed node towards its descendant `rel`.
#[derive(Clone, Copy)]
pub struct Zoom<'a> {
    pub rel: &'a [usize],
    /// 0 = the displayed node as usual, 1 = `rel` fills the view.
    pub amount: f32,
}

/// Read-only access to repo line counts for a view whose paths are relative to `base`.
#[derive(Clone, Copy)]
pub struct LocView<'a> {
    pub results: &'a HashMap<Vec<usize>, LocResult>,
    pub kinds: &'a HashMap<Vec<usize>, RepoKind>,
    /// Code lines of files and folders inside repos.
    pub lines: &'a Lines,
    pub base: &'a [usize],
}

impl<'a> LocView<'a> {
    pub fn get(&self, rel: &[usize]) -> Option<(RepoKind, &'a LocResult)> {
        let key = [self.base, rel].concat();
        Some((*self.kinds.get(&key)?, self.results.get(&key)?))
    }

    pub fn lines(&self, rel: &[usize]) -> Option<u64> {
        self.lines.get(&[self.base, rel].concat()).copied()
    }

    /// Hover card line: the repo's summary for a repo root, else the item's lines of code.
    pub fn hover_line(&self, rel: &[usize]) -> Option<String> {
        match self.get(rel) {
            Some((_, r)) => Some(crate::ui::format::hover_line(r)),
            None => self.lines(rel).map(crate::ui::format::lines_of_code),
        }
    }
}

pub fn badge_label(kind: RepoKind) -> &'static str {
    match kind {
        RepoKind::Repo => "git",
        RepoKind::Linked => "linked",
    }
}

/// Small outlined pill after a repo's name; returns its rect.
pub fn badge(painter: &Painter, left: Pos2, y: f32, kind: RepoKind) -> Rect {
    let galley = painter.layout_no_wrap(badge_label(kind).to_owned(), crate::ui::theme::medium(10.0), crate::ui::theme::TEXT_3);
    let rect = Rect::from_min_size(Pos2::new(left.x, y - 8.0), vec2(galley.size().x + 10.0, 16.0));
    painter.rect(rect, 4, crate::ui::theme::FIELD, Stroke::new(1.0, crate::ui::theme::LINE_STRONG), StrokeKind::Inside);
    painter.galley(rect.center() - galley.size() / 2.0, galley, crate::ui::theme::TEXT_3);
    rect
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn loc_view_resolves_relative_paths() {
        let results = HashMap::from([(vec![2, 1], LocResult::Pending)]);
        let kinds = HashMap::from([(vec![2, 1], RepoKind::Linked)]);
        let lines = HashMap::from([(vec![2, 0, 3], 42)]);
        let view = LocView { results: &results, kinds: &kinds, lines: &lines, base: &[2] };
        assert_eq!(view.get(&[1]), Some((RepoKind::Linked, &LocResult::Pending)));
        assert_eq!(view.get(&[0]), None);
        assert_eq!(view.lines(&[0, 3]), Some(42));
        assert_eq!(view.lines(&[0]), None);
        assert_eq!(view.hover_line(&[1]).as_deref(), Some("counting lines…"), "repo roots keep their summary");
        assert_eq!(view.hover_line(&[0, 3]).as_deref(), Some("42 lines of code"));
        assert_eq!(view.hover_line(&[0]), None);
    }

    #[test]
    fn badge_labels() {
        assert_eq!(badge_label(RepoKind::Repo), "git");
        assert_eq!(badge_label(RepoKind::Linked), "linked");
    }
}
