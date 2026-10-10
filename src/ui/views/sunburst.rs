//! DaisyDisk-style radial "sunburst" chart: each ring is one directory level.

use std::f32::consts::TAU;

use eframe::egui::{pos2, vec2, Align2, Color32, Mesh, Pos2, Rect, Sense, Shape, Stroke, Ui};

use super::{Interaction, LocView, Zoom};
use crate::backend::model::Node;
use crate::ui::anim::lerp;
use crate::ui::format::{format_count, format_size};
use crate::ui::theme::{self, mix};

const MAX_DEPTH: usize = 6;
/// Segments thinner than this (radians) are merged into a grey "smaller items" wedge.
const MIN_SPAN: f32 = 0.006;
const HINT_HEIGHT: f32 = 36.0;

struct Segment {
    /// `None` for the aggregated "smaller items" wedge.
    path: Option<Vec<usize>>,
    /// Ring index on screen; fractional while zooming, negative rings sit under the centre disc.
    depth: f32,
    a0: f32,
    a1: f32,
    base: Color32,
    is_dir: bool,
}

/// The part of the full chart that is on screen: the arc `w0..w1` is stretched to a full
/// circle and every ring moves `shift` levels inwards.
struct Window<'a> {
    w0: f32,
    w1: f32,
    shift: f32,
    /// While zooming: the zoom target and how far along the zoom is (for colour blending).
    target: Option<(&'a [usize], f32)>,
}

impl Window<'_> {
    fn to_screen(&self, a: f32) -> f32 {
        (a - self.w0) / (self.w1 - self.w0) * TAU
    }
}

