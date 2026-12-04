//! Moving items to the Trash: ask first, move them on a background thread, then take them out of
//! the tree so every view shows the result without a rescan. Also the Cleanup view's glue.

use std::collections::{HashMap, HashSet};
use std::path::{Path, PathBuf};
use std::sync::atomic::AtomicBool;
use std::sync::{mpsc, Arc, Weak};

use eframe::egui::{self, vec2, Align, Key, Layout, Margin, RichText, ScrollArea, Ui};

use super::{busy_center, busy_row, tilde, App, LocState, View};
use crate::backend::analysis::cleanup::Match;
use crate::backend::loc;
use crate::backend::model::Node;
use crate::backend::prune::Remap;
use crate::backend::trash::{self, bin_name, Item, Mode, Outcome, NO_TRASH};
use crate::ui::format::{format_count, format_files, format_size};
use crate::ui::theme;
use crate::ui::views::cleanup as view;

/// Items waiting for the user's yes: absolute index paths, none inside another.
pub(super) struct Confirm {
    items: Vec<Vec<usize>>,
    mode: Mode,
}

/// A batch being moved.
pub(super) struct Trashing {
    /// The tree the index paths belong to. A rescan replaces the tree, and the paths with it.
    tree: Weak<Node>,
    mode: Mode,
    items: Vec<Entry>,
    /// What happened to the first items, in order.
    outcomes: Vec<Outcome>,
    rx: mpsc::Receiver<(usize, Outcome)>,
}

struct Entry {
    path: Vec<usize>,
    /// Path below the scanned folder, as shown to the user.
    name: String,
    size: u64,
}

/// The result of the last batch, shown until dismissed.
pub(super) struct Notice {
    text: String,
    /// (item, why it stayed).
    failures: Vec<(String, String)>,
    /// Items that stayed because their disk has no Trash. They can be deleted permanently instead.
    no_trash: usize,
}

/// Failures listed in the notice before "and N more".
const MAX_FAILURES_SHOWN: usize = 4;

/// Drop duplicates, the root, and anything inside another listed item.
fn top_level(mut items: Vec<Vec<usize>>) -> Vec<Vec<usize>> {
    items.sort();
    items.dedup();
    let mut out: Vec<Vec<usize>> = Vec::new();
    for path in items {
        // Sorted, so everything inside an item follows it directly.
        if path.is_empty() || out.last().is_some_and(|last| path.starts_with(last)) {
            continue;
        }
        out.push(path);
    }
    out
}

/// Every folder without children below `node` (at `path`): where another filesystem could be mounted.
fn empty_dirs(node: &Node, path: &mut PathBuf, out: &mut Vec<PathBuf>) {
    for child in node.children.iter().filter(|c| c.is_dir) {
        path.push(&*child.name);
        if child.children.is_empty() {
            out.push(path.clone());
        } else {
            empty_dirs(child, path, out);
        }
        path.pop();
    }
}

/// "about 12.4 GB": hard links and clones are counted once in a scan, so less may come back.
fn about(bytes: u64) -> String {
    format!("about {}", format_size(bytes))
}

/// "3 items are on a disk that has no Trash, so they were left in place."
fn no_trash_text(count: usize, bin: &str) -> String {
    match count {
        1 => format!("1 item is on a disk that has no {bin}, so it was left in place."),
        n => format!("{} items are on a disk that has no {bin}, so they were left in place.", format_count(n as u64)),
    }
}

fn result_text(mode: Mode, moved: usize, bytes: u64, gone: usize, bin: &str) -> String {
    let already = match gone {
        0 => String::new(),
        1 => "1 item was already gone.".into(),
        n => format!("{} items were already gone.", format_count(n as u64)),
    };
    match (moved, gone) {
        (0, 0) if mode == Mode::Delete => "Nothing was deleted.".into(),
        (0, 0) => "Nothing was moved.".into(),
        (0, _) => already,
        _ if mode == Mode::Delete => format!("Permanently deleted {}. {already}", about(bytes)).trim_end().to_owned(),
        _ => format!("Moved {} to the {bin}. Empty the {bin} to free the space. {already}", about(bytes)).trim_end().to_owned(),
    }
}

impl LocState {
    /// Count every repo of the tree from scratch.
    pub(super) fn start(root: &Arc<Node>, root_path: &Path, ctx: &egui::Context) -> Self {
        let repos = loc::find_repos(root);
        let jobs = loc::jobs_for(root_path, root, &repos);
        let cancel = Arc::new(AtomicBool::new(false));
        let ctx = ctx.clone();
        let rx = loc::worker::spawn(jobs, root.clone(), cancel.clone(), move || ctx.request_repaint());
        Self {
            kinds: repos.iter().map(|r| (r.path.clone(), r.kind)).collect(),
            results: repos.iter().map(|r| (r.path.clone(), loc::LocResult::Pending)).collect(),
            repos,
            lines: HashMap::new(),
            rx: Some(rx),
            cancel,
        }
    }

