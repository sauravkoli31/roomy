use std::collections::{HashMap, HashSet};
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{mpsc, Arc};
use std::time::{Duration, Instant};

use eframe::egui::{self, Key, Margin, Modifiers, RichText, Ui};

use crate::backend::analysis::cleanup::{self, Match};
use crate::backend::analysis::search::{self, MAX_RESULTS};
use crate::backend::analysis::stats::Stats;
use crate::backend::filetype::Category;
use crate::backend::analysis::type_files::{files_of_type, TypeFilter, TypeFiles};
use crate::backend::loc;
use crate::backend::model::Node;
use crate::backend::platform::{self, load_volumes, Volume};
use crate::backend::scan::{self, Progress, ScanResult};
use crate::backend::update::{self, Release};
use crate::ui::anim::{Kind, Transition};
use crate::ui::format::{format_count, format_files, format_size};
use crate::ui::progress::{scan_total, ScanAnim};
use crate::ui::theme::{self, Icon};
use crate::ui::views::treemap::ColorMode;
use crate::ui::views::{list, path_list, repos, sunburst, treemap, types, Interaction, LocView, Zoom};

mod footer;
mod inspector;
mod jobs;
mod nav;
mod removal;
mod session;
mod sidebar;
mod toolbar;

use jobs::Jobs;
use session::{main_area, store_result, switch_session, MainArea, ScanSession};
use sidebar::load_places;

const MAX_RECENT: usize = 6;
/// Search starts this long after the last change of the query.
const SEARCH_DEBOUNCE: Duration = Duration::from_millis(150);

/// Search results cached for (folder, query): paths relative to that folder with sizes.
type SearchCache = (Vec<usize>, String, Matches);
/// Index paths relative to the searched folder, with sizes, largest first.
type Matches = Vec<(Vec<usize>, u64)>;
/// The files of one type below a folder, cached for (folder, type).
type TypeCache = (Vec<usize>, TypeFilter, TypeFiles);

#[derive(Clone, Copy, PartialEq, Eq)]
enum View {
    Sunburst,
    Treemap,
    Outline,
    Types,
    Largest,
    Repos,
    Cleanup,
}

