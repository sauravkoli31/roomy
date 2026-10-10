use std::path::{Path, PathBuf};

pub struct Volume {
    pub name: String,
    pub mount: PathBuf,
    pub total: u64,
    pub available: u64,
}

pub fn load_volumes() -> Vec<Volume> {
    let disks = sysinfo::Disks::new_with_refreshed_list();
    let mut volumes: Vec<Volume> = disks
        .list()
        .iter()
        .filter(|d| d.total_space() > 0)
        .filter(|d| {
            // macOS exposes internal APFS volumes (VM, Preboot, …); the root "/" covers the user's data.
            let m = d.mount_point().to_string_lossy();
            !(m.starts_with("/System/Volumes/") || m.starts_with("/private/var/vm"))
        })
        .map(|d| {
            let name = d.name().to_string_lossy().into_owned();
            Volume {
                name: if name.is_empty() { d.mount_point().display().to_string() } else { name },
                mount: d.mount_point().to_path_buf(),
                total: d.total_space(),
                available: d.available_space(),
            }
        })
        .collect();
    volumes.dedup_by(|a, b| a.mount == b.mount);
    volumes
}

pub fn reveal_label() -> &'static str {
    if cfg!(target_os = "macos") {
        "Reveal in Finder"
    } else if cfg!(target_os = "windows") {
        "Show in Explorer"
    } else {
        "Open Folder"
    }
}

pub fn reveal(path: &Path) {
    let result = if cfg!(target_os = "macos") {
        std::process::Command::new("open").arg("-R").arg(path).spawn()
    } else if cfg!(target_os = "windows") {
        std::process::Command::new("explorer").arg(format!("/select,{}", path.display())).spawn()
    } else {
        let dir = if path.is_dir() { path } else { path.parent().unwrap_or(path) };
        std::process::Command::new("xdg-open").arg(dir).spawn()
    };
    if let Err(e) = result {
        eprintln!("could not reveal {}: {e}", path.display());
    }
}

/// Whether the OS has a Full Disk Access setting the app can open.
pub fn has_full_disk_access_settings() -> bool {
    cfg!(target_os = "macos")
}

/// Open System Settings at Privacy & Security › Full Disk Access (macOS only).
pub fn open_full_disk_access_settings() {
    if !has_full_disk_access_settings() {
        return;
    }
    let url = "x-apple.systempreferences:com.apple.preference.security?Privacy_AllFiles";
    if let Err(e) = std::process::Command::new("open").arg(url).spawn() {
        eprintln!("could not open Full Disk Access settings: {e}");
    }
}
