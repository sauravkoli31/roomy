//! One finished scan with its own view state. Every scan of the session is kept, so switching
//! back to an earlier one is instant and restores where it was left.

use std::collections::HashSet;
use std::path::{Path, PathBuf};
use std::sync::Arc;

use super::nav::openable_in_tree;
use super::{LocState, Summary};
use crate::backend::analysis::type_files::TypeFilter;
use crate::backend::model::Node;
use crate::backend::prune::{self, Remap};
use crate::ui::anim::Transition;

pub(super) struct ScanSession {
    pub(super) root: Arc<Node>,
    pub(super) root_path: PathBuf,
    pub(super) summary: Summary,
    /// Absolute index path from `root` to the folder being viewed.
    pub(super) nav: Vec<usize>,
    pub(super) back: Vec<Vec<usize>>,
    pub(super) forward: Vec<Vec<usize>>,
    /// Absolute index path of the selected item.
    pub(super) selected: Option<Vec<usize>>,
    pub(super) expanded: HashSet<Vec<usize>>,
    /// The type opened from the Types view, whose files are listed instead of the breakdown.
    pub(super) type_filter: Option<TypeFilter>,
    /// Line counting for this tree's repos; its worker keeps running while the session is saved.
    pub(super) loc: Option<LocState>,
}

impl ScanSession {
    pub(super) fn new(root_path: PathBuf, root: Node, summary: Summary) -> Self {
        Self {
            root: Arc::new(root),
            root_path,
            summary,
            nav: Vec::new(),
            back: Vec::new(),
            forward: Vec::new(),
            selected: None,
            expanded: HashSet::new(),
            type_filter: None,
            loc: None,
        }
    }

    pub(super) fn node(&self, abs: &[usize]) -> Option<&Node> {
        self.root.get(abs)
    }

    /// Show the folder `target`, returning the transition to animate.
    pub(super) fn navigate(&mut self, target: Vec<usize>) -> Option<Transition> {
        if target == self.nav || !self.node(&target).is_some_and(|n| n.is_dir) {
            return None;
        }
        let anim = Transition::between(&self.nav, &target);
        self.back.push(std::mem::replace(&mut self.nav, target));
        self.forward.clear();
        Some(anim)
    }

    pub(super) fn go_up(&mut self) -> Option<Transition> {
        let (_, parent) = self.nav.split_last()?;
        self.navigate(parent.to_vec())
    }

    pub(super) fn go_back(&mut self) -> Option<Transition> {
        let prev = self.back.pop()?;
        let anim = Transition::between(&self.nav, &prev);
        self.forward.push(std::mem::replace(&mut self.nav, prev));
        Some(anim)
    }

    pub(super) fn go_forward(&mut self) -> Option<Transition> {
        let next = self.forward.pop()?;
        let anim = Transition::between(&self.nav, &next);
        self.back.push(std::mem::replace(&mut self.nav, next));
        Some(anim)
    }

    /// Take the items at `paths` out of the tree and move every stored index path to the new tree.
    /// The folder on screen falls back to its nearest surviving ancestor; history entries, the
    /// selection and expanded rows inside a removed item are dropped. Line counts are not touched.
    pub(super) fn remove(&mut self, paths: &[Vec<usize>]) -> Remap {
        // Copies the tree only while a background job still reads the old one.
        let remap = prune::remove(Arc::make_mut(&mut self.root), paths);
        self.nav = remap.nearest(&self.nav);
        for history in [&mut self.back, &mut self.forward] {
            *history = history.iter().filter_map(|p| remap.translate(p)).collect();
        }
        self.selected = self.selected.take().and_then(|p| remap.translate(&p));
        self.expanded = self.expanded.iter().filter_map(|p| remap.translate(p)).collect();
        remap
    }
}

/// Make the saved session `index` current; the current one is saved.
pub(super) fn switch_session(current: &mut Option<ScanSession>, saved: &mut Vec<ScanSession>, index: usize) {
    let next = saved.remove(index);
    if let Some(previous) = current.replace(next) {
        saved.push(previous);
    }
}

/// A finished scan becomes current. The session it replaces is saved, and any session of the same
/// root (the one a rescan was started from) is dropped.
pub(super) fn store_result(current: &mut Option<ScanSession>, saved: &mut Vec<ScanSession>, result: ScanSession) {
    saved.extend(current.take());
    saved.retain(|s| s.root_path != result.root_path);
    *current = Some(result);
}