impl View {
    const ALL: [View; 7] = [View::Sunburst, View::Treemap, View::Outline, View::Types, View::Largest, View::Repos, View::Cleanup];
    const LABELS: [&'static str; 7] = ["Sunburst", "Treemap", "Outline", "Types", "Largest", "Repos", "Cleanup"];
}

struct ActiveScan {
    path: PathBuf,
    progress: Arc<Progress>,
    rx: mpsc::Receiver<ScanResult>,
    started: Instant,
    /// Bytes expected, from the disk's used space or an earlier scan; fixed when the scan starts.
    total: Option<u64>,
    /// Numbers gliding towards the live counters, and when they last moved.
    anim: ScanAnim,
    last_frame: Instant,
}

/// (category, bytes), largest first.
type CategorySizes = Vec<(Category, u64)>;

struct Summary {
    elapsed: Duration,
    errors: u64,
    cancelled: bool,
}

/// Background line counting for the repos of one scan.
struct LocState {
    repos: Vec<loc::Repo>,
    kinds: HashMap<Vec<usize>, loc::RepoKind>,
    results: HashMap<Vec<usize>, loc::LocResult>,
    /// Code lines of every file and folder inside a counted repo, merged from every repo's table.
    lines: loc::Lines,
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
                        Ok((s, lines)) => {
                            // Tables overlap on the folders around nested repos: sum them.
                            for (p, n) in lines {
                                *self.lines.entry(p).or_default() += n;
                            }
                            loc::LocResult::Counted(s)
                        }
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

/// A session that is dropped (replaced by a rescan of its root) stops counting.
impl Drop for LocState {
    fn drop(&mut self) {
        self.cancel.store(true, Ordering::Relaxed);
    }
}

pub struct App {
    volumes: Vec<Volume>,
    /// Updated volume lists from the mount watcher.
    volume_rx: mpsc::Receiver<Vec<Volume>>,
    places: Vec<(Icon, &'static str, PathBuf)>,
    recent: Vec<(PathBuf, u64)>,
    /// The scan being viewed.
    session: Option<ScanSession>,
    /// Every other finished scan, kept until quit.
    saved: Vec<ScanSession>,
    /// A saved session was opened while a scan runs, so it is shown instead of the progress.
    viewing_saved: bool,
    /// Absolute index path of the item under the pointer.
    hovered: Option<Vec<usize>>,
    stats: Option<(Vec<usize>, Stats)>,
    stats_jobs: Jobs<Vec<usize>, Option<Stats>>,
    /// File categories (category, bytes) of the item in the details panel.
    insp_types: Option<(Vec<usize>, CategorySizes)>,
    insp_jobs: Jobs<Vec<usize>, Option<CategorySizes>>,
    search: String,
    /// The trimmed query and when it last changed, for the search debounce.
    query_changed: (String, Instant),
    search_results: Option<SearchCache>,
    search_jobs: Jobs<(Vec<usize>, String), Option<Matches>>,
    type_files: Option<TypeCache>,
    type_jobs: Jobs<(Vec<usize>, TypeFilter), Option<TypeFiles>>,
    /// Reclaimable items below a folder, for the Cleanup view.
    cleanup: Option<(Vec<usize>, Vec<Match>)>,
    cleanup_jobs: Jobs<Vec<usize>, Option<Vec<Match>>>,
    /// Items ticked in the Cleanup view (absolute index paths).
    checked: HashSet<Vec<usize>>,
    /// Items that could not be moved to the Trash, and why.
    trash_failed: HashMap<Vec<usize>, String>,
    /// Items waiting for the user's confirmation.
    confirm: Option<removal::Confirm>,
    /// The batch being moved to the Trash.
    trashing: Option<removal::Trashing>,
    /// How the last batch went.
    notice: Option<removal::Notice>,
    view: View,
    color_mode: ColorMode,
    scan: Option<ActiveScan>,
    error: Option<String>,
    /// Animation for the most recent change of folder.
    anim: Option<Transition>,
    repo_sort: repos::Sort,
    outline_sort: list::OutlineSort,
    /// A newer release, once the launch check finds one.
    update: Option<Release>,
    update_rx: mpsc::Receiver<Release>,
    /// Disk shown in the sidebar carousel, and the drag offset while it is being swiped.
    disk_index: usize,
    disk_drag: f32,
}

impl App {
    pub fn new(cc: &eframe::CreationContext<'_>, initial: Option<PathBuf>) -> Self {
        theme::install(&cc.egui_ctx);
        let volumes = load_volumes();
        let ctx = cc.egui_ctx.clone();
        let volume_rx = platform::watch_volumes(volumes.clone(), move || ctx.request_repaint());
        let ctx = cc.egui_ctx.clone();
        let update_rx = update::check_in_background(move || ctx.request_repaint());
        let mut app = Self::with_sources(&cc.egui_ctx, volumes, volume_rx, update_rx);
        if let Some(path) = initial {
            app.start_scan(path, &cc.egui_ctx);
        }
        app
    }

    /// The app with nothing scanned, fed by the given volume and update channels.
    fn with_sources(ctx: &egui::Context, volumes: Vec<Volume>, volume_rx: mpsc::Receiver<Vec<Volume>>, update_rx: mpsc::Receiver<Release>) -> Self {
        Self {
            volumes,
            volume_rx,
            places: load_places(),
            update: None,
            update_rx,
            disk_index: 0,
            disk_drag: 0.0,
            recent: Vec::new(),
            session: None,
            saved: Vec::new(),
            viewing_saved: false,
            hovered: None,
            stats: None,
            stats_jobs: Jobs::new(ctx.clone()),
            insp_types: None,
            insp_jobs: Jobs::new(ctx.clone()),
            search: String::new(),
            query_changed: (String::new(), Instant::now()),
            search_results: None,
            search_jobs: Jobs::new(ctx.clone()),
            type_files: None,
            type_jobs: Jobs::new(ctx.clone()),
            cleanup: None,
            cleanup_jobs: Jobs::new(ctx.clone()),
            checked: HashSet::new(),
            trash_failed: HashMap::new(),
            confirm: None,
            trashing: None,
            notice: None,
            view: View::Sunburst,
            color_mode: ColorMode::Size,
            scan: None,
            error: None,
            anim: None,
            repo_sort: repos::Sort::default(),
            outline_sort: list::OutlineSort::default(),
        }
    }

    /// What the main area shows.
    fn main_area(&self) -> MainArea {
        // Starting a scan saves the session on screen; only a switch during the scan shows one.
        debug_assert!(self.scan.is_none() || self.viewing_saved || self.session.is_none(), "a session is current during a scan without a switch");
        main_area(self.scan.is_some(), self.session.is_some(), self.viewing_saved)
    }

