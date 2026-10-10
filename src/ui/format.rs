use crate::backend::filetype::{extension, Category};
use crate::backend::loc::{LocResult, RepoStats};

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
/// `1 file`, `3 files`.
pub fn format_files(n: u64) -> String {
    format!("{} {}", format_count(n), if n == 1 { "file" } else { "files" })
}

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

/// Outline / Repos cell: blank for non-repos, `…` pending, `—` failed, else code lines.
pub fn cell_text(result: Option<&LocResult>) -> String {
    match result {
        None => String::new(),
        Some(LocResult::Pending) => "…".into(),
        Some(LocResult::Failed(_)) => "—".into(),
        Some(LocResult::Counted(s)) => format_count(s.total.code),
    }
}

pub fn top_languages(stats: &RepoStats, n: usize) -> String {
    stats.languages.iter().take(n).map(|(name, _)| name.as_str()).collect::<Vec<_>>().join(", ")
}

/// Extra line on hover cards for repos.
pub fn hover_line(result: &LocResult) -> String {
    match result {
        LocResult::Pending => "counting lines…".into(),
        LocResult::Failed(_) => "lines of code unavailable".into(),
        LocResult::Counted(s) if s.languages.is_empty() => "no source files".into(),
        LocResult::Counted(s) => format!("{} lines of code · {}", format_count(s.total.code), top_languages(s, 2)),
    }
}

/// Hover card and details panel line for an item inside a repo.
pub fn lines_of_code(n: u64) -> String {
    format!("{} lines of code", format_count(n))
}

pub fn footer_text(done: usize, total: usize, code: u64, finished: bool) -> Option<String> {
    if total == 0 {
        return None;
    }
    if !finished {
        return Some(format!("Counting code · {done} / {total} repos"));
    }
    let noun = if total == 1 { "repo" } else { "repos" };
    Some(format!("{total} {noun} · {} lines of code", format_compact(code)))
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::backend::loc::Counts;
    use crate::ui::colors::language_color;

    #[test]
    fn formats() {
        assert_eq!(format_size(999), "999 B");
        assert_eq!(format_size(47_300_000_000), "47.3 GB");
        assert_eq!(format_files(1), "1 file");
        assert_eq!(format_files(0), "0 files");
        assert_eq!(format_files(1_500), "1,500 files");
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

    #[test]
    fn display_text() {
        let counted = LocResult::Counted(RepoStats {
            total: Counts { files: 3, code: 128_400, comments: 0, blanks: 0 },
            languages: vec![("Rust".into(), Counts::default()), ("TypeScript".into(), Counts::default())],
            other: Counts::default(),
        });
        assert_eq!(cell_text(None), "");
        assert_eq!(cell_text(Some(&LocResult::Pending)), "…");
        assert_eq!(cell_text(Some(&LocResult::Failed("x".into()))), "—");
        assert_eq!(cell_text(Some(&counted)), "128,400");
        assert_eq!(hover_line(&counted), "128,400 lines of code · Rust, TypeScript");
        assert_eq!(hover_line(&LocResult::Pending), "counting lines…");
        assert_eq!(lines_of_code(1_234), "1,234 lines of code");
        assert_eq!(footer_text(12, 40, 0, false).as_deref(), Some("Counting code · 12 / 40 repos"));
        assert_eq!(footer_text(40, 40, 1_234_567, true).as_deref(), Some("40 repos · 1.2M lines of code"));
        assert_eq!(footer_text(1, 1, 50, true).as_deref(), Some("1 repo · 50 lines of code"));
        assert_eq!(footer_text(0, 0, 0, true), None);
        assert_eq!(language_color("Rust"), language_color("Rust"));
    }
}
