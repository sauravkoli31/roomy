//! Squarified, nested treemap. Leaf tiles are coloured as a heat map by size, age or file type.

use eframe::egui::{pos2, vec2, Align2, Color32, FontId, Painter, Pos2, Rect, Sense, Stroke, StrokeKind, Ui};

use super::{Interaction, LocView, Zoom};
use crate::backend::filetype::Category;
use crate::backend::model::Node;
use crate::ui::anim::smoothstep;
use crate::ui::colors::{age_color, heat, CategoryColor};
use crate::ui::format::{format_count, format_date, format_size};

const MAX_DEPTH: usize = 5;
const HEADER: f32 = 15.0;

#[derive(Clone, Copy, PartialEq, Eq)]
pub enum ColorMode {
    Size,
    Age,
    Type,
}

impl ColorMode {
    pub const ALL: [ColorMode; 3] = [ColorMode::Size, ColorMode::Age, ColorMode::Type];

    pub fn label(self) -> &'static str {
        match self {
            ColorMode::Size => "Heat: size",
            ColorMode::Age => "Heat: last modified",
            ColorMode::Type => "File type",
        }
    }
}

struct Tile {
    rect: Rect,
    /// `None` for an aggregated "small items" tile.
    path: Option<Vec<usize>>,
    /// Directory drawn as a frame with its children inside.
    frame: bool,
}

/// `node` is drawn normally, or, with `zoom`, part-way towards its descendant `zoom.rel`
/// (no interaction while zooming).
pub fn show(ui: &mut Ui, node: &Node, mode: ColorMode, zoom: Option<Zoom>, loc: Option<LocView>, out: &mut Interaction) {
    let (rect, response) = ui.allocate_exact_size(ui.available_size(), Sense::click());
    let painter = ui.painter_at(rect);
    let area = rect.shrink(1.0);
    let style = Style {
        mode,
        dark: ui.visuals().dark_mode,
        now: crate::ui::format::now_secs(),
        header_text: ui.visuals().strong_text_color(),
    };

    if let Some(z) = zoom {
        let target = node.get(z.rel);
        match (locate(node, area, z.rel), target) {
            (Some(from), Some(target)) => {
                // The parent's map scales so the target tile fills the view while the
                // target's own map fades in on top of that tile.
                let xf = Xf { from, to: area, t: z.amount };
                let mut back = painter.clone();
                back.set_opacity(1.0 - smoothstep(0.55, 1.0, z.amount));
                paint(&back, node, &tiles_of(node, area), &style, Some(&xf), None);
                let child_rect = xf.rect(from);
                let mut front = painter.clone();
                front.set_opacity(smoothstep(0.1, 0.8, z.amount));
                front.rect_filled(child_rect, 0, crate::ui::theme::BG);
                paint(&front, target, &tiles_of(target, child_rect), &style, None, None);
            }
            (_, target) => {
                // Target too small to have its own tile: crossfade instead.
                let mut p = painter.clone();
                let shown = if z.amount >= 0.5 { target.unwrap_or(node) } else { node };
                p.set_opacity((z.amount * 2.0 - 1.0).abs());
                paint(&p, shown, &tiles_of(shown, area), &style, None, None);
            }
        }
        return;
    }

    let tiles = tiles_of(node, area);
    // Children are pushed after their parents, so the last hit is the deepest.
    let hovered_idx = response.hover_pos().and_then(|p| tiles.iter().rposition(|t| t.rect.contains(p)));
    let hovered = hovered_idx.and_then(|i| tiles[i].path.clone());
    paint(&painter, node, &tiles, &style, None, hovered_idx);

    if let Some(path) = &hovered {
        let n = node.get(path).filter(|_| response.clicked() || response.double_clicked());
        if let Some(n) = n {
            if n.is_dir {
                out.enter = Some(path.clone());
            } else if response.double_clicked() && path.len() > 1 {
                out.enter = Some(path[..path.len() - 1].to_vec());
            } else {
                out.selected = Some(path.clone());
            }
        }
        if let Some(n) = node.get(path) {
            response.on_hover_ui_at_pointer(|ui| {
                ui.strong(&n.name);
                ui.label(format_size(n.size));
                if n.is_dir {
                    ui.label(format!("{} files — click to open", format_count(n.files)));
                } else {
                    ui.label(format!("Modified {}", format_date(n.modified)));
                }
                if let Some((_, r)) = loc.and_then(|l| l.get(path)) {
                    ui.label(crate::ui::format::hover_line(r));
                }
            });
        }
    }
    out.hovered = hovered;
}