    /// The session on screen; None while the main area shows a scan's progress or the welcome screen.
    fn s(&self) -> Option<&ScanSession> {
        self.session.as_ref().filter(|_| self.main_area() == MainArea::Session)
    }

    fn s_mut(&mut self) -> Option<&mut ScanSession> {
        if self.main_area() == MainArea::Session {
            self.session.as_mut()
        } else {
            None
        }
    }

    /// Absolute index path to the folder being viewed.
    fn nav(&self) -> &[usize] {
        self.s().map_or(&[], |s| &s.nav)
    }

    fn selected(&self) -> Option<&[usize]> {
        self.s().and_then(|s| s.selected.as_deref())
    }

    fn set_selected(&mut self, path: Vec<usize>) {
        if let Some(s) = self.s_mut() {
            s.selected = Some(path);
        }
    }

    fn type_filter(&self) -> Option<&TypeFilter> {
        self.s().and_then(|s| s.type_filter.as_ref())
    }

    fn set_type_filter(&mut self, filter: Option<TypeFilter>) {
        if let Some(s) = self.s_mut() {
            s.type_filter = filter;
        }
    }

    /// Forget everything computed from the tree that was on screen: its index paths mean nothing
    /// in another tree.
    fn clear_tree_caches(&mut self) {
        self.hovered = None;
        self.stats = None;
        self.stats_jobs.clear();
        self.insp_types = None;
        self.insp_jobs.clear();
        self.search_results = None;
        self.search_jobs.clear();
        self.type_files = None;
        self.type_jobs.clear();
        self.cleanup = None;
        self.cleanup_jobs.clear();
        self.checked.clear();
        self.trash_failed.clear();
        self.confirm = None;
        self.anim = None;
    }

    /// Show the saved session `index`, also while a scan runs.
    fn switch_to(&mut self, index: usize) {
        switch_session(&mut self.session, &mut self.saved, index);
        self.viewing_saved = self.scan.is_some();
        self.clear_tree_caches();
    }

    /// Show the running scan's progress again after a saved session was opened during it.
    fn show_progress(&mut self) {
        self.saved.extend(self.session.take());
        self.viewing_saved = false;
        self.clear_tree_caches();
    }

    fn start_scan(&mut self, path: PathBuf, ctx: &egui::Context) {
        if let Some(old) = &self.scan {
            old.progress.cancel.store(true, Ordering::Relaxed);
        }
        let progress = Arc::new(Progress::default());
        let ctx = ctx.clone();
        let rx = scan::spawn(path.clone(), progress.clone(), move || ctx.request_repaint());
        self.error = None;
        // What the last cleanup moved says nothing about the tree this scan will bring.
        self.notice = None;
        let total = scan_total(&path, &self.volumes, &self.recent);
        let now = Instant::now();
        self.scan = Some(ActiveScan { path, progress, rx, started: now, total, anim: ScanAnim::new(), last_frame: now });
        // The session being viewed is kept while the progress is shown.
        self.show_progress();
    }

    /// A picked folder is opened like a sidebar click: shown from a kept scan if one has it.
    fn pick_and_scan(&mut self, ctx: &egui::Context) {
        if let Some(path) = rfd::FileDialog::new().set_title("Choose a folder to analyze").pick_folder() {
            self.open_location(path, ctx);
        }
    }

    fn poll_scan(&mut self, ctx: &egui::Context) {
        let Some(active) = &mut self.scan else { return };
        let now = Instant::now();
        let dt = now.duration_since(active.last_frame).as_secs_f64();
        active.last_frame = now;
        let p = &active.progress;
        let (files, bytes) = (p.files.load(Ordering::Relaxed), p.bytes.load(Ordering::Relaxed));
        active.anim.step(files, bytes, active.total, active.started.elapsed().as_secs_f64(), dt);
        match active.rx.try_recv() {
            Ok(ScanResult::Done { root, elapsed, errors, cancelled }) => {
                let path = active.path.clone();
                self.recent.retain(|(p, _)| *p != path);
                self.recent.insert(0, (path.clone(), root.size));
                self.recent.truncate(MAX_RECENT);
                let result = ScanSession::new(path, root, Summary { elapsed, errors, cancelled });
                store_result(&mut self.session, &mut self.saved, result);
                self.scan = None;
                self.viewing_saved = false;
                self.clear_tree_caches();
                self.start_loc(ctx);
            }
            Ok(ScanResult::Failed(msg)) => {
                self.error = Some(msg);
                self.end_failed_scan();
            }
            Err(mpsc::TryRecvError::Empty) => ctx.request_repaint(),
            Err(mpsc::TryRecvError::Disconnected) => self.end_failed_scan(),
        }
    }