/// `node` is drawn normally, or, with `zoom`, part-way towards its descendant `zoom.rel`
/// (no interaction while zooming).
pub fn show(ui: &mut Ui, node: &Node, zoom: Option<Zoom>, loc: Option<LocView>, out: &mut Interaction) {
    let (rect, response) = ui.allocate_exact_size(ui.available_size(), Sense::click());
    let painter = ui.painter_at(rect);

    let chart_rect = Rect::from_min_max(rect.min, pos2(rect.max.x, rect.max.y - HINT_HEIGHT));
    let center = chart_rect.center();
    let radius = (chart_rect.width().min(chart_rect.height()) * 0.5 - 20.0).clamp(80.0, 420.0);
    let r0 = (radius * 0.33).max(70.0);
    let ring = (radius - r0) / MAX_DEPTH as f32;

    let window = match zoom.and_then(|z| arc_of(node, z.rel).map(|arc| (z, arc))) {
        Some((z, (a0, a1))) => Window {
            w0: lerp(0.0, a0, z.amount),
            w1: lerp(TAU, a1, z.amount),
            shift: z.amount * z.rel.len() as f32,
            target: Some((z.rel, z.amount)),
        },
        None => Window { w0: 0.0, w1: TAU, shift: 0.0, target: None },
    };
    let zooming = window.target.is_some();

    let mut segments = Vec::new();
    if node.size > 0 {
        layout(node, &mut Vec::new(), 0, 0.0, TAU, None, &window, &mut segments);
    }

    // Hit testing (not while zooming).
    let mut hovered: Option<Vec<usize>> = None;
    let mut center_hovered = false;
    if let Some(p) = response.hover_pos().filter(|p| !zooming && chart_rect.contains(*p)) {
        let d = p - center;
        let dist = d.length();
        if dist < r0 {
            center_hovered = true;
        } else if dist < radius {
            let depth = ((dist - r0) / ring).floor();
            let angle = (d.y.atan2(d.x) + TAU / 4.0).rem_euclid(TAU);
            hovered = segments
                .iter()
                .find(|s| s.depth == depth && angle >= s.a0 && angle < s.a1)
                .and_then(|s| s.path.clone());
        }
    }

    // Rings. Rings sliding inwards are clipped at the centre disc.
    let mut mesh = Mesh::default();
    for s in &segments {
        let ri = r0 + s.depth * ring + 1.0;
        let ro = ri + ring - 2.0;
        if ro <= r0 + 1.0 {
            continue;
        }
        let ri = ri.max(r0 + 1.0);
        let lit = match (&hovered, &s.path) {
            (Some(h), Some(p)) => p.starts_with(h),
            _ => false,
        };
        let gap = (0.9 / ri).min((s.a1 - s.a0) * 0.25);
        add_sector(&mut mesh, center, ri, ro, s.a0 + gap, s.a1 - gap, segment_color(s, lit));
    }
    painter.add(Shape::mesh(mesh));

    // Names on the two innermost rings where they fit (hidden while zooming).
    for s in segments.iter().filter(|s| !zooming && s.depth <= 1.0) {
        let Some(child) = s.path.as_ref().and_then(|p| node.get(p)) else { continue };
        let mid_r = r0 + (s.depth + 0.5) * ring;
        let galley = painter.layout_no_wrap(child.name.clone(), theme::medium(11.0), theme::BG);
        // Horizontal text must fit both across the ring and along the arc at this angle.
        let a = (s.a0 + s.a1) * 0.5 - TAU / 4.0;
        let (w, h) = (galley.size().x + 8.0, galley.size().y);
        let radial = w * a.cos().abs() + h * a.sin().abs();
        let tangential = w * a.sin().abs() + h * a.cos().abs();
        if radial < ring - 4.0 && tangential < (s.a1 - s.a0) * (mid_r - ring * 0.5) {
            let pos = center + vec2(a.cos(), a.sin()) * mid_r;
            painter.galley(pos - galley.size() * 0.5, galley, theme::BG);
        }
    }

    // Centre disc: the folder being shown (the zoom target once past half way); click to go up.
    let shown = match window.target {
        Some((rel, amount)) if amount > 0.5 => node.get(rel).unwrap_or(node),
        _ => node,
    };
    let disc_fill = if center_hovered { theme::CONTROL } else { theme::SIDEBAR };
    painter.circle(center, r0 - 4.0, disc_fill, Stroke::new(1.0, Color32::from_rgb(0x38, 0x38, 0x3B)));
    painter.text(center - vec2(0.0, 24.0), Align2::CENTER_CENTER, ellipsize(&shown.name, 20), theme::regular(12.0), theme::TEXT_3);
    painter.text(center, Align2::CENTER_CENTER, format_size(shown.size), theme::semibold((r0 * 0.3).clamp(20.0, 32.0)), theme::TEXT);
    let sub = if center_hovered { "Go up one level".to_owned() } else { format!("{} files", format_count(shown.files)) };
    painter.text(center + vec2(0.0, 24.0), Align2::CENTER_CENTER, sub, theme::mono(11.0), theme::TEXT_4);

    painter.text(
        pos2(rect.center().x, rect.max.y - HINT_HEIGHT * 0.5),
        Align2::CENTER_CENTER,
        "Click a segment to open  ·  Click the centre to go up  ·  Backspace to go back",
        theme::regular(12.0),
        theme::TEXT_4,
    );

    if zooming {
        return;
    }
    if response.clicked() {
        if center_hovered {
            out.go_up = true;
        } else if let Some(path) = &hovered {
            if node.get(path).is_some_and(|n| n.is_dir) {
                out.enter = Some(path.clone());
            } else {
                out.selected = Some(path.clone());
            }
        }
    }
    if let Some((path, n)) = hovered.as_ref().and_then(|p| node.get(p).map(|n| (p, n))) {
        let color = segments.iter().find(|s| s.path.as_ref() == Some(path)).map(|s| s.base).unwrap_or(theme::ACCENT);
        let parent = node.get(&path[..path.len() - 1]).unwrap_or(node);
        let extra = loc.and_then(|l| l.get(path)).map(|(_, r)| crate::ui::format::hover_line(r));
        response.on_hover_ui_at_pointer(|ui| hover_card(ui, node, path, n, parent, color, extra));
    }
    out.hovered = hovered;
}

