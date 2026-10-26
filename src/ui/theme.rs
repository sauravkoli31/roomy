//! "Graphite" theme: colours, fonts, egui visuals and a few shared widgets.

use std::sync::Arc;

use eframe::egui::{
    self, epaint::Shadow, pos2, vec2, Color32, CornerRadius, FontData, FontDefinitions, FontFamily, FontId, Margin, Painter,
    Pos2, Rect, Response, Sense, Shape, Stroke, StrokeKind, TextStyle, Ui,
};

pub const BG: Color32 = Color32::from_rgb(0x1E, 0x1E, 0x20);
pub const BAR: Color32 = Color32::from_rgb(0x25, 0x25, 0x27);
pub const SIDEBAR: Color32 = Color32::from_rgb(0x23, 0x23, 0x25);
pub const FIELD: Color32 = Color32::from_rgb(0x1A, 0x1A, 0x1C);
pub const CONTROL: Color32 = Color32::from_rgb(0x2E, 0x2E, 0x31);
pub const RAISED: Color32 = Color32::from_rgb(0x3A, 0x3A, 0x3E);
pub const LINE: Color32 = Color32::from_rgb(0x33, 0x33, 0x36);
pub const LINE_STRONG: Color32 = Color32::from_rgb(0x44, 0x44, 0x4A);
pub const TEXT: Color32 = Color32::from_rgb(0xEC, 0xEC, 0xEE);
pub const TEXT_2: Color32 = Color32::from_rgb(0xB4, 0xB4, 0xBA);
pub const TEXT_3: Color32 = Color32::from_rgb(0x9A, 0x9A, 0xA0);
pub const TEXT_4: Color32 = Color32::from_rgb(0x8A, 0x8A, 0x90);
pub const ACCENT: Color32 = Color32::from_rgb(0x0A, 0x84, 0xFF);
pub const WARN: Color32 = Color32::from_rgb(0xF0, 0xB3, 0x5A);
/// Near-black behind the sidebar's glowing tiles.
pub const INK: Color32 = Color32::from_rgb(0x0C, 0x0C, 0x0E);
pub const TILE: Color32 = Color32::from_rgb(0x17, 0x17, 0x1A);
pub const TILE_HI: Color32 = Color32::from_rgb(0x20, 0x20, 0x24);
/// Marker on dotted meters.
pub const LIME: Color32 = Color32::from_rgb(0xD9, 0xF2, 0x5C);

/// Muted per-folder palette used by the sunburst (one colour per top-level item).
pub const PALETTE: [Color32; 13] = [
    Color32::from_rgb(0x5B, 0x8D, 0xEF),
    Color32::from_rgb(0x4F, 0xB3, 0xA5),
    Color32::from_rgb(0x9B, 0x7A, 0xE0),
    Color32::from_rgb(0xE0, 0xA4, 0x58),
    Color32::from_rgb(0xD9, 0x70, 0x7A),
    Color32::from_rgb(0x6C, 0xC2, 0x8A),
    Color32::from_rgb(0xC9, 0x8B, 0xD6),
    Color32::from_rgb(0x5F, 0xB6, 0xD9),
    Color32::from_rgb(0xD6, 0xB6, 0x5A),
    Color32::from_rgb(0x8A, 0x9B, 0xB5),
    Color32::from_rgb(0xE0, 0x8A, 0x63),
    Color32::from_rgb(0x7F, 0xA7, 0xC9),
    Color32::from_rgb(0xB5, 0xA3, 0x8A),
];

pub fn medium(size: f32) -> FontId {
    FontId::new(size, FontFamily::Name("medium".into()))
}

pub fn semibold(size: f32) -> FontId {
    FontId::new(size, FontFamily::Name("semibold".into()))
}

pub fn regular(size: f32) -> FontId {
    FontId::proportional(size)
}

pub fn mono(size: f32) -> FontId {
    FontId::monospace(size)
}

pub fn mix(a: Color32, b: Color32, t: f32) -> Color32 {
    let l = |x: u8, y: u8| (x as f32 + (y as f32 - x as f32) * t).round() as u8;
    Color32::from_rgb(l(a.r(), b.r()), l(a.g(), b.g()), l(a.b(), b.b()))
}