    /// Bring the counts to the tree after a removal. `touched` are the folders (new paths) that
    /// lost an item. Repos elsewhere keep their results; a repo that lost something is counted
    /// again, together with the repos sharing its outermost repo, whose lines are summed into the
    /// same folders. A count that was still running starts over.
    pub(super) fn after_removal(&mut self, root: &Arc<Node>, root_path: &Path, remap: &Remap, touched: &[Vec<usize>], ctx: &egui::Context) {
        if self.rx.is_some() {
            *self = Self::start(root, root_path, ctx);
            return;
        }
        let repos = loc::find_repos(root);
        let mut jobs = loc::jobs_for(root_path, root, &repos);
        let recount: HashSet<Vec<usize>> = jobs.iter().filter(|j| touched.iter().any(|t| t.starts_with(&j.path))).map(|j| j.top.clone()).collect();
        jobs.retain(|j| recount.contains(&j.top));

        let mut kept: HashMap<Vec<usize>, loc::LocResult> =
            std::mem::take(&mut self.results).into_iter().filter_map(|(p, r)| Some((remap.translate(&p)?, r))).collect();
        self.results = repos.iter().map(|r| (r.path.clone(), kept.remove(&r.path).unwrap_or(loc::LocResult::Pending))).collect();
        for job in &jobs {
            self.results.insert(job.path.clone(), loc::LocResult::Pending);
        }
        self.lines = std::mem::take(&mut self.lines)
            .into_iter()
            .filter_map(|(p, n)| Some((remap.translate(&p)?, n)))
            .filter(|(p, _)| !recount.iter().any(|top| p.starts_with(top)))
            .collect();
        self.kinds = repos.iter().map(|r| (r.path.clone(), r.kind)).collect();
        self.repos = repos;
        if !jobs.is_empty() {
            self.cancel = Arc::new(AtomicBool::new(false));
            let ctx = ctx.clone();
            self.rx = Some(loc::worker::spawn(jobs, root.clone(), self.cancel.clone(), move || ctx.request_repaint()));
        }
    }
}

