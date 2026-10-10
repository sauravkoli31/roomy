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
pub const CARD: Color32 = Color32::from_rgb(0x2A, 0x2A, 0x2D);
pub const RAISED: Color32 = Color32::from_rgb(0x3A, 0x3A, 0x3E);
pub const LINE: Color32 = Color32::from_rgb(0x33, 0x33, 0x36);
pub const LINE_STRONG: Color32 = Color32::from_rgb(0x44, 0x44, 0x4A);
pub const TEXT: Color32 = Color32::from_rgb(0xEC, 0xEC, 0xEE);
pub const TEXT_2: Color32 = Color32::from_rgb(0xB4, 0xB4, 0xBA);
pub const TEXT_3: Color32 = Color32::from_rgb(0x9A, 0x9A, 0xA0);
pub const TEXT_4: Color32 = Color32::from_rgb(0x8A, 0x8A, 0x90);
pub const ACCENT: Color32 = Color32::from_rgb(0x0A, 0x84, 0xFF);
pub const WARN: Color32 = Color32::from_rgb(0xF0, 0xB3, 0x5A);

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

/// Small uppercase section header ("LOCATIONS").
pub fn section_label(ui: &mut Ui, text: &str) {
    ui.label(egui::RichText::new(text.to_uppercase()).font(semibold(10.5)).color(TEXT_4).extra_letter_spacing(0.7));
}

/// Thin rounded progress track.
pub fn meter(painter: &Painter, rect: Rect, frac: f32, color: Color32) {
    let r = (rect.height() / 2.0).round() as u8;
    painter.rect_filled(rect, r, RAISED);
    let mut fill = rect;
    fill.set_width(rect.width() * frac.clamp(0.0, 1.0));
    if fill.width() > 0.5 {
        painter.rect_filled(fill, r, color);
    }
}

/// Rounded progress bar with a soft accent glow. `fraction` None draws an indeterminate segment
/// sweeping back and forth; `time` is the UI clock in seconds.
pub fn glow_progress(ui: &mut Ui, rect: Rect, fraction: Option<f32>, time: f64) {
    const SWEEP_SECS: f64 = 1.6;
    let painter = ui.painter();
    let r = (rect.height() / 2.0).round() as u8;
    painter.rect_filled(rect, r, RAISED);
    let fill = match fraction {
        Some(f) => {
            let mut fill = rect;
            fill.set_width(rect.width() * f.clamp(0.0, 1.0));
            fill
        }
        None => {
            let phase = (time / SWEEP_SECS).rem_euclid(2.0);
            let t = if phase < 1.0 { phase } else { 2.0 - phase } as f32;
            let eased = t * t * (3.0 - 2.0 * t);
            let w = rect.width() * 0.3;
            Rect::from_min_size(pos2(rect.left() + (rect.width() - w) * eased, rect.top()), vec2(w, rect.height()))
        }
    };
    if fill.width() > 0.5 {
        let halo = Shadow { offset: [0, 0], blur: 6, spread: 0, color: ACCENT.gamma_multiply(0.25) };
        painter.with_clip_rect(rect.expand(6.0)).add(halo.as_shape(fill, r));
        painter.rect_filled(fill, r, ACCENT);
    }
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
    ui.painter().rect(outer, 7, FIELD, Stroke::new(1.0, Color32::from_rgb(0x38, 0x38, 0x3B)), StrokeKind::Inside);
    let mut x = outer.min.x + 2.0;
    let mut picked = None;
    for (i, (label, w)) in labels.iter().zip(&widths).enumerate() {
        let r = Rect::from_min_size(pos2(x, outer.min.y + 2.0), vec2(*w, outer.height() - 4.0));
        let resp = ui.interact(r, ui.id().with(("seg", i)), if enabled { Sense::click() } else { Sense::hover() });
        let on = i == selected;
        if on {
            ui.painter().rect_filled(r, 5, RAISED);
        } else if enabled && resp.hovered() {
            ui.painter().rect_filled(r, 5, Color32::from_rgb(0x2A, 0x2A, 0x2D));
        }
        let color = if !enabled { Color32::from_rgb(0x5E, 0x5E, 0x64) } else if on { Color32::WHITE } else { TEXT_2 };
        ui.painter().text(r.center(), egui::Align2::CENTER_CENTER, *label, font.clone(), color);
        if enabled && resp.clicked() {
            picked = Some(i);
        }
        x += w + 2.0;
    }
    picked
}

/// Flat icon button (toolbar back/forward etc.).
pub fn icon_button(ui: &mut Ui, icon: Icon, enabled: bool, tooltip: &str) -> Response {
    let (rect, resp) = ui.allocate_exact_size(vec2(26.0, 24.0), if enabled { Sense::click() } else { Sense::hover() });
    if enabled && resp.hovered() {
        ui.painter().rect_filled(rect, 6, CONTROL);
    }
    let color = if enabled { TEXT_2 } else { Color32::from_rgb(0x5E, 0x5E, 0x64) };
    draw_icon(ui.painter(), Rect::from_center_size(rect.center(), vec2(14.0, 14.0)), icon, color);
    resp.on_hover_text(tooltip)
}

/// Filled call-to-action button.
pub fn primary_button(ui: &mut Ui, text: &str, size: egui::Vec2) -> Response {
    let (rect, resp) = ui.allocate_exact_size(size, Sense::click());
    let fill = if resp.is_pointer_button_down_on() {
        mix(ACCENT, Color32::BLACK, 0.15)
    } else if resp.hovered() {
        mix(ACCENT, Color32::WHITE, 0.1)
    } else {
        ACCENT
    };
    ui.painter().rect_filled(rect, 7, fill);
    ui.painter().text(rect.center(), egui::Align2::CENTER_CENTER, text, medium(13.0), Color32::WHITE);
    resp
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
        Icon::File => {
            // Page outline with a folded corner.
            painter.add(Shape::closed_line(vec![p(4.0, 1.8), p(9.0, 1.8), p(12.5, 5.3), p(12.5, 14.2), p(4.0, 14.2)], stroke));
            line(vec![p(9.0, 1.8), p(9.0, 5.3), p(12.5, 5.3)]);
        }
    }
}