pub fn install(ctx: &egui::Context) {
    let mut fonts = FontDefinitions::default();
    let add = |fonts: &mut FontDefinitions, name: &str, bytes: &'static [u8]| {
        fonts.font_data.insert(name.to_owned(), Arc::new(FontData::from_static(bytes)));
    };
    add(&mut fonts, "geist", include_bytes!("../../assets/fonts/Geist-Regular.ttf"));
    add(&mut fonts, "geist-medium", include_bytes!("../../assets/fonts/Geist-Medium.ttf"));
    add(&mut fonts, "geist-semibold", include_bytes!("../../assets/fonts/Geist-SemiBold.ttf"));
    add(&mut fonts, "geist-mono", include_bytes!("../../assets/fonts/GeistMono-Regular.ttf"));

    // Keep egui's bundled fonts as fallbacks for symbols Geist lacks.
    let fallbacks: Vec<String> = fonts.families[&FontFamily::Proportional].clone();
    let family = |first: &str| std::iter::once(first.to_owned()).chain(fallbacks.iter().cloned()).collect::<Vec<_>>();
    fonts.families.insert(FontFamily::Proportional, family("geist"));
    fonts.families.insert(FontFamily::Name("medium".into()), family("geist-medium"));
    fonts.families.insert(FontFamily::Name("semibold".into()), family("geist-semibold"));
    fonts.families.get_mut(&FontFamily::Monospace).unwrap().insert(0, "geist-mono".into());
    ctx.set_fonts(fonts);

    ctx.set_theme(egui::Theme::Dark);
    ctx.style_mut_of(egui::Theme::Dark, |style| {
        style.text_styles = [
            (TextStyle::Small, regular(11.0)),
            (TextStyle::Body, regular(13.0)),
            (TextStyle::Button, regular(13.0)),
            (TextStyle::Heading, semibold(18.0)),
            (TextStyle::Monospace, mono(12.0)),
        ]
        .into();
        style.spacing.item_spacing = vec2(8.0, 6.0);
        style.spacing.button_padding = vec2(10.0, 5.0);
        style.spacing.interact_size.y = 26.0;
        // Hover cards and tooltips appear immediately and follow the pointer.
        style.interaction.tooltip_delay = 0.0;
        style.interaction.show_tooltips_only_when_still = false;

        let v = &mut style.visuals;
        v.dark_mode = true;
        v.panel_fill = BG;
        v.window_fill = Color32::from_rgb(0x2C, 0x2C, 0x2F);
        v.window_stroke = Stroke::new(1.0, LINE_STRONG);
        v.window_corner_radius = CornerRadius::same(10);
        v.menu_corner_radius = CornerRadius::same(8);
        v.window_shadow = Shadow { offset: [0, 8], blur: 24, spread: 0, color: Color32::from_black_alpha(115) };
        v.popup_shadow = v.window_shadow;
        v.extreme_bg_color = FIELD;
        v.faint_bg_color = Color32::from_rgb(0x23, 0x23, 0x26);
        v.code_bg_color = FIELD;
        v.warn_fg_color = WARN;
        v.hyperlink_color = Color32::from_rgb(0x4D, 0xA3, 0xFF);
        v.selection.bg_fill = ACCENT;
        v.selection.stroke = Stroke::new(1.0, Color32::WHITE);
        v.text_cursor.stroke = Stroke::new(1.5, ACCENT);
        v.interact_cursor = Some(egui::CursorIcon::PointingHand);

        let radius = CornerRadius::same(7);
        let w = &mut v.widgets;
        w.noninteractive.bg_fill = SIDEBAR;
        w.noninteractive.weak_bg_fill = SIDEBAR;
        w.noninteractive.bg_stroke = Stroke::new(1.0, LINE);
        w.noninteractive.fg_stroke = Stroke::new(1.0, TEXT);
        w.noninteractive.corner_radius = radius;
        w.inactive.bg_fill = CONTROL;
        w.inactive.weak_bg_fill = CONTROL;
        w.inactive.bg_stroke = Stroke::new(1.0, LINE_STRONG);
        w.inactive.fg_stroke = Stroke::new(1.0, TEXT);
        w.inactive.corner_radius = radius;
        w.hovered.bg_fill = Color32::from_rgb(0x38, 0x38, 0x3C);
        w.hovered.weak_bg_fill = Color32::from_rgb(0x38, 0x38, 0x3C);
        w.hovered.bg_stroke = Stroke::new(1.0, Color32::from_rgb(0x55, 0x55, 0x5A));
        w.hovered.fg_stroke = Stroke::new(1.0, Color32::WHITE);
        w.hovered.corner_radius = radius;
        w.hovered.expansion = 0.0;
        w.active.bg_fill = Color32::from_rgb(0x42, 0x42, 0x47);
        w.active.weak_bg_fill = Color32::from_rgb(0x42, 0x42, 0x47);
        w.active.bg_stroke = Stroke::new(1.0, Color32::from_rgb(0x5A, 0x5A, 0x60));
        w.active.fg_stroke = Stroke::new(1.0, Color32::WHITE);
        w.active.corner_radius = radius;
        w.active.expansion = 0.0;
        w.open = w.active;
    });
}

