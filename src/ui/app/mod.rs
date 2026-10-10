use std::collections::{HashMap, HashSet};
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{mpsc, Arc};
use std::time::{Duration, Instant};

use eframe::egui::{self, Key, Margin, Modifiers, RichText, Ui};

use crate::backend::analysis::search;
use crate::backend::analysis::stats::Stats;
use crate::backend::loc;
use crate::backend::model::Node;
use crate::backend::platform::{load_volumes, Volume};
use crate::backend::scan::{self, Progress, ScanResult};
use crate::ui::anim::{Kind, Transition};
use crate::ui::format::format_count;
use crate::ui::theme::{self, Icon};
use crate::ui::views::treemap::ColorMode;
use crate::ui::views::{list, path_list, repos, sunburst, treemap, types, Interaction, LocView, Zoom};

mod footer;
mod inspector;
mod nav;
mod sidebar;
mod toolbar;

use sidebar::load_places;

const MAX_RECENT: usize = 6;

/// Search results cached for (folder, query): paths relative to that folder with sizes.
type SearchCache = (Vec<usize>, String, Vec<(Vec<usize>, u64)>);

#[derive(Clone, Copy, PartialEq, Eq)]
enum View {
    Sunburst,
    Treemap,
    Outline,
    Types,
    Largest,
    Repos,
}

impl View {
    const ALL: [View; 6] = [View::Sunburst, View::Treemap, View::Outline, View::Types, View::Largest, View::Repos];
    const LABELS: [&'static str; 6] = ["Sunburst", "Treemap", "Outline", "Types", "Largest", "Repos"];
}

struct ActiveScan {
    path: PathBuf,
    progress: Arc<Progress>,
    rx: mpsc::Receiver<ScanResult>,
    started: Instant,
}

struct Summary {
    elapsed: Duration,
    errors: u64,
    cancelled: bool,
}

/// Background line counting for the repos in the current scan.
struct LocState {
    repos: Vec<loc::Repo>,
    kinds: HashMap<Vec<usize>, loc::RepoKind>,
    results: HashMap<Vec<usize>, loc::LocResult>,
    rx: Option<mpsc::Receiver<loc::LocMsg>>,
    cancel: Arc<AtomicBool>,
}

impl LocState {
    fn done(&self) -> usize {
        self.results.values().filter(|r| !matches!(r, loc::LocResult::Pending)).count()
    }

    /// Apply everything the worker has sent. A worker that disappears without `Finished`
    /// (a panic while counting) fails its remaining repos instead of leaving them pending.
    fn drain(&mut self) {
        let Some(rx) = &self.rx else { return };
        let mut ended = false;
        loop {
            match rx.try_recv() {
                Ok(loc::LocMsg::Counted { path, result }) => {
                    let value = match result {
                        Ok(s) => loc::LocResult::Counted(s),
                        Err(e) => loc::LocResult::Failed(e),
                    };
                    self.results.insert(path, value);
                }
                Ok(loc::LocMsg::Finished) => {
                    ended = true;
                    break;
                }
                Err(mpsc::TryRecvError::Empty) => break,
                Err(mpsc::TryRecvError::Disconnected) => {
                    for r in self.results.values_mut().filter(|r| matches!(r, loc::LocResult::Pending)) {
                        *r = loc::LocResult::Failed("counting stopped unexpectedly".into());
                    }
                    ended = true;
                    break;
                }
            }
        }
        if ended {
            self.rx = None;
        }
    }

    fn total_code(&self) -> u64 {
        self.results.values().map(|r| if let loc::LocResult::Counted(s) = r { s.total.code } else { 0 }).sum()
    }
}

pub struct App {
    volumes: Vec<Volume>,
    places: Vec<(Icon, &'static str, PathBuf)>,
    recent: Vec<(PathBuf, u64)>,
    root: Option<Node>,
    root_path: PathBuf,
    summary: Option<Summary>,
    /// Absolute index path from `root` to the folder being viewed.
    nav: Vec<usize>,
    back: Vec<Vec<usize>>,
    forward: Vec<Vec<usize>>,
    /// Absolute index path of the selected item.
    selected: Option<Vec<usize>>,
    /// Absolute index path of the item under the pointer.
    hovered: Option<Vec<usize>>,
    expanded: HashSet<Vec<usize>>,
    stats: Option<(Vec<usize>, Stats)>,
    search: String,
    search_results: Option<SearchCache>,
    view: View,
    color_mode: ColorMode,
    scan: Option<ActiveScan>,
    error: Option<String>,
    /// Animation for the most recent change of folder.
    anim: Option<Transition>,
    loc: Option<LocState>,
    repo_sort: repos::Sort,
}

impl App {
    pub fn new(cc: &eframe::CreationContext<'_>, initial: Option<PathBuf>) -> Self {
        theme::install(&cc.egui_ctx);
        let mut app = Self {
            volumes: load_volumes(),
            places: load_places(),
            recent: Vec::new(),
            root: None,
            root_path: PathBuf::new(),
            summary: None,
            nav: Vec::new(),
            back: Vec::new(),
            forward: Vec::new(),
            selected: None,
            hovered: None,
            expanded: HashSet::new(),
            stats: None,
            search: String::new(),
            search_results: None,
            view: View::Sunburst,
            color_mode: ColorMode::Size,
            scan: None,
            error: None,
            anim: None,
            loc: None,
            repo_sort: repos::Sort::default(),
        };
        if let Some(path) = initial {
            app.start_scan(path, &cc.egui_ctx);
        }
        app
    }

