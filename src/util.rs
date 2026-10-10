use eframe::egui::Color32;

pub fn format_size(bytes: u64) -> String {
    const UNITS: [&str; 6] = ["B", "KB", "MB", "GB", "TB", "PB"];
    if bytes < 1000 {
        return format!("{bytes} B");
    }
    let mut value = bytes as f64;
    let mut unit = 0;
    while value >= 1000.0 && unit < UNITS.len() - 1 {
        value /= 1000.0;
        unit += 1;
    }
    match value {
        v if v >= 100.0 => format!("{v:.0} {}", UNITS[unit]),
        v if v >= 10.0 => format!("{v:.1} {}", UNITS[unit]),
        v => format!("{v:.2} {}", UNITS[unit]),
    }
}

pub fn format_count(n: u64) -> String {
    let digits = n.to_string();
    let mut out = String::with_capacity(digits.len() + digits.len() / 3);
    for (i, ch) in digits.chars().enumerate() {
        if i > 0 && (digits.len() - i) % 3 == 0 {
            out.push(',');
        }
        out.push(ch);
    }
    out
}

/// Unix seconds to `YYYY-MM-DD` (UTC).
pub fn format_date(secs: i64) -> String {
    if secs <= 0 {
        return "—".into();
    }
    // Howard Hinnant's civil_from_days.
    let z = secs.div_euclid(86_400) + 719_468;
    let era = z.div_euclid(146_097);
    let doe = z - era * 146_097;
    let yoe = (doe - doe / 1460 + doe / 36_524 - doe / 146_096) / 365;
    let doy = doe - (365 * yoe + yoe / 4 - yoe / 100);
    let mp = (5 * doy + 2) / 153;
    let day = doy - (153 * mp + 2) / 5 + 1;
    let month = if mp < 10 { mp + 3 } else { mp - 9 };
    let year = yoe + era * 400 + i64::from(month <= 2);
    format!("{year:04}-{month:02}-{day:02}")
}

pub fn now_secs() -> i64 {
    std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .map(|d| d.as_secs() as i64)
        .unwrap_or(0)
}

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

pub fn extension(name: &str) -> String {
    match name.rsplit_once('.') {
        Some((stem, ext)) if !stem.is_empty() && ext.len() <= 10 => ext.to_ascii_lowercase(),
        _ => "(none)".into(),
    }
}

#[derive(Clone, Copy, PartialEq, Eq, Hash, Debug)]
pub enum Category {
    Folder,
    Image,
    Video,
    Audio,
    Archive,
    Document,
    Code,
    Application,
    Other,
}

impl Category {
    pub fn of(name: &str, is_dir: bool) -> Self {
        let ext = extension(name);
        if is_dir {
            return if matches!(ext.as_str(), "app" | "framework" | "bundle") {
                Category::Application
            } else {
                Category::Folder
            };
        }
        match ext.as_str() {
            "jpg" | "jpeg" | "png" | "gif" | "bmp" | "tif" | "tiff" | "heic" | "webp" | "svg" | "raw"
            | "cr2" | "nef" | "arw" | "dng" | "psd" | "ico" | "icns" => Category::Image,
            "mp4" | "mov" | "mkv" | "avi" | "wmv" | "m4v" | "webm" | "flv" | "mpg" | "mpeg" => Category::Video,
            "mp3" | "wav" | "flac" | "aac" | "m4a" | "ogg" | "aiff" | "aif" | "wma" => Category::Audio,
            "zip" | "tar" | "gz" | "tgz" | "bz2" | "xz" | "7z" | "rar" | "dmg" | "iso" | "pkg" | "zst"
            | "img" => Category::Archive,
            "pdf" | "doc" | "docx" | "xls" | "xlsx" | "ppt" | "pptx" | "txt" | "md" | "rtf" | "pages"
            | "numbers" | "key" | "csv" | "epub" | "odt" => Category::Document,
            "rs" | "c" | "h" | "cpp" | "hpp" | "py" | "js" | "ts" | "tsx" | "jsx" | "go" | "java"
            | "swift" | "kt" | "rb" | "php" | "html" | "css" | "json" | "toml" | "yaml" | "yml" | "xml"
            | "sh" | "sql" | "rlib" | "rmeta" | "o" | "a" => Category::Code,
            "exe" | "dll" | "so" | "dylib" | "app" | "msi" | "deb" | "rpm" | "apk" | "jar" | "wasm" => {
                Category::Application
            }
            _ => Category::Other,
        }
    }