/// Panel frame with a flat fill and inner margin.
pub fn frame(fill: Color32, margin: Margin) -> egui::Frame {
    egui::Frame::new().fill(fill).inner_margin(margin)
}

/// Sentence-case group label for the sidebar and inspector ("Largest inside").
pub fn group_label(ui: &mut Ui, text: &str) {
    ui.label(egui::RichText::new(text).font(medium(12.0)).color(TEXT_3));
    ui.add_space(2.0);
}

/// Small uppercase section header ("LOCATIONS").
pub fn section_label(ui: &mut Ui, text: &str) {
    ui.label(egui::RichText::new(text.to_uppercase()).font(semibold(10.5)).color(TEXT_4).extra_letter_spacing(0.7));
}

/// Tint of a glowing tile: a hot colour spilling down from the top edge over a deep base, and the
/// colour of the inner rim.
#[derive(Clone, Copy)]
pub struct Glow {
    hot: Color32,
    deep: Color32,
    rim: Color32,
}

impl Glow {
    pub const VIOLET: Glow = Glow { hot: Color32::from_rgb(0xD6, 0x60, 0xE2), deep: Color32::from_rgb(0x3B, 0x18, 0x44), rim: Color32::from_rgb(0xE8, 0x8C, 0xFF) };
    pub const INDIGO: Glow = Glow { hot: Color32::from_rgb(0x68, 0x76, 0xFF), deep: Color32::from_rgb(0x1B, 0x1E, 0x4C), rim: Color32::from_rgb(0x8C, 0x96, 0xFF) };
    pub const EMBER: Glow = Glow { hot: Color32::from_rgb(0xFF, 0x78, 0x40), deep: Color32::from_rgb(0x4A, 0x1C, 0x10), rim: Color32::from_rgb(0xFF, 0x96, 0x64) };

    /// A glow in any colour, such as a sunburst wedge's.
    pub fn tinted(c: Color32) -> Glow {
        Glow { hot: c, deep: mix(c, Color32::BLACK, 0.72), rim: mix(c, Color32::WHITE, 0.35) }
    }
}

