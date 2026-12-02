//! DaisyDisk-style radial "sunburst" chart: each ring is one directory level.

use std::f32::consts::TAU;

use eframe::egui::{pos2, vec2, Align2, Color32, CursorIcon, Id, Mesh, Pos2, Rect, Sense, Shape, Stroke, Ui, UiBuilder, Vec2};

use super::{Interaction, LocView, Zoom};
use crate::backend::model::Node;
use crate::ui::anim::lerp;
use crate::ui::format::{format_count, format_size};
use crate::ui::theme::{self, mix};

const MAX_DEPTH: usize = 6;
/// Segments thinner than this (radians) are merged into a grey "smaller items" wedge.
const MIN_SPAN: f32 = 0.006;
const HINT_HEIGHT: f32 = 36.0;
const MAX_SCALE: f32 = 32.0;

/// Map-style magnification: the chart is scaled about its centre, then moved by `offset`.
#[derive(Clone, Copy, PartialEq, Debug)]
struct Magnify {
    scale: f32,
    offset: Vec2,
}

impl Magnify {
    const IDENTITY: Magnify = Magnify { scale: 1.0, offset: Vec2::ZERO };

    /// Keeps the scale in range and the view's middle at least one unzoomed radius inside the chart.
    fn clamped(self, base_radius: f32) -> Magnify {
        let scale = self.scale.clamp(1.0, MAX_SCALE);
        let max = base_radius * (scale - 1.0);
        let len = self.offset.length();
        let offset = if len > max { self.offset * (max / len) } else { self.offset };
        Magnify { scale, offset }
    }

    /// Zooms by `factor`, keeping the chart point under `pointer` (relative to the unzoomed centre) still.
    fn zoomed(self, pointer: Vec2, factor: f32, base_radius: f32) -> Magnify {
        let scale = (self.scale * factor).clamp(1.0, MAX_SCALE);
        let offset = pointer - (pointer - self.offset) * (scale / self.scale);
        Magnify { scale, offset }.clamped(base_radius)
    }
}

/// The magnification, remembered between frames for the folder it was applied to.
#[derive(Clone, Copy)]
struct ViewState {
    node: usize,
    mag: Magnify,
    resetting: bool,
}

/// The part of a magnified chart that is on screen; everything else is skipped.
struct Cull {
    /// Visible angles as (start, length); `None` when the centre is on screen.
    arc: Option<(f32, f32)>,
    /// Visible rings, as fractional ring indices.
    min_depth: f32,
    max_depth: f32,
}

fn magnify_id() -> Id {
    Id::new("sunburst_magnify")
}

/// Chart angle (0 at the top, clockwise) of the direction `d`.
fn chart_angle(d: Vec2) -> f32 {
    (d.y.atan2(d.x) + TAU / 4.0).rem_euclid(TAU)
}

/// The arc of chart angles (start, length) that `rect` spans as seen from `center`.
fn visible_arc(center: Pos2, rect: Rect) -> Option<(f32, f32)> {
    if rect.contains(center) {
        return None;
    }
    let mid = chart_angle(rect.center() - center);
    let (mut lo, mut hi) = (0.0f32, 0.0f32);
    for corner in [rect.left_top(), rect.right_top(), rect.right_bottom(), rect.left_bottom()] {
        let d = (chart_angle(corner - center) - mid + TAU / 2.0).rem_euclid(TAU) - TAU / 2.0;
        lo = lo.min(d);
        hi = hi.max(d);
    }
    Some(((mid + lo).rem_euclid(TAU), hi - lo))
}

fn arc_overlaps((start, len): (f32, f32), a0: f32, a1: f32) -> bool {
    let d = (a0 - start).rem_euclid(TAU);
    d < len || d + (a1 - a0) > TAU
}

/// The largest piece of `a0..a1` (within 0..TAU) that lies inside the arc.
fn clip_to_arc((start, len): (f32, f32), a0: f32, a1: f32) -> Option<(f32, f32)> {
    [-TAU, 0.0, TAU]
        .into_iter()
        .map(|k| (a0.max(start + k), a1.min(start + len + k)))
        .filter(|(lo, hi)| hi > lo)
        .max_by(|a, b| (a.1 - a.0).total_cmp(&(b.1 - b.0)))
}