struct Style {
    mode: ColorMode,
    dark: bool,
    now: i64,
    header_text: Color32,
}

/// Moves a layout part-way (`t`) from its own coordinates towards a mapping of `from` onto `to`.
struct Xf {
    from: Rect,
    to: Rect,
    t: f32,
}

impl Xf {
    fn pos(&self, p: Pos2) -> Pos2 {
        let scale = self.to.size() / self.from.size().max(vec2(1e-3, 1e-3));
        let mapped = self.to.min + (p - self.from.min) * scale;
        p + (mapped - p) * self.t
    }

    fn rect(&self, r: Rect) -> Rect {
        Rect::from_min_max(self.pos(r.min), self.pos(r.max))
    }
}

/// Paint `tiles` (paths relative to `node`), optionally transformed by `xf`.
fn paint(painter: &Painter, node: &Node, tiles: &[Tile], style: &Style, xf: Option<&Xf>, hovered: Option<usize>) {
    // Size heat is relative to the biggest leaf on screen, on a log scale.
    let max_leaf = tiles
        .iter()
        .filter(|t| !t.frame)
        .filter_map(|t| t.path.as_ref().and_then(|p| node.get(p)))
        .map(|n| n.size)
        .max()
        .unwrap_or(1)
        .max(2);
    let log_max = (max_leaf as f32).ln();
    let log_min = 4096f32.ln().min(log_max - 1.0);

    let dark = style.dark;
    let frame_fill = |depth: usize| {
        let g = if dark { 28 + depth.min(8) as u8 * 10 } else { 235 - depth.min(8) as u8 * 12 };
        Color32::from_gray(g)
    };
    let line = if dark { Color32::from_black_alpha(160) } else { Color32::from_black_alpha(90) };
    let clip = painter.clip_rect();

    for (i, tile) in tiles.iter().enumerate() {
        let r = xf.map_or(tile.rect, |x| x.rect(tile.rect));
        if !clip.intersects(r) {
            continue;
        }
        let Some(path) = &tile.path else {
            painter.rect_filled(r, 0.0, if dark { Color32::from_gray(55) } else { Color32::from_gray(205) });
            continue;
        };
        let Some(n) = node.get(path) else { continue };

        if tile.frame {
            painter.rect_filled(r, 2.0, frame_fill(path.len()));
            painter.rect_stroke(r, 2.0, Stroke::new(1.0, line), StrokeKind::Inside);
            if r.height() > HEADER + 8.0 && r.width() > 40.0 {
                let clip = Rect::from_min_max(r.min + vec2(4.0, 0.0), pos2(r.max.x - 4.0, r.min.y + HEADER));
                let label = format!("{}  {}", n.name, format_size(n.size));
                painter.with_clip_rect(clip.intersect(painter.clip_rect())).text(
                    pos2(clip.min.x, clip.center().y + 1.0),
                    Align2::LEFT_CENTER,
                    label,
                    FontId::proportional(11.0),
                    style.header_text,
                );
            }
        } else {
            let fill = match style.mode {
                ColorMode::Size => heat(((n.size.max(1) as f32).ln() - log_min) / (log_max - log_min)),
                ColorMode::Age => age_color(n.modified, style.now),
                ColorMode::Type => Category::of(&n.name, n.is_dir).color(),
            };
            let fill = if Some(i) == hovered { fill.lerp_to_gamma(Color32::WHITE, 0.35) } else { fill };
            painter.rect_filled(r, 0.0, fill);
            painter.rect_stroke(r, 0.0, Stroke::new(0.5, line), StrokeKind::Inside);
            if r.width() > 46.0 && r.height() > 18.0 {
                let text_clip = r.shrink(3.0);
                let p = painter.with_clip_rect(text_clip.intersect(painter.clip_rect()));
                p.text(text_clip.min, Align2::LEFT_TOP, &n.name, FontId::proportional(11.0), Color32::from_black_alpha(230));
                if r.height() > 32.0 {
                    p.text(text_clip.min + vec2(0.0, 13.0), Align2::LEFT_TOP, format_size(n.size), FontId::proportional(10.0), Color32::from_black_alpha(180));
                }
            }
        }
    }

    if let Some(i) = hovered {
        painter.rect_stroke(tiles[i].rect, 1.0, Stroke::new(2.0, Color32::WHITE), StrokeKind::Inside);
    }
}