/// Rounded tile lit from the top edge, with a soft inner rim. `bg` is the colour behind the tile,
/// used to mask the gradient's square corners. `strength` scales the glow (1 = full).
pub fn glow_tile(painter: &Painter, rect: Rect, radius: f32, glow: Glow, bg: Color32, strength: f32) {
    const BOTTOM: Color32 = Color32::from_rgb(0x0D, 0x0A, 0x10);
    const COLS: usize = 6;
    const ROWS: usize = 14;
    let hot_alpha = 0.85 * strength;
    let color_at = |p: Pos2| {
        let t = ((p.y - rect.top()) / rect.height()).clamp(0.0, 1.0);
        let base = mix(mix(glow.deep, BOTTOM, t), bg, 1.0 - strength);
        // Elliptical hot spot centred just above the top edge.
        let dx = (p.x - rect.center().x) / (1.2 * rect.width());
        let dy = (p.y - (rect.top() - 0.1 * rect.height())) / (0.7 * rect.height());
        let a = (1.0 - (dx * dx + dy * dy).sqrt() / 0.62).clamp(0.0, 1.0) * hot_alpha;
        mix(base, glow.hot, a)
    };
    let mut mesh = egui::Mesh::default();
    for row in 0..=ROWS {
        for col in 0..=COLS {
            let p = pos2(
                rect.left() + rect.width() * col as f32 / COLS as f32,
                rect.top() + rect.height() * row as f32 / ROWS as f32,
            );
            mesh.colored_vertex(p, color_at(p));
        }
    }
    let idx = |row: usize, col: usize| (row * (COLS + 1) + col) as u32;
    for row in 0..ROWS {
        for col in 0..COLS {
            mesh.add_triangle(idx(row, col), idx(row, col + 1), idx(row + 1, col));
            mesh.add_triangle(idx(row, col + 1), idx(row + 1, col + 1), idx(row + 1, col));
        }
    }
    painter.add(Shape::mesh(mesh));
    mask_corners(painter, rect, radius, bg);

    // Inner rim: strokes stepping inwards, fading out.
    const RIM_STEPS: usize = 7;
    for i in 0..RIM_STEPS {
        let f = 1.0 - i as f32 / RIM_STEPS as f32;
        let r = rect.shrink(i as f32 + 0.5);
        let alpha = (f * f * 0.5 * strength * 255.0) as u8;
        let rim = Color32::from_rgba_unmultiplied(glow.rim.r(), glow.rim.g(), glow.rim.b(), alpha);
        painter.rect_stroke(r, (radius - i as f32).max(0.0), Stroke::new(1.0, rim), StrokeKind::Middle);
    }
    // Crisp highlight on the outer edge, brighter along the top.
    painter.rect_stroke(rect.shrink(0.5), radius, Stroke::new(1.0, Color32::from_white_alpha(20)), StrokeKind::Middle);
    let top = Rect::from_min_max(rect.min, pos2(rect.max.x, rect.min.y + radius));
    painter
        .with_clip_rect(top)
        .rect_stroke(rect.shrink(0.5), radius, Stroke::new(1.0, Color32::from_white_alpha((40.0 * strength) as u8)), StrokeKind::Middle);
}

/// Paint `bg` over the parts of `rect` outside its rounded corners.
fn mask_corners(painter: &Painter, rect: Rect, radius: f32, bg: Color32) {
    const SEGMENTS: usize = 8;
    let corners = [
        (rect.left_top(), pos2(rect.left() + radius, rect.top() + radius), std::f32::consts::PI),
        (rect.right_top(), pos2(rect.right() - radius, rect.top() + radius), 1.5 * std::f32::consts::PI),
        (rect.right_bottom(), pos2(rect.right() - radius, rect.bottom() - radius), 0.0),
        (rect.left_bottom(), pos2(rect.left() + radius, rect.bottom() - radius), 0.5 * std::f32::consts::PI),
    ];
    for (corner, centre, start) in corners {
        let mut mesh = egui::Mesh::default();
        mesh.colored_vertex(corner, bg);
        for s in 0..=SEGMENTS {
            let a = start + std::f32::consts::FRAC_PI_2 * s as f32 / SEGMENTS as f32;
            mesh.colored_vertex(centre + vec2(a.cos(), a.sin()) * radius, bg);
        }
        for s in 0..SEGMENTS as u32 {
            mesh.add_triangle(0, s + 1, s + 2);
        }
        painter.add(Shape::mesh(mesh));
    }
}

/// 5×7 dot-matrix glyphs, one row per byte, high bit on the left (of five).
fn dot_glyph(c: char) -> Option<[u8; 7]> {
    Some(match c {
        '0' => [0b01110, 0b10001, 0b10011, 0b10101, 0b11001, 0b10001, 0b01110],
        '1' => [0b00100, 0b01100, 0b00100, 0b00100, 0b00100, 0b00100, 0b01110],
        '2' => [0b01110, 0b10001, 0b00001, 0b00010, 0b00100, 0b01000, 0b11111],
        '3' => [0b11110, 0b00001, 0b00001, 0b01110, 0b00001, 0b00001, 0b11110],
        '4' => [0b00010, 0b00110, 0b01010, 0b10010, 0b11111, 0b00010, 0b00010],
        '5' => [0b11111, 0b10000, 0b11110, 0b00001, 0b00001, 0b10001, 0b01110],
        '6' => [0b00110, 0b01000, 0b10000, 0b11110, 0b10001, 0b10001, 0b01110],
        '7' => [0b11111, 0b00001, 0b00010, 0b00100, 0b01000, 0b01000, 0b01000],
        '8' => [0b01110, 0b10001, 0b10001, 0b01110, 0b10001, 0b10001, 0b01110],
        '9' => [0b01110, 0b10001, 0b10001, 0b01111, 0b00001, 0b00010, 0b01100],
        '.' | ',' => [0, 0, 0, 0, 0, 0, 0b00100],
        _ => return None,
    })
}