    fn start_scan(&mut self, path: PathBuf, ctx: &egui::Context) {
        if let Some(old) = self.loc.take() {
            old.cancel.store(true, Ordering::Relaxed);
        }
        if let Some(old) = &self.scan {
            old.progress.cancel.store(true, Ordering::Relaxed);
        }
        let progress = Arc::new(Progress::default());
        let ctx = ctx.clone();
        let rx = scan::spawn(path.clone(), progress.clone(), move || ctx.request_repaint());
        self.error = None;
        self.scan = Some(ActiveScan { path, progress, rx, started: Instant::now() });
    }

    fn pick_and_scan(&mut self, ctx: &egui::Context) {
        if let Some(path) = rfd::FileDialog::new().set_title("Choose a folder to analyze").pick_folder() {
            self.start_scan(path, ctx);
        }
    }

    fn poll_scan(&mut self, ctx: &egui::Context) {
        let Some(active) = &self.scan else { return };
        match active.rx.try_recv() {
            Ok(ScanResult::Done { root, elapsed, errors, cancelled }) => {
                let path = active.path.clone();
                self.recent.retain(|(p, _)| *p != path);
                self.recent.insert(0, (path.clone(), root.size));
                self.recent.truncate(MAX_RECENT);
                self.root_path = path;
                self.root = Some(root);
                self.summary = Some(Summary { elapsed, errors, cancelled });
                self.nav.clear();
                self.back.clear();
                self.forward.clear();
                self.selected = None;
                self.hovered = None;
                self.expanded.clear();
                self.stats = None;
                self.search_results = None;
                self.anim = None;
                self.scan = None;
                self.start_loc(ctx);
            }
            Ok(ScanResult::Failed(msg)) => {
                self.error = Some(msg);
                self.scan = None;
            }
            Err(mpsc::TryRecvError::Empty) => ctx.request_repaint_after(Duration::from_millis(100)),
            Err(mpsc::TryRecvError::Disconnected) => self.scan = None,
        }
    }

    fn start_loc(&mut self, ctx: &egui::Context) {
        let Some(root) = &self.root else { return };
        let repos = loc::find_repos(root);
        let jobs = loc::jobs_for(&self.root_path, root, &repos);
        let cancel = Arc::new(AtomicBool::new(false));
        let ctx = ctx.clone();
        let rx = loc::worker::spawn(jobs, cancel.clone(), move || ctx.request_repaint());
        self.loc = Some(LocState {
            kinds: repos.iter().map(|r| (r.path.clone(), r.kind)).collect(),
            results: repos.iter().map(|r| (r.path.clone(), loc::LocResult::Pending)).collect(),
            repos,
            rx: Some(rx),
            cancel,
        });
    }

    fn poll_loc(&mut self) {
        if let Some(state) = &mut self.loc {
            state.drain();
        }
    }

    fn node(&self, abs: &[usize]) -> Option<&Node> {
        self.root.as_ref().and_then(|r| r.get(abs))
    }

    fn full_path(&self, abs: &[usize]) -> PathBuf {
        let mut path = self.root_path.clone();
        for k in 1..=abs.len() {
            if let Some(n) = self.node(&abs[..k]) {
                path.push(&n.name);
            }
        }
        path
    }

    fn apply(&mut self, action: Interaction) {
        let abs = |rel: Vec<usize>| [self.nav.as_slice(), rel.as_slice()].concat();
        self.hovered = action.hovered.map(abs);
        if let Some(sel) = action.selected {
            self.selected = Some(abs(sel));
        }
        if let Some(rel) = action.enter {
            let target = abs(rel);
            self.selected = Some(target.clone());
            self.navigate(target);
        }
        if action.go_up {
            self.go_up();
        }
    }

    fn rescan(&mut self, ctx: &egui::Context) {
        if self.root.is_some() && self.scan.is_none() {
            self.start_scan(self.root_path.clone(), ctx);
        }
    }