#[derive(Debug, PartialEq, Eq)]
pub(super) enum OpenDecision {
    /// Show this folder of the current session.
    NavigateCurrent(Vec<usize>),
    /// Switch to the saved session at this index, then show this folder of it.
    SwitchTo(usize, Vec<usize>),
    Scan,
    /// The path is the running scan's: bring its progress back instead of restarting it.
    ShowProgress,
}

/// What a click on a disk, place or recent scan at `path` does: show the running scan of it, show it
/// in the current tree or in the most specific saved tree that contains it, or scan it.
pub(super) fn open_decision(path: &Path, scanning: Option<&Path>, current: Option<(&Path, &Node)>, saved: &[(&Path, &Node)]) -> OpenDecision {
    if scanning == Some(path) {
        return OpenDecision::ShowProgress;
    }
    if let Some(index_path) = current.and_then(|(root_path, root)| openable_in_tree(root, root_path, path)) {
        return OpenDecision::NavigateCurrent(index_path);
    }
    let mut best: Option<(usize, usize, Vec<usize>)> = None;
    for (i, (root_path, root)) in saved.iter().enumerate() {
        let len = root_path.as_os_str().len();
        if best.as_ref().is_some_and(|(_, l, _)| *l >= len) {
            continue;
        }
        if let Some(index_path) = openable_in_tree(root, root_path, path) {
            best = Some((i, len, index_path));
        }
    }
    match best {
        Some((i, _, index_path)) => OpenDecision::SwitchTo(i, index_path),
        None => OpenDecision::Scan,
    }
}

/// After switching to a saved session for a click, whether to move to the clicked folder. A click on
/// the session's root restores the folder, history and selection it was left with.
pub(super) fn switch_navigates(index_path: &[usize]) -> bool {
    !index_path.is_empty()
}

#[derive(Debug, PartialEq, Eq)]
pub(super) enum MainArea {
    /// The running scan's progress.
    Progress,
    Session,
    /// The welcome screen.
    Empty,
}