/// Columns a dot-matrix character takes, without the gap after it.
fn dot_columns(c: char) -> usize {
    if matches!(c, '.' | ',') { 1 } else { 5 }
}

/// Width of `text` drawn by [`dot_digits`] with dots `pitch` apart.
pub fn dot_digits_width(text: &str, pitch: f32) -> f32 {
    let cols: usize = text.chars().filter(|c| dot_glyph(*c).is_some()).map(|c| dot_columns(c) + 1).sum();
    (cols.saturating_sub(1)) as f32 * pitch
}

/// Draw digits as a dot matrix with its top-left dot centred at `origin`; `glow` adds a faint halo.
pub fn dot_digits(painter: &Painter, origin: Pos2, text: &str, pitch: f32, color: Color32, glow: bool) {
    let radius = pitch * 0.36;
    let mut x = origin.x;
    for c in text.chars() {
        let Some(rows) = dot_glyph(c) else { continue };
        // Narrow glyphs keep only their middle column.
        let (first, cols) = if dot_columns(c) == 1 { (2, 1) } else { (0, 5) };
        for (row, bits) in rows.iter().enumerate() {
            for col in 0..cols {
                if bits & (0b10000 >> (first + col)) != 0 {
                    let p = pos2(x + col as f32 * pitch, origin.y + row as f32 * pitch);
                    if glow {
                        painter.circle_filled(p, radius * 1.7, color.gamma_multiply(0.08));
                    }
                    painter.circle_filled(p, radius, color);
                }
            }
        }
        x += (cols + 1) as f32 * pitch;
    }
}

/// A row of dots, lit up to `fraction`, with a lime marker where the lit run ends when `marker`.
#[allow(clippy::too_many_arguments)]
pub fn dotted_meter(painter: &Painter, rect: Rect, fraction: f32, pitch: f32, dot: f32, lit: Color32, unlit: Color32, marker: bool) {
    let n = ((rect.width() / pitch).floor() as usize).max(2);
    let on = ((fraction.clamp(0.0, 1.0) * n as f32).round() as usize).min(n);
    let y = rect.center().y;
    for i in 0..n {
        let p = pos2(rect.left() + dot / 2.0 + i as f32 * pitch, y);
        painter.circle_filled(p, dot / 2.0, if i < on { lit } else { unlit });
    }
    if marker && on > 0 {
        let x = rect.left() + dot / 2.0 + (on as f32 - 0.5) * pitch;
        let marker = Rect::from_center_size(pos2(x, y), vec2(dot, rect.height()));
        painter.rect_filled(marker.expand(1.5), 2, LIME.gamma_multiply(0.25));
        painter.rect_filled(marker, 2, LIME);
    }
}

/// A disc of dots around `center`, leaving `hole` (centred) empty for a readout. With a
/// `progress`, that share of the dots lights up from the bottom; without one they pulse slowly.
pub fn dot_field(painter: &Painter, center: Pos2, radius: f32, pitch: f32, hole: egui::Vec2, progress: Option<f32>, time: f64) {
    let mut dots = Vec::new();
    let steps = (radius / pitch).floor() as i32;
    for iy in -steps..=steps {
        for ix in -steps..=steps {
            let off = vec2(ix as f32, iy as f32) * pitch;
            if off.length() <= radius {
                dots.push(off);
            }
        }
    }
    // Bottom row first, so lighting the first `lit` dots fills the disc from the bottom up.
    dots.sort_by(|a, b| b.y.total_cmp(&a.y));
    let lit = progress.map_or(0, |p| (p.clamp(0.0, 1.0) * dots.len() as f32).round() as usize);
    for (i, off) in dots.iter().enumerate() {
        if off.x.abs() < hole.x / 2.0 && off.y.abs() < hole.y / 2.0 {
            continue;
        }
        let edge = 1.0 - off.length() / radius;
        let alpha = if i < lit {
            0.95
        } else if progress.is_none() {
            let wave = ((time * 1.6 - off.length() as f64 * 0.04).sin() * 0.5 + 0.5) as f32;
            0.1 + 0.3 * edge + 0.25 * wave
        } else {
            0.12 + 0.35 * edge
        };
        painter.circle_filled(center + *off, 1.3, Color32::WHITE.gamma_multiply(alpha));
    }
}