fn tiles_of(node: &Node, rect: Rect) -> Vec<Tile> {
    let mut tiles = Vec::new();
    layout(node, rect, &mut Vec::new(), 0, &mut tiles);
    tiles
}

fn layout(node: &Node, rect: Rect, path: &mut Vec<usize>, depth: usize, tiles: &mut Vec<Tile>) {
    let Some((rects, shown)) = child_rects(node, rect) else { return };
    for (i, r) in rects.into_iter().enumerate() {
        if i == shown {
            tiles.push(Tile { rect: r, path: None, frame: false });
            continue;
        }
        let child = &node.children[i];
        path.push(i);
        let inner = nested_rect(child, r, depth);
        tiles.push(Tile { rect: r, path: Some(path.clone()), frame: inner.is_some() });
        if let Some(inner) = inner {
            layout(child, inner, path, depth + 1, tiles);
        }
        path.pop();
    }
}

/// Tile rects for `node`'s children in `rect`, plus how many children get their own tile
/// (the rest share one grey tile at index `shown`).
fn child_rects(node: &Node, rect: Rect) -> Option<(Vec<Rect>, usize)> {
    if node.size == 0 || rect.width() < 1.0 || rect.height() < 1.0 {
        return None;
    }
    // Keep children that get at least a few pixels; the rest become one grey tile.
    let px_per_byte = rect.area() as f64 / node.size as f64;
    let shown = node.children.iter().take_while(|c| c.size as f64 * px_per_byte >= 16.0).count();
    let mut sizes: Vec<f64> = node.children[..shown].iter().map(|c| c.size as f64).collect();
    let rest: u64 = node.children[shown..].iter().map(|c| c.size).sum();
    if rest > 0 {
        sizes.push(rest as f64);
    }
    Some((squarify(&sizes, rect), shown))
}

/// The area inside a directory tile where its children are drawn, if it is nested at all.
fn nested_rect(child: &Node, r: Rect, depth: usize) -> Option<Rect> {
    let nest = child.is_dir && !child.children.is_empty() && depth + 1 < MAX_DEPTH && r.width() > 30.0 && r.height() > 30.0;
    nest.then(|| {
        let header = if r.height() > HEADER + 20.0 { HEADER } else { 2.0 };
        Rect::from_min_max(r.min + vec2(2.0, header), r.max - vec2(2.0, 2.0))
    })
}

/// Where descendant `rel` is drawn when `node` is laid out in `rect`, if it has its own tile.
fn locate(node: &Node, rect: Rect, rel: &[usize]) -> Option<Rect> {
    let (mut cur, mut area) = (node, rect);
    for (depth, &i) in rel.iter().enumerate() {
        let (rects, shown) = child_rects(cur, area)?;
        if i >= shown {
            return None;
        }
        if depth + 1 == rel.len() {
            return Some(rects[i]);
        }
        let child = &cur.children[i];
        area = nested_rect(child, rects[i], depth)?;
        cur = child;
    }
    Some(rect)
}