impl App {
    /// Why nothing can be moved to the Trash right now.
    pub(super) fn trash_blocked(&self) -> Option<&'static str> {
        if self.scan.is_some() {
            Some("Not available while a scan is running")
        } else if self.trashing.is_some() {
            Some("Items are already being removed")
        } else {
            None
        }
    }

    /// Ask whether to move these items (absolute index paths) to the Trash.
    pub(super) fn request_trash(&mut self, items: Vec<Vec<usize>>) {
        self.request_removal(items, Mode::Trash);
    }

    fn request_removal(&mut self, items: Vec<Vec<usize>>, mode: Mode) {
        if self.trash_blocked().is_some() {
            return;
        }
        let items: Vec<_> = top_level(items).into_iter().filter(|p| self.node(p).is_some()).collect();
        if !items.is_empty() {
            self.confirm = Some(Confirm { items, mode });
        }
    }

    /// The items the last attempts left in place because their disk has no Trash.
    fn without_trash(&self) -> Vec<Vec<usize>> {
        self.trash_failed.iter().filter(|(_, why)| *why == NO_TRASH).map(|(p, _)| p.clone()).collect()
    }

    /// The item in the details panel, if it can be removed (the scanned folder itself cannot).
    pub(super) fn trash_target(&self) -> Option<Vec<usize>> {
        self.selected().filter(|p| !p.is_empty() && self.node(p).is_some()).map(<[usize]>::to_vec)
    }

    /// The item's path below the scanned folder, e.g. `web/node_modules`.
    fn relative_name(&self, abs: &[usize]) -> String {
        (1..=abs.len()).filter_map(|k| self.node(&abs[..k])).map(|n| n.name.as_ref()).collect::<Vec<_>>().join("/")
    }

    /// Whether the confirmation is open; it takes the keyboard while it is.
    pub(super) fn confirming(&self) -> bool {
        self.confirm.is_some()
    }

    pub(super) fn confirm_dialog(&mut self, ctx: &egui::Context) {
        let Some(confirm) = &self.confirm else { return };
        if self.trash_blocked().is_some() || self.s().is_none() {
            self.confirm = None;
            return;
        }
        // (full path, path below the scanned folder, size, files, is a folder), largest first.
        let mut rows: Vec<(String, String, u64, u32, bool)> = confirm
            .items
            .iter()
            .filter_map(|p| self.node(p).map(|n| (tilde(&self.full_path(p)), self.relative_name(p), n.size, n.files, n.is_dir)))
            .collect();
        rows.sort_by(|a, b| b.2.cmp(&a.2));
        let total: u64 = rows.iter().map(|r| r.2).sum();
        let bin = bin_name();
        let permanent = confirm.mode == Mode::Delete;
        let mut go = None;
        let frame = theme::frame(theme::BAR, Margin::same(20)).corner_radius(16).stroke(egui::Stroke::new(1.0, theme::LINE_STRONG));
        let modal = egui::Modal::new(egui::Id::new("confirm-trash")).frame(frame).show(ctx, |ui| {
            ui.set_width(440.0);
            ui.spacing_mut().item_spacing.y = 6.0;
            match rows.as_slice() {
                [(path, _, size, files, is_dir)] => {
                    let name = path.rsplit(['/', '\\']).next().unwrap_or(path);
                    ui.add(egui::Label::new(RichText::new(if permanent { format!("Permanently delete “{name}”?") } else { format!("Move “{name}” to the {bin}?") }).font(theme::semibold(16.0)).color(theme::TEXT)).wrap());
                    ui.add(egui::Label::new(RichText::new(path).color(theme::TEXT_3)).wrap());
                    let detail = if *is_dir { format!("{} · {}", about(*size), format_files((*files).into())) } else { about(*size) };
                    ui.label(RichText::new(detail).color(theme::TEXT_2));
                }
                rows => {
                    let count = format_count(rows.len() as u64);
                    let title = if permanent { format!("Permanently delete {count} items?") } else { format!("Move {count} items to the {bin}?") };
                    ui.label(RichText::new(title).font(theme::semibold(16.0)).color(theme::TEXT));
                    ui.label(RichText::new(format!("{} in total", about(total))).color(theme::TEXT_2));
                    ui.add_space(4.0);
                    ScrollArea::vertical().max_height(220.0).show(ui, |ui| {
                        for (path, name, size, ..) in rows {
                            ui.horizontal(|ui| {
                                ui.with_layout(Layout::right_to_left(Align::Center), |ui| {
                                    ui.label(RichText::new(format_size(*size)).color(theme::TEXT_2));
                                    ui.with_layout(Layout::left_to_right(Align::Center), |ui| {
                                        ui.add(egui::Label::new(RichText::new(name).color(theme::TEXT)).truncate()).on_hover_text(path);
                                    });
                                });
                            });
                        }
                    });
                }
            }
            ui.add_space(4.0);
            let it = if rows.len() == 1 { "it" } else { "them" };
            let (note, color) = if permanent {
                (format!("This disk has no {bin}, so this deletes {it} for good. It can't be undone."), theme::WARN)
            } else {
                (format!("You can put {it} back from the {bin}. The space is freed when you empty it."), theme::TEXT_3)
            };
            ui.add(egui::Label::new(RichText::new(note).color(color)).wrap());
            ui.add_space(10.0);
            ui.allocate_ui_with_layout(vec2(ui.available_width(), 32.0), Layout::right_to_left(Align::Center), |ui| {
                let label = if permanent { "Delete Permanently".to_owned() } else { format!("Move to {bin}") };
                if theme::pill_button(ui, &label, vec2(theme::pill_width(ui, &label), 32.0)).clicked() {
                    go = Some(true);
                }
                // Cancel is the highlighted default: Enter and Esc both leave everything in place.
                if theme::solid_pill_button(ui, "Cancel", vec2(96.0, 32.0)).clicked() {
                    go = Some(false);
                }
            });
        });
        if modal.should_close() || ctx.input(|i| i.key_pressed(Key::Enter)) {
            go = go.or(Some(false));
        }
        match go {
            Some(true) => self.start_trash(ctx),
            Some(false) => self.confirm = None,
            None => {}
        }
    }

    fn start_trash(&mut self, ctx: &egui::Context) {
        let Some(confirm) = self.confirm.take() else { return };
        let Some(session) = self.s() else { return };
        let (mut entries, mut items) = (Vec::new(), Vec::new());
        for path in confirm.items {
            let Some(node) = session.node(&path) else { continue };
            let full = self.full_path(&path);
            let mut empty = Vec::new();
            empty_dirs(node, &mut full.clone(), &mut empty);
            entries.push(Entry { name: self.relative_name(&path), path, size: node.size });
            items.push(Item { path: full, empty_dirs: empty });
        }
        let tree = Arc::downgrade(&session.root);
        let ctx = ctx.clone();
        let rx = trash::spawn(items, confirm.mode, move || ctx.request_repaint());
        self.notice = None;
        self.trashing = Some(Trashing { tree, mode: confirm.mode, items: entries, outcomes: Vec::new(), rx });
    }

    pub(super) fn poll_trash(&mut self, ctx: &egui::Context) {
        let Some(batch) = &mut self.trashing else { return };
        loop {
            match batch.rx.try_recv() {
                Ok((_, outcome)) => batch.outcomes.push(outcome),
                Err(mpsc::TryRecvError::Empty) => return,
                Err(mpsc::TryRecvError::Disconnected) => break,
            }
        }
        let Some(batch) = self.trashing.take() else { return };
        let (mut removed, mut failed) = (Vec::new(), Vec::new());
        let (mut moved, mut bytes, mut gone) = (0, 0u64, 0);
        for (i, entry) in batch.items.into_iter().enumerate() {
            match batch.outcomes.get(i) {
                Some(Outcome::Trashed | Outcome::Deleted) => {
                    moved += 1;
                    bytes += entry.size;
                    removed.push(entry.path);
                }
                Some(Outcome::Gone) => {
                    gone += 1;
                    removed.push(entry.path);
                }
                Some(Outcome::Failed(why)) => failed.push((entry.path, entry.name, why.clone())),
                // The worker died before reaching it.
                None => failed.push((entry.path, entry.name, "moving stopped unexpectedly".into())),
            }
        }
        let no_trash = failed.iter().filter(|(.., why)| why == NO_TRASH).count();
        let failures = failed.iter().filter(|(.., why)| why != NO_TRASH).map(|(_, name, why)| (name.clone(), why.clone())).collect();
        self.apply_removed(&batch.tree, &removed, failed.into_iter().map(|(p, _, why)| (p, why)).collect(), ctx);
        let text = match (moved + gone, no_trash) {
            (0, 1..) => String::new(),
            _ => result_text(batch.mode, moved, bytes, gone, bin_name()),
        };
        self.notice = Some(Notice { text, failures, no_trash });
    }

    /// Take `removed` out of the tree they were picked in and fix up everything that stores index
    /// paths. If that tree is gone (rescanned meanwhile), there is nothing to fix.
    fn apply_removed(&mut self, tree: &Weak<Node>, removed: &[Vec<usize>], failed: Vec<(Vec<usize>, String)>, ctx: &egui::Context) {
        let is_tree = |s: &super::ScanSession| Weak::ptr_eq(tree, &Arc::downgrade(&s.root));
        let current = self.session.as_ref().is_some_and(is_tree);
        let Some(session) = self.session.iter_mut().chain(&mut self.saved).find(|s| is_tree(s)) else { return };
        let parents: Vec<Vec<usize>> = removed.iter().filter_map(|p| p.split_last().map(|(_, parent)| parent.to_vec())).collect();
        let remap = session.remove(removed);
        let touched: Vec<Vec<usize>> = parents.iter().filter_map(|p| remap.translate(p)).collect();
        if let Some(loc) = &mut session.loc {
            loc.after_removal(&session.root, &session.root_path, &remap, &touched, ctx);
        }
        let (root_path, size) = (session.root_path.clone(), session.root.size);
        if let Some(recent) = self.recent.iter_mut().find(|(p, _)| *p == root_path) {
            recent.1 = size;
        }
        if current {
            let checked: HashSet<_> = self.checked.iter().filter_map(|p| remap.translate(p)).collect();
            let mut trash_failed: HashMap<_, _> = std::mem::take(&mut self.trash_failed).into_iter().filter_map(|(p, why)| Some((remap.translate(&p)?, why))).collect();
            trash_failed.extend(failed.into_iter().filter_map(|(p, why)| Some((remap.translate(&p)?, why))));
            self.clear_tree_caches();
            self.checked = checked;
            self.trash_failed = trash_failed;
        }
    }

    /// Above the content: the running batch, or how the last one went.
    pub(super) fn removal_status(&mut self, ui: &mut Ui) {
        if let Some(batch) = &self.trashing {
            let total = batch.items.len();
            let at = (batch.outcomes.len() + 1).min(total);
            let (at, total) = (format_count(at as u64), format_count(total as u64));
            let text = match batch.mode {
                Mode::Trash => format!("Moving {at} of {total} to the {}…", bin_name()),
                Mode::Delete => format!("Deleting {at} of {total}…"),
            };
            busy_row(ui, &text);
            ui.add_space(6.0);
            return;
        }
        let Some(notice) = &self.notice else { return };
        let mut dismiss = false;
        let mut delete = false;
        // Offered while the items it would delete are still known (a rescan forgets them).
        let offer = notice.no_trash > 0 && !self.without_trash().is_empty();
        theme::frame(theme::TILE, Margin::symmetric(12, 8)).corner_radius(12).show(ui, |ui| {
            ui.horizontal(|ui| {
                ui.with_layout(Layout::right_to_left(Align::Min), |ui| {
                    dismiss = theme::secondary_button(ui, "Dismiss", vec2(76.0, 24.0)).clicked();
                    ui.with_layout(Layout::top_down(Align::Min), |ui| {
                        if !notice.text.is_empty() {
                            ui.add(egui::Label::new(RichText::new(&notice.text).color(theme::TEXT)).wrap());
                        }
                        if notice.no_trash > 0 {
                            ui.add(egui::Label::new(RichText::new(no_trash_text(notice.no_trash, bin_name())).color(theme::WARN)).wrap());
                        }
                        if offer {
                            ui.add_space(2.0);
                            let label = "Delete Permanently…";
                            delete = theme::secondary_button(ui, label, vec2(theme::pill_width(ui, label), 24.0)).on_hover_text("Asks first. Deleted items can't be brought back").clicked();
                        }
                        for (name, why) in notice.failures.iter().take(MAX_FAILURES_SHOWN) {
                            ui.add(egui::Label::new(RichText::new(format!("Couldn't move {name}: {why}")).color(theme::WARN)).wrap());
                        }
                        if notice.failures.len() > MAX_FAILURES_SHOWN {
                            let more = format_count((notice.failures.len() - MAX_FAILURES_SHOWN) as u64);
                            ui.label(RichText::new(format!("…and {more} more that couldn't be moved")).color(theme::WARN));
                        }
                    });
                });
            });
        });
        ui.add_space(8.0);
        if dismiss {
            self.notice = None;
        }
        if delete {
            self.request_removal(self.without_trash(), Mode::Delete);
        }
    }

    /// The Cleanup view for the folder on screen.
    pub(super) fn cleanup_content(&mut self, ui: &mut Ui, pending: bool) {
        enum Do {
            Select(Vec<usize>),
            Open(Vec<usize>),
            Toggle(Vec<usize>),
            Check(Vec<Vec<usize>>),
            Trash(Vec<Vec<usize>>),
        }
        let todo = {
            let nav = self.nav();
            let Some((base, matches)) = self.cleanup.as_ref().filter(|(base, _)| base == nav) else {
                if pending {
                    busy_center(ui, "Analyzing…");
                }
                return;
            };
            let abs = |m: &Match| [base.as_slice(), m.path.as_slice()].concat();
            let selected = self.selected().and_then(|s| s.strip_prefix(base.as_slice())).and_then(|rel| matches.iter().position(|m| m.path == rel));
            let state = view::State {
                matches,
                checked: &|i| self.checked.contains(&abs(&matches[i])),
                failed: &|i| matches[i].paths().find_map(|p| self.trash_failed.get(&[base.as_slice(), p.as_slice()].concat())).map(String::as_str),
                selected,
                bin: bin_name(),
                blocked: self.trash_blocked(),
            };
            view::show(ui, &state).map(|action| match action {
                view::Action::Select(i) => Do::Select(abs(&matches[i])),
                view::Action::Open(i) => Do::Open(abs(&matches[i])),
                view::Action::Toggle(i) => Do::Toggle(abs(&matches[i])),
                view::Action::SelectAllSafe => Do::Check(matches.iter().filter(|m| m.safe).map(abs).collect()),
                view::Action::Trash => {
                    let picked = matches.iter().filter(|m| self.checked.contains(&abs(m)));
                    Do::Trash(picked.flat_map(Match::paths).map(|p| [base.as_slice(), p.as_slice()].concat()).collect())
                }
            })
        };
        match todo {
            None => {}
            Some(Do::Select(p)) => self.set_selected(p),
            Some(Do::Toggle(p)) => {
                if !self.checked.remove(&p) {
                    self.checked.insert(p);
                }
            }
            Some(Do::Check(paths)) => self.checked.extend(paths),
            Some(Do::Trash(paths)) => self.request_trash(paths),
            Some(Do::Open(p)) => {
                // A file is shown in its folder.
                let folder = if self.node(&p).is_some_and(|n| n.is_dir) { p.clone() } else { p[..p.len().saturating_sub(1)].to_vec() };
                self.set_selected(p);
                self.navigate(folder);
                self.view = View::Sunburst;
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn dir(name: &str, children: Vec<Node>) -> Node {
        let mut n = Node::dir(name.into(), 0);
        n.children = children.into();
        n.finalize();
        n
    }

    #[test]
    fn nested_duplicate_and_root_items_are_dropped() {
        let items = vec![vec![2, 1], vec![0], vec![2], vec![], vec![0], vec![2, 1, 5], vec![1, 0]];
        assert_eq!(top_level(items), vec![vec![0], vec![1, 0], vec![2]]);
        assert_eq!(top_level(vec![vec![]]), Vec::<Vec<usize>>::new());
    }

    #[test]
    fn empty_folders_are_collected_at_any_depth() {
        let tree = dir("item", vec![
            dir("a", vec![dir("mnt", vec![]), Node::file("f".into(), 9, 0)]),
            dir("empty", vec![]),
            Node::file("g".into(), 1, 0),
        ]);
        let mut out = Vec::new();
        empty_dirs(&tree, &mut PathBuf::from("/x/item"), &mut out);
        out.sort();
        assert_eq!(out, vec![PathBuf::from("/x/item/a/mnt"), PathBuf::from("/x/item/empty")]);
    }

    #[test]
    fn result_says_what_moved_and_that_the_space_is_not_free_yet() {
        let t = Mode::Trash;
        assert_eq!(result_text(t, 3, 12_400_000_000, 0, "Trash"), "Moved about 12.4 GB to the Trash. Empty the Trash to free the space.");
        assert_eq!(result_text(t, 1, 2_000_000, 0, "Recycle Bin"), "Moved about 2.00 MB to the Recycle Bin. Empty the Recycle Bin to free the space.");
        assert!(result_text(t, 1, 5, 2, "Trash").ends_with("free the space. 2 items were already gone."));
        assert_eq!(result_text(t, 0, 0, 1, "Trash"), "1 item was already gone.");
        assert_eq!(result_text(t, 0, 0, 0, "Trash"), "Nothing was moved.");
    }

    #[test]
    fn permanent_deletion_is_worded_as_such() {
        let d = Mode::Delete;
        assert_eq!(result_text(d, 2, 12_400_000_000, 0, "Trash"), "Permanently deleted about 12.4 GB.");
        assert_eq!(result_text(d, 1, 5_000_000, 1, "Trash"), "Permanently deleted about 5.00 MB. 1 item was already gone.");
        assert_eq!(result_text(d, 0, 0, 0, "Trash"), "Nothing was deleted.");
        assert_eq!(no_trash_text(1, "Trash"), "1 item is on a disk that has no Trash, so it was left in place.");
        assert_eq!(no_trash_text(1200, "Trash"), "1,200 items are on a disk that has no Trash, so they were left in place.");
    }

    fn counted(code: u64) -> loc::LocResult {
        let mut s = loc::RepoStats::default();
        s.total.code = code;
        loc::LocResult::Counted(s)
    }

    /// Repos `big` (with a nested repo in `big/vendor/lib`) and `other`; `junk` is no repo.
    fn repos_tree() -> Node {
        dir("/nowhere-roomy-test", vec![
            dir("big", vec![
                dir(".git", vec![]),
                Node::file("a.rs".into(), 500, 0),
                dir("vendor", vec![dir("lib", vec![dir(".git", vec![]), Node::file("l.rs".into(), 200, 0)])]),
            ]),
            dir("other", vec![dir(".git", vec![]), Node::file("o.rs".into(), 300, 0)]),
            dir("junk", vec![Node::file("j.bin".into(), 100, 0)]),
        ])
    }

    fn idx(n: &Node, name: &str) -> usize {
        n.children.iter().position(|c| &*c.name == name).unwrap()
    }

    /// A finished count over `repos_tree`, every repo counted, with a line entry per repo root.
    fn finished(root: &Node) -> LocState {
        let repos = loc::find_repos(root);
        LocState {
            kinds: repos.iter().map(|r| (r.path.clone(), r.kind)).collect(),
            results: repos.iter().map(|r| (r.path.clone(), counted(10))).collect(),
            lines: repos.iter().map(|r| (r.path.clone(), 10)).collect(),
            repos,
            rx: None,
            cancel: Arc::new(AtomicBool::new(false)),
        }
    }

    fn after(remove: &dyn Fn(&Node) -> Vec<usize>) -> (Arc<Node>, LocState) {
        let mut root = repos_tree();
        let mut state = finished(&root);
        let path = remove(&root);
        let parent = path[..path.len() - 1].to_vec();
        let remap = crate::backend::prune::remove(&mut root, &[path]);
        let root = Arc::new(root);
        let touched: Vec<_> = remap.translate(&parent).into_iter().collect();
        state.after_removal(&root, Path::new("/nowhere-roomy-test"), &remap, &touched, &egui::Context::default());
        (root, state)
    }

    #[test]
    fn removing_outside_any_repo_keeps_every_count() {
        let (root, state) = after(&|r| vec![idx(r, "junk"), 0]);
        assert!(state.rx.is_none(), "nothing to recount");
        assert_eq!(state.results.len(), 3);
        assert!(state.results.values().all(|r| matches!(r, loc::LocResult::Counted(_))));
        assert_eq!(state.lines.len(), 3);
        assert!(state.results.keys().all(|p| root.get(p).is_some_and(|n| n.children.iter().any(|c| &*c.name == ".git"))), "keys point at repos in the new tree");
    }

    #[test]
    fn a_repo_that_lost_something_is_recounted_with_its_nested_repos() {
        // big/a.rs goes: big shrinks below other, so every path moves.
        let (root, state) = after(&|r| {
            let big = idx(r, "big");
            vec![big, idx(&r.children[big], "a.rs")]
        });
        let (big, other) = (vec![idx(&root, "big")], vec![idx(&root, "other")]);
        assert_ne!(big, vec![0], "big is no longer the largest");
        let lib = state.repos.iter().map(|r| r.path.clone()).find(|p| p.len() == 3).expect("the nested repo");
        assert!(matches!(state.results[&other], loc::LocResult::Counted(_)), "untouched repo keeps its count");
        assert!(matches!(state.results[&big], loc::LocResult::Pending));
        assert!(matches!(state.results[&lib], loc::LocResult::Pending), "it shares big's folders, so it is recounted too");
        assert_eq!(state.lines.keys().cloned().collect::<Vec<_>>(), vec![other], "lines under the recounted repo are dropped");
        assert!(state.rx.is_some());
    }

    #[test]
    fn a_removed_repo_disappears_and_a_running_count_restarts() {
        let (root, mut state) = after(&|r| vec![idx(r, "other")]);
        assert_eq!(state.repos.len(), 2);
        assert!(state.rx.is_none(), "removing a whole top-level repo recounts nothing");
        assert!(!state.results.keys().any(|p| root.get(p).is_none()));

        // A count in progress has results for the old tree only in part: start over.
        state.rx = Some(mpsc::channel().1);
        let junk = vec![idx(&root, "junk")];
        let mut tree = (*root).clone();
        let remap = crate::backend::prune::remove(&mut tree, &[junk]);
        state.after_removal(&Arc::new(tree), Path::new("/nowhere-roomy-test"), &remap, &[vec![]], &egui::Context::default());
        assert!(state.rx.is_some());
        assert!(state.results.values().all(|r| matches!(r, loc::LocResult::Pending)));
        assert!(state.lines.is_empty());
    }

    /// The whole path on real files: confirm, move, and the tree follows. Skipped without a Trash.
    #[cfg(unix)]
    #[test]
    fn confirming_moves_the_items_and_updates_the_session() {
        use crate::backend::scan::{self, Progress, ScanResult};
        let dir = std::env::temp_dir().join(format!("roomy-removal-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        std::fs::create_dir_all(dir.join("proj/roomy-test-target")).unwrap();
        std::fs::write(dir.join("proj/roomy-test-target/big.bin"), vec![7u8; 300_000]).unwrap();
        std::fs::write(dir.join("proj/keep.rs"), vec![1u8; 50_000]).unwrap();
        std::fs::write(dir.join("roomy-test-gone.bin"), vec![2u8; 20_000]).unwrap();
        std::fs::write(dir.join("stays.bin"), vec![3u8; 10_000]).unwrap();
        let probe = dir.join("roomy-test-probe");
        std::fs::write(&probe, b"x").unwrap();
        if let Outcome::Failed(why) = trash::trash_one(&Item { path: probe, empty_dirs: Vec::new() }) {
            eprintln!("skipped: no usable Trash here ({why})");
            let _ = std::fs::remove_dir_all(&dir);
            return;
        }

        let ScanResult::Done { root, elapsed, errors, cancelled } = scan::spawn(dir.clone(), Arc::new(Progress::default()), || {}).recv().unwrap() else {
            panic!("scan failed")
        };
        let ctx = egui::Context::default();
        let mut app = App::with_sources(&ctx, Vec::new(), mpsc::channel().1, mpsc::channel().1);
        app.session = Some(super::super::ScanSession::new(dir.clone(), root, super::super::Summary { elapsed, errors, cancelled }));
        app.recent = vec![(dir.clone(), 0)];
        let before = app.node(&[]).unwrap().size;
        let find = |app: &App, names: &[&str]| {
            let mut path = Vec::new();
            for name in names {
                let i = app.node(&path).unwrap().children.iter().position(|c| &*c.name == *name).unwrap();
                path.push(i);
            }
            path
        };
        let target = find(&app, &["proj", "roomy-test-target"]);
        let gone = find(&app, &["roomy-test-gone.bin"]);
        let target_size = app.node(&target).unwrap().size;
        let gone_size = app.node(&gone).unwrap().size;
        // Deleted behind the app's back: it must count as already gone, not as a failure.
        std::fs::remove_file(dir.join("roomy-test-gone.bin")).unwrap();
        app.session.as_mut().unwrap().nav = target.clone();
        app.checked = HashSet::from([target.clone(), find(&app, &["stays.bin"])]);

        // The root and an item inside another are not offered; nothing moves before the yes.
        app.request_trash(vec![vec![], target.clone(), [target.as_slice(), &[0]].concat(), gone.clone()]);
        assert_eq!(app.confirm.as_ref().map(|c| c.items.len()), Some(2));
        assert!(dir.join("proj/roomy-test-target").exists());
        app.start_trash(&ctx);
        assert!(app.trash_blocked().is_some(), "one batch at a time");
        let started = std::time::Instant::now();
        while app.trashing.is_some() {
            assert!(started.elapsed().as_secs() < 30, "the batch never finished");
            std::thread::sleep(std::time::Duration::from_millis(10));
            app.poll_trash(&ctx);
        }

        assert!(!dir.join("proj/roomy-test-target").exists(), "moved off its place on disk");
        assert!(dir.join("proj/keep.rs").exists() && dir.join("stays.bin").exists());
        let root = app.node(&[]).unwrap();
        assert_eq!(root.size, before - target_size - gone_size);
        assert!(root.children.windows(2).all(|w| w[0].size >= w[1].size), "still sorted");
        let proj = find(&app, &["proj"]);
        assert_eq!(app.node(&proj).unwrap().children.iter().map(|c| &*c.name).collect::<Vec<_>>(), ["keep.rs"]);
        assert_eq!(app.nav(), proj.as_slice(), "the folder on screen was removed: its parent is shown");
        assert_eq!(app.checked, HashSet::from([find(&app, &["stays.bin"])]), "ticks follow their items");
        assert_eq!(app.recent[0].1, root.size);
        let notice = app.notice.as_ref().unwrap();
        assert!(notice.text.starts_with("Moved about ") && notice.text.ends_with("1 item was already gone."), "{}", notice.text);
        assert!(notice.failures.is_empty());
        assert!(app.trash_blocked().is_none());
        let _ = std::fs::remove_dir_all(&dir);
    }

    fn key(key: Key) -> egui::Event {
        egui::Event::Key { key, physical_key: None, pressed: true, repeat: false, modifiers: Default::default() }
    }

    /// An app showing a made-up tree with one item waiting for confirmation.
    fn confirming_app(ctx: &egui::Context) -> App {
        theme::install(ctx);
        let mut app = App::with_sources(ctx, Vec::new(), mpsc::channel().1, mpsc::channel().1);
        let summary = super::super::Summary { elapsed: Default::default(), errors: 0, cancelled: false };
        app.session = Some(super::super::ScanSession::new(PathBuf::from("/nowhere-roomy-test"), repos_tree(), summary));
        app.request_trash(vec![vec![0]]);
        assert!(app.confirming());
        app
    }

    #[test]
    fn escape_and_enter_cancel_the_confirmation() {
        for cancel in [Key::Escape, Key::Enter] {
            let ctx = egui::Context::default();
            let mut app = confirming_app(&ctx);
            let _ = ctx.run(Default::default(), |ctx| app.confirm_dialog(ctx));
            assert!(app.confirming(), "stays open until answered");
            let _ = ctx.run(egui::RawInput { events: vec![key(cancel)], ..Default::default() }, |ctx| app.confirm_dialog(ctx));
            assert!(!app.confirming());
            assert!(app.trashing.is_none(), "{cancel:?} must not move anything");
        }
    }

    #[test]
    fn nothing_is_offered_while_a_scan_runs_or_for_the_root() {
        let ctx = egui::Context::default();
        let mut app = confirming_app(&ctx);
        app.confirm = None;
        app.request_trash(vec![vec![]]);
        assert!(!app.confirming(), "the scanned folder itself");
        app.request_trash(vec![vec![42]]);
        assert!(!app.confirming(), "an item that is not in the tree");
        assert_eq!(app.trash_target(), None);
        app.set_selected(vec![1]);
        assert_eq!(app.trash_target(), Some(vec![1]));
    }
}
