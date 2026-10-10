use std::collections::{HashMap, HashSet};
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{mpsc, Arc};
use std::time::{Duration, Instant};

use eframe::egui::{self, pos2, vec2, Align, Align2, Color32, Key, Layout, Margin, Modifiers, Rect, RichText, Sense, Stroke, Ui};

use crate::anim::{Kind, Transition};
use crate::loc;
use crate::model::Node;
use crate::scan::{self, Progress, ScanResult};
use crate::theme::{self, Icon};
use crate::util::{format_count, format_date_long, format_rate, format_size, kind_label};
use crate::views::stats::{self, Stats};
use crate::views::treemap::ColorMode;
use crate::views::{list, repos, sunburst, treemap, Interaction, LocView, Zoom};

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

struct Volume {
    name: String,
    mount: PathBuf,
    total: u64,
    available: u64,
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
        let rx = scan::spawn(path.clone(), progress.clone(), ctx.clone());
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
        let rx = loc::spawn(jobs, cancel.clone(), ctx.clone());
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

    // ── Navigation ────────────────────────────────────────────────────────

    fn navigate(&mut self, target: Vec<usize>) {
        if target != self.nav && self.node(&target).is_some_and(|n| n.is_dir) {
            self.anim = Some(Transition::between(&self.nav, &target));
            self.back.push(std::mem::replace(&mut self.nav, target));
            self.forward.clear();
        }
    }

    fn go_up(&mut self) {
        if let Some((_, parent)) = self.nav.split_last() {
            self.navigate(parent.to_vec());
        }
    }

    fn go_back(&mut self) {
        if let Some(prev) = self.back.pop() {
            self.anim = Some(Transition::between(&self.nav, &prev));
            self.forward.push(std::mem::replace(&mut self.nav, prev));
        }
    }