/// The distances along the ray `origin + t * dir` (t >= 0) that are inside `rect`.
fn ray_range(origin: Pos2, dir: Vec2, rect: Rect) -> Option<(f32, f32)> {
    let (mut t0, mut t1) = (0.0f32, f32::INFINITY);
    for (o, d, lo, hi) in [(origin.x, dir.x, rect.min.x, rect.max.x), (origin.y, dir.y, rect.min.y, rect.max.y)] {
        if d.abs() < 1e-6 {
            if o < lo || o > hi {
                return None;
            }
        } else {
            let (a, b) = ((lo - o) / d, (hi - o) / d);
            t0 = t0.max(a.min(b));
            t1 = t1.min(a.max(b));
        }
    }
    (t1 > t0).then_some((t0, t1))
}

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
    /// Segments thinner than this on screen (radians) are merged; shrinks as the chart is magnified.
    min_span: f32,
    cull: Option<Cull>,
}

impl Window<'_> {
    fn to_screen(&self, a: f32) -> f32 {
        (a - self.w0) / (self.w1 - self.w0) * TAU
    }
}

/// `node` is drawn normally, or, with `zoom`, part-way towards its descendant `zoom.rel`
/// (no interaction while zooming).
pub fn show(ui: &mut Ui, node: &Node, zoom: Option<Zoom>, loc: Option<LocView>, out: &mut Interaction) {
    let (rect, response) = ui.allocate_exact_size(ui.available_size(), Sense::click_and_drag());
    let chart_rect = Rect::from_min_max(rect.min, pos2(rect.max.x, rect.max.y - HINT_HEIGHT));
    let painter = ui.painter_at(chart_rect);
    let base_center = chart_rect.center();
    let base_radius = (chart_rect.width().min(chart_rect.height()) * 0.5 - 20.0).clamp(80.0, 420.0);

    let drill = zoom.and_then(|z| arc_of(node, z.rel).map(|arc| (z, arc)));
    let zooming = drill.is_some();

    // Magnification: scroll or pinch zooms around the pointer, drag pans. It belongs to the folder
    // on screen and is dropped while a drill-in animation plays.
    let state_id = magnify_id();
    let key = node as *const Node as usize;
    let mut state = ui
        .data(|d| d.get_temp::<ViewState>(state_id))
        .filter(|s| s.node == key && !zooming)
        .unwrap_or(ViewState { node: key, mag: Magnify::IDENTITY, resetting: false });
    if !zooming {
        if let Some(p) = response.hover_pos().filter(|p| chart_rect.contains(*p)) {
            let (pinch, scroll) = ui.input(|i| (i.zoom_delta(), i.smooth_scroll_delta.y));
            let factor = pinch * (scroll * 0.004).exp();
            if factor != 1.0 {
                state.mag = state.mag.zoomed(p - base_center, factor, base_radius);
                state.resetting = false;
            }
        }
        if response.dragged() {
            state.mag.offset += response.drag_delta();
            state.resetting = false;
            ui.ctx().set_cursor_icon(CursorIcon::Grabbing);
        }
        if response.double_clicked() {
            state.resetting = true;
        }
        if state.resetting {
            let k = (-ui.input(|i| i.stable_dt).min(0.1) * 14.0).exp();
            state.mag.scale = state.mag.scale.powf(k);
            state.mag.offset *= k;
            if state.mag.scale < 1.004 {
                state.mag = Magnify::IDENTITY;
                state.resetting = false;
            }
            ui.ctx().request_repaint();
        }
        state.mag = state.mag.clamped(base_radius);
    }
    ui.data_mut(|d| d.insert_temp(state_id, state));
    let mag = state.mag;

    let center = base_center + mag.offset;
    let radius = base_radius * mag.scale;
    let base_r0 = (base_radius * 0.33).max(70.0);
    let r0 = base_r0 * mag.scale;
    let ring = (radius - r0) / MAX_DEPTH as f32;

    let cull = (mag.scale > 1.0).then(|| {
        let nearest = chart_rect.clamp(center);
        let far = [chart_rect.left_top(), chart_rect.right_top(), chart_rect.right_bottom(), chart_rect.left_bottom()]
            .into_iter()
            .map(|c| (c - center).length())
            .fold(0.0, f32::max);
        Cull {
            arc: visible_arc(center, chart_rect),
            min_depth: ((nearest - center).length() - r0) / ring,
            max_depth: (far - r0) / ring,
        }
    });
    let min_span = MIN_SPAN / mag.scale;
    let window = match drill {
        Some((z, (a0, a1))) => Window {
            w0: lerp(0.0, a0, z.amount),
            w1: lerp(TAU, a1, z.amount),
            shift: z.amount * z.rel.len() as f32,
            target: Some((z.rel, z.amount)),
            min_span,
            cull,
        },
        None => Window { w0: 0.0, w1: TAU, shift: 0.0, target: None, min_span, cull },
    };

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
            let angle = chart_angle(d);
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

    // Names wherever they fit, placed in the part of the segment that is on screen (hidden while zooming).
    for s in segments.iter().filter(|_| !zooming) {
        let Some(path) = &s.path else { continue };
        let ri = r0 + s.depth * ring;
        let (a0, a1) = match window.cull.as_ref().and_then(|c| c.arc) {
            Some(arc) => match clip_to_arc(arc, s.a0, s.a1) {
                Some(part) => part,
                None => continue,
            },
            None => (s.a0, s.a1),
        };
        if (a1 - a0) * ri < 14.0 {
            continue;
        }
        let a = (a0 + a1) * 0.5 - TAU / 4.0;
        let dir = vec2(a.cos(), a.sin());
        let Some((t0, t1)) = ray_range(center, dir, chart_rect) else { continue };
        let (v0, v1) = (ri.max(t0), (ri + ring).min(t1));
        if v1 - v0 < 14.0 {
            continue;
        }
        let Some(child) = node.get(path) else { continue };
        let fill = segment_color(s, false);
        let dark = u32::from(fill.r()) * 3 + u32::from(fill.g()) * 6 + u32::from(fill.b()) < 1100;
        let color = if dark { theme::TEXT } else { theme::BG };
        let galley = painter.layout_no_wrap(child.name.to_string(), theme::medium(11.0), color);
        // Horizontal text must fit both across the ring and along the arc at this angle.
        let (w, h) = (galley.size().x + 8.0, galley.size().y);
        let radial = w * a.cos().abs() + h * a.sin().abs();
        let tangential = w * a.sin().abs() + h * a.cos().abs();
        let mid_r = (v0 + v1) * 0.5;
        if radial < v1 - v0 - 4.0 && tangential < (a1 - a0) * (mid_r - radial * 0.5) {
            painter.galley(center + dir * mid_r - galley.size() * 0.5, galley, color);
        }
    }

    // Centre disc: the folder being shown (the zoom target once past half way); click to go up.
    let shown = match window.target {
        Some((rel, amount)) if amount > 0.5 => node.get(rel).unwrap_or(node),
        _ => node,
    };
    let disc_fill = if center_hovered { theme::CONTROL } else { theme::SIDEBAR };
    let disc_line = Color32::from_rgb(0x38, 0x38, 0x3B);
    if r0 < 400.0 {
        painter.circle(center, r0 - 4.0, disc_fill, Stroke::new(1.0, disc_line));
    } else {
        // A magnified disc is drawn as a mesh: a stock circle this large shows its corners.
        let mut disc = Mesh::default();
        add_sector(&mut disc, center, 0.0, r0 - 4.5, 0.0, TAU, disc_fill);
        add_sector(&mut disc, center, r0 - 4.5, r0 - 3.5, 0.0, TAU, disc_line);
        painter.add(Shape::mesh(disc));
    }
    painter.text(center - vec2(0.0, 24.0), Align2::CENTER_CENTER, ellipsize(&shown.name, 20), theme::regular(12.0), theme::TEXT_3);
    painter.text(center, Align2::CENTER_CENTER, format_size(shown.size), theme::semibold((base_r0 * 0.3).clamp(20.0, 32.0)), theme::TEXT);
    let sub = if center_hovered { "Go up one level".to_owned() } else { format!("{} files", format_count(shown.files.into())) };
    painter.text(center + vec2(0.0, 24.0), Align2::CENTER_CENTER, sub, theme::mono(11.0), theme::TEXT_4);

    ui.painter_at(rect).text(
        pos2(rect.center().x, rect.max.y - HINT_HEIGHT * 0.5),
        Align2::CENTER_CENTER,
        "Scroll to zoom  ·  Drag to pan  ·  Click a segment to open  ·  Click the centre to go up  ·  Backspace to go back",
        theme::regular(12.0),
        theme::TEXT_4,
    );

    if zooming {
        return;
    }
    // Drawn last so it sits on top of the chart.
    if mag.scale > 1.0 {
        let size = vec2(theme::pill_width(ui, "Reset zoom"), 28.0);
        let at = Rect::from_min_size(pos2(chart_rect.max.x - size.x - 4.0, chart_rect.min.y + 4.0), size);
        let reset = ui.scope_builder(UiBuilder::new().max_rect(at), |ui| theme::secondary_button(ui, "Reset zoom", size)).inner;
        if reset.clicked() {
            state.resetting = true;
            ui.data_mut(|d| d.insert_temp(state_id, state));
        }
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
        let extra = loc.and_then(|l| l.hover_line(path));
        response.on_hover_ui_at_pointer(|ui| hover_card(ui, node, path, n, parent, color, extra));
    }
    out.hovered = hovered;
}