/// Round icon button (sidebar dock).
pub fn circle_button(ui: &mut Ui, icon: Icon, enabled: bool, tooltip: &str) -> Response {
    let (rect, resp) = ui.allocate_exact_size(vec2(34.0, 34.0), if enabled { Sense::click() } else { Sense::hover() });
    let fill = if enabled && resp.hovered() { Color32::from_white_alpha(36) } else { Color32::from_white_alpha(22) };
    ui.painter().circle_filled(rect.center(), 17.0, fill);
    let color = if enabled { TEXT } else { Color32::from_rgb(0x5E, 0x5E, 0x64) };
    draw_icon(ui.painter(), Rect::from_center_size(rect.center(), vec2(15.0, 15.0)), icon, color);
    resp.on_hover_text(tooltip)
}

/// Fully rounded translucent button.
pub fn pill_button(ui: &mut Ui, text: &str, size: egui::Vec2) -> Response {
    let (rect, resp) = ui.allocate_exact_size(size, Sense::click());
    let fill = if resp.hovered() { Color32::from_white_alpha(30) } else { Color32::from_white_alpha(18) };
    let r = (size.y / 2.0).round() as u8;
    ui.painter().rect(rect, r, fill, Stroke::new(1.0, Color32::from_white_alpha(14)), StrokeKind::Inside);
    ui.painter().text(rect.center(), egui::Align2::CENTER_CENTER, text, medium(13.0), TEXT);
    resp
}

/// White pill for the one main action on a screen.
pub fn solid_pill_button(ui: &mut Ui, text: &str, size: egui::Vec2) -> Response {
    let (rect, resp) = ui.allocate_exact_size(size, Sense::click());
    let fill = if resp.is_pointer_button_down_on() {
        Color32::from_rgb(0xD8, 0xD8, 0xDC)
    } else if resp.hovered() {
        Color32::from_rgb(0xEC, 0xEC, 0xEE)
    } else {
        Color32::WHITE
    };
    ui.painter().rect_filled(rect, (size.y / 2.0).round() as u8, fill);
    ui.painter().text(rect.center(), egui::Align2::CENTER_CENTER, text, medium(13.0), INK);
    resp
}

/// Width a pill needs for `text`.
pub fn pill_width(ui: &Ui, text: &str) -> f32 {
    ui.painter().layout_no_wrap(text.to_owned(), medium(13.0), TEXT).size().x + 36.0
}

/// Segmented control. Returns the newly picked index, if any.
pub fn segmented(ui: &mut Ui, labels: &[&str], selected: usize) -> Option<usize> {
    segmented_enabled(ui, labels, selected, true)
}

