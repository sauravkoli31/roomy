//! File-type breakdown and largest-files views. Both are computed once per folder and cached.

use std::cmp::Reverse;
use std::collections::{BinaryHeap, HashMap};

use eframe::egui::{pos2, vec2, Align2, Color32, FontId, Grid, Rect, RichText, ScrollArea, Sense, Ui};

use super::Interaction;
use crate::model::Node;
use crate::util::{extension, format_count, format_date, format_size, Category};

const TOP_FILES: usize = 200;

pub struct Stats {
    pub total: u64,
    /// (category, bytes, files), largest first.
    pub categories: Vec<(Category, u64, u64)>,
    /// (extension, bytes, files), largest first.
    pub extensions: Vec<(String, u64, u64)>,
    /// (path relative to the scanned node, bytes), largest first.
    pub top_files: Vec<(Vec<usize>, u64)>,
}

impl Stats {
    pub fn compute(node: &Node) -> Self {
        let mut cats: HashMap<Category, (u64, u64)> = HashMap::new();
        let mut exts: HashMap<String, (u64, u64)> = HashMap::new();
        let mut heap: BinaryHeap<Reverse<(u64, Vec<usize>)>> = BinaryHeap::new();
        walk(node, &mut Vec::new(), &mut cats, &mut exts, &mut heap);

        let mut categories: Vec<_> = cats.into_iter().map(|(c, (b, f))| (c, b, f)).collect();
        categories.sort_by(|a, b| b.1.cmp(&a.1));
        let mut extensions: Vec<_> = exts.into_iter().map(|(e, (b, f))| (e, b, f)).collect();
        extensions.sort_by(|a, b| b.1.cmp(&a.1));
        let mut top_files: Vec<_> = heap.into_iter().map(|Reverse((s, p))| (p, s)).collect();
        top_files.sort_by(|a, b| b.1.cmp(&a.1));
        Self { total: node.size, categories, extensions, top_files }
    }
}

type Tally<K> = HashMap<K, (u64, u64)>;

fn walk(node: &Node, path: &mut Vec<usize>, cats: &mut Tally<Category>, exts: &mut Tally<String>, heap: &mut BinaryHeap<Reverse<(u64, Vec<usize>)>>) {
    for (i, child) in node.children.iter().enumerate() {
        path.push(i);
        if child.is_dir {
            walk(child, path, cats, exts, heap);
        } else {
            let c = cats.entry(Category::of(&child.name, false)).or_default();
            c.0 += child.size;
            c.1 += 1;
            let e = exts.entry(extension(&child.name)).or_default();
            e.0 += child.size;
            e.1 += 1;
            if heap.len() < TOP_FILES {
                heap.push(Reverse((child.size, path.clone())));
            } else if heap.peek().is_some_and(|Reverse((min, _))| child.size > *min) {
                heap.pop();
                heap.push(Reverse((child.size, path.clone())));
            }
        }
        path.pop();
    }
}

pub fn show_types(ui: &mut Ui, stats: &Stats) {
    let total = stats.total.max(1);
    ui.add_space(6.0);
    ui.heading("By category");
    ui.add_space(4.0);

    // One stacked bar for the whole folder.
    let (bar, resp) = ui.allocate_exact_size(vec2(ui.available_width(), 34.0), Sense::hover());
    let painter = ui.painter();
    let mut x = bar.min.x;
    let mut hovered = None;
    for (cat, bytes, files) in &stats.categories {
        let w = bar.width() * (*bytes as f64 / total as f64) as f32;
        let r = Rect::from_min_size(pos2(x, bar.min.y), vec2(w, bar.height()));
        painter.rect_filled(r, 0.0, cat.color());
        if w > 70.0 {
            painter.with_clip_rect(r.shrink(4.0)).text(r.center(), Align2::CENTER_CENTER, cat.label(), FontId::proportional(11.0), Color32::from_black_alpha(220));
        }
        if resp.hover_pos().is_some_and(|p| r.contains(p)) {
            hovered = Some((*cat, *bytes, *files));
        }
        x += w;
    }
    if let Some((cat, bytes, files)) = hovered {
        resp.on_hover_text_at_pointer(format!("{}\n{} in {} files", cat.label(), format_size(bytes), format_count(files)));
    }

    ui.add_space(8.0);
    ui.columns(2, |cols| {
        cols[0].heading("Categories");
        Grid::new("cats").striped(true).num_columns(4).spacing([12.0, 6.0]).show(&mut cols[0], |ui| {
            for (cat, bytes, files) in &stats.categories {
                ui.horizontal(|ui| {
                    let (r, _) = ui.allocate_exact_size(vec2(12.0, 12.0), Sense::hover());
                    ui.painter().rect_filled(r, 2.0, cat.color());
                    ui.label(cat.label());
                });
                ui.label(RichText::new(format_size(*bytes)).strong());
                ui.label(format!("{:.1}%", *bytes as f64 / total as f64 * 100.0));
                ui.label(RichText::new(format_count(*files)).color(ui.visuals().weak_text_color()));
                ui.end_row();
            }
        });

        cols[1].heading("Extensions");
        ScrollArea::vertical().id_salt("exts").show(&mut cols[1], |ui| {
            let max = stats.extensions.first().map(|e| e.1).unwrap_or(1).max(1);
            for (ext, bytes, files) in stats.extensions.iter().take(300) {
                let (r, _) = ui.allocate_exact_size(vec2(ui.available_width(), 20.0), Sense::hover());
                let p = ui.painter();
                let mut bar = Rect::from_min_size(pos2(r.min.x + 90.0, r.min.y + 4.0), vec2(r.width() - 280.0, 12.0));
                bar.set_width(bar.width() * (*bytes as f64 / max as f64) as f32);
                p.text(pos2(r.min.x, r.center().y), Align2::LEFT_CENTER, if ext.starts_with('(') { ext.clone() } else { format!(".{ext}") }, FontId::monospace(12.0), ui.visuals().strong_text_color());
                p.rect_filled(bar, 2.0, Category::of(&format!("x.{ext}"), false).color());
                p.text(pos2(r.max.x - 100.0, r.center().y), Align2::RIGHT_CENTER, format_size(*bytes), FontId::proportional(12.0), ui.visuals().text_color());
                p.text(pos2(r.max.x, r.center().y), Align2::RIGHT_CENTER, format!("{} files", format_count(*files)), FontId::proportional(11.0), ui.visuals().weak_text_color());
            }
        });
    });
}