/// The floating card shown next to the pointer.
pub fn hover_card(ui: &mut Ui, root: &Node, path: &[usize], n: &Node, parent: &Node, color: Color32, extra: Option<String>) {
    ui.set_min_width(180.0);
    ui.spacing_mut().item_spacing.y = 3.0;
    let names: Vec<&str> = (1..=path.len()).filter_map(|k| root.get(&path[..k])).map(|n| n.name.as_ref()).collect();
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
        format!("{} folders · {} files · click to open", format_count(dirs as u64), format_count(n.files.into()))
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
    // Rings further out than the view are skipped with everything beyond them; rings nearer the
    // centre than the view are walked for their children but not drawn.
    let (arc, ring_visible) = match &win.cull {
        Some(c) if screen_depth >= c.max_depth => return,
        Some(c) => (c.arc, screen_depth + 1.0 > c.min_depth),
        None => (None, true),
    };
    let visible = |v0: f32, v1: f32| arc.is_none_or(|arc| arc_overlaps(arc, v0, v1));
    let scale = (a1 - a0) as f64 / node.size as f64;
    let stretch = TAU / (win.w1 - win.w0);
    let mut a = a0 as f64;
    for (i, child) in node.children.iter().enumerate() {
        let span = child.size as f64 * scale;
        let (s0, s1) = (a as f32, (a + span) as f32);
        a += span;
        if (span as f32) * stretch < win.min_span {
            // Children are sorted, so everything that remains is smaller still.
            let (c0, c1) = (s0.max(win.w0), a1.min(win.w1));
            if (c1 - c0) * stretch > win.min_span / 3.0 && ring_visible && visible(win.to_screen(c0), win.to_screen(c1)) {
                out.push(Segment { path: None, depth: screen_depth, a0: win.to_screen(c0), a1: win.to_screen(c1), base: theme::RAISED, is_dir: false });
            }
            return;
        }
        if s1 <= win.w0 || s0 >= win.w1 {
            continue;
        }
        let (v0, v1) = (win.to_screen(s0.max(win.w0)), win.to_screen(s1.min(win.w1)));
        if !visible(v0, v1) {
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
        if ring_visible {
            out.push(Segment { path: Some(path.clone()), depth: screen_depth, a0: v0, a1: v1, base: shown, is_dir: child.is_dir });
        }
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
        a.children = vec![Node::file("x".into(), 30, 0), Node::file("y".into(), 10, 0)].into();
        a.finalize();
        let mut root = Node::dir("root".into(), 0);
        root.children = vec![Node::file("big".into(), 60, 0), a].into();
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
        let win = Window { w0, w1, shift: 1.0, target: Some((&rel, 1.0)), min_span: MIN_SPAN, cull: None };
        let mut segs = Vec::new();
        layout(&root, &mut Vec::new(), 0, 0.0, TAU, None, &win, &mut segs);
        let ring0: Vec<_> = segs.iter().filter(|s| s.depth == 0.0).collect();
        assert_eq!(ring0.len(), 2);
        assert!(ring0[0].a0.abs() < 1e-3 && (ring0[1].a1 - TAU).abs() < 1e-3);
        assert!(((ring0[0].a1 - ring0[0].a0) - TAU * 0.75).abs() < 1e-3);
    }

    #[test]
    fn zoom_keeps_point_under_pointer() {
        let p = vec2(120.0, -80.0);
        let before = Magnify::IDENTITY.zoomed(vec2(30.0, 40.0), 3.0, 300.0);
        let after = before.zoomed(p, 2.0, 300.0);
        assert_eq!(after.scale, 6.0);
        let chart_point = |m: Magnify| (p - m.offset) / m.scale;
        assert!((chart_point(before) - chart_point(after)).length() < 1e-3);
    }

    #[test]
    fn zoom_and_pan_are_clamped() {
        assert_eq!(Magnify::IDENTITY.zoomed(vec2(50.0, 0.0), 0.5, 300.0), Magnify::IDENTITY);
        assert_eq!(Magnify::IDENTITY.zoomed(Vec2::ZERO, 1000.0, 300.0).scale, MAX_SCALE);
        // At 1x the chart cannot be moved; at 3x by at most two radii.
        assert_eq!(Magnify { scale: 1.0, offset: vec2(40.0, 0.0) }.clamped(300.0).offset, Vec2::ZERO);
        let m = Magnify { scale: 3.0, offset: vec2(0.0, 5000.0) }.clamped(300.0);
        assert!((m.offset.length() - 600.0).abs() < 1e-2);
    }

    #[test]
    fn visible_arc_covers_rect_and_wraps() {
        let rect = Rect::from_min_max(pos2(0.0, 0.0), pos2(100.0, 100.0));
        assert!(visible_arc(pos2(50.0, 50.0), rect).is_none());
        // Centre straight below the view: the view straddles the top of the chart (angle 0).
        let arc = visible_arc(pos2(50.0, 300.0), rect).unwrap();
        assert!(arc.0 > TAU * 0.9 && arc.1 < TAU * 0.2);
        assert!(arc_overlaps(arc, 0.0, 0.01));
        assert!(arc_overlaps(arc, TAU - 0.01, TAU));
        assert!(arc_overlaps(arc, 0.0, TAU));
        assert!(!arc_overlaps(arc, TAU * 0.25, TAU * 0.75));
        // The part of a full-circle segment that is in view is the arc itself, across the seam.
        let (lo, hi) = clip_to_arc(arc, 0.0, TAU).unwrap();
        assert!(hi > lo && hi - lo <= arc.1 + 1e-4);
        assert!(clip_to_arc(arc, TAU * 0.25, TAU * 0.75).is_none());
    }

    #[test]
    fn ray_range_is_the_stretch_inside_the_rect() {
        let rect = Rect::from_min_max(pos2(0.0, 0.0), pos2(100.0, 100.0));
        let (t0, t1) = ray_range(pos2(50.0, 300.0), vec2(0.0, -1.0), rect).unwrap();
        assert!((t0 - 200.0).abs() < 1e-3 && (t1 - 300.0).abs() < 1e-3);
        assert!(ray_range(pos2(50.0, 300.0), vec2(0.0, 1.0), rect).is_none());
        assert!(ray_range(pos2(500.0, 300.0), vec2(0.0, -1.0), rect).is_none());
    }

    /// One big file and 2000 files too small to draw at 1x.
    fn crowded() -> Node {
        let mut root = Node::dir("root".into(), 0);
        let mut children = vec![Node::file("big".into(), 1_000_000, 0)];
        children.extend((0..2000).map(|i| Node::file(format!("f{i}"), 500, 0)));
        root.children = children.into();
        root.finalize();
        root
    }

    fn segments(root: &Node, min_span: f32, cull: Option<Cull>) -> Vec<Segment> {
        let win = Window { w0: 0.0, w1: TAU, shift: 0.0, target: None, min_span, cull };
        let mut segs = Vec::new();
        layout(root, &mut Vec::new(), 0, 0.0, TAU, None, &win, &mut segs);
        segs
    }

    #[test]
    fn small_items_split_out_when_magnified() {
        let root = crowded(); // each small file spans TAU / 4000 = 0.0016 rad
        let plain = segments(&root, MIN_SPAN, None);
        assert_eq!(plain.iter().filter(|s| s.path.is_some()).count(), 1);
        assert_eq!(plain.iter().filter(|s| s.path.is_none()).count(), 1);
        let magnified = segments(&root, MIN_SPAN / 8.0, None);
        assert_eq!(magnified.iter().filter(|s| s.path.is_some()).count(), 2001);
    }

    #[test]
    fn culling_keeps_only_visible_wedges() {
        let root = crowded();
        // A view over the last tenth of the circle, crossing the seam into the big file.
        let arc = (TAU * 0.9, TAU * 0.15);
        let all = segments(&root, MIN_SPAN / 8.0, None);
        let seen = segments(&root, MIN_SPAN / 8.0, Some(Cull { arc: Some(arc), min_depth: -1.0, max_depth: 1.0 }));
        let expected: Vec<_> = all.iter().filter(|s| arc_overlaps(arc, s.a0, s.a1)).map(|s| s.path.clone()).collect();
        assert_eq!(seen.iter().map(|s| s.path.clone()).collect::<Vec<_>>(), expected);
        assert!(seen.len() > 300 && seen.len() < 500);
        assert_eq!(seen[0].path, Some(vec![0]));
        // Rings outside the visible range are not laid out at all.
        assert!(segments(&root, MIN_SPAN, Some(Cull { arc: None, min_depth: 2.0, max_depth: 4.0 })).is_empty());
        assert!(segments(&root, MIN_SPAN, Some(Cull { arc: None, min_depth: -5.0, max_depth: 0.0 })).is_empty());
    }

    use eframe::egui::{self, Event, Modifiers, PointerButton};

    /// Runs one frame of the chart in an 800 x 636 window and returns what the user did in it.
    fn frame(ctx: &egui::Context, node: &Node, events: Vec<Event>) -> Interaction {
        let mut out = Interaction::default();
        let screen = Rect::from_min_size(Pos2::ZERO, vec2(800.0, 636.0));
        let input = egui::RawInput { screen_rect: Some(screen), events, ..Default::default() };
        let _ = ctx.run(input, |ctx| {
            egui::CentralPanel::default().frame(egui::Frame::NONE).show(ctx, |ui| show(ui, node, None, None, &mut out));
        });
        out
    }

    fn button(pos: Pos2, pressed: bool) -> Event {
        Event::PointerButton { pos, button: PointerButton::Primary, pressed, modifiers: Modifiers::NONE }
    }

    fn magnify(ctx: &egui::Context) -> Magnify {
        ctx.data(|d| d.get_temp::<ViewState>(magnify_id())).map_or(Magnify::IDENTITY, |s| s.mag)
    }

    #[test]
    fn scroll_zooms_drag_pans_and_double_click_resets() {
        let ctx = egui::Context::default();
        theme::install(&ctx);
        let root = crowded();
        // The chart is centred at (400, 300); this point is on the innermost ring, over "big".
        let p = pos2(430.0, 300.0 - 100.0);
        frame(&ctx, &root, vec![]);
        frame(&ctx, &root, vec![Event::PointerMoved(p)]);

        // A plain click selects the file under the pointer.
        frame(&ctx, &root, vec![button(p, true)]);
        assert_eq!(frame(&ctx, &root, vec![button(p, false)]).selected, Some(vec![0]));

        // Scrolling magnifies around the pointer: the same file stays under it.
        frame(&ctx, &root, vec![Event::MouseWheel { unit: egui::MouseWheelUnit::Point, delta: vec2(0.0, 300.0), modifiers: Modifiers::NONE }]);
        let mut hovered = None;
        for _ in 0..30 {
            hovered = frame(&ctx, &root, vec![]).hovered;
        }
        let zoomed = magnify(&ctx);
        assert!(zoomed.scale > 2.0 && zoomed.scale < 5.0, "scale {}", zoomed.scale);
        assert_eq!(hovered, Some(vec![0]));

        // Dragging pans by the distance dragged and neither selects nor opens anything.
        let mut acted = frame(&ctx, &root, vec![button(p, true)]).selected.is_some();
        for step in 1..=10 {
            let out = frame(&ctx, &root, vec![Event::PointerMoved(p + vec2(4.0, 2.0) * step as f32)]);
            acted |= out.selected.is_some() || out.enter.is_some() || out.go_up;
        }
        let end = p + vec2(40.0, 20.0);
        let out = frame(&ctx, &root, vec![button(end, false)]);
        acted |= out.selected.is_some() || out.enter.is_some() || out.go_up;
        assert!(!acted);
        let panned = magnify(&ctx);
        assert_eq!(panned.scale, zoomed.scale);
        assert!((panned.offset - zoomed.offset - vec2(40.0, 20.0)).length() < 8.0, "{:?} -> {:?}", zoomed.offset, panned.offset);

        // A double-click eases back to the whole chart.
        for pressed in [true, false, true, false] {
            frame(&ctx, &root, vec![button(end, pressed)]);
        }
        for _ in 0..120 {
            frame(&ctx, &root, vec![]);
        }
        assert_eq!(magnify(&ctx), Magnify::IDENTITY);
    }

    #[test]
    fn scrolling_outside_the_chart_does_not_zoom() {
        let ctx = egui::Context::default();
        theme::install(&ctx);
        let root = crowded();
        frame(&ctx, &root, vec![]);
        // The hint line under the chart is not part of it.
        frame(&ctx, &root, vec![Event::PointerMoved(pos2(400.0, 625.0))]);
        frame(&ctx, &root, vec![Event::MouseWheel { unit: egui::MouseWheelUnit::Point, delta: vec2(0.0, 300.0), modifiers: Modifiers::NONE }]);
        for _ in 0..10 {
            frame(&ctx, &root, vec![]);
        }
        assert_eq!(magnify(&ctx), Magnify::IDENTITY);
    }
}