/// Segmented control that can be dimmed and made inert while there is nothing to switch.
pub fn segmented_enabled(ui: &mut Ui, labels: &[&str], selected: usize, enabled: bool) -> Option<usize> {
    let font = medium(12.0);
    let widths: Vec<f32> = labels
        .iter()
        .map(|l| ui.painter().layout_no_wrap((*l).to_owned(), font.clone(), TEXT).size().x + 20.0)
        .collect();
    let total = widths.iter().sum::<f32>() + 4.0 + 2.0 * (labels.len() as f32 - 1.0);
    let (outer, _) = ui.allocate_exact_size(vec2(total, 24.0), Sense::hover());
    ui.painter().rect(outer, 12, Color32::from_rgb(0x14, 0x14, 0x17), Stroke::new(1.0, Color32::from_white_alpha(16)), StrokeKind::Inside);
    let mut x = outer.min.x + 2.0;
    let mut picked = None;
    for (i, (label, w)) in labels.iter().zip(&widths).enumerate() {
        let r = Rect::from_min_size(pos2(x, outer.min.y + 2.0), vec2(*w, outer.height() - 4.0));
        let resp = ui.interact(r, ui.id().with(("seg", i)), if enabled { Sense::click() } else { Sense::hover() });
        let on = i == selected;
        // The picked segment is a white pill; it stays grey while there is nothing to switch.
        if on {
            ui.painter().rect_filled(r, 10, if enabled { Color32::WHITE } else { RAISED });
        } else if enabled && resp.hovered() {
            ui.painter().rect_filled(r, 10, Color32::from_white_alpha(16));
        }
        let color = if !enabled { Color32::from_rgb(0x5E, 0x5E, 0x64) } else if on { INK } else { TEXT_2 };
        ui.painter().text(r.center(), egui::Align2::CENTER_CENTER, *label, font.clone(), color);
        if enabled && resp.clicked() {
            picked = Some(i);
        }
        x += w + 2.0;
    }
    picked
}

/// Round icon button (toolbar back/forward etc.).
pub fn icon_button(ui: &mut Ui, icon: Icon, enabled: bool, tooltip: &str) -> Response {
    let (rect, resp) = ui.allocate_exact_size(vec2(24.0, 24.0), if enabled { Sense::click() } else { Sense::hover() });
    let fill = match (enabled, resp.hovered()) {
        (false, _) => Color32::from_white_alpha(8),
        (true, false) => Color32::from_white_alpha(18),
        (true, true) => Color32::from_white_alpha(34),
    };
    ui.painter().circle_filled(rect.center(), 12.0, fill);
    let color = if enabled { TEXT } else { Color32::from_rgb(0x55, 0x55, 0x5C) };
    draw_icon(ui.painter(), Rect::from_center_size(rect.center(), vec2(12.0, 12.0)), icon, color);
    resp.on_hover_text(tooltip)
}

/// Outlined secondary button.
pub fn secondary_button(ui: &mut Ui, text: &str, size: egui::Vec2) -> Response {
    let (rect, resp) = ui.allocate_exact_size(size, Sense::click());
    let fill = if resp.hovered() { Color32::from_rgb(0x38, 0x38, 0x3C) } else { CONTROL };
    ui.painter().rect(rect, 7, fill, Stroke::new(1.0, LINE_STRONG), StrokeKind::Inside);
    ui.painter().text(rect.center(), egui::Align2::CENTER_CENTER, text, medium(13.0), TEXT);
    resp
}

#[derive(Clone, Copy)]
pub enum Icon {
    Back,
    Forward,
    Up,
    Disk,
    External,
    Network,
    Folder,
    Home,
    Download,
    Apps,
    Desktop,
    Search,
    FolderSolid,
    File,
    Rescan,
    Close,
}

