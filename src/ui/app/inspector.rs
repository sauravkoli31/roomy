use std::collections::HashMap;

use eframe::egui::{self, pos2, vec2, Align, Align2, Color32, Layout, Rect, RichText, Sense, Ui};

use super::{display_name, tilde, App};
use crate::backend::analysis::stats::Stats;
use crate::backend::filetype::Category;
use crate::backend::loc;
use crate::backend::platform::{reveal, reveal_label};
use crate::backend::trash::bin_name;
use crate::ui::colors::{language_color, CategoryColor};
use crate::ui::format::{format_count, format_date_long, format_size, kind_label, lines_of_code};
use crate::ui::theme;
use crate::ui::views::LocView;

impl App {
    /// Compute the inspected folder's category sizes in the background, once per folder.
    fn request_type_breakdown(&mut self, target: &[usize]) {
        if self.insp_types.as_ref().is_some_and(|(p, _)| p == target) {
            self.insp_jobs.clear();
        } else if !self.insp_jobs.requested(&target.to_vec()) {
            let Some(root) = self.s().map(|s| s.root.clone()) else { return };
            let path = target.to_vec();
            self.insp_jobs.request(target.to_vec(), move || root.get(&path).map(|cur| Stats::compute(cur).categories.into_iter().map(|(c, b, _)| (c, b)).collect()));
        }
    }