/// A running scan's progress replaces the results, unless a saved session was opened during it.
pub(super) fn main_area(scanning: bool, has_session: bool, viewing_saved_during_scan: bool) -> MainArea {
    match (scanning, has_session) {
        (true, true) if viewing_saved_during_scan => MainArea::Session,
        (true, _) => MainArea::Progress,
        (false, true) => MainArea::Session,
        (false, false) => MainArea::Empty,
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::time::Duration;

    fn dir(name: &str, children: Vec<Node>) -> Node {
        let mut n = Node::dir(name.into(), 0);
        n.children = children.into();
        n.finalize();
        n
    }

    fn file(name: &str) -> Node {
        Node::file(name.into(), 10, 0)
    }

    /// /data with Users/x/Documents (holding a file) and an empty `mnt` mount boundary.
    fn data() -> Node {
        dir("/data", vec![dir("Users", vec![dir("x", vec![dir("Documents", vec![file("a")])])]), dir("mnt", vec![])])
    }

    fn summary() -> Summary {
        Summary { elapsed: Duration::ZERO, errors: 0, cancelled: false }
    }

    fn session(root_path: &str, root: Node) -> ScanSession {
        ScanSession::new(PathBuf::from(root_path), root, summary())
    }

    fn index_of(n: &Node, name: &str) -> usize {
        n.children.iter().position(|c| &*c.name == name).unwrap()
    }

    #[test]
    fn removal_moves_the_view_to_the_nearest_surviving_ancestor() {
        let mut s = session("/data", data());
        let users = index_of(&s.root, "Users");
        let docs = vec![users, 0, 0];
        s.nav = docs.clone();
        s.back = vec![vec![], docs.clone(), vec![users]];
        s.selected = Some([docs.as_slice(), &[0]].concat());
        s.expanded = HashSet::from([docs.clone(), vec![users]]);
        s.remove(&[vec![users, 0]]); // Users/x
        let users = index_of(&s.root, "Users");
        assert_eq!(s.nav, vec![users]);
        assert_eq!(s.back, vec![vec![], vec![users]]);
        assert_eq!(s.selected, None);
        assert_eq!(s.expanded, HashSet::from([vec![users]]));
        assert_eq!((s.root.size, s.root.files), (0, 0));
    }

    #[test]
    fn a_path_in_the_current_tree_navigates_there() {
        let root = data();
        let users = index_of(&root, "Users");
        let current = Some((Path::new("/data"), &root));
        assert_eq!(open_decision(Path::new("/data/Users/x"), None, current, &[]), OpenDecision::NavigateCurrent(vec![users, 0]));
        assert_eq!(open_decision(Path::new("/data"), None, current, &[]), OpenDecision::NavigateCurrent(vec![]));
    }

    #[test]
    fn a_saved_root_switches_to_it() {
        let cur = data();
        let other = dir("/other", vec![file("f")]);
        let saved = [(Path::new("/elsewhere"), &cur), (Path::new("/other"), &other)];
        assert_eq!(open_decision(Path::new("/other"), None, Some((Path::new("/data"), &cur)), &saved), OpenDecision::SwitchTo(1, vec![]));
    }

    #[test]
    fn a_path_inside_a_saved_tree_switches_and_navigates() {
        let root = data();
        let users = index_of(&root, "Users");
        let saved = [(Path::new("/data"), &root)];
        assert_eq!(open_decision(Path::new("/data/Users/x/Documents"), None, None, &saved), OpenDecision::SwitchTo(0, vec![users, 0, 0]));
    }

    #[test]
    fn the_current_tree_wins_over_saved_ones() {
        let root = data();
        let users = index_of(&root, "Users");
        let saved = [(Path::new("/data"), &root)];
        let current = Some((Path::new("/data"), &root));
        assert_eq!(open_decision(Path::new("/data/Users"), None, current, &saved), OpenDecision::NavigateCurrent(vec![users]));
    }

    #[test]
    fn the_most_specific_saved_root_wins() {
        let outer = data();
        let users = dir("Users", vec![dir("x", vec![dir("Documents", vec![file("a")])])]);
        let saved = [(Path::new("/data"), &outer), (Path::new("/data/Users"), &users), (Path::new("/"), &outer)];
        assert_eq!(open_decision(Path::new("/data/Users/x"), None, None, &saved), OpenDecision::SwitchTo(1, vec![0]));
        let saved = [(Path::new("/data/Users"), &users), (Path::new("/data"), &outer)];
        assert_eq!(open_decision(Path::new("/data/Users/x"), None, None, &saved), OpenDecision::SwitchTo(0, vec![0]));
    }

    #[test]
    fn an_unknown_path_is_scanned() {
        let root = data();
        let saved = [(Path::new("/data"), &root)];
        assert_eq!(open_decision(Path::new("/elsewhere/x"), None, Some((Path::new("/data"), &root)), &saved), OpenDecision::Scan);
        assert_eq!(open_decision(Path::new("/data/Users/nobody"), None, None, &saved), OpenDecision::Scan);
        assert_eq!(open_decision(Path::new("/anything"), None, None, &[]), OpenDecision::Scan);
    }

    #[test]
    fn an_empty_zero_byte_folder_is_scanned() {
        let root = data();
        let saved = [(Path::new("/data"), &root)];
        assert_eq!(open_decision(Path::new("/data/mnt"), None, Some((Path::new("/data"), &root)), &[]), OpenDecision::Scan);
        assert_eq!(open_decision(Path::new("/data/mnt"), None, None, &saved), OpenDecision::Scan);
    }

    #[test]
    fn the_running_scans_path_shows_its_progress() {
        let root = data();
        let saved = [(Path::new("/data"), &root)];
        let current = Some((Path::new("/data"), &root));
        let scanning = Some(Path::new("/data"));
        assert_eq!(open_decision(Path::new("/data"), scanning, current, &saved), OpenDecision::ShowProgress);
        assert_eq!(open_decision(Path::new("/data/"), scanning, None, &saved), OpenDecision::ShowProgress);
        assert_eq!(open_decision(Path::new("/new"), Some(Path::new("/new")), None, &[]), OpenDecision::ShowProgress);
        // Other paths follow the usual rules while a scan runs.
        let users = index_of(&root, "Users");
        assert_eq!(open_decision(Path::new("/data/Users"), scanning, None, &saved), OpenDecision::SwitchTo(0, vec![users]));
        assert_eq!(open_decision(Path::new("/other"), scanning, None, &saved), OpenDecision::Scan);
    }

    #[test]
    fn switching_to_a_saved_root_keeps_its_folder() {
        assert!(!switch_navigates(&[]), "a click on the saved root restores where it was left");
        assert!(switch_navigates(&[0]));
        assert!(switch_navigates(&[2, 1]));
    }

    #[test]
    fn main_area_truth_table() {
        use MainArea::*;
        // (scanning, has_session, viewing saved during scan)
        assert_eq!(main_area(false, false, false), Empty);
        assert_eq!(main_area(false, true, false), Session);
        assert_eq!(main_area(false, true, true), Session);
        assert_eq!(main_area(false, false, true), Empty);
        assert_eq!(main_area(true, false, false), Progress);
        assert_eq!(main_area(true, true, false), Progress);
        assert_eq!(main_area(true, false, true), Progress);
        assert_eq!(main_area(true, true, true), Session);
    }

    #[test]
    fn switching_keeps_each_sessions_history_and_selection() {
        let mut current = Some(session("/data", data()));
        let mut saved = vec![session("/other", dir("/other", vec![dir("d", vec![file("f")])]))];
        {
            let a = current.as_mut().unwrap();
            assert!(a.navigate(vec![0]).is_some());
            a.navigate(vec![0, 0]);
            a.go_back();
            a.selected = Some(vec![0, 0]);
        }
        switch_session(&mut current, &mut saved, 0);
        let b = current.as_mut().unwrap();
        assert_eq!(b.root_path, Path::new("/other"));
        assert!(b.nav.is_empty() && b.back.is_empty() && b.selected.is_none());
        b.navigate(vec![0]);
        assert_eq!(saved.len(), 1);
        assert_eq!(saved[0].root_path, Path::new("/data"));

        switch_session(&mut current, &mut saved, 0);
        let a = current.as_ref().unwrap();
        assert_eq!(a.root_path, Path::new("/data"));
        assert_eq!(a.nav, vec![0]);
        assert_eq!(a.back, vec![Vec::<usize>::new()]);
        assert_eq!(a.forward, vec![vec![0, 0]]);
        assert_eq!(a.selected, Some(vec![0, 0]));
        assert_eq!(saved[0].root_path, Path::new("/other"));
        assert_eq!(saved[0].nav, vec![0]);
    }

    #[test]
    fn navigation_moves_through_folders_only() {
        let mut s = session("/data", data());
        let users = index_of(&s.root, "Users");
        assert!(s.navigate(vec![users]).is_some());
        assert!(s.navigate(vec![users]).is_none(), "already there");
        assert!(s.navigate(vec![users, 0, 0, 0]).is_none(), "a file is not a folder");
        assert!(s.go_up().is_some());
        assert!(s.nav.is_empty());
        assert!(s.go_up().is_none());
        assert!(s.go_back().is_some());
        assert_eq!(s.nav, vec![users]);
        assert!(s.go_forward().is_some());
        assert!(s.nav.is_empty());
        assert!(s.go_forward().is_none());
    }

    #[test]
    fn a_rescan_replaces_the_session_of_the_same_root() {
        // Viewing the session that was rescanned.
        let mut current = Some(session("/data", data()));
        let mut saved = vec![session("/other", dir("/other", vec![file("f")]))];
        current.as_mut().unwrap().navigate(vec![0]);
        store_result(&mut current, &mut saved, session("/data", data()));
        assert_eq!(current.as_ref().unwrap().root_path, Path::new("/data"));
        assert!(current.as_ref().unwrap().nav.is_empty(), "the new result starts at its root");
        assert_eq!(saved.iter().map(|s| s.root_path.as_path()).collect::<Vec<_>>(), [Path::new("/other")]);

        // Viewing another session when the rescan finishes (scan started from /data, then switched to /other).
        let mut current = Some(session("/other", dir("/other", vec![file("f")])));
        let mut saved = vec![session("/data", data())];
        store_result(&mut current, &mut saved, session("/data/", data()));
        assert_eq!(current.as_ref().unwrap().root_path, Path::new("/data"));
        assert_eq!(saved.iter().map(|s| s.root_path.as_path()).collect::<Vec<_>>(), [Path::new("/other")]);
    }

    #[test]
    fn a_new_scan_keeps_the_session_it_replaces() {
        let mut current = Some(session("/data", data()));
        let mut saved = Vec::new();
        store_result(&mut current, &mut saved, session("/other", dir("/other", vec![file("f")])));
        assert_eq!(current.as_ref().unwrap().root_path, Path::new("/other"));
        assert_eq!(saved.len(), 1);
        assert_eq!(saved[0].root_path, Path::new("/data"));

        let mut current = None;
        let mut saved = vec![session("/data", data())];
        store_result(&mut current, &mut saved, session("/other", dir("/other", vec![file("f")])));
        assert_eq!(current.as_ref().unwrap().root_path, Path::new("/other"));
        assert_eq!(saved.len(), 1);
    }
}
