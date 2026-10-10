//! Scan progress maths: the expected total, percentage, time left and smoothing. No egui types.

use std::path::{Path, PathBuf};

use crate::backend::platform::Volume;

/// The ETA stays hidden until the scan has run this long.
const ETA_WARMUP: f64 = 2.0;
/// Time constant of the byte-rate moving average.
const RATE_TAU: f64 = 3.0;
/// Time constant of the displayed numbers gliding to their targets.
pub const GLIDE_TAU: f64 = 0.25;
/// A running scan never shows 100%.
const MAX_FRACTION: f32 = 0.99;

/// Bytes the scan is expected to find: the used space of the disk when `path` is a mount point,
/// else the size recorded by an earlier scan of `path`.
pub fn scan_total(path: &Path, volumes: &[Volume], recent: &[(PathBuf, u64)]) -> Option<u64> {
    // A zero total would pin the bar at 0%, so it counts as unknown.
    volumes
        .iter()
        .find(|v| v.mount == path)
        .map(|v| v.total.saturating_sub(v.available))
        .filter(|used| *used > 0)
        .or_else(|| recent.iter().find(|(p, _)| p == path).map(|(_, size)| *size))
        .filter(|size| *size > 0)
}

/// Scanned share of `total`, kept below 100% while the scan is still running.
pub fn percent(bytes: u64, total: u64) -> f32 {
    if total == 0 {
        return 0.0;
    }
    ((bytes as f64 / total as f64) as f32).clamp(0.0, MAX_FRACTION)
}

/// "about 2 min left" style wording for a remaining time in seconds.
pub fn eta_text(secs: f64) -> String {
    if secs >= 90.0 {
        format!("about {} min left", (secs / 60.0).round() as u64)
    } else if secs >= 60.0 {
        "about 1 min left".into()
    } else if secs >= 45.0 {
        "less than a minute left".into()
    } else {
        format!("about {} s left", ((secs / 5.0).round() as u64 * 5).max(5))
    }
}

/// Move `current` towards `target`, independent of the frame rate.
pub fn approach(current: f64, target: f64, dt: f64, tau: f64) -> f64 {
    current + (target - current) * (1.0 - (-dt / tau).exp())
}

/// Smoothed byte rate (exponential moving average) and the time left it implies.
#[derive(Default)]
pub struct Eta {
    rate: f64,
    last: Option<(u64, f64)>,
}

impl Eta {
    /// Feed the byte counter at `elapsed` seconds since the scan started.
    pub fn update(&mut self, bytes: u64, elapsed: f64) {
        match self.last {
            Some((prev_bytes, prev_t)) if elapsed > prev_t => {
                let dt = elapsed - prev_t;
                let instant = bytes.saturating_sub(prev_bytes) as f64 / dt;
                self.rate = approach(self.rate, instant, dt, RATE_TAU);
                self.last = Some((bytes, elapsed));
            }
            Some(_) => {}
            None => {
                self.rate = if elapsed > 0.0 { bytes as f64 / elapsed } else { 0.0 };
                self.last = Some((bytes, elapsed));
            }
        }
    }

    #[cfg(test)]
    pub fn rate(&self) -> f64 {
        self.rate
    }

    /// Seconds left, or None while warming up or when nothing is being read.
    pub fn remaining(&self, bytes: u64, total: u64, elapsed: f64) -> Option<f64> {
        if elapsed < ETA_WARMUP || self.rate <= 0.0 {
            return None;
        }
        Some(total.saturating_sub(bytes) as f64 / self.rate)
    }
}

/// The ETA line: "about 2 min left", "almost done", or None when it should stay hidden.
pub fn eta_line(eta: &Eta, bytes: u64, total: u64, elapsed: f64) -> Option<String> {
    let secs = eta.remaining(bytes, total, elapsed)?;
    Some(if bytes >= total { "almost done".into() } else { eta_text(secs) })
}

/// Numbers shown while scanning, gliding towards the live counters.
pub struct ScanAnim {
    pub fraction: f64,
    pub files: f64,
    pub bytes: f64,
    pub file_rate: f64,
    pub byte_rate: f64,
    pub eta: Eta,
}

impl ScanAnim {
    pub fn new() -> Self {
        Self { fraction: 0.0, files: 0.0, bytes: 0.0, file_rate: 0.0, byte_rate: 0.0, eta: Eta::default() }
    }

    /// Advance by `dt` seconds towards the live counters at `elapsed` seconds into the scan.
    pub fn step(&mut self, files: u64, bytes: u64, total: Option<u64>, elapsed: f64, dt: f64) {
        let glide = |cur: f64, target: f64| approach(cur, target, dt, GLIDE_TAU);
        self.files = glide(self.files, files as f64);
        self.bytes = glide(self.bytes, bytes as f64);
        let secs = elapsed.max(0.001);
        self.file_rate = glide(self.file_rate, files as f64 / secs);
        self.byte_rate = glide(self.byte_rate, bytes as f64 / secs);
        if let Some(total) = total {
            self.fraction = glide(self.fraction, percent(bytes, total) as f64);
            self.eta.update(bytes, elapsed);
        }
    }

