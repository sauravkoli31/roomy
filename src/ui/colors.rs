use eframe::egui::Color32;

use crate::backend::filetype::Category;

/// Heat-map gradient: 0 = cool blue, 1 = hot red.
pub fn heat(t: f32) -> Color32 {
    const STOPS: [(f32, [u8; 3]); 6] = [
        (0.0, [49, 54, 149]),
        (0.2, [69, 117, 180]),
        (0.4, [116, 196, 160]),
        (0.6, [254, 224, 120]),
        (0.8, [244, 109, 67]),
        (1.0, [190, 24, 38]),
    ];
    let t = t.clamp(0.0, 1.0);
    for pair in STOPS.windows(2) {
        let ((t0, c0), (t1, c1)) = (pair[0], pair[1]);
        if t <= t1 {
            let f = (t - t0) / (t1 - t0);
            let mix = |a: u8, b: u8| (a as f32 + (b as f32 - a as f32) * f).round() as u8;
            return Color32::from_rgb(mix(c0[0], c1[0]), mix(c0[1], c1[1]), mix(c0[2], c1[2]));
        }
    }
    Color32::from_rgb(190, 24, 38)
}

/// Heat colour for a file's age: recently modified files are hot.
pub fn age_color(modified: i64, now: i64) -> Color32 {
    let days = ((now - modified).max(0) as f32) / 86_400.0;
    heat(1.0 - ((days + 1.0).log10() / 3651f32.log10()))
}

pub trait CategoryColor {
    fn color(&self) -> Color32;
}

impl CategoryColor for Category {
    fn color(&self) -> Color32 {
        match self {
            Category::Folder => Color32::from_rgb(120, 130, 150),
            Category::Image => Color32::from_rgb(76, 175, 80),
            Category::Video => Color32::from_rgb(229, 57, 53),
            Category::Audio => Color32::from_rgb(171, 71, 188),
            Category::Archive => Color32::from_rgb(255, 160, 0),
            Category::Document => Color32::from_rgb(30, 136, 229),
            Category::Code => Color32::from_rgb(0, 172, 193),
            Category::Application => Color32::from_rgb(141, 110, 99),
            Category::Other => Color32::from_rgb(158, 158, 158),
        }
    }
}

/// A stable colour per language (FNV-1a hash into the shared palette).
pub fn language_color(name: &str) -> Color32 {
    let hash = name.bytes().fold(0xcbf2_9ce4_8422_2325u64, |h, b| (h ^ b as u64).wrapping_mul(0x0100_0000_01b3));
    crate::ui::theme::PALETTE[(hash % crate::ui::theme::PALETTE.len() as u64) as usize]
}