    /// A scan that ended without a result goes back to the session viewed before it.
    fn end_failed_scan(&mut self) {
        self.scan = None;
        self.viewing_saved = false;
        if self.session.is_none() {
            self.session = self.saved.pop();
            self.clear_tree_caches();
        }
    }

    fn start_loc(&mut self, ctx: &egui::Context) {
        let Some(session) = &mut self.session else { return };
        session.loc = Some(LocState::start(&session.root, &session.root_path, ctx));
    }

    /// Saved sessions keep counting in the background, so every session is drained.
    fn poll_loc(&mut self) {
        for state in self.session.iter_mut().chain(&mut self.saved).filter_map(|s| s.loc.as_mut()) {
            state.drain();
        }
    }

    fn poll_jobs(&mut self) {
        if let Some((nav, Some(stats))) = self.stats_jobs.poll() {
            self.stats = Some((nav, stats));
        }
        if let Some((path, Some(cats))) = self.insp_jobs.poll() {
            self.insp_types = Some((path, cats));
        }
        if let Some(((nav, query), Some(results))) = self.search_jobs.poll() {
            self.search_results = Some((nav, query, results));
        }
        if let Some(((nav, filter), Some(files))) = self.type_jobs.poll() {
            self.type_files = Some((nav, filter, files));
        }
        if let Some((nav, Some(matches))) = self.cleanup_jobs.poll() {
            self.cleanup = Some((nav, matches));
        }
    }

    /// Start search and stats jobs for the current folder when the shown results are for
    /// something else.
    fn request_jobs(&mut self, ctx: &egui::Context, query: &str) -> Pending {
        let mut pending = Pending::default();
        let Some(root) = self.s().map(|s| s.root.clone()) else { return pending };
        let nav = self.nav().to_vec();
        if self.query_changed.0 != query {
            self.query_changed = (query.to_owned(), Instant::now());
        }

        let key = (nav.clone(), query.to_owned());
        if query.is_empty() || self.search_results.as_ref().is_some_and(|(n, q, _)| *n == key.0 && *q == key.1) {
            self.search_jobs.clear();
        } else if self.search_jobs.requested(&key) {
            pending.search = self.search_jobs.pending();
        } else {
            let wait = SEARCH_DEBOUNCE.saturating_sub(self.query_changed.1.elapsed());
            if wait.is_zero() {
                let root = root.clone();
                let (nav, query) = key.clone();
                self.search_jobs.request(key, move || root.get(&nav).map(|cur| search::search(cur, &query)));
            } else {
                ctx.request_repaint_after(wait);
            }
            pending.search = true;
        }

        match self.type_filter().cloned().filter(|_| self.view == View::Types) {
            None => self.type_jobs.clear(),
            Some(filter) => {
                let key = (nav.clone(), filter);
                if self.type_files.as_ref().is_some_and(|(n, f, _)| *n == key.0 && *f == key.1) {
                    self.type_jobs.clear();
                } else {
                    if !self.type_jobs.requested(&key) {
                        let root = root.clone();
                        let (nav, filter) = key.clone();
                        self.type_jobs.request(key, move || root.get(&nav).map(|cur| files_of_type(cur, &filter)));
                    }
                    pending.types = self.type_jobs.pending();
                }
            }
        }

        if self.view != View::Cleanup || self.cleanup.as_ref().is_some_and(|(p, _)| *p == nav) {
            self.cleanup_jobs.clear();
        } else {
            if !self.cleanup_jobs.requested(&nav) {
                let (root, nav, dir, home) = (root.clone(), nav.clone(), self.full_path(&nav), cleanup::home_dir());
                self.cleanup_jobs.request(nav.clone(), move || root.get(&nav).map(|cur| cleanup::find(cur, &dir, home.as_deref())));
            }
            pending.cleanup = self.cleanup_jobs.pending();
        }

        if matches!(self.view, View::Types | View::Largest) {
            if self.stats.as_ref().is_some_and(|(p, _)| *p == nav) {
                self.stats_jobs.clear();
            } else {
                if !self.stats_jobs.requested(&nav) {
                    self.stats_jobs.request(nav.clone(), move || root.get(&nav).map(Stats::compute));
                }
                pending.stats = self.stats_jobs.pending();
            }
        }
        pending
    }