    fn go_forward(&mut self) {
        if let Some(next) = self.forward.pop() {
            self.anim = Some(Transition::between(&self.nav, &next));
            self.back.push(std::mem::replace(&mut self.nav, next));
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

    // ── Toolbar ───────────────────────────────────────────────────────────

    fn toolbar(&mut self, ui: &mut Ui) {
        // The empty toolbar area drags the window (the title bar is hidden on macOS).
        let bg = ui.interact(ui.max_rect(), ui.id().with("drag"), Sense::click_and_drag());
        if bg.drag_started_by(egui::PointerButton::Primary) {
            ui.ctx().send_viewport_cmd(egui::ViewportCommand::StartDrag);
        }
        if bg.double_clicked() {
            let maximized = ui.ctx().input(|i| i.viewport().maximized.unwrap_or(false));
            ui.ctx().send_viewport_cmd(egui::ViewportCommand::Maximized(!maximized));
        }

        ui.horizontal_centered(|ui| {
            if cfg!(target_os = "macos") {
                ui.add_space(64.0);
            }
            ui.spacing_mut().item_spacing.x = 2.0;
            if theme::icon_button(ui, Icon::Back, !self.back.is_empty(), "Back  ⌘[").clicked() {
                self.go_back();
            }
            if theme::icon_button(ui, Icon::Forward, !self.forward.is_empty(), "Forward  ⌘]").clicked() {
                self.go_forward();
            }
            ui.add_space(12.0);
            ui.spacing_mut().item_spacing.x = 6.0;

            ui.with_layout(Layout::right_to_left(Align::Center), |ui| {
                ui.spacing_mut().item_spacing.x = 12.0;
                self.search_field(ui);
                if self.root.is_some() {
                    let current = View::ALL.iter().position(|v| *v == self.view).unwrap_or(0);
                    if let Some(i) = theme::segmented(ui, &View::LABELS, current) {
                        self.view = View::ALL[i];
                        self.search.clear();
                    }
                }
                ui.with_layout(Layout::left_to_right(Align::Center), |ui| {
                    ui.spacing_mut().item_spacing.x = 6.0;
                    self.breadcrumbs(ui);
                });
            });
        });
    }

    fn breadcrumbs(&mut self, ui: &mut Ui) {
        let sep = |ui: &mut Ui| ui.label(RichText::new("/").color(Color32::from_rgb(0x5E, 0x5E, 0x64)));
        if self.root.is_none() {
            ui.label(RichText::new("Folder Size").font(theme::semibold(13.0)).color(theme::TEXT));
            return;
        }
        // Folders above the scanned root are context only.
        let ancestors: Vec<String> = self
            .root_path
            .parent()
            .map(|p| p.components().filter_map(|c| c.as_os_str().to_str()).filter(|s| *s != "/").map(str::to_owned).collect())
            .unwrap_or_default();
        let mut jump = None;
        let mut crumbs: Vec<(String, Option<usize>)> = ancestors.into_iter().map(|a| (a, None)).collect();
        for depth in 0..=self.nav.len() {
            if let Some(n) = self.node(&self.nav[..depth]) {
                crumbs.push((display_name(n, &self.root_path, depth == 0), Some(depth)));
            }
        }
        if crumbs.len() > 6 {
            crumbs.drain(..crumbs.len() - 5);
            ui.label(RichText::new("…").color(theme::TEXT_4));
            sep(ui);
        }
        let last = crumbs.len() - 1;
        for (i, (name, depth)) in crumbs.into_iter().enumerate() {
            if i > 0 {
                sep(ui);
            }
            let font = theme::medium(13.0);
            match depth {
                Some(d) if i < last => {
                    let resp = ui.add(egui::Label::new(RichText::new(&name).font(font).color(theme::TEXT_3)).sense(Sense::click()));
                    if resp.hovered() {
                        ui.painter().hline(resp.rect.x_range(), resp.rect.max.y, Stroke::new(1.0, theme::TEXT_3));
                    }
                    if resp.clicked() {
                        jump = Some(d);
                    }
                }
                Some(_) => {
                    ui.label(RichText::new(&name).font(font).color(theme::TEXT));
                }
                None => {
                    ui.label(RichText::new(&name).font(font).color(theme::TEXT_4));
                }
            }
        }
        if let Some(d) = jump {
            self.navigate(self.nav[..d].to_vec());
        }
    }

    fn search_field(&mut self, ui: &mut Ui) {
        let enabled = self.root.is_some();
        let folder = self.node(&self.nav).map(|n| display_name(n, &self.root_path, self.nav.is_empty())).unwrap_or_default();
        egui::Frame::new()
            .fill(theme::FIELD)
            .stroke(Stroke::new(1.0, Color32::from_rgb(0x38, 0x38, 0x3B)))
            .corner_radius(8)
            .inner_margin(Margin::symmetric(8, 5))
            .show(ui, |ui| {
                ui.set_width(190.0);
                ui.horizontal(|ui| {
                    ui.spacing_mut().item_spacing.x = 6.0;
                    let (r, _) = ui.allocate_exact_size(vec2(14.0, 14.0), Sense::hover());
                    theme::draw_icon(ui.painter(), r, Icon::Search, theme::TEXT_4);
                    let hint = if enabled { format!("Find in {folder}") } else { "Find".to_owned() };
                    ui.add_enabled(
                        enabled,
                        egui::TextEdit::singleline(&mut self.search).id(search_id()).hint_text(hint).frame(false).desired_width(f32::INFINITY),
                    );
                });
            });
    }

    // ── Sidebar ───────────────────────────────────────────────────────────

    fn sidebar(&mut self, ui: &mut Ui) {
        ui.spacing_mut().item_spacing.y = 4.0;
        let mut scan_target = None;
        theme::section_label(ui, "Locations");
        ui.add_space(2.0);
        for vol in &self.volumes {
            if disk_card(ui, vol).clicked() {
                scan_target = Some(vol.mount.clone());
            }
        }
        for (icon, name, path) in &self.places {
            if sidebar_row(ui, *icon, name, None, false).clicked() {
                scan_target = Some(path.clone());
            }
        }
        if !self.recent.is_empty() {
            ui.add_space(14.0);
            theme::section_label(ui, "Recent scans");
            ui.add_space(2.0);
            for (path, size) in &self.recent {
                let name = path.file_name().map(|f| f.to_string_lossy().into_owned()).unwrap_or_else(|| path.display().to_string());
                let active = self.root.is_some() && *path == self.root_path;
                let resp = sidebar_row(ui, Icon::Folder, &name, Some(&format_size(*size)), active).on_hover_text(path.display().to_string());
                if resp.clicked() && !active {
                    scan_target = Some(path.clone());
                }
            }
        }

        ui.with_layout(Layout::bottom_up(Align::Min), |ui| {
            ui.label(RichText::new("or drop a folder anywhere").size(11.0).color(theme::TEXT_4));
            if theme::secondary_button(ui, "Scan folder…", vec2(ui.available_width(), 32.0)).clicked() {
                self.pick_and_scan(ui.ctx());
            }
            ui.add_space(6.0);
            let r = ui.available_rect_before_wrap();
            ui.painter().hline(r.x_range(), r.max.y, Stroke::new(1.0, theme::LINE));
            if let Some(err) = &self.error {
                ui.add_space(8.0);
                ui.add(egui::Label::new(RichText::new(err).size(11.5).color(theme::WARN)).wrap());
            }
        });

        if let Some(target) = scan_target {
            self.start_scan(target, ui.ctx());
        }
    }

    // ── Inspector ─────────────────────────────────────────────────────────

    fn inspector(&mut self, ui: &mut Ui) {
        let target = self.selected.clone().filter(|p| self.node(p).is_some()).unwrap_or_else(|| self.nav.clone());
        let Some(n) = self.node(&target) else { return };
        let is_current = target == self.nav;
        let path = self.full_path(&target);
        let parent = if target.is_empty() { None } else { self.node(&target[..target.len() - 1]) };
        let mut select = None;
        let repo = self.loc.as_ref().and_then(|s| Some((*s.kinds.get(&target)?, s.results.get(&target)?)));

        ui.spacing_mut().item_spacing.y = 4.0;
        theme::section_label(ui, if is_current { "Current folder" } else { "Selected" });
        let name = display_name(n, &self.root_path, target.is_empty());
        ui.add(egui::Label::new(RichText::new(name).font(theme::semibold(18.0)).color(theme::TEXT)).wrap());
        ui.add(egui::Label::new(RichText::new(tilde(&path)).font(theme::mono(12.0)).color(theme::TEXT_3)).wrap());
        ui.add_space(12.0);

        ui.horizontal_wrapped(|ui| {
            ui.label(RichText::new(format_size(n.size)).font(theme::semibold(32.0)).color(theme::TEXT));
            if let Some(p) = parent {
                let pct = n.size as f64 / p.size.max(1) as f64 * 100.0;
                let pname = display_name(p, &self.root_path, target.len() == 1);
                ui.label(RichText::new(format!("{pct:.1}% of {pname}")).color(theme::TEXT_3));
            }
        });
        ui.add_space(12.0);

        // 2×2 stat grid.
        let volume = self.volumes.iter().filter(|v| self.root_path.starts_with(&v.mount)).max_by_key(|v| v.mount.as_os_str().len());
        let used = volume.map(|v| v.total.saturating_sub(v.available)).unwrap_or(0);
        let cells = [
            ("Files", format_count(n.files)),
            ("Modified", format_date_long(n.modified)),
            ("Of used disk", if used > 0 { format!("{:.1}%", n.size as f64 / used as f64 * 100.0) } else { "—".into() }),
            ("Kind", kind_label(&n.name, n.is_dir)),
        ];
        let w = ui.available_width();
        let (grid, _) = ui.allocate_exact_size(vec2(w, 104.0), Sense::hover());
        ui.painter().rect_filled(grid, 8, theme::RAISED);
        for (i, (label, value)) in cells.iter().enumerate() {
            let (cx, cy) = ((i % 2) as f32, (i / 2) as f32);
            let cell = Rect::from_min_size(grid.min + vec2(cx * (w / 2.0 + 0.5), cy * 52.5), vec2(w / 2.0 - 0.5, 51.5));
            let radius = egui::CornerRadius {
                nw: if i == 0 { 8 } else { 0 },
                ne: if i == 1 { 8 } else { 0 },
                sw: if i == 2 { 8 } else { 0 },
                se: if i == 3 { 8 } else { 0 },
            };
            ui.painter().rect_filled(cell, radius, theme::CARD);
            ui.painter().text(cell.min + vec2(10.0, 10.0), Align2::LEFT_TOP, *label, theme::regular(11.0), theme::TEXT_3);
            let font = if *label == "Kind" { theme::medium(13.0) } else { theme::mono(13.0) };
            ui.painter().with_clip_rect(cell.shrink(4.0)).text(cell.min + vec2(10.0, 27.0), Align2::LEFT_TOP, value, font, theme::TEXT);
        }

        if let Some((_, result)) = repo {
            ui.add_space(18.0);
            theme::section_label(ui, "Code");
            ui.add_space(4.0);
            code_section(ui, result);
        }

        if n.is_dir && !n.children.is_empty() {
            ui.add_space(18.0);
            theme::section_label(ui, "Largest inside");
            ui.add_space(4.0);
            let max = n.children[0].size.max(1);
            for (i, child) in n.children.iter().take(if repo.is_some() { 4 } else { 6 }).enumerate() {
                let (r, resp) = ui.allocate_exact_size(vec2(ui.available_width(), 30.0), Sense::click());
                if resp.hovered() {
                    ui.painter().rect_filled(r.expand2(vec2(6.0, 0.0)), 5, theme::CONTROL);
                }
                let clip = Rect::from_min_max(r.min, pos2(r.max.x - 70.0, r.min.y + 18.0));
                ui.painter().with_clip_rect(clip).text(r.min + vec2(0.0, 2.0), Align2::LEFT_TOP, &child.name, theme::regular(13.0), theme::TEXT);
                ui.painter().text(pos2(r.max.x, r.min.y + 2.0), Align2::RIGHT_TOP, format_size(child.size), theme::mono(12.0), theme::TEXT_2);
                let track = Rect::from_min_size(pos2(r.min.x, r.min.y + 21.0), vec2(r.width(), 4.0));
                theme::meter(ui.painter(), track, child.size as f32 / max as f32, theme::PALETTE[i % theme::PALETTE.len()]);
                if resp.clicked() {
                    select = Some([target.as_slice(), &[i]].concat());
                }
            }
        }

        ui.with_layout(Layout::bottom_up(Align::Min), |ui| {
            ui.horizontal(|ui| {
                let w = (ui.available_width() - 8.0) / 2.0;
                if theme::primary_button(ui, reveal_label(), vec2(w, 34.0)).on_hover_text(path.display().to_string()).clicked() {
                    reveal(&path);
                }
                if theme::secondary_button(ui, "Copy Path", vec2(w, 34.0)).clicked() {
                    ui.ctx().copy_text(path.display().to_string());
                }
            });
        });

        if let Some(s) = select {
            self.selected = Some(s);
        }
    }

    // ── Footer ────────────────────────────────────────────────────────────

    fn footer(&mut self, ui: &mut Ui) {
        let dim = |s: String| RichText::new(s).font(theme::mono(11.0)).color(theme::TEXT_3);
        ui.horizontal_centered(|ui| {
            ui.spacing_mut().item_spacing.x = 16.0;
            if let Some(active) = &self.scan {
                let p = &active.progress;
                let (files, bytes) = (p.files.load(Ordering::Relaxed), p.bytes.load(Ordering::Relaxed));
                let secs = active.started.elapsed().as_secs_f64();
                ui.add(egui::Spinner::new().size(12.0).color(theme::ACCENT));
                ui.label(dim(format!("Scanning {} · {} files · {}", tilde(&active.path), format_count(files), format_size(bytes))));
                ui.label(dim(format!("{secs:.1} s")));
                ui.label(dim(format_rate(files, bytes, secs)).color(theme::TEXT_2));
                ui.with_layout(Layout::right_to_left(Align::Center), |ui| {
                    let stop = ui.add(egui::Label::new(dim("Stop".into()).color(theme::TEXT)).sense(Sense::click()));
                    if stop.on_hover_text("Stop and keep what was scanned").clicked() {
                        p.cancel.store(true, Ordering::Relaxed);
                    }
                });
                return;
            }
            let (Some(root), Some(s)) = (&self.root, &self.summary) else { return };
            let secs = s.elapsed.as_secs_f64();
            ui.label(dim(format!("{} · {} files", format_size(root.size), format_count(root.files))));
            ui.label(dim(format!("{} in {secs:.1} s", if s.cancelled { "Partial scan" } else { "Scanned" })));
            ui.label(dim(format_rate(root.files, root.size, secs)).color(theme::TEXT_2))
                .on_hover_text("Average scan speed: files per second and bytes on disk per second");
            if let Some(state) = &self.loc {
                let finished = state.rx.is_none();
                if let Some(text) = loc::footer_text(state.done(), state.repos.len(), state.total_code(), finished) {
                    if !finished {
                        ui.add(egui::Spinner::new().size(10.0).color(theme::TEXT_3));
                    }
                    ui.label(dim(text));
                }
            }
            if s.errors > 0 {
                ui.label(dim(format!("{} items unreadable — grant Full Disk Access", format_count(s.errors))).color(theme::WARN))
                    .on_hover_text("System Settings › Privacy & Security › Full Disk Access");
            }
            ui.with_layout(Layout::right_to_left(Align::Center), |ui| {
                if ui.add(egui::Label::new(dim("Rescan ⌘R".into())).sense(Sense::click())).clicked() {
                    self.rescan(ui.ctx());
                }
            });
        });
    }

    // ── Central area ──────────────────────────────────────────────────────

    fn empty_state(&mut self, ui: &mut Ui) {
        ui.vertical_centered(|ui| {
            ui.add_space((ui.available_height() * 0.5 - 90.0).max(0.0));
            if let Some(active) = &self.scan {
                let p = &active.progress;
                let (files, bytes) = (p.files.load(Ordering::Relaxed), p.bytes.load(Ordering::Relaxed));
                ui.add(egui::Spinner::new().size(28.0).color(theme::ACCENT));
                ui.add_space(12.0);
                ui.label(RichText::new(format!("Scanning {}", tilde(&active.path))).font(theme::semibold(20.0)).color(theme::TEXT));
                ui.add_space(4.0);
                ui.label(RichText::new(format!("{} files · {}", format_count(files), format_size(bytes))).font(theme::mono(13.0)).color(theme::TEXT_2));
                ui.label(RichText::new(format_rate(files, bytes, active.started.elapsed().as_secs_f64())).font(theme::mono(12.0)).color(theme::TEXT_3));
                if let Ok(current) = p.current.try_lock() {
                    ui.add_space(8.0);
                    ui.add(egui::Label::new(RichText::new(tilde(Path::new(current.as_str()))).size(11.0).color(theme::TEXT_4)).truncate());
                }
            } else {
                ui.label(RichText::new("See where your disk space went").font(theme::semibold(24.0)).color(theme::TEXT));
                ui.add_space(6.0);
                ui.label(RichText::new("Choose a folder or a disk on the left, or drop a folder onto this window.").color(theme::TEXT_3));
                ui.add_space(18.0);
                if theme::primary_button(ui, "Scan folder…", vec2(160.0, 36.0)).clicked() {
                    self.pick_and_scan(ui.ctx());
                }
            }
        });
    }

    fn content(&mut self, ui: &mut Ui) -> Interaction {
        let mut action = Interaction::default();
        let query = self.search.trim().to_owned();
        if !query.is_empty() {
            let stale = self.search_results.as_ref().is_none_or(|(n, q, _)| *n != self.nav || *q != query);
            if stale {
                if let Some(cur) = self.node(&self.nav) {
                    self.search_results = Some((self.nav.clone(), query.clone(), stats::search(cur, &query)));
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
                stats::show_path_list(ui, node, &title, results, selected_rel, &mut action);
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
                    stats::show_types(ui, s);
                }
            }
            View::Largest => {
                if let Some((_, s)) = &self.stats {
                    let title = format!("{} largest files", s.top_files.len());
                    stats::show_path_list(ui, node, &title, &s.top_files, selected_rel, &mut action);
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

// ── Details panel: lines of code ──────────────────────────────────────────

fn code_section(ui: &mut Ui, result: &loc::LocResult) {
    match result {
        loc::LocResult::Pending => {
            ui.horizontal(|ui| {
                ui.add(egui::Spinner::new().size(12.0).color(theme::TEXT_3));
                ui.label(RichText::new("Counting lines of code…").color(theme::TEXT_3));
            });
        }
        loc::LocResult::Failed(reason) => {
            ui.add(egui::Label::new(RichText::new(format!("Couldn't count: {reason}")).color(theme::WARN)).wrap());
        }
        loc::LocResult::Counted(s) => {
            ui.label(RichText::new(format!("{} lines", format_count(s.total.code))).font(theme::semibold(20.0)).color(theme::TEXT));
            let detail = format!(
                "{} source files · {} comments · {} blank",
                format_count(s.total.files),
                format_count(s.total.comments),
                format_count(s.total.blanks)
            );
            ui.add(egui::Label::new(RichText::new(detail).size(11.5).color(theme::TEXT_3)).wrap());
            if s.languages.is_empty() {
                return;
            }
            ui.add_space(6.0);

            // Stacked bar: top 5 languages; the remainder shows as the track colour ("Other").
            let (bar, _) = ui.allocate_exact_size(vec2(ui.available_width(), 8.0), Sense::hover());
            ui.painter().rect_filled(bar, 4, theme::RAISED);
            let total = s.total.code.max(1) as f32;
            let mut x = bar.min.x;
            for (name, c) in s.languages.iter().take(5) {
                let w = bar.width() * c.code as f32 / total;
                ui.painter().rect_filled(Rect::from_min_size(pos2(x, bar.min.y), vec2(w, bar.height())), 0, loc::language_color(name));
                x += w;
            }
            ui.add_space(6.0);

            for (name, c) in s.languages.iter().take(6) {
                ui.horizontal(|ui| {
                    let (sw, _) = ui.allocate_exact_size(vec2(8.0, 8.0), Sense::hover());
                    ui.painter().rect_filled(sw, 2, loc::language_color(name));
                    ui.label(RichText::new(name).color(theme::TEXT));
                    ui.with_layout(Layout::right_to_left(Align::Center), |ui| {
                        ui.label(RichText::new(format!("{:.0}%", c.code as f32 / total * 100.0)).font(theme::mono(11.0)).color(theme::TEXT_3));
                        ui.label(RichText::new(format_count(c.code)).font(theme::mono(12.0)).color(theme::TEXT_2));
                    });
                });
            }
        }
    }
}

// ── Sidebar widgets ───────────────────────────────────────────────────────

fn disk_card(ui: &mut Ui, vol: &Volume) -> egui::Response {
    let (rect, resp) = ui.allocate_exact_size(vec2(ui.available_width(), 66.0), Sense::click());
    let fill = if resp.hovered() { Color32::from_rgb(0x34, 0x34, 0x38) } else { theme::CONTROL };
    let p = ui.painter();
    p.rect_filled(rect, 8, fill);
    theme::draw_icon(p, Rect::from_min_size(rect.min + vec2(10.0, 10.0), vec2(16.0, 16.0)), Icon::Disk, theme::TEXT_2);
    let clip = Rect::from_min_max(rect.min, pos2(rect.max.x - 8.0, rect.max.y));
    p.with_clip_rect(clip).text(rect.min + vec2(34.0, 18.0), Align2::LEFT_CENTER, &vol.name, theme::medium(13.0), theme::TEXT);
    let used = vol.total.saturating_sub(vol.available);
    let frac = used as f32 / vol.total.max(1) as f32;
    let color = if frac > 0.9 { theme::WARN } else { theme::ACCENT };
    theme::meter(p, Rect::from_min_size(rect.min + vec2(10.0, 32.0), vec2(rect.width() - 20.0, 4.0)), frac, color);
    let detail = format!("{} of {} · {} free", format_size(used), format_size(vol.total), format_size(vol.available));
    p.with_clip_rect(clip).text(rect.min + vec2(10.0, 50.0), Align2::LEFT_CENTER, detail, theme::mono(10.5), theme::TEXT_3);
    resp.on_hover_text(format!("Scan {}", vol.mount.display()))
}

fn sidebar_row(ui: &mut Ui, icon: Icon, label: &str, trailing: Option<&str>, active: bool) -> egui::Response {
    let (rect, resp) = ui.allocate_exact_size(vec2(ui.available_width(), 30.0), Sense::click());
    let p = ui.painter();
    if active {
        p.rect_filled(rect, 6, theme::ACCENT);
    } else if resp.hovered() {
        p.rect_filled(rect, 6, theme::CONTROL);
    }
    let (fg, fg2) = if active { (Color32::WHITE, Color32::WHITE) } else { (Color32::from_rgb(0xD4, 0xD4, 0xD8), theme::TEXT_4) };
    let icon_rect = Rect::from_min_size(pos2(rect.min.x + 10.0, rect.center().y - 8.0), vec2(16.0, 16.0));
    theme::draw_icon(p, icon_rect, icon, if active { Color32::WHITE } else { theme::TEXT_4 });
    let mut right = rect.max.x - 10.0;
    if let Some(t) = trailing {
        let r = p.text(pos2(right, rect.center().y), Align2::RIGHT_CENTER, t, theme::mono(11.0), fg2);
        right = r.min.x - 8.0;
    }
    let clip = Rect::from_min_max(rect.min, pos2(right, rect.max.y));
    p.with_clip_rect(clip).text(pos2(rect.min.x + 34.0, rect.center().y), Align2::LEFT_CENTER, label, theme::regular(13.0), fg);
    resp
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

fn load_places() -> Vec<(Icon, &'static str, PathBuf)> {
    let home = std::env::var_os("HOME").or_else(|| std::env::var_os("USERPROFILE")).map(PathBuf::from);
    let mut places = Vec::new();
    if let Some(home) = home {
        places.push((Icon::Home, "Home", home.clone()));
        for (icon, name) in [(Icon::Folder, "Documents"), (Icon::Download, "Downloads"), (Icon::Desktop, "Desktop")] {
            places.push((icon, name, home.join(name)));
        }
    }
    if cfg!(target_os = "macos") {
        places.push((Icon::Apps, "Applications", PathBuf::from("/Applications")));
    }
    places.retain(|(_, _, p)| p.is_dir());
    places
}

fn load_volumes() -> Vec<Volume> {
    let disks = sysinfo::Disks::new_with_refreshed_list();
    let mut volumes: Vec<Volume> = disks
        .list()
        .iter()
        .filter(|d| d.total_space() > 0)
        .filter(|d| {
            // macOS exposes internal APFS volumes (VM, Preboot, …); the root "/" covers the user's data.
            let m = d.mount_point().to_string_lossy();
            !(m.starts_with("/System/Volumes/") || m.starts_with("/private/var/vm"))
        })
        .map(|d| {
            let name = d.name().to_string_lossy().into_owned();
            Volume {
                name: if name.is_empty() { d.mount_point().display().to_string() } else { name },
                mount: d.mount_point().to_path_buf(),
                total: d.total_space(),
                available: d.available_space(),
            }
        })
        .collect();
    volumes.dedup_by(|a, b| a.mount == b.mount);
    volumes
}

fn reveal_label() -> &'static str {
    if cfg!(target_os = "macos") {
        "Reveal in Finder"
    } else if cfg!(target_os = "windows") {
        "Show in Explorer"
    } else {
        "Open Folder"
    }
}

fn reveal(path: &Path) {
    let result = if cfg!(target_os = "macos") {
        std::process::Command::new("open").arg("-R").arg(path).spawn()
    } else if cfg!(target_os = "windows") {
        std::process::Command::new("explorer").arg(format!("/select,{}", path.display())).spawn()
    } else {
        let dir = if path.is_dir() { path } else { path.parent().unwrap_or(path) };
        std::process::Command::new("xdg-open").arg(dir).spawn()
    };
    if let Err(e) = result {
        eprintln!("could not reveal {}: {e}", path.display());
    }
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