    fn handle_keys(&mut self, ctx: &egui::Context) {
        let cmd = |k: Key| ctx.input_mut(|i| i.consume_key(Modifiers::COMMAND, k));
        if cmd(Key::R) {
            self.rescan(ctx);
        }
        if cmd(Key::F) {
            ctx.memory_mut(|m| m.request_focus(search_id()));
        }
        if cmd(Key::OpenBracket) {
            self.go_back();
        }
        if cmd(Key::CloseBracket) {
            self.go_forward();
        }
        if cmd(Key::ArrowUp) {
            self.go_up();
        }
        if ctx.input(|i| i.key_pressed(Key::Escape)) {
            self.search.clear();
        }
        let typing = ctx.wants_keyboard_input();
        if !typing && ctx.input(|i| i.key_pressed(Key::Backspace) || i.pointer.button_clicked(egui::PointerButton::Extra1)) {
            self.go_up();
        }
    }

    fn content(&mut self, ui: &mut Ui) -> Interaction {
        let mut action = Interaction::default();
        let query = self.search.trim().to_owned();
        if !query.is_empty() {
            let stale = self.search_results.as_ref().is_none_or(|(n, q, _)| *n != self.nav || *q != query);
            if stale {
                if let Some(cur) = self.node(&self.nav) {
                    self.search_results = Some((self.nav.clone(), query.clone(), search::search(cur, &query)));
                }
            }
        }
        if matches!(self.view, View::Types | View::Largest) && self.stats.as_ref().is_none_or(|(p, _)| *p != self.nav) {
            if let Some(cur) = self.node(&self.nav) {
                self.stats = Some((self.nav.clone(), Stats::compute(cur)));
            }
        }

        // While a zoom runs, the chart views draw the shallower folder and zoom towards the deeper one;
        // every other view fades in.
        let zoomable = query.is_empty() && matches!(self.view, View::Sunburst | View::Treemap);
        let mut drawn = self.nav.as_slice();
        let mut zoom = None;
        if let Some(anim) = &self.anim {
            match &anim.kind {
                Kind::Zoom { parent, rel, .. } if zoomable => {
                    drawn = parent.as_slice();
                    zoom = Some(Zoom { rel: rel.as_slice(), amount: anim.zoom_amount() });
                }
                _ => ui.set_opacity(anim.progress()),
            }
        }

        let Some(node) = self.root.as_ref().and_then(|r| r.get(drawn)) else { return action };
        let loc_view = self.loc.as_ref().map(|s| LocView { results: &s.results, kinds: &s.kinds, base: drawn });
        let selected_rel = self.selected.as_deref().and_then(|s| s.strip_prefix(self.nav.as_slice()));

        if !query.is_empty() {
            if let Some((_, _, results)) = &self.search_results {
                let title = if results.len() >= 500 {
                    format!("Largest 500 matches for “{query}”")
                } else {
                    format!("{} matches for “{query}”", format_count(results.len() as u64))
                };
                path_list::show_path_list(ui, node, &title, results, selected_rel, &mut action);
            }
            return action;
        }
        let mut repo_action = None;
        let mut repo_sort = None;
        match self.view {
            View::Sunburst => sunburst::show(ui, node, zoom, loc_view, &mut action),
            View::Treemap => {
                ui.horizontal(|ui| {
                    ui.label(RichText::new("Colour").color(theme::TEXT_3));
                    let labels: Vec<&str> = ColorMode::ALL.iter().map(|m| m.label()).collect();
                    let current = ColorMode::ALL.iter().position(|m| *m == self.color_mode).unwrap_or(0);
                    if let Some(i) = theme::segmented(ui, &labels, current) {
                        self.color_mode = ColorMode::ALL[i];
                    }
                });
                ui.add_space(8.0);
                treemap::show(ui, node, self.color_mode, zoom, loc_view, &mut action);
            }
            View::Outline => list::show(ui, node, &self.nav, &mut self.expanded, selected_rel, loc_view, &mut action),
            View::Types => {
                if let Some((_, s)) = &self.stats {
                    types::show_types(ui, s);
                }
            }
            View::Largest => {
                if let Some((_, s)) = &self.stats {
                    let title = format!("{} largest files", s.top_files.len());
                    path_list::show_path_list(ui, node, &title, &s.top_files, selected_rel, &mut action);
                }
            }
            View::Repos => {
                let root = self.root.as_ref().expect("content() runs only with a scan");
                let mut rows: Vec<repos::Row> = self
                    .loc
                    .iter()
                    .flat_map(|s| s.repos.iter().map(move |r| (r, s.results.get(&r.path))))
                    .map(|(r, result)| repos::Row {
                        path: r.path.clone(),
                        name: if r.path.is_empty() {
                            display_name(root, &self.root_path, true)
                        } else {
                            (1..=r.path.len()).filter_map(|k| root.get(&r.path[..k])).map(|n| n.name.as_str()).collect::<Vec<_>>().join("/")
                        },
                        kind: r.kind,
                        size: r.size,
                        result,
                    })
                    .collect();
                let mut sort = self.repo_sort;
                repos::sort_rows(&mut rows, sort);
                repo_action = repos::show(ui, &rows, &mut sort, self.selected.as_deref());
                repo_sort = Some(sort);
            }
        }
        if let Some(sort) = repo_sort {
            self.repo_sort = sort;
        }
        match repo_action {
            Some(repos::Action::Select(p)) => self.selected = Some(p),
            Some(repos::Action::Open(p)) => {
                self.selected = Some(p.clone());
                self.navigate(p);
                self.view = View::Sunburst;
            }
            None => {}
        }
        action
    }
}

impl eframe::App for App {
    fn update(&mut self, ctx: &egui::Context, _frame: &mut eframe::Frame) {
        self.poll_scan(ctx);
        self.poll_loc();

        let dropped = ctx.input(|i| i.raw.dropped_files.iter().find_map(|f| f.path.clone()));
        if let Some(path) = dropped {
            let dir = if path.is_dir() { path } else { path.parent().map(Path::to_path_buf).unwrap_or(path) };
            self.start_scan(dir, ctx);
        }
        self.handle_keys(ctx);
        if self.anim.as_ref().is_some_and(|a| a.finished()) || ctx.input(|i| i.pointer.any_pressed()) {
            self.anim = None;
        }
        if self.anim.is_some() {
            ctx.request_repaint();
        }

        egui::TopBottomPanel::top("toolbar")
            .exact_height(48.0)
            .frame(theme::frame(theme::BAR, Margin::symmetric(14, 0)))
            .show(ctx, |ui| self.toolbar(ui));

        if self.root.is_some() || self.scan.is_some() {
            egui::TopBottomPanel::bottom("footer")
                .exact_height(28.0)
                .frame(theme::frame(theme::BAR, Margin::symmetric(16, 0)))
                .show(ctx, |ui| self.footer(ui));
        }

        egui::SidePanel::left("sidebar")
            .exact_width(236.0)
            .resizable(false)
            .frame(theme::frame(theme::SIDEBAR, Margin { left: 10, right: 10, top: 16, bottom: 14 }))
            .show(ctx, |ui| self.sidebar(ui));

        if self.root.is_some() {
            egui::SidePanel::right("inspector")
                .exact_width(300.0)
                .resizable(false)
                .frame(theme::frame(theme::SIDEBAR, Margin::same(20)))
                .show(ctx, |ui| self.inspector(ui));
        }

        let mut action = Interaction::default();
        egui::CentralPanel::default().frame(theme::frame(theme::BG, Margin::same(16))).show(ctx, |ui| {
            if self.root.is_none() {
                self.empty_state(ui);
            } else {
                action = self.content(ui);
            }
        });
        self.apply(action);
    }
}

// ── Helpers ───────────────────────────────────────────────────────────────

fn search_id() -> egui::Id {
    egui::Id::new("search-field")
}

/// The root node's name is its full path; show just the last component.
fn display_name(n: &Node, root_path: &Path, is_root: bool) -> String {
    if is_root {
        root_path.file_name().map(|f| f.to_string_lossy().into_owned()).unwrap_or_else(|| n.name.clone())
    } else {
        n.name.clone()
    }
}

fn tilde(path: &Path) -> String {
    if let Some(home) = std::env::var_os("HOME").map(PathBuf::from) {
        if let Ok(rest) = path.strip_prefix(&home) {
            return if rest.as_os_str().is_empty() { "~".into() } else { format!("~/{}", rest.display()) };
        }
    }
    path.display().to_string()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn worker_dying_without_finished_marks_pending_repos_failed() {
        let (tx, rx) = mpsc::channel();
        let mut state = LocState {
            repos: Vec::new(),
            kinds: HashMap::new(),
            results: HashMap::from([(vec![0], loc::LocResult::Pending), (vec![1], loc::LocResult::Pending)]),
            rx: Some(rx),
            cancel: Arc::new(AtomicBool::new(false)),
        };
        tx.send(loc::LocMsg::Counted { path: vec![0], result: Ok(loc::RepoStats::default()) }).unwrap();
        drop(tx); // the worker panicked: no Finished
        state.drain();
        assert!(state.rx.is_none(), "a dead worker must end the counting state");
        assert!(matches!(state.results[&vec![0]], loc::LocResult::Counted(_)));
        assert!(matches!(state.results[&vec![1]], loc::LocResult::Failed(_)));
    }
}
