use std::collections::HashMap;

use eframe::egui::{vec2, Painter, Pos2, Rect, Stroke, StrokeKind};

use crate::backend::loc::{Lines, LocResult, RepoKind};

pub mod cleanup;
pub mod elide;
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

    /// The item's code lines, hidden while a repo they depend on is still counting: the innermost repo
    /// enclosing the item, or any repo at or beneath it. A failed repo counts as done: its folders show
    /// whatever the other repos added.
    pub fn lines(&self, rel: &[usize]) -> Option<u64> {
        let key = [self.base, rel].concat();
        let pending = |r: &LocResult| matches!(r, LocResult::Pending);
        let innermost = (0..=key.len()).rev().find_map(|k| self.results.get(&key[..k]))?;
        if pending(innermost) || self.results.iter().any(|(p, r)| pending(r) && p.starts_with(&key)) {
            return None;
        }
        self.lines.get(&key).copied()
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
        let results = HashMap::from([(vec![2], LocResult::Failed("x".into())), (vec![2, 1], LocResult::Pending)]);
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
    fn lines_stay_hidden_while_a_repo_that_affects_them_is_pending() {
        // outer repo [] ─ [0] ─ [0, 1] nested repo ─ [0, 1, 0] file ; [2] folder of the outer repo only
        let lines = HashMap::from([(vec![], 9), (vec![0], 7), (vec![0, 1], 3), (vec![0, 1, 0], 3), (vec![2], 2)]);
        let kinds = HashMap::from([(vec![], RepoKind::Repo), (vec![0, 1], RepoKind::Repo)]);
        let counted = || LocResult::Counted(Default::default());
        let lookup = |outer: LocResult, nested: LocResult, rel: &[usize]| {
            let results = HashMap::from([(vec![], outer), (vec![0, 1], nested)]);
            LocView { results: &results, kinds: &kinds, lines: &lines, base: &[] }.lines(rel)
        };
        // Nested counted, outer pending: the outer repo's folders stay blank, the nested repo's items show.
        assert_eq!(lookup(LocResult::Pending, counted(), &[0]), None);
        assert_eq!(lookup(LocResult::Pending, counted(), &[2]), None);
        assert_eq!(lookup(LocResult::Pending, counted(), &[0, 1, 0]), Some(3));
        // Both counted: everything shows.
        assert_eq!(lookup(counted(), counted(), &[0]), Some(7));
        // Outer counted, nested pending: folders at or above the nested repo blank, other outer folders shown.
        assert_eq!(lookup(counted(), LocResult::Pending, &[0]), None);
        assert_eq!(lookup(counted(), LocResult::Pending, &[0, 1]), None);
        assert_eq!(lookup(counted(), LocResult::Pending, &[0, 1, 0]), None);
        assert_eq!(lookup(counted(), LocResult::Pending, &[2]), Some(2));
        // A failed repo is not pending.
        assert_eq!(lookup(counted(), LocResult::Failed("x".into()), &[0]), Some(7));
    }

    #[test]
    fn badge_labels() {
        assert_eq!(badge_label(RepoKind::Repo), "git");
        assert_eq!(badge_label(RepoKind::Linked), "linked");
    }
}