    /// A ranked list computed for the folder `base`. One kept from another folder while this
    /// folder's list is computed is shown read-only, since its paths are relative to that folder.
    fn ranked_list(&self, ui: &mut Ui, base: &[usize], title: &str, items: &[(Vec<usize>, u64)], action: &mut Interaction) {
        let Some(node) = self.node(base) else { return };
        let selected = self.selected().and_then(|s| s.strip_prefix(base));
        let mut ignored = Interaction::default();
        let out = if base == self.nav() { action } else { &mut ignored };
        path_list::show_path_list(ui, node, title, items, selected, out);
    }

    /// The files of the open type, with a button back to the breakdown. While a list for another
    /// folder is being replaced, the old one stays visible, titled with its own folder.
    fn type_list(&mut self, ui: &mut Ui, pending: bool, action: &mut Interaction) {
        ui.add_space(6.0);
        if theme::secondary_button(ui, "‹ All types", egui::vec2(96.0, 28.0)).on_hover_cursor(egui::CursorIcon::PointingHand).clicked() {
            self.set_type_filter(None);
            return;
        }
        // A list kept for another type is not shown while this type's list is computed.
        match self.type_files.as_ref().filter(|(_, f, _)| Some(f) == self.type_filter()) {
            None if pending => busy_center(ui, "Analyzing…"),
            None => {}
            Some((base, filter, found)) => {
                if pending {
                    busy_row(ui, "Analyzing…");
                }
                let Some(node) = self.node(base) else { return };
                let label = match filter {
                    TypeFilter::Category(c) => c.label().to_owned(),
                    TypeFilter::Extension(e) if e.starts_with('(') => e.clone(),
                    TypeFilter::Extension(e) => format!(".{e}"),
                };
                let folder = display_name(node, self.root_path(), base.is_empty());
                let title = type_list_title(&label, found.files, found.bytes, &folder, found.files > MAX_RESULTS as u64);
                self.ranked_list(ui, base, &title, &found.items, action);
            }
        }
    }

    fn node(&self, abs: &[usize]) -> Option<&Node> {
        self.s().and_then(|s| s.node(abs))
    }

    fn root_path(&self) -> &Path {
        self.s().map_or(Path::new(""), |s| &s.root_path)
    }

    fn full_path(&self, abs: &[usize]) -> PathBuf {
        let mut path = self.root_path().to_path_buf();
        for k in 1..=abs.len() {
            if let Some(n) = self.node(&abs[..k]) {
                path.push(&*n.name);
            }
        }
        path
    }

    fn apply(&mut self, action: Interaction) {
        let nav = self.nav().to_vec();
        let abs = |rel: Vec<usize>| [nav.as_slice(), rel.as_slice()].concat();
        self.hovered = action.hovered.map(abs);
        if let Some(sel) = action.selected {
            self.set_selected(abs(sel));
        }
        if let Some(rel) = action.enter {
            let target = abs(rel);
            self.set_selected(target.clone());
            self.navigate(target);
        }
        if action.go_up {
            self.go_up();
        }
    }

    /// Back button and ⌘[: an open type list closes first, otherwise folder history goes back.
    fn back_or_close_type_list(&mut self) {
        match back_action(self.type_filter().is_some()) {
            BackAction::CloseTypeList => self.set_type_filter(None),
            BackAction::History => self.go_back(),
        }
    }

    /// Rescan the session on screen; the result replaces it.
    fn rescan(&mut self, ctx: &egui::Context) {
        if self.scan.is_some() {
            return;
        }
        if let Some(path) = self.s().map(|s| s.root_path.clone()) {
            self.start_scan(path, ctx);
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
            self.back_or_close_type_list();
        }
        if cmd(Key::CloseBracket) {
            self.go_forward();
        }
        if cmd(Key::ArrowUp) {
            self.go_up();
        }
        if ctx.input(|i| i.key_pressed(Key::Escape)) {
            match esc_action(self.search.is_empty(), self.type_filter().is_some()) {
                EscAction::ClearSearch => self.search.clear(),
                EscAction::CloseTypeList => self.set_type_filter(None),
                EscAction::Nothing => {}
            }
        }
        let typing = ctx.wants_keyboard_input();
        // ⌘⌫ as in Finder (Ctrl+Backspace or Ctrl+Delete elsewhere). Consumed, so it does not also go up.
        if !typing && (cmd(Key::Backspace) | cmd(Key::Delete)) {
            if let Some(target) = self.trash_target() {
                self.request_trash(vec![target]);
            }
        }
        if !typing && ctx.input(|i| i.key_pressed(Key::Backspace) || i.pointer.button_clicked(egui::PointerButton::Extra1)) {
            self.go_up();
        }
    }