/// The floating card shown next to the pointer.
pub fn hover_card(ui: &mut Ui, root: &Node, path: &[usize], n: &Node, parent: &Node, color: Color32, extra: Option<String>) {
    ui.set_min_width(180.0);
    ui.spacing_mut().item_spacing.y = 3.0;
    let names: Vec<&str> = (1..=path.len()).filter_map(|k| root.get(&path[..k])).map(|n| n.name.as_str()).collect();
    let label = if names.len() > 2 { format!("…/{}", names[names.len() - 2..].join(" / ")) } else { names.join(" / ") };
    ui.horizontal(|ui| {
        let (r, _) = ui.allocate_exact_size(vec2(8.0, 8.0), Sense::hover());
        ui.painter().rect_filled(r, 2, color);
        ui.label(egui_text(&label, theme::semibold(13.0), theme::TEXT));
    });
    let pct = n.size as f64 / parent.size.max(1) as f64 * 100.0;
    ui.label(egui_text(&format!("{} · {pct:.1}% of {}", format_size(n.size), parent.name), theme::mono(12.0), theme::TEXT));
    let sub = if n.is_dir {
        let dirs = n.children.iter().filter(|c| c.is_dir).count();
        format!("{} folders · {} files · click to open", format_count(dirs as u64), format_count(n.files))
    } else {
        format!("{} · click to select", crate::ui::format::kind_label(&n.name, false))
    };
    ui.label(egui_text(&sub, theme::regular(11.0), theme::TEXT_3));
    if let Some(extra) = extra {
        ui.label(egui_text(&extra, theme::regular(11.0), theme::TEXT_3));
    }
}

fn egui_text(s: &str, font: eframe::egui::FontId, color: Color32) -> eframe::egui::RichText {
    eframe::egui::RichText::new(s).font(font).color(color)
}

fn ellipsize(s: &str, max: usize) -> String {
    if s.chars().count() > max {
        s.chars().take(max - 1).chain(std::iter::once('…')).collect()
    } else {
        s.to_owned()
    }
}

/// The angular range (radians, 0 at the top) that descendant `rel` occupies in `node`'s chart.
fn arc_of(node: &Node, rel: &[usize]) -> Option<(f32, f32)> {
    let (mut a0, mut a1) = (0.0f64, TAU as f64);
    let mut cur = node;
    for &i in rel {
        let total = cur.size.max(1) as f64;
        let before: u64 = cur.children.get(..i)?.iter().map(|c| c.size).sum();
        let child = cur.children.get(i)?;
        let span = a1 - a0;
        a0 += span * before as f64 / total;
        a1 = a0 + span * child.size as f64 / total;
        cur = child;
    }
    (a1 > a0).then_some((a0 as f32, a1 as f32))
}

#[allow(clippy::too_many_arguments)]
fn layout(node: &Node, path: &mut Vec<usize>, depth: usize, a0: f32, a1: f32, base: Option<Color32>, win: &Window, out: &mut Vec<Segment>) {
    let screen_depth = depth as f32 - win.shift;
    if screen_depth >= MAX_DEPTH as f32 || node.size == 0 {
        return;
    }
    let scale = (a1 - a0) as f64 / node.size as f64;
    let stretch = TAU / (win.w1 - win.w0);
    let mut a = a0 as f64;
    for (i, child) in node.children.iter().enumerate() {
        let span = child.size as f64 * scale;
        let (s0, s1) = (a as f32, (a + span) as f32);
        a += span;
        if (span as f32) * stretch < MIN_SPAN {
            // Children are sorted, so everything that remains is smaller still.
            let (c0, c1) = (s0.max(win.w0), a1.min(win.w1));
            if (c1 - c0) * stretch > 0.002 {
                out.push(Segment { path: None, depth: screen_depth, a0: win.to_screen(c0), a1: win.to_screen(c1), base: theme::RAISED, is_dir: false });
            }
            return;
        }
        if s1 <= win.w0 || s0 >= win.w1 {
            continue;
        }
        path.push(i);
        let color = base.unwrap_or(theme::PALETTE[i % theme::PALETTE.len()]);
        // Inside the zoom target, blend towards the colours the target's own chart will use.
        let shown = match win.target {
            Some((rel, amount)) if path.len() > rel.len() && path.starts_with(rel) => {
                mix(color, theme::PALETTE[path[rel.len()] % theme::PALETTE.len()], amount)
            }
            _ => color,
        };
        out.push(Segment {
            path: Some(path.clone()),
            depth: screen_depth,
            a0: win.to_screen(s0.max(win.w0)),
            a1: win.to_screen(s1.min(win.w1)),
            base: shown,
            is_dir: child.is_dir,
        });
        if child.is_dir {
            layout(child, path, depth + 1, s0, s1, Some(color), win, out);
        }
        path.pop();
    }
}

