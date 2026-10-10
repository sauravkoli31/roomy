//! DaisyDisk-style radial "sunburst" chart: each ring is one directory level.

use std::f32::consts::TAU;

use eframe::egui::{pos2, vec2, Align2, Color32, Mesh, Pos2, Rect, Sense, Shape, Stroke, Ui};

use super::Interaction;
use crate::model::Node;
use crate::theme::{self, mix};
use crate::util::{format_count, format_size};

const MAX_DEPTH: usize = 6;
/// Segments thinner than this (radians) are merged into a grey "smaller items" wedge.
const MIN_SPAN: f32 = 0.006;
const HINT_HEIGHT: f32 = 36.0;

struct Segment {
    /// `None` for the aggregated "smaller items" wedge.
    path: Option<Vec<usize>>,
    depth: usize,
    a0: f32,
    a1: f32,
    base: Color32,
    is_dir: bool,
}

pub fn show(ui: &mut Ui, node: &Node, out: &mut Interaction) {
    let (rect, response) = ui.allocate_exact_size(ui.available_size(), Sense::click());
    let painter = ui.painter_at(rect);

    let chart_rect = Rect::from_min_max(rect.min, pos2(rect.max.x, rect.max.y - HINT_HEIGHT));
    let center = chart_rect.center();
    let radius = (chart_rect.width().min(chart_rect.height()) * 0.5 - 20.0).clamp(80.0, 420.0);
    let r0 = (radius * 0.33).max(70.0);
    let ring = (radius - r0) / MAX_DEPTH as f32;

    let mut segments = Vec::new();
    if node.size > 0 {
        layout(node, &mut Vec::new(), 0, 0.0, TAU, None, &mut segments);
    }

    // Hit testing.
    let mut hovered: Option<Vec<usize>> = None;
    let mut center_hovered = false;
    if let Some(p) = response.hover_pos().filter(|p| chart_rect.contains(*p)) {
        let d = p - center;
        let dist = d.length();
        if dist < r0 {
            center_hovered = true;
        } else if dist < radius {
            let depth = ((dist - r0) / ring) as usize;
            let angle = (d.y.atan2(d.x) + TAU / 4.0).rem_euclid(TAU);
            hovered = segments
                .iter()
                .find(|s| s.depth == depth && angle >= s.a0 && angle < s.a1)
                .and_then(|s| s.path.clone());
        }
    }

    // Rings.
    let mut mesh = Mesh::default();
    for s in &segments {
        let lit = match (&hovered, &s.path) {
            (Some(h), Some(p)) => p.starts_with(h),
            _ => false,
        };
        let ri = r0 + s.depth as f32 * ring + 1.0;
        let ro = ri + ring - 2.0;
        let gap = (0.9 / ri).min((s.a1 - s.a0) * 0.25);
        add_sector(&mut mesh, center, ri, ro, s.a0 + gap, s.a1 - gap, segment_color(s, lit));
    }
    painter.add(Shape::mesh(mesh));

    // Names on the two innermost rings where they fit.
    for s in segments.iter().filter(|s| s.depth <= 1) {
        let Some(child) = s.path.as_ref().and_then(|p| node.get(p)) else { continue };
        let mid_r = r0 + (s.depth as f32 + 0.5) * ring;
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

    // Centre disc: current folder; click to go up.
    let disc_fill = if center_hovered { theme::CONTROL } else { theme::SIDEBAR };
    painter.circle(center, r0 - 4.0, disc_fill, Stroke::new(1.0, Color32::from_rgb(0x38, 0x38, 0x3B)));
    let title = ellipsize(&node.name, 20);
    painter.text(center - vec2(0.0, 24.0), Align2::CENTER_CENTER, title, theme::regular(12.0), theme::TEXT_3);
    painter.text(center, Align2::CENTER_CENTER, format_size(node.size), theme::semibold((r0 * 0.3).clamp(20.0, 32.0)), theme::TEXT);
    let sub = if center_hovered { "Go up one level".to_owned() } else { format!("{} files", format_count(node.files)) };
    painter.text(center + vec2(0.0, 24.0), Align2::CENTER_CENTER, sub, theme::mono(11.0), theme::TEXT_4);

    painter.text(
        pos2(rect.center().x, rect.max.y - HINT_HEIGHT * 0.5),
        Align2::CENTER_CENTER,
        "Click a segment to open  ·  Click the centre to go up  ·  Backspace to go back",
        theme::regular(12.0),
        theme::TEXT_4,
    );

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
        response.on_hover_ui_at_pointer(|ui| hover_card(ui, node, path, n, parent, color));
    }
    out.hovered = hovered;
}

/// The floating card shown next to the pointer.
pub fn hover_card(ui: &mut Ui, root: &Node, path: &[usize], n: &Node, parent: &Node, color: Color32) {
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
        format!("{} · click to select", crate::util::kind_label(&n.name, false))
    };
    ui.label(egui_text(&sub, theme::regular(11.0), theme::TEXT_3));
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

fn layout(node: &Node, path: &mut Vec<usize>, depth: usize, a0: f32, a1: f32, base: Option<Color32>, out: &mut Vec<Segment>) {
    if depth >= MAX_DEPTH || node.size == 0 {
        return;
    }
    let scale = (a1 - a0) as f64 / node.size as f64;
    let mut a = a0 as f64;
    for (i, child) in node.children.iter().enumerate() {
        let span = child.size as f64 * scale;
        if (span as f32) < MIN_SPAN {
            // Children are sorted, so everything that remains is smaller still.
            if a1 - a as f32 > 0.002 {
                out.push(Segment { path: None, depth, a0: a as f32, a1, base: theme::RAISED, is_dir: false });
            }
            return;
        }
        let (s0, s1) = (a as f32, (a + span) as f32);
        let color = base.unwrap_or(theme::PALETTE[i % theme::PALETTE.len()]);
        path.push(i);
        out.push(Segment { path: Some(path.clone()), depth, a0: s0, a1: s1, base: color, is_dir: child.is_dir });
        if child.is_dir {
            layout(child, path, depth + 1, s0, s1, Some(color), out);
        }
        path.pop();
        a += span;
    }
}

fn segment_color(s: &Segment, lit: bool) -> Color32 {
    if s.path.is_none() {
        return Color32::from_rgb(0x38, 0x38, 0x3C);
    }
    let mut c = mix(s.base, theme::BG, (s.depth as f32 * 0.13).min(0.6));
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