/// Case-insensitive name search below `node`; the 500 largest matches, largest first.
pub fn search(node: &Node, query: &str) -> Vec<(Vec<usize>, u64)> {
    fn walk(node: &Node, q: &str, path: &mut Vec<usize>, heap: &mut BinaryHeap<Reverse<(u64, Vec<usize>)>>) {
        for (i, child) in node.children.iter().enumerate() {
            path.push(i);
            if child.name.to_lowercase().contains(q) {
                heap.push(Reverse((child.size, path.clone())));
                if heap.len() > 500 {
                    heap.pop();
                }
            }
            if child.is_dir {
                walk(child, q, path, heap);
            }
            path.pop();
        }
    }
    let mut heap = BinaryHeap::new();
    walk(node, &query.to_lowercase(), &mut Vec::new(), &mut heap);
    let mut out: Vec<_> = heap.into_iter().map(|Reverse((s, p))| (p, s)).collect();
    out.sort_by(|a, b| b.1.cmp(&a.1));
    out
}

/// A ranked list of items below `node` (largest files, search results).
pub fn show_path_list(ui: &mut Ui, node: &Node, title: &str, items: &[(Vec<usize>, u64)], selected: Option<&[usize]>, out: &mut Interaction) {
    ui.add_space(6.0);
    ui.heading(title);
    ui.add_space(4.0);
    if items.is_empty() {
        ui.label(RichText::new("Nothing found.").color(crate::theme::TEXT_3));
        return;
    }
    let max = items.first().map(|f| f.1).unwrap_or(1).max(1);
    ScrollArea::vertical().auto_shrink(false).show(ui, |ui| {
        ui.spacing_mut().item_spacing.y = 0.0;
        for (i, (path, bytes)) in items.iter().enumerate() {
            let Some(n) = node.get(path) else { continue };
            let (r, resp) = ui.allocate_exact_size(vec2(ui.available_width(), 26.0), Sense::click());
            let p = ui.painter_at(r);
            let v = ui.visuals();
            if selected == Some(path.as_slice()) {
                p.rect_filled(r, 4, v.selection.bg_fill);
            } else if resp.hovered() {
                p.rect_filled(r, 4, v.widgets.hovered.weak_bg_fill);
            } else if i % 2 == 1 {
                p.rect_filled(r, 0, v.faint_bg_color);
            }
            let bar = Rect::from_min_size(pos2(r.max.x - 300.0, r.min.y + 9.0), vec2(120.0 * (*bytes as f64 / max as f64) as f32, 8.0));
            p.rect_filled(bar, 2, Category::of(&n.name, n.is_dir).color());
            let full: Vec<&str> = (1..=path.len()).filter_map(|k| node.get(&path[..k])).map(|n| n.name.as_str()).collect();
            let clip = Rect::from_min_max(pos2(r.min.x + 10.0, r.min.y), pos2(r.max.x - 310.0, r.max.y));
            let (parent, name) = full.split_at(full.len() - 1);
            let prefix = if parent.is_empty() { String::new() } else { format!("{}/", parent.join("/")) };
            let galley = p.layout_no_wrap(prefix, crate::theme::regular(12.5), v.weak_text_color());
            let w = galley.size().x;
            p.with_clip_rect(clip).galley(pos2(clip.min.x, r.center().y - galley.size().y / 2.0), galley, v.weak_text_color());
            p.with_clip_rect(clip).text(pos2(clip.min.x + w, r.center().y), Align2::LEFT_CENTER, name[0], crate::theme::medium(12.5), v.text_color());
            p.text(pos2(r.max.x - 100.0, r.center().y), Align2::RIGHT_CENTER, format_size(*bytes), FontId::monospace(12.0), v.strong_text_color());
            p.text(pos2(r.max.x - 10.0, r.center().y), Align2::RIGHT_CENTER, format_date(n.modified), FontId::monospace(11.0), v.weak_text_color());
            if resp.double_clicked() {
                let target = if n.is_dir { path.clone() } else { path[..path.len() - 1].to_vec() };
                if !target.is_empty() {
                    out.enter = Some(target);
                }
            } else if resp.clicked() {
                out.selected = Some(path.clone());
            }
            if resp.hovered() {
                out.hovered = Some(path.clone());
            }
        }
    });
}