    pub(super) fn inspector(&mut self, ui: &mut Ui) {
        let target = self.selected().map(<[usize]>::to_vec).filter(|p| self.node(p).is_some()).unwrap_or_else(|| self.nav().to_vec());
        let Some(n) = self.node(&target) else { return };
        let path = self.full_path(&target);
        let parent = if target.is_empty() { None } else { self.node(&target[..target.len() - 1]) };
        let mut select = None;
        let repo = self.s().and_then(|s| s.loc.as_ref()).and_then(|s| Some((*s.kinds.get(&target)?, s.results.get(&target)?)));
        let lines = self.s().and_then(|s| s.loc.as_ref()).and_then(|s| LocView { results: &s.results, kinds: &s.kinds, lines: &s.lines, base: &[] }.lines(&target));

        ui.spacing_mut().item_spacing.y = 4.0;
        let name = display_name(n, self.root_path(), target.is_empty());
        let volume = self.volumes.iter().filter(|v| self.root_path().starts_with(&v.mount)).max_by_key(|v| v.mount.as_os_str().len());
        let used = volume.map(|v| v.total.saturating_sub(v.available)).unwrap_or(0);
        // Share of the parent folder, or of the disk's used space for the scanned folder itself.
        let share = match parent {
            Some(p) => Some((n.size as f64 / p.size.max(1) as f64, display_name(p, self.root_path(), target.len() == 1), p.size)),
            None if used > 0 => Some((n.size as f64 / used as f64, "used disk".to_owned(), used)),
            None => None,
        };
        // Tinted like the item's wedge in the sunburst; the folder on screen itself is indigo.
        let nav = self.nav();
        let glow = if target.len() > nav.len() && target.starts_with(nav) {
            theme::Glow::tinted(theme::PALETTE[target[nav.len()] % theme::PALETTE.len()])
        } else {
            theme::Glow::INDIGO
        };
        let (card, card_resp) = ui.allocate_exact_size(vec2(ui.available_width(), 168.0), Sense::hover());
        selection_card(ui.painter(), card, glow, &name, &tilde(&path), n.is_dir, n.size, share.as_ref());
        card_resp.on_hover_text(path.display().to_string());
        ui.add_space(8.0);

        let second = if n.is_dir { ("Modified", format_date_long(n.modified)) } else { ("Kind", kind_label(&n.name, n.is_dir)) };
        let first = if n.is_dir { ("Files", format_count(n.files.into())) } else { ("Modified", format_date_long(n.modified)) };
        let (row, _) = ui.allocate_exact_size(vec2(ui.available_width(), 52.0), Sense::hover());
        let tile_w = (row.width() - 8.0) / 2.0;
        for (i, (label, value)) in [first, second].iter().enumerate() {
            let tile = Rect::from_min_size(row.min + vec2(i as f32 * (tile_w + 8.0), 0.0), vec2(tile_w, row.height()));
            let p = ui.painter();
            p.rect(tile, 16, theme::TILE, egui::Stroke::new(1.0, Color32::from_white_alpha(16)), egui::StrokeKind::Inside);
            p.text(tile.min + vec2(12.0, 10.0), Align2::LEFT_TOP, *label, theme::regular(11.0), theme::TEXT_3);
            p.with_clip_rect(tile.shrink(4.0)).text(tile.min + vec2(12.0, 26.0), Align2::LEFT_TOP, value, theme::medium(13.0), theme::TEXT);
        }

        let loc_state = self.s().and_then(|s| s.loc.as_ref());
        let inside_repo = loc_state.is_some_and(|s| (0..target.len()).any(|k| s.kinds.contains_key(&target[..k])));
        let below = if repo.is_none() && !inside_repo && n.is_dir { loc_state.and_then(|s| repos_below(&s.results, &target)) } else { None };
        if let Some((_, result)) = repo {
            ui.add_space(18.0);
            theme::group_label(ui, "Code");
            ui.add_space(4.0);
            code_section(ui, result);
        } else if let Some(below) = below {
            ui.add_space(18.0);
            theme::group_label(ui, "Code");
            ui.add_space(4.0);
            match below.lines {
                Some(lines) => {
                    ui.horizontal_wrapped(|ui| {
                        ui.label(RichText::new(format!("{} lines", format_count(lines))).font(theme::semibold(16.0)).color(theme::TEXT));
                        ui.label(RichText::new(repos_phrase(below.repos)).color(theme::TEXT_3));
                    });
                }
                None => {
                    ui.horizontal(|ui| {
                        ui.add(egui::Spinner::new().size(12.0).color(theme::TEXT_3));
                        ui.label(RichText::new("Counting lines of code…").color(theme::TEXT_3));
                    });
                }
            }
        } else if let Some(lines) = lines {
            ui.add_space(18.0);
            theme::group_label(ui, "Code");
            ui.add_space(4.0);
            ui.label(RichText::new(lines_of_code(lines)).font(theme::semibold(20.0)).color(theme::TEXT));
        }

        if n.is_dir && !n.children.is_empty() {
            ui.add_space(18.0);
            theme::group_label(ui, "Largest inside");
            ui.add_space(4.0);
            for (i, child) in n.children.iter().take(if repo.is_some() { 4 } else { 6 }).enumerate() {
                let (r, resp) = ui.allocate_exact_size(vec2(ui.available_width(), 32.0), Sense::click());
                if resp.hovered() {
                    ui.painter().rect_filled(r.expand2(vec2(6.0, 0.0)), 8, theme::TILE);
                }
                let clip = Rect::from_min_max(r.min, pos2(r.max.x - 70.0, r.min.y + 18.0));
                ui.painter().with_clip_rect(clip).text(r.min + vec2(0.0, 2.0), Align2::LEFT_TOP, &child.name, theme::regular(13.0), theme::TEXT);
                ui.painter().text(pos2(r.max.x, r.min.y + 2.0), Align2::RIGHT_TOP, format_size(child.size), theme::regular(13.0), theme::TEXT_2);
                // Scaled to the item itself, so the meters add up to the card's size.
                let track = Rect::from_min_size(pos2(r.min.x, r.min.y + 20.0), vec2(r.width(), 8.0));
                let frac = child.size as f32 / n.size.max(1) as f32;
                theme::dotted_meter(ui.painter(), track, frac, 4.0, 2.0, Color32::from_white_alpha(190), Color32::from_white_alpha(40), false);
                if resp.clicked() {
                    select = Some([target.as_slice(), &[i]].concat());
                }
            }
        }

        if n.is_dir && n.size > 0 {
            self.request_type_breakdown(&target);
            if let Some((p, cats)) = &self.insp_types {
                if *p == target && !cats.is_empty() {
                    ui.add_space(18.0);
                    theme::group_label(ui, "By type");
                    ui.add_space(4.0);
                    type_section(ui, cats);
                }
            }
        }

        let mut trash = false;
        ui.with_layout(Layout::bottom_up(Align::Min), |ui| {
            // Bottom-up: this row sits under the other two buttons.
            let label = format!("Move to {}", bin_name());
            let blocked = if target.is_empty() { Some("The scanned folder itself can't be moved") } else { self.trash_blocked() };
            let button = ui.add_enabled_ui(blocked.is_none(), |ui| theme::pill_button(ui, &label, vec2(ui.available_width(), 34.0))).inner;
            trash = button.on_disabled_hover_text(blocked.unwrap_or_default()).on_hover_text(format!("{label} ({})", trash_shortcut())).clicked();
            ui.add_space(4.0);
            ui.horizontal(|ui| {
                let w = (ui.available_width() - 8.0) / 2.0;
                if theme::pill_button(ui, reveal_label(), vec2(w, 34.0)).on_hover_text(path.display().to_string()).clicked() {
                    reveal(&path);
                }
                if theme::pill_button(ui, "Copy Path", vec2(w, 34.0)).clicked() {
                    ui.ctx().copy_text(path.display().to_string());
                }
            });
        });

        if let Some(s) = select {
            self.set_selected(s);
        }
        if trash {
            self.request_trash(vec![target]);
        }
    }
}

