//! Reclaimable items below the folder on screen, grouped, with checkboxes to trash several at once.

use eframe::egui::{pos2, vec2, Align, Align2, Color32, Layout, Rect, RichText, ScrollArea, Sense, Stroke, StrokeKind, Ui};

use crate::backend::analysis::cleanup::{Group, Match};
use crate::ui::format::{format_count, format_size};
use crate::ui::theme;

const ROW: f32 = 32.0;
const KIND_W: f32 = 180.0;
const CHIP_W: f32 = 76.0;
const SIZE_W: f32 = 90.0;

pub struct State<'a> {
    pub matches: &'a [Match],
    /// Whether the match at this index is checked.
    pub checked: &'a dyn Fn(usize) -> bool,
    /// Why the match at this index could not be moved last time, if it failed.
    pub failed: &'a dyn Fn(usize) -> Option<&'a str>,
    /// Index of the match shown in the details panel.
    pub selected: Option<usize>,
    /// "Trash" or "Recycle Bin".
    pub bin: &'a str,
    /// Why nothing can be moved right now.
    pub blocked: Option<&'a str>,
}

#[derive(Debug, PartialEq, Eq)]
pub enum Action {
    Select(usize),
    Open(usize),
    Toggle(usize),
    SelectAllSafe,
    /// Move the checked items.
    Trash,
}

enum Line {
    Header(Group, u64),
    Item(usize),
}

/// "38.6 GB reclaimable in 41 items".
pub fn totals_text(matches: &[Match]) -> String {
    let bytes: u64 = matches.iter().map(|m| m.size).sum();
    format!("{} reclaimable in {}", format_size(bytes), items(matches.iter().map(Match::count).sum()))
}

/// "3 selected · about 12.4 GB".
pub fn selection_text(count: usize, bytes: u64) -> String {
    if count == 0 {
        "Nothing selected".into()
    } else {
        format!("{} selected · about {}", format_count(count as u64), format_size(bytes))
    }
}

fn items(n: usize) -> String {
    format!("{} {}", format_count(n as u64), if n == 1 { "item" } else { "items" })
}

/// Group headers with their totals, each followed by its matches (which arrive grouped).
fn lines(matches: &[Match]) -> Vec<Line> {
    let mut out = Vec::with_capacity(matches.len() + Group::ALL.len());
    for group in Group::ALL {
        let total: u64 = matches.iter().filter(|m| m.group == group).map(|m| m.size).sum();
        if matches.iter().any(|m| m.group == group) {
            out.push(Line::Header(group, total));
            out.extend(matches.iter().enumerate().filter(|(_, m)| m.group == group).map(|(i, _)| Line::Item(i)));
        }
    }
    out
}

pub fn show(ui: &mut Ui, state: &State) -> Option<Action> {
    let mut action = None;
    ui.add_space(6.0);
    ui.horizontal(|ui| {
        ui.heading("Cleanup");
        if !state.matches.is_empty() {
            ui.with_layout(Layout::right_to_left(Align::Center), |ui| {
                ui.label(RichText::new(totals_text(state.matches)).color(theme::TEXT_3));
            });
        }
    });
    ui.add_space(4.0);
    if state.matches.is_empty() {
        ui.label(RichText::new("Nothing to clean up here.").color(theme::TEXT_3));
        return None;
    }

    let picked: Vec<usize> = (0..state.matches.len()).filter(|&i| (state.checked)(i)).collect();
    let picked_bytes: u64 = picked.iter().map(|&i| state.matches[i].size).sum();
    ui.horizontal(|ui| {
        if theme::secondary_button(ui, "Select all safe", vec2(124.0, 28.0)).on_hover_text("Tick everything that is rebuilt automatically").clicked() {
            action = Some(Action::SelectAllSafe);
        }
        ui.with_layout(Layout::right_to_left(Align::Center), |ui| {
            let label = format!("Move to {}", state.bin);
            let enabled = !picked.is_empty() && state.blocked.is_none();
            let width = theme::pill_width(ui, &label);
            let resp = ui.add_enabled_ui(enabled, |ui| theme::solid_pill_button(ui, &label, vec2(width, 28.0))).inner;
            let resp = match state.blocked {
                Some(why) => resp.on_disabled_hover_text(why),
                None => resp.on_disabled_hover_text("Tick the items to move first"),
            };
            if resp.clicked() {
                action = Some(Action::Trash);
            }
            ui.add_space(6.0);
            ui.label(RichText::new(selection_text(picked.len(), picked_bytes)).color(theme::TEXT_2));
        });
    });
    ui.add_space(6.0);

    let lines = lines(state.matches);
    ScrollArea::vertical().auto_shrink(false).show_rows(ui, ROW, lines.len(), |ui, range| {
        ui.spacing_mut().item_spacing.y = 0.0;
        for line in &lines[range] {
            match line {
                Line::Header(group, total) => {
                    let (r, _) = ui.allocate_exact_size(vec2(ui.available_width(), ROW), Sense::hover());
                    let y = r.max.y - 11.0;
                    ui.painter().text(pos2(r.min.x + 10.0, y), Align2::LEFT_CENTER, group.label(), theme::semibold(12.0), theme::TEXT_3);
                    ui.painter().text(pos2(r.max.x - 8.0, y), Align2::RIGHT_CENTER, format_size(*total), theme::semibold(12.0), theme::TEXT_3);
                }
                Line::Item(i) => {
                    if let Some(a) = row(ui, state, *i) {
                        action = Some(a);
                    }
                }
            }
        }
    });
    action
}