/// Squarified treemap layout (Bruls, Huizing, van Wijk). `sizes` must be sorted descending.
fn squarify(sizes: &[f64], rect: Rect) -> Vec<Rect> {
    let total: f64 = sizes.iter().sum();
    let mut out = Vec::with_capacity(sizes.len());
    if total <= 0.0 {
        return out;
    }
    let scale = rect.area() as f64 / total;
    let mut r = rect;
    let mut i = 0;
    while i < sizes.len() {
        let short = r.width().min(r.height()).max(1e-3) as f64;
        let mut j = i + 1;
        let mut row = sizes[i] * scale;
        let mut best = worst(&sizes[i..j], row, short, scale);
        while j < sizes.len() {
            let next = row + sizes[j] * scale;
            let w = worst(&sizes[i..=j], next, short, scale);
            if w > best {
                break;
            }
            best = w;
            row = next;
            j += 1;
        }

        if r.width() >= r.height() {
            let col_w = (row / r.height().max(1e-3) as f64) as f32;
            let mut y = r.min.y;
            for &s in &sizes[i..j] {
                let h = (s * scale / col_w.max(1e-3) as f64) as f32;
                out.push(Rect::from_min_size(pos2(r.min.x, y), vec2(col_w, h)));
                y += h;
            }
            r.min.x += col_w;
        } else {
            let row_h = (row / r.width().max(1e-3) as f64) as f32;
            let mut x = r.min.x;
            for &s in &sizes[i..j] {
                let w = (s * scale / row_h.max(1e-3) as f64) as f32;
                out.push(Rect::from_min_size(pos2(x, r.min.y), vec2(w, row_h)));
                x += w;
            }
            r.min.y += row_h;
        }
        i = j;
    }
    out
}

/// Worst aspect ratio in a row laid out along a side of length `short`.
fn worst(row: &[f64], sum: f64, short: f64, scale: f64) -> f64 {
    let max = row.iter().cloned().fold(f64::MIN, f64::max) * scale;
    let min = row.iter().cloned().fold(f64::MAX, f64::min) * scale;
    let (s2, w2) = (sum * sum, short * short);
    f64::max(w2 * max / s2, s2 / (w2 * min))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn squarify_fills_rect() {
        let rect = Rect::from_min_size(pos2(0.0, 0.0), vec2(600.0, 400.0));
        let sizes = [6.0, 6.0, 4.0, 3.0, 2.0, 2.0, 1.0];
        let rects = squarify(&sizes, rect);
        assert_eq!(rects.len(), sizes.len());
        let area: f32 = rects.iter().map(|r| r.area()).sum();
        assert!((area - rect.area()).abs() < 1.0);
        for r in &rects {
            assert!(rect.expand(0.01).contains_rect(*r));
        }
    }

    #[test]
    fn locate_matches_layout() {
        let mut inner = Node::dir("inner".into(), 0);
        inner.children = (0..6).map(|i| Node::file(format!("f{i}"), 1000 * (6 - i), 0)).collect();
        inner.finalize();
        let mut root = Node::dir("root".into(), 0);
        root.children = vec![inner, Node::file("big".into(), 30_000, 0), Node::file("small".into(), 9_000, 0)];
        root.finalize();
        let rect = Rect::from_min_size(pos2(0.0, 0.0), vec2(800.0, 500.0));
        let tiles = tiles_of(&root, rect);
        for tile in tiles.iter().filter(|t| t.path.is_some()) {
            let path = tile.path.as_ref().unwrap();
            assert_eq!(locate(&root, rect, path), Some(tile.rect), "path {path:?}");
        }
        assert_eq!(locate(&root, rect, &[]), Some(rect));
    }
}