/// Stroke icons drawn in a 16×16 design grid scaled to `rect`.
pub fn draw_icon(painter: &Painter, rect: Rect, icon: Icon, color: Color32) {
    let s = rect.width() / 16.0;
    let p = |x: f32, y: f32| -> Pos2 { rect.min + vec2(x, y) * s };
    let stroke = Stroke::new(1.4 * s.max(1.0), color);
    let line = |pts: Vec<Pos2>| painter.add(Shape::line(pts, stroke));
    match icon {
        Icon::Back => {
            line(vec![p(10.0, 3.0), p(5.0, 8.0), p(10.0, 13.0)]);
        }
        Icon::Forward => {
            line(vec![p(6.0, 3.0), p(11.0, 8.0), p(6.0, 13.0)]);
        }
        Icon::Up => {
            line(vec![p(3.0, 10.0), p(8.0, 5.0), p(13.0, 10.0)]);
        }
        Icon::Disk => {
            painter.rect_stroke(Rect::from_min_max(p(2.0, 4.0), p(14.0, 12.0)), 2.0 * s, stroke, StrokeKind::Middle);
            painter.circle_filled(p(11.0, 8.0), 0.9 * s, color);
        }
        Icon::External => {
            // Drive case with two feet, a slot line and an activity light.
            painter.rect_stroke(Rect::from_min_max(p(1.5, 4.5), p(14.5, 11.5)), 2.0 * s, stroke, StrokeKind::Middle);
            line(vec![p(4.5, 11.5), p(4.5, 13.5)]);
            line(vec![p(11.5, 11.5), p(11.5, 13.5)]);
            line(vec![p(4.5, 8.0), p(8.5, 8.0)]);
            painter.circle_filled(p(11.5, 8.0), 1.0 * s, color);
        }
        Icon::Network => {
            // Globe: outline, equator and one meridian.
            painter.circle_stroke(p(8.0, 8.0), 6.0 * s, stroke);
            painter.add(Shape::ellipse_stroke(p(8.0, 8.0), vec2(2.6, 6.0) * s, stroke));
            line(vec![p(2.0, 8.0), p(14.0, 8.0)]);
        }
        Icon::Folder => {
            painter.add(Shape::closed_line(
                vec![p(2.0, 4.0), p(6.0, 4.0), p(7.5, 5.5), p(14.0, 5.5), p(14.0, 12.5), p(2.0, 12.5)],
                stroke,
            ));
        }
        Icon::Home => {
            painter.add(Shape::closed_line(vec![p(3.0, 7.0), p(8.0, 2.5), p(13.0, 7.0), p(13.0, 13.5), p(3.0, 13.5)], stroke));
            line(vec![p(6.5, 13.5), p(6.5, 9.5), p(9.5, 9.5), p(9.5, 13.5)]);
        }
        Icon::Download => {
            line(vec![p(8.0, 2.5), p(8.0, 10.0)]);
            line(vec![p(4.5, 6.5), p(8.0, 10.0), p(11.5, 6.5)]);
            line(vec![p(3.0, 13.0), p(13.0, 13.0)]);
        }
        Icon::Apps => {
            for (x, y) in [(2.5, 2.5), (9.0, 2.5), (2.5, 9.0), (9.0, 9.0)] {
                painter.rect_stroke(Rect::from_min_size(p(x, y), vec2(4.5, 4.5) * s), 1.2 * s, stroke, StrokeKind::Middle);
            }
        }
        Icon::Desktop => {
            painter.rect_stroke(Rect::from_min_max(p(2.0, 3.0), p(14.0, 11.0)), 1.5 * s, stroke, StrokeKind::Middle);
            line(vec![p(6.0, 13.5), p(10.0, 13.5)]);
        }
        Icon::Search => {
            painter.circle_stroke(p(7.0, 7.0), 4.5 * s, stroke);
            line(vec![p(10.5, 10.5), p(13.5, 13.5)]);
        }
        Icon::FolderSolid => {
            // Filled folder: tab plus body.
            painter.rect_filled(Rect::from_min_max(p(1.5, 3.0), p(6.5, 6.0)), 1.0 * s, color);
            painter.rect_filled(Rect::from_min_max(p(1.5, 4.5), p(14.5, 13.0)), 1.5 * s, color);
        }
        Icon::Rescan => {
            // Circular arrow: most of a ring with an arrowhead at its open end.
            let pts: Vec<Pos2> = (0..=20)
                .map(|i| {
                    let a = 0.25 * std::f32::consts::PI + 1.6 * std::f32::consts::PI * i as f32 / 20.0;
                    p(8.0 + 5.0 * a.cos(), 8.0 - 5.0 * a.sin())
                })
                .collect();
            line(pts);
            line(vec![p(9.5, 1.8), p(11.6, 4.5), p(8.6, 5.6)]);
        }
        Icon::Close => {
            line(vec![p(4.0, 4.0), p(12.0, 12.0)]);
            line(vec![p(12.0, 4.0), p(4.0, 12.0)]);
        }
        Icon::File => {
            // Page outline with a folded corner.
            painter.add(Shape::closed_line(vec![p(4.0, 1.8), p(9.0, 1.8), p(12.5, 5.3), p(12.5, 14.2), p(4.0, 14.2)], stroke));
            line(vec![p(9.0, 1.8), p(9.0, 5.3), p(12.5, 5.3)]);
        }
    }
}