fn segment_color(s: &Segment, lit: bool) -> Color32 {
    if s.path.is_none() {
        return Color32::from_rgb(0x38, 0x38, 0x3C);
    }
    let mut c = mix(s.base, theme::BG, (s.depth.max(0.0) * 0.13).min(0.6));
    if !s.is_dir {
        c = mix(c, theme::TEXT_3, 0.6);
    }
    if lit {
        c = mix(c, Color32::WHITE, 0.28);
    }
    c
}

fn add_sector(mesh: &mut Mesh, c: Pos2, ri: f32, ro: f32, a0: f32, a1: f32, color: Color32) {
    if a1 <= a0 {
        return;
    }
    let steps = (((a1 - a0) * ro / 3.0).ceil() as u32).clamp(1, 360);
    let base = mesh.vertices.len() as u32;
    for k in 0..=steps {
        let a = a0 + (a1 - a0) * k as f32 / steps as f32 - TAU / 4.0;
        let dir = vec2(a.cos(), a.sin());
        mesh.colored_vertex(c + dir * ri, color);
        mesh.colored_vertex(c + dir * ro, color);
    }
    for k in 0..steps {
        let i = base + 2 * k;
        mesh.add_triangle(i, i + 1, i + 2);
        mesh.add_triangle(i + 1, i + 3, i + 2);
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn tree() -> Node {
        let mut a = Node::dir("a".into(), 0);
        a.children = vec![Node::file("x".into(), 30, 0), Node::file("y".into(), 10, 0)];
        a.finalize();
        let mut root = Node::dir("root".into(), 0);
        root.children = vec![Node::file("big".into(), 60, 0), a];
        root.finalize();
        root
    }

    #[test]
    fn arc_of_matches_size_shares() {
        let root = tree(); // big 60 | a 40 (x 30, y 10)
        let close = |(a, b): (f32, f32), (c, d): (f32, f32)| (a - c).abs() < 1e-4 && (b - d).abs() < 1e-4;
        assert!(close(arc_of(&root, &[]).unwrap(), (0.0, TAU)));
        assert!(close(arc_of(&root, &[0]).unwrap(), (0.0, TAU * 0.6)));
        assert!(close(arc_of(&root, &[1]).unwrap(), (TAU * 0.6, TAU)));
        assert!(close(arc_of(&root, &[1, 1]).unwrap(), (TAU * 0.9, TAU)));
        assert!(arc_of(&root, &[5]).is_none());
    }

    #[test]
    fn full_zoom_equals_target_chart() {
        // Zoomed all the way into `a`, its children must cover the whole circle at ring 0.
        let root = tree();
        let (w0, w1) = arc_of(&root, &[1]).unwrap();
        let rel = [1usize];
        let win = Window { w0, w1, shift: 1.0, target: Some((&rel, 1.0)) };
        let mut segs = Vec::new();
        layout(&root, &mut Vec::new(), 0, 0.0, TAU, None, &win, &mut segs);
        let ring0: Vec<_> = segs.iter().filter(|s| s.depth == 0.0).collect();
        assert_eq!(ring0.len(), 2);
        assert!(ring0[0].a0.abs() < 1e-3 && (ring0[1].a1 - TAU).abs() < 1e-3);
        assert!(((ring0[0].a1 - ring0[0].a0) - TAU * 0.75).abs() < 1e-3);
    }
}