fn row(ui: &mut Ui, state: &State, i: usize) -> Option<Action> {
    let m = &state.matches[i];
    let (r, resp) = ui.allocate_exact_size(vec2(ui.available_width(), ROW), Sense::click());
    let p = ui.painter_at(r);
    if state.selected == Some(i) {
        p.rect(r.shrink(0.5), 10, theme::TILE_HI, Stroke::new(1.0, Color32::from_white_alpha(20)), StrokeKind::Inside);
    } else if resp.hovered() {
        p.rect_filled(r, 10, theme::TILE);
    }

    // The box is its own target, laid over the row, so ticking does not also select.
    let checked = (state.checked)(i);
    let square = Rect::from_center_size(pos2(r.min.x + 20.0, r.center().y), vec2(16.0, 16.0));
    let tick = ui.interact(square.expand(6.0), ui.id().with(("cleanup-check", &m.path)), Sense::click());
    if checked {
        p.rect_filled(square, 4, Color32::WHITE);
        let c = square.center();
        let stroke = Stroke::new(1.8, theme::INK);
        p.line_segment([c + vec2(-4.0, 0.0), c + vec2(-1.2, 3.0)], stroke);
        p.line_segment([c + vec2(-1.2, 3.0), c + vec2(4.2, -3.4)], stroke);
    } else {
        let line = if tick.hovered() { theme::TEXT_2 } else { theme::LINE_STRONG };
        p.rect(square, 4, theme::FIELD, Stroke::new(1.0, line), StrokeKind::Inside);
    }

    let fixed = KIND_W + CHIP_W + SIZE_W;
    let name_left = r.min.x + 40.0;
    let name_clip = Rect::from_min_max(pos2(name_left, r.min.y), pos2(r.max.x - fixed - 8.0, r.max.y));
    // The folder part is dimmed so the item's own name stands out.
    let (folder, name) = match m.name.rfind('/') {
        Some(cut) => m.name.split_at(cut + 1),
        None => ("", m.name.as_str()),
    };
    let counted;
    let name = if m.also.is_empty() {
        name
    } else {
        counted = format!("{} {name}", format_count(m.count() as u64));
        &counted
    };
    let folder_rect = p.with_clip_rect(name_clip).text(pos2(name_left, r.center().y), Align2::LEFT_CENTER, folder, theme::regular(13.0), theme::TEXT_3);
    let name_x = if folder.is_empty() { name_left } else { folder_rect.max.x };
    p.with_clip_rect(name_clip).text(pos2(name_x, r.center().y), Align2::LEFT_CENTER, name, theme::regular(13.0), theme::TEXT);

    let mut x = r.max.x - fixed;
    let failed = (state.failed)(i);
    let kind_clip = Rect::from_min_max(pos2(x, r.min.y), pos2(x + KIND_W - 8.0, r.max.y));
    let (kind, kind_color) = match failed {
        Some(_) => ("Couldn't be moved", theme::WARN),
        None => (m.kind, theme::TEXT_3),
    };
    p.with_clip_rect(kind_clip).text(pos2(x, r.center().y), Align2::LEFT_CENTER, kind, theme::regular(12.0), kind_color);
    x += KIND_W;
    let (chip, chip_color) = if m.safe { ("Safe", theme::LIME) } else { ("Review", theme::WARN) };
    let galley = p.layout_no_wrap(chip.to_owned(), theme::medium(11.0), chip_color);
    let chip_rect = Rect::from_min_size(pos2(x, r.center().y - 9.0), vec2(galley.size().x + 14.0, 18.0));
    p.rect(chip_rect, 9, chip_color.gamma_multiply(0.12), Stroke::new(1.0, chip_color.gamma_multiply(0.45)), StrokeKind::Inside);
    p.galley(chip_rect.center() - galley.size() / 2.0, galley, chip_color);
    x += CHIP_W;
    p.text(pos2(x + SIZE_W - 8.0, r.center().y), Align2::RIGHT_CENTER, format_size(m.size), theme::regular(13.0), theme::TEXT_2);

    let hover = match failed {
        Some(why) => format!("{}\nCouldn't be moved: {why}", m.name),
        None if m.group == Group::Clutter => format!("{}\n{} · not needed, the system makes new ones as it goes", m.name, m.kind),
        None if m.safe => format!("{}\n{} · rebuilt automatically when needed", m.name, m.kind),
        None => format!("{}\n{} · can't be recreated, check before removing", m.name, m.kind),
    };
    let resp = resp.on_hover_text(hover);
    if tick.clicked() {
        Some(Action::Toggle(i))
    } else if resp.double_clicked() {
        Some(Action::Open(i))
    } else if resp.clicked() {
        Some(Action::Select(i))
    } else {
        None
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use eframe::egui;

    fn m(name: &str, group: Group, safe: bool, size: u64) -> Match {
        Match { path: vec![size as usize], also: Vec::new(), name: name.into(), group, kind: "Rust build output", safe, size }
    }

    fn sample() -> Vec<Match> {
        vec![m("a/target", Group::Build, true, 4_200_000_000), m("web/node_modules", Group::Deps, true, 7_100_000_000), m("Downloads/x.dmg", Group::Review, false, 1_200_000_000)]
    }

    #[test]
    fn header_and_selection_texts() {
        assert_eq!(totals_text(&sample()), "12.5 GB reclaimable in 3 items");
        assert_eq!(totals_text(&sample()[..1]), "4.20 GB reclaimable in 1 item");
        assert_eq!(selection_text(0, 0), "Nothing selected");
        assert_eq!(selection_text(3, 12_400_000_000), "3 selected · about 12.4 GB");
    }

    #[test]
    fn lines_put_each_group_under_its_header_and_skip_empty_groups() {
        let matches = sample();
        let shape: Vec<String> = lines(&matches)
            .iter()
            .map(|l| match l {
                Line::Header(g, total) => format!("{} {total}", g.label()),
                Line::Item(i) => matches[*i].name.clone(),
            })
            .collect();
        assert_eq!(shape, ["Build output 4200000000", "a/target", "Dependencies 7100000000", "web/node_modules", "Review first 1200000000", "Downloads/x.dmg"]);
    }

    /// Runs the view for two frames with a click at `at` and returns what it reported.
    fn click(matches: &[Match], checked: &[usize], blocked: Option<&str>, at: egui::Pos2) -> Option<Action> {
        let ctx = egui::Context::default();
        theme::install(&ctx);
        let screen = Rect::from_min_size(pos2(0.0, 0.0), vec2(900.0, 500.0));
        let mut result = None;
        let frames = [
            vec![egui::Event::PointerMoved(at)],
            vec![egui::Event::PointerButton { pos: at, button: egui::PointerButton::Primary, pressed: true, modifiers: Default::default() }],
            vec![egui::Event::PointerButton { pos: at, button: egui::PointerButton::Primary, pressed: false, modifiers: Default::default() }],
        ];
        for events in frames {
            let input = egui::RawInput { screen_rect: Some(screen), events, ..Default::default() };
            let _ = ctx.run(input, |ctx| {
                egui::CentralPanel::default().show(ctx, |ui| {
                    let state = State { matches, checked: &|i| checked.contains(&i), failed: &|_| None, selected: None, bin: "Trash", blocked };
                    if let Some(a) = show(ui, &state) {
                        result = Some(a);
                    }
                });
            });
        }
        result
    }

    #[test]
    fn clicking_a_row_selects_and_its_box_toggles() {
        let matches = sample();
        // Probe downwards for the first item row, so the test does not depend on exact paddings.
        let first = (40..200).map(|y| y as f32).find(|&y| matches!(click(&matches, &[], None, pos2(300.0, y)), Some(Action::Select(0)))).expect("a row that selects the first match");
        // Clicks snap to widgets a few pixels away, so `first` can be just above the row: aim at its middle.
        let mid = first + ROW / 2.0;
        assert_eq!(click(&matches, &[], None, pos2(300.0, mid)), Some(Action::Select(0)));
        let box_x = (10..60).map(|x| x as f32).find(|&x| click(&matches, &[], None, pos2(x, mid)) == Some(Action::Toggle(0))).expect("a checkbox on the row");
        assert_eq!(click(&matches, &[], None, pos2(box_x, mid + 2.0 * ROW)), Some(Action::Toggle(1)), "two lines down: the next group's first item");
    }

    #[test]
    fn the_move_button_needs_a_selection_and_no_blocker() {
        let matches = sample();
        let press = |checked: &[usize], blocked| (700..890).step_by(10).find_map(|x| {
            (40..90).step_by(6).find_map(|y| click(&matches, checked, blocked, pos2(x as f32, y as f32)).filter(|a| *a == Action::Trash))
        });
        assert_eq!(press(&[0], None), Some(Action::Trash));
        assert_eq!(press(&[], None), None, "nothing ticked");
        assert_eq!(press(&[0], Some("a scan is running")), None, "blocked");
    }
}