    fn content(&mut self, ui: &mut Ui) -> Interaction {
        let mut action = Interaction::default();
        let query = self.search.trim().to_owned();
        let pending = self.request_jobs(ui.ctx(), &query);

        // While a zoom runs, the chart views draw the shallower folder and zoom towards the deeper one;
        // every other view fades in.
        let zoomable = query.is_empty() && matches!(self.view, View::Sunburst | View::Treemap);
        if self.s().is_none() {
            return action;
        }
        // The session is on screen (checked above). Borrowing only its field lets the views change
        // other settings.
        let Some(session) = self.session.as_ref() else { return action };
        let root = session.root.clone();
        let mut drawn = session.nav.as_slice();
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

        let Some(node) = root.get(drawn) else { return action };
        let loc_view = session.loc.as_ref().map(|s| LocView { results: &s.results, kinds: &s.kinds, lines: &s.lines, base: drawn });

        if !query.is_empty() {
            // The row's height is reserved while idle, so the list doesn't jump when a search starts or ends.
            if pending.search {
                busy_row(ui, "Searching…");
            } else {
                ui.allocate_space(egui::vec2(0.0, ui.spacing().interact_size.y));
            }
            // While a search runs this is the previous result, so its title names its own query.
            if let Some((base, query, results)) = &self.search_results {
                let title = if results.len() >= 500 {
                    format!("Largest 500 matches for “{query}”")
                } else {
                    format!("{} matches for “{query}”", format_count(results.len() as u64))
                };
                self.ranked_list(ui, base, &title, results, &mut action);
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
            View::Outline => {
                let mut sort = self.outline_sort;
                let Some(s) = self.s_mut() else { return action };
                let loc_view = s.loc.as_ref().map(|l| LocView { results: &l.results, kinds: &l.kinds, lines: &l.lines, base: &s.nav });
                let selected_rel = s.selected.as_deref().and_then(|p| p.strip_prefix(s.nav.as_slice()));
                list::show(ui, node, &s.nav, &mut s.expanded, selected_rel, loc_view, &mut sort, &mut action);
                self.outline_sort = sort;
            }
            View::Types if self.type_filter().is_some() => self.type_list(ui, pending.types, &mut action),
            View::Types | View::Largest => match &self.stats {
                None if pending.stats => busy_center(ui, "Analyzing…"),
                None => {}
                Some((base, s)) => {
                    if pending.stats {
                        busy_row(ui, "Analyzing…");
                    }
                    if self.view == View::Types {
                        if let Some(filter) = types::show_types(ui, s) {
                            self.set_type_filter(Some(filter));
                        }
                    } else {
                        let title = format!("{} largest files", s.top_files.len());
                        self.ranked_list(ui, base, &title, &s.top_files, &mut action);
                    }
                }
            },
            View::Repos => {
                let Some(session) = self.s() else { return action };
                let mut rows: Vec<repos::Row> = session
                    .loc
                    .iter()
                    .flat_map(|s| s.repos.iter().map(move |r| (r, s.results.get(&r.path))))
                    .map(|(r, result)| repos::Row {
                        path: r.path.clone(),
                        name: if r.path.is_empty() {
                            display_name(&root, &session.root_path, true)
                        } else {
                            (1..=r.path.len()).filter_map(|k| root.get(&r.path[..k])).map(|n| n.name.as_ref()).collect::<Vec<_>>().join("/")
                        },
                        kind: r.kind,
                        size: r.size,
                        result,
                    })
                    .collect();
                let mut sort = self.repo_sort;
                repos::sort_rows(&mut rows, sort);
                repo_action = repos::show(ui, &rows, &mut sort, self.selected());
                repo_sort = Some(sort);
            }
            View::Cleanup => self.cleanup_content(ui, pending.cleanup),
        }
        if let Some(sort) = repo_sort {
            self.repo_sort = sort;
        }
        match repo_action {
            Some(repos::Action::Select(p)) => self.set_selected(p),
            Some(repos::Action::Open(p)) => {
                self.set_selected(p.clone());
                self.navigate(p);
                self.view = View::Sunburst;
                self.set_type_filter(None);
            }
            None => {}
        }
        action
    }
}

impl eframe::App for App {
    fn update(&mut self, ctx: &egui::Context, _frame: &mut eframe::Frame) {
        if let Some(volumes) = self.volume_rx.try_iter().last() {
            self.volumes = volumes;
        }
        if let Ok(release) = self.update_rx.try_recv() {
            self.update = Some(release);
        }
        self.poll_scan(ctx);
        self.poll_loc();
        self.poll_jobs();
        self.poll_trash(ctx);

        let dropped = ctx.input(|i| i.raw.dropped_files.iter().find_map(|f| f.path.clone()));
        if let Some(path) = dropped {
            let dir = if path.is_dir() { path } else { path.parent().map(Path::to_path_buf).unwrap_or(path) };
            self.open_location(dir, ctx);
        }
        // The confirmation takes the keyboard while it is open.
        if !self.confirming() {
            self.handle_keys(ctx);
        }
        if self.anim.as_ref().is_some_and(|a| a.finished()) || ctx.input(|i| i.pointer.any_pressed()) {
            self.anim = None;
        }
        if self.anim.is_some() {
            ctx.request_repaint();
        }

        egui::TopBottomPanel::top("toolbar")
            // Matches the macOS title bar so every control shares the traffic lights' centre line.
            .exact_height(32.0)
            .frame(theme::frame(theme::INK, Margin::symmetric(14, 0)))
            .show(ctx, |ui| self.toolbar(ui));

        if self.session.is_some() || self.scan.is_some() {
            egui::TopBottomPanel::bottom("footer")
                .exact_height(28.0)
                .frame(theme::frame(theme::BAR, Margin::symmetric(16, 0)))
                .show(ctx, |ui| self.footer(ui));
        }

        egui::SidePanel::left("sidebar")
            .exact_width(268.0)
            .resizable(false)
            .frame(theme::frame(theme::INK, Margin { left: 12, right: 12, top: 14, bottom: 12 }))
            .show(ctx, |ui| self.sidebar(ui));

        // After the sidebar, whose clicks can switch sessions or bring a scan's progress back.
        let main_area = self.main_area();
        if main_area == MainArea::Session {
            egui::SidePanel::right("inspector")
                .exact_width(300.0)
                .resizable(false)
                .frame(theme::frame(theme::INK, Margin::same(16)))
                .show(ctx, |ui| self.inspector(ui));
        }

        let mut action = Interaction::default();
        // Near-black while scanning, so the progress panel's glow reads.
        let fill = if main_area == MainArea::Progress { theme::INK } else { theme::BG };
        egui::CentralPanel::default().frame(theme::frame(fill, Margin::same(16))).show(ctx, |ui| {
            match main_area {
                MainArea::Session => {
                    self.removal_status(ui);
                    action = self.content(ui);
                }
                MainArea::Progress | MainArea::Empty => self.empty_state(ui),
            }
        });
        self.apply(action);
        self.confirm_dialog(ctx);
        footer::drop_highlight(ctx);
    }
}

// ── Helpers ───────────────────────────────────────────────────────────────

/// Which background results the content area is waiting for.
#[derive(Default)]
struct Pending {
    search: bool,
    stats: bool,
    types: bool,
    cleanup: bool,
}

/// A spinner row above a list whose previous result stays visible while a new one is computed.
fn busy_row(ui: &mut Ui, label: &str) {
    ui.horizontal(|ui| {
        ui.set_min_height(ui.spacing().interact_size.y);
        ui.spinner();
        ui.label(RichText::new(label).color(theme::TEXT_3));
    });
}

/// A spinner in the middle of an area that has nothing to show yet.
fn busy_center(ui: &mut Ui, label: &str) {
    ui.vertical_centered(|ui| {
        ui.add_space((ui.available_height() / 2.0 - 24.0).max(0.0));
        ui.spinner();
        ui.label(RichText::new(label).color(theme::TEXT_3));
    });
}

#[derive(Debug, PartialEq, Eq)]
enum EscAction {
    ClearSearch,
    CloseTypeList,
    Nothing,
}

/// Esc clears the search first and closes the type list only when there is no search text.
fn esc_action(search_empty: bool, type_list_open: bool) -> EscAction {
    match (search_empty, type_list_open) {
        (false, _) => EscAction::ClearSearch,
        (true, true) => EscAction::CloseTypeList,
        (true, false) => EscAction::Nothing,
    }
}

#[derive(Debug, PartialEq, Eq)]
enum BackAction {
    CloseTypeList,
    History,
}

fn back_action(type_list_open: bool) -> BackAction {
    if type_list_open {
        BackAction::CloseTypeList
    } else {
        BackAction::History
    }
}

/// "{type} · {N} files · {size} in {folder}", plus a note when only the largest are listed.
fn type_list_title(label: &str, files: u64, bytes: u64, folder: &str, capped: bool) -> String {
    let mut title = format!("{label} · {} · {} in {folder}", format_files(files), format_size(bytes));
    if capped {
        title.push_str(" · largest 500 shown");
    }
    title
}

fn search_id() -> egui::Id {
    egui::Id::new("search-field")
}

/// The root node's name is its full path; show just the last component.
fn display_name(n: &Node, root_path: &Path, is_root: bool) -> String {
    if is_root {
        root_path.file_name().map(|f| f.to_string_lossy().into_owned()).unwrap_or_else(|| n.name.to_string())
    } else {
        n.name.to_string()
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
            lines: HashMap::new(),
            rx: Some(rx),
            cancel: Arc::new(AtomicBool::new(false)),
        };
        tx.send(loc::LocMsg::Counted { path: vec![0], result: Ok((loc::RepoStats::default(), loc::Lines::new())) }).unwrap();
        drop(tx); // the worker panicked: no Finished
        state.drain();
        assert!(state.rx.is_none(), "a dead worker must end the counting state");
        assert!(matches!(state.results[&vec![0]], loc::LocResult::Counted(_)));
        assert!(matches!(state.results[&vec![1]], loc::LocResult::Failed(_)));
    }