    pub fn label(self) -> &'static str {
        match self {
            Category::Folder => "Folders",
            Category::Image => "Images",
            Category::Video => "Video",
            Category::Audio => "Audio",
            Category::Archive => "Archives & disk images",
            Category::Document => "Documents",
            Category::Code => "Code & build output",
            Category::Application => "Applications & libraries",
            Category::Other => "Other",
        }
    }

    pub fn color(self) -> Color32 {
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

/// Short counts for tight spaces: `9,999`, `12.3k`, `1.2M`.
pub fn format_compact(n: u64) -> String {
    match n {
        0..=9_999 => format_count(n),
        10_000..=999_999 => format!("{:.1}k", n as f64 / 1e3),
        _ => format!("{:.1}M", n as f64 / 1e6),
    }
}

/// Unix seconds to `27 Sep 2026` (UTC).
pub fn format_date_long(secs: i64) -> String {
    let iso = format_date(secs);
    let parts: Vec<&str> = iso.split('-').collect();
    if parts.len() != 3 {
        return iso;
    }
    const MONTHS: [&str; 12] = ["Jan", "Feb", "Mar", "Apr", "May", "Jun", "Jul", "Aug", "Sep", "Oct", "Nov", "Dec"];
    let month = parts[1].parse::<usize>().ok().and_then(|m| MONTHS.get(m.wrapping_sub(1))).unwrap_or(&"?");
    format!("{} {month} {}", parts[2].trim_start_matches('0'), parts[0])
}

/// Throughput such as `142,276 files/s · 5.26 GB/s`.
pub fn format_rate(files: u64, bytes: u64, secs: f64) -> String {
    if secs <= 0.0 {
        return String::new();
    }
    let fps = (files as f64 / secs).round() as u64;
    let bps = (bytes as f64 / secs).round() as u64;
    format!("{} files/s · {}/s", format_count(fps), format_size(bps))
}

/// Human description of what a node is, e.g. "Folder" or "MP4 · Video".
pub fn kind_label(name: &str, is_dir: bool) -> String {
    let cat = Category::of(name, is_dir);
    match (is_dir, cat) {
        (true, Category::Application) => "Application bundle".into(),
        (true, _) => "Folder".into(),
        (false, _) => {
            let ext = extension(name);
            let cat = match cat {
                Category::Image => "Image",
                Category::Video => "Video",
                Category::Audio => "Audio",
                Category::Archive => "Archive",
                Category::Document => "Document",
                Category::Code => "Code",
                Category::Application => "Binary",
                _ => "File",
            };
            if ext.starts_with('(') { cat.into() } else { format!("{} · {cat}", ext.to_uppercase()) }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn formats() {
        assert_eq!(format_size(999), "999 B");
        assert_eq!(format_size(47_300_000_000), "47.3 GB");
        assert_eq!(format_count(1_280_484), "1,280,484");
        assert_eq!(format_date(1_790_467_200), "2026-09-27");
        assert_eq!(format_date_long(1_790_467_200), "27 Sep 2026");
        assert_eq!(format_rate(1_000, 2_000_000_000, 2.0), "500 files/s · 1.00 GB/s");
        assert_eq!(kind_label("clip.mp4", false), "MP4 · Video");
        assert_eq!(kind_label("Foo.app", true), "Application bundle");
        assert_eq!(format_compact(9_999), "9,999");
        assert_eq!(format_compact(12_345), "12.3k");
        assert_eq!(format_compact(1_234_567), "1.2M");
    }
}