fn trash_shortcut() -> &'static str {
    if cfg!(target_os = "macos") {
        "⌘⌫"
    } else {
        "Ctrl+Delete"
    }
}

/// The selection as a glowing card: name and path, the size in dot-matrix digits, and a dotted
/// meter of its share of `share` = (fraction, of what, that total).
#[allow(clippy::too_many_arguments)]
fn selection_card(painter: &egui::Painter, rect: Rect, glow: theme::Glow, name: &str, path: &str, is_dir: bool, size: u64, share: Option<&(f64, String, u64)>) {
    let pad = 14.0;
    theme::glow_tile(painter, rect, 24.0, glow, theme::INK, 1.0);
    let white = |a: f32| Color32::WHITE.gamma_multiply(a);
    let circle = pos2(rect.right() - pad - 13.0, rect.top() + pad + 13.0);
    painter.circle_filled(circle, 13.0, white(0.14));
    let icon = if is_dir { theme::Icon::Folder } else { theme::Icon::File };
    theme::draw_icon(painter, Rect::from_center_size(circle, vec2(13.0, 13.0)), icon, Color32::WHITE);
    let clip = Rect::from_min_max(rect.min, pos2(circle.x - 18.0, rect.max.y));
    painter.with_clip_rect(clip).text(pos2(rect.left() + pad, rect.top() + pad + 2.0), Align2::LEFT_TOP, name, theme::semibold(15.0), Color32::WHITE);
    painter.with_clip_rect(clip).text(pos2(rect.left() + pad, rect.top() + pad + 22.0), Align2::LEFT_TOP, path, theme::regular(11.5), white(0.6));

    let text = format_size(size);
    let (number, unit) = text.split_once(' ').unwrap_or((text.as_str(), ""));
    let pitch = 6.2_f32.min((rect.width() - 2.0 * pad - 40.0) / theme::dot_digits_width(number, 1.0).max(1.0));
    let top = rect.top() + 64.0;
    theme::dot_digits(painter, pos2(rect.left() + pad + pitch * 0.36, top), number, pitch, Color32::WHITE, true);
    let digits_right = rect.left() + pad + theme::dot_digits_width(number, pitch) + pitch;
    painter.text(pos2(digits_right + 8.0, top + 6.0 * pitch + pitch * 0.4), Align2::LEFT_BOTTOM, unit, theme::regular(12.0), white(0.72));

    if let Some((frac, of, total)) = share {
        let meter = Rect::from_min_size(pos2(rect.left() + pad, rect.bottom() - 22.0), vec2(rect.width() - 2.0 * pad, 12.0));
        let caption_y = meter.top() - 10.0;
        painter.text(pos2(meter.left(), caption_y), Align2::LEFT_CENTER, format!("{:.0}% of {of}", frac * 100.0), theme::regular(11.0), white(0.62));
        painter.text(pos2(meter.right(), caption_y), Align2::RIGHT_CENTER, format_size(*total), theme::regular(11.0), white(0.62));
        theme::dotted_meter(painter, meter, *frac as f32, 6.0, 3.0, white(0.95), white(0.22), true);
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
            let mut detail = format!(
                "{} source files · {} comments · {} blank",
                format_count(s.total.files),
                format_count(s.total.comments),
                format_count(s.total.blanks)
            );
            if s.other.code > 0 {
                detail.push_str(&format!(" · {} lines of data & docs", format_count(s.other.code)));
            }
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
                ui.painter().rect_filled(Rect::from_min_size(pos2(x, bar.min.y), vec2(w, bar.height())), 0, language_color(name));
                x += w;
            }
            ui.add_space(6.0);

            for (name, c) in s.languages.iter().take(6) {
                ui.horizontal(|ui| {
                    let (sw, _) = ui.allocate_exact_size(vec2(8.0, 8.0), Sense::hover());
                    ui.painter().rect_filled(sw, 2, language_color(name));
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

// ── Details panel: file types ─────────────────────────────────────────────

/// Number of categories named in the legend.
const LEGEND_ROWS: usize = 3;

/// The largest `LEGEND_ROWS` categories, skipping empty ones.
fn top_categories(cats: &[(Category, u64)]) -> Vec<(Category, u64)> {
    let mut v: Vec<_> = cats.iter().copied().filter(|c| c.1 > 0).collect();
    v.sort_by(|a, b| b.1.cmp(&a.1));
    v.truncate(LEGEND_ROWS);
    v
}

fn type_section(ui: &mut Ui, cats: &[(Category, u64)]) {
    let total: u64 = cats.iter().map(|c| c.1).sum::<u64>().max(1);
    let (bar, _) = ui.allocate_exact_size(vec2(ui.available_width(), 8.0), Sense::hover());
    ui.painter().rect_filled(bar, 4, theme::RAISED);
    let mut sorted = cats.to_vec();
    sorted.sort_by(|a, b| b.1.cmp(&a.1));
    let mut x = bar.min.x;
    for (c, bytes) in &sorted {
        let w = bar.width() * *bytes as f32 / total as f32;
        ui.painter().rect_filled(Rect::from_min_size(pos2(x, bar.min.y), vec2(w, bar.height())), 0, c.color());
        x += w;
    }
    ui.add_space(6.0);
    for (c, bytes) in top_categories(cats) {
        ui.horizontal(|ui| {
            let (sw, _) = ui.allocate_exact_size(vec2(8.0, 8.0), Sense::hover());
            ui.painter().rect_filled(sw, 2, c.color());
            ui.label(RichText::new(c.label()).color(theme::TEXT));
            ui.with_layout(Layout::right_to_left(Align::Center), |ui| {
                ui.label(RichText::new(format_size(bytes)).font(theme::mono(12.0)).color(theme::TEXT_2));
            });
        });
    }
}

// ── Details panel: code beneath a folder ──────────────────────────────────

#[derive(Debug, PartialEq)]
struct ReposBelow {
    /// None while any of the repos is still being counted.
    lines: Option<u64>,
    repos: usize,
}

/// Lines and repo count of the repos at or below `target`. A repo's count covers only its own files
/// (nested repos are counted separately), so the totals add up without double counting. Failed repos
/// count as zero lines but still as repos.
fn repos_below(results: &HashMap<Vec<usize>, loc::LocResult>, target: &[usize]) -> Option<ReposBelow> {
    let mut found = ReposBelow { lines: Some(0), repos: 0 };
    for (_, r) in results.iter().filter(|(p, _)| p.starts_with(target)) {
        found.repos += 1;
        match (r, found.lines) {
            (loc::LocResult::Pending, _) => found.lines = None,
            (loc::LocResult::Counted(s), Some(n)) => found.lines = Some(n + s.total.code),
            _ => {}
        }
    }
    (found.repos > 0).then_some(found)
}

fn repos_phrase(n: usize) -> String {
    format!("in {} {}", format_count(n as u64), if n == 1 { "repo" } else { "repos" })
}

#[cfg(test)]
mod tests {
    use super::*;

    fn counted(code: u64) -> loc::LocResult {
        let mut s = loc::RepoStats::default();
        s.total.code = code;
        loc::LocResult::Counted(s)
    }

    #[test]
    fn repo_lines_sum_at_and_below_the_folder() {
        let results = HashMap::from([(vec![1, 0], counted(100)), (vec![1, 2], counted(50)), (vec![1, 2, 4], counted(7)), (vec![3], counted(999))]);
        assert_eq!(repos_below(&results, &[1]), Some(ReposBelow { lines: Some(157), repos: 3 }));
        assert_eq!(repos_below(&results, &[1, 2]), Some(ReposBelow { lines: Some(57), repos: 2 }));
        assert_eq!(repos_below(&results, &[5]), None);
        assert_eq!(repos_below(&results, &[]).map(|r| r.repos), Some(4));
    }

    #[test]
    fn pending_repo_hides_the_total_and_failed_adds_nothing() {
        let results = HashMap::from([(vec![0], counted(10)), (vec![1], loc::LocResult::Pending)]);
        assert_eq!(repos_below(&results, &[]), Some(ReposBelow { lines: None, repos: 2 }));
        let results = HashMap::from([(vec![0], counted(10)), (vec![1], loc::LocResult::Failed("x".into()))]);
        assert_eq!(repos_below(&results, &[]), Some(ReposBelow { lines: Some(10), repos: 2 }));
    }

    #[test]
    fn repos_phrase_pluralises() {
        assert_eq!(repos_phrase(1), "in 1 repo");
        assert_eq!(repos_phrase(1200), "in 1,200 repos");
    }

    #[test]
    fn legend_keeps_the_three_largest_non_empty() {
        let cats = [(Category::Image, 5), (Category::Code, 40), (Category::Video, 0), (Category::Other, 20), (Category::Audio, 10)];
        assert_eq!(top_categories(&cats), vec![(Category::Code, 40), (Category::Other, 20), (Category::Audio, 10)]);
        assert_eq!(top_categories(&[]), vec![]);
    }
}