    #[test]
    fn per_node_lines_merge_and_sum_where_repos_overlap() {
        let (tx, rx) = mpsc::channel();
        let mut state = LocState {
            repos: Vec::new(),
            kinds: HashMap::new(),
            results: HashMap::from([(vec![], loc::LocResult::Pending), (vec![0, 1], loc::LocResult::Pending)]),
            lines: HashMap::new(),
            rx: Some(rx),
            cancel: Arc::new(AtomicBool::new(false)),
        };
        let outer = loc::Lines::from([(vec![], 10), (vec![0], 4), (vec![0, 0], 4), (vec![2], 6)]);
        let inner = loc::Lines::from([(vec![], 3), (vec![0], 3), (vec![0, 1], 3), (vec![0, 1, 0], 3)]);
        tx.send(loc::LocMsg::Counted { path: vec![], result: Ok((loc::RepoStats::default(), outer)) }).unwrap();
        tx.send(loc::LocMsg::Counted { path: vec![0, 1], result: Ok((loc::RepoStats::default(), inner)) }).unwrap();
        tx.send(loc::LocMsg::Counted { path: vec![9], result: Err("x".into()) }).unwrap();
        state.drain();
        let expected = HashMap::from([(vec![], 13), (vec![0], 7), (vec![0, 0], 4), (vec![2], 6), (vec![0, 1], 3), (vec![0, 1, 0], 3)]);
        assert_eq!(state.lines, expected);
    }

    #[test]
    fn esc_clears_search_before_closing_the_type_list() {
        assert_eq!(esc_action(false, true), EscAction::ClearSearch);
        assert_eq!(esc_action(false, false), EscAction::ClearSearch);
        assert_eq!(esc_action(true, true), EscAction::CloseTypeList);
        assert_eq!(esc_action(true, false), EscAction::Nothing);
    }

    #[test]
    fn back_closes_the_type_list_before_history() {
        assert_eq!(back_action(true), BackAction::CloseTypeList);
        assert_eq!(back_action(false), BackAction::History);
    }

    #[test]
    fn type_list_title_names_type_count_size_and_folder() {
        assert_eq!(type_list_title(".mp4", 3, 2048, "Movies", false), "\u{2e}mp4 · 3 files · 2.05 KB in Movies");
        assert!(type_list_title("Video", 1500, 0, "x", true).ends_with(" · largest 500 shown"));
        assert_eq!(type_list_title("Video", 1, 5, "x", false), "Video · 1 file · 5 B in x");
        assert!(!type_list_title("Video", 3, 0, "x", false).contains("largest"));
    }
}