    /// Whole percent to display.
    pub fn percent(&self) -> u32 {
        (self.fraction * 100.0).floor() as u32
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::backend::platform::VolumeKind;

    fn vol(mount: &str, total: u64, available: u64) -> Volume {
        Volume { name: "Disk".into(), mount: mount.into(), total, available, kind: VolumeKind::Internal, source: String::new() }
    }

    #[test]
    fn total_from_volume_is_used_bytes() {
        assert_eq!(scan_total(Path::new("/"), &[vol("/", 100, 30)], &[]), Some(70));
    }

    #[test]
    fn total_from_recent_scan() {
        let recent = vec![(PathBuf::from("/a"), 42)];
        assert_eq!(scan_total(Path::new("/a"), &[vol("/", 100, 30)], &recent), Some(42));
    }

    #[test]
    fn volume_beats_recent() {
        let recent = vec![(PathBuf::from("/"), 5)];
        assert_eq!(scan_total(Path::new("/"), &[vol("/", 100, 30)], &recent), Some(70));
    }

    #[test]
    fn total_unknown() {
        assert_eq!(scan_total(Path::new("/x"), &[vol("/", 100, 30)], &[(PathBuf::from("/a"), 1)]), None);
    }

    #[test]
    fn zero_total_is_unknown() {
        assert_eq!(scan_total(Path::new("/a"), &[], &[(PathBuf::from("/a"), 0)]), None);
        assert_eq!(scan_total(Path::new("/"), &[vol("/", 100, 100)], &[]), None);
        let recent = vec![(PathBuf::from("/"), 5)];
        assert_eq!(scan_total(Path::new("/"), &[vol("/", 100, 100)], &recent), Some(5));
    }

    #[test]
    fn trailing_slash_matches() {
        assert_eq!(scan_total(Path::new("/Volumes/Data/"), &[vol("/Volumes/Data", 10, 4)], &[]), Some(6));
        assert_eq!(scan_total(Path::new("/a/"), &[], &[(PathBuf::from("/a"), 9)]), Some(9));
    }

    #[test]
    fn percent_is_clamped() {
        assert_eq!(percent(10, 0), 0.0);
        assert_eq!(percent(0, 0), 0.0);
        assert_eq!(percent(500, 100), 0.99);
        assert_eq!(percent(100, 100), 0.99);
        assert!((percent(50, 100) - 0.5).abs() < 1e-6);
        assert!(percent(0, 100) >= 0.0);
    }

    #[test]
    fn eta_wording_boundaries() {
        assert_eq!(eta_text(30.0), "about 30 s left");
        assert_eq!(eta_text(44.0), "about 45 s left");
        assert_eq!(eta_text(45.0), "less than a minute left");
        assert_eq!(eta_text(59.0), "less than a minute left");
        assert_eq!(eta_text(60.0), "about 1 min left");
        assert_eq!(eta_text(89.0), "about 1 min left");
        assert_eq!(eta_text(90.0), "about 2 min left");
        assert_eq!(eta_text(150.0), "about 3 min left");
        assert_eq!(eta_text(3600.0), "about 60 min left");
        assert_eq!(eta_text(1.0), "about 5 s left");
    }

    #[test]
    fn rate_converges_on_steady_input() {
        let mut eta = Eta::default();
        for i in 0..=300 {
            let t = i as f64 * 0.1;
            eta.update((t * 1000.0) as u64, t);
        }
        assert!((eta.rate() - 1000.0).abs() < 20.0, "rate {}", eta.rate());
        let left = eta.remaining(30_000, 40_000, 30.0).unwrap();
        assert!((left - 10.0).abs() < 0.5, "left {left}");
    }

    #[test]
    fn eta_hidden_during_warmup_and_at_zero_rate() {
        let mut eta = Eta::default();
        eta.update(0, 0.0);
        eta.update(1000, 1.0);
        assert_eq!(eta.remaining(1000, 5000, 1.9), None);
        assert!(eta.remaining(1000, 5000, 2.0).is_some());
        let mut idle = Eta::default();
        idle.update(0, 0.0);
        idle.update(0, 3.0);
        assert_eq!(idle.remaining(0, 5000, 3.0), None);
    }

    #[test]
    fn eta_line_says_almost_done() {
        let mut eta = Eta::default();
        eta.update(0, 0.0);
        eta.update(1000, 3.0);
        assert_eq!(eta_line(&eta, 6000, 5000, 3.0).as_deref(), Some("almost done"));
        assert_eq!(eta_line(&eta, 1000, 5000, 1.0), None);
    }

    #[test]
    fn approach_basics() {
        assert_eq!(approach(3.0, 10.0, 0.0, 0.25), 3.0);
        assert!((approach(0.0, 10.0, 10.0, 0.25) - 10.0).abs() < 1e-6);
        let one = approach(0.0, 10.0, 0.4, 0.25);
        let mut split = 0.0;
        for _ in 0..4 {
            split = approach(split, 10.0, 0.1, 0.25);
        }
        assert!((one - split).abs() < 1e-9);
    }

    #[test]
    fn scan_anim_glides_and_clamps() {
        let mut a = ScanAnim::new();
        for i in 1..=200 {
            a.step(1000, 5000, Some(5000), i as f64 * 0.05, 0.05);
        }
        assert!((a.fraction - 0.99).abs() < 0.01);
        assert_eq!(a.percent(), 99);
        assert!((a.files - 1000.0).abs() < 1.0);
    }
}
