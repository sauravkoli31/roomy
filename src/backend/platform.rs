use std::path::{Path, PathBuf};
use std::sync::mpsc;
use std::time::Duration;

/// Where a volume lives, which picks its sidebar group.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum VolumeKind {
    /// On the same disk as the system volume.
    Internal,
    /// Another local disk: USB/Thunderbolt drives, SD cards, mounted disk images.
    External,
    /// A file share mounted over the network.
    Network,
}

#[derive(Clone)]
pub struct Volume {
    pub name: String,
    pub mount: PathBuf,
    pub total: u64,
    pub available: u64,
    pub kind: VolumeKind,
    /// What is mounted, for display (network shares: "//nas.local/Media"); empty when not useful.
    pub source: String,
}

/// statfs f_flags bits from <sys/mount.h>.
const MNT_LOCAL: u32 = 0x0000_1000;
const MNT_DONTBROWSE: u32 = 0x0010_0000;

const NETWORK_FS: [&str; 5] = ["smbfs", "afpfs", "nfs", "webdav", "cifs"];

/// How often the watcher lists the mounted volumes.
const WATCH_INTERVAL: Duration = Duration::from_secs(1);

/// Sidebar group for a mounted filesystem, or None when it should stay hidden.
/// `root_whole_disk` is the whole disk holding "/" (e.g. "disk3").
#[cfg_attr(not(target_os = "macos"), allow(dead_code))]
pub fn classify(fs_type: &str, flags: u32, mount_from: &str, root_whole_disk: Option<&str>) -> Option<VolumeKind> {
    if flags & MNT_DONTBROWSE != 0 {
        return None;
    }
    if flags & MNT_LOCAL == 0 || NETWORK_FS.contains(&fs_type) {
        return Some(VolumeKind::Network);
    }
    match (whole_disk(mount_from), root_whole_disk) {
        (Some(disk), Some(root)) if disk == root => Some(VolumeKind::Internal),
        _ => Some(VolumeKind::External),
    }
}

/// The whole disk of a BSD device path: "/dev/disk3s1s1" → "disk3". None for anything else.
#[cfg_attr(not(target_os = "macos"), allow(dead_code))]
pub fn whole_disk(mount_from: &str) -> Option<&str> {
    let name = mount_from.strip_prefix("/dev/")?;
    let digits = name.strip_prefix("disk")?;
    let len = digits.bytes().take_while(u8::is_ascii_digit).count();
    (len > 0).then(|| &name[..4 + len])
}

/// A mount source without the user name: "//user@nas.local/Media" → "//nas.local/Media".
#[cfg_attr(not(target_os = "macos"), allow(dead_code))]
pub fn display_source(mount_from: &str) -> String {
    let host_start = mount_from.find("//").map(|i| i + 2).unwrap_or(0);
    let rest = &mount_from[host_start..];
    let host_end = rest.find('/').unwrap_or(rest.len());
    match rest[..host_end].rfind('@') {
        Some(at) => format!("{}{}", &mount_from[..host_start], &rest[at + 1..]),
        None => mount_from.to_owned(),
    }
}

/// Whether the sidebar should show `new` instead of `old`: a volume appeared, went away or
/// changed name, kind or source, or its size or free space moved by at least 1%.
pub fn volumes_changed(old: &[Volume], new: &[Volume]) -> bool {
    old.len() != new.len()
        || old.iter().zip(new).any(|(a, b)| {
            let free_moved = a.available.abs_diff(b.available) as f64 >= a.total.max(b.total) as f64 * 0.01;
            a.mount != b.mount
                || a.kind != b.kind
                || a.name != b.name
                || a.source != b.source
                || a.total != b.total
                || (free_moved && a.available != b.available)
        })
}

/// List the mounted volumes every second on a background thread, starting from `current`.
/// Each changed list arrives on the returned channel, followed by a call to `notify`.
pub fn watch_volumes(current: Vec<Volume>, notify: impl Fn() + Send + 'static) -> mpsc::Receiver<Vec<Volume>> {
    let (tx, rx) = mpsc::channel();
    std::thread::spawn(move || {
        let mut last = current;
        loop {
            std::thread::sleep(WATCH_INTERVAL);
            let volumes = load_volumes();
            if volumes_changed(&last, &volumes) {
                if tx.send(volumes.clone()).is_err() {
                    break;
                }
                notify();
                last = volumes;
            }
        }
    });
    rx
}

/// macOS exposes internal APFS volumes (VM, Preboot, …); the root "/" covers the user's data.
fn system_mount(mount: &Path) -> bool {
    let m = mount.to_string_lossy();
    m.starts_with("/System/Volumes/") || m.starts_with("/private/var/vm")
}

/// The browsable mounted volumes. Uses getfsstat(MNT_NOWAIT), which returns the kernel's cached
/// figures and so never blocks on an unreachable network share.
#[cfg(target_os = "macos")]
pub fn load_volumes() -> Vec<Volume> {
    use std::ffi::CStr;
    use std::os::unix::ffi::OsStrExt;

    // Read up to the NUL, never past the end of the fixed-size field.
    let cstr = |field: &[libc::c_char]| -> Vec<u8> {
        let bytes: Vec<u8> = field.iter().map(|&c| c as u8).collect();
        match CStr::from_bytes_until_nul(&bytes) {
            Ok(s) => s.to_bytes().to_vec(),
            Err(_) => bytes,
        }
    };
    let entries = {
        let count = unsafe { libc::getfsstat(std::ptr::null_mut(), 0, libc::MNT_NOWAIT) };
        if count <= 0 {
            return Vec::new();
        }
        // Headroom for volumes mounted between the two calls.
        let mut buf: Vec<libc::statfs> = Vec::with_capacity(count as usize + 8);
        let bytes = (buf.capacity() * std::mem::size_of::<libc::statfs>()) as libc::c_int;
        let n = unsafe { libc::getfsstat(buf.as_mut_ptr(), bytes, libc::MNT_NOWAIT) };
        if n <= 0 {
            return Vec::new();
        }
        unsafe { buf.set_len((n as usize).min(buf.capacity())) };
        buf
    };
    let root_disk = entries
        .iter()
        .find(|e| cstr(&e.f_mntonname) == b"/")
        .and_then(|e| whole_disk(&String::from_utf8_lossy(&cstr(&e.f_mntfromname))).map(str::to_owned));

    let mut volumes: Vec<Volume> = Vec::new();
    for e in &entries {
        let mount = PathBuf::from(std::ffi::OsStr::from_bytes(&cstr(&e.f_mntonname)));
        let from = String::from_utf8_lossy(&cstr(&e.f_mntfromname)).into_owned();
        let fs_type = String::from_utf8_lossy(&cstr(&e.f_fstypename)).into_owned();
        let Some(kind) = classify(&fs_type, e.f_flags, &from, root_disk.as_deref()) else { continue };
        let total = e.f_blocks.saturating_mul(e.f_bsize as u64);
        let available = e.f_bavail.saturating_mul(e.f_bsize as u64);
        if system_mount(&mount) || (total == 0 && kind != VolumeKind::Network) || volumes.iter().any(|v| v.mount == mount) {
            continue;
        }
        let name = if mount == Path::new("/") {
            root_volume_name()
        } else {
            mount.file_name().map(|n| n.to_string_lossy().into_owned()).unwrap_or_else(|| mount.display().to_string())
        };
        let source = if kind == VolumeKind::Network { display_source(&from) } else { String::new() };
        volumes.push(Volume { name, mount, total, available, kind, source });
    }
    volumes
}

/// The label of the system volume ("Macintosh HD"), read once with getattrlist(ATTR_VOL_NAME).
#[cfg(target_os = "macos")]
fn root_volume_name() -> String {
    static NAME: std::sync::OnceLock<String> = std::sync::OnceLock::new();
    NAME.get_or_init(|| {
        let mut attrs = libc::attrlist {
            bitmapcount: libc::ATTR_BIT_MAP_COUNT,
            reserved: 0,
            commonattr: 0,
            volattr: libc::ATTR_VOL_INFO | libc::ATTR_VOL_NAME,
            dirattr: 0,
            fileattr: 0,
            forkattr: 0,
        };
        let mut buf = [0u8; 1024];
        let ok = unsafe { libc::getattrlist(c"/".as_ptr(), (&raw mut attrs).cast(), buf.as_mut_ptr().cast(), buf.len(), 0) } == 0;
        let name = ok.then(|| {
            // Layout: u32 total length, then an attrreference_t whose offset is relative to itself.
            let base = std::mem::size_of::<u32>();
            let r: libc::attrreference_t = unsafe { std::ptr::read_unaligned(buf[base..].as_ptr().cast()) };
            let start = base.checked_add_signed(r.attr_dataoffset as isize)?;
            let bytes = buf.get(start..start.checked_add(r.attr_length as usize)?)?;
            let name = String::from_utf8_lossy(bytes).trim_end_matches('\0').to_owned();
            (!name.is_empty()).then_some(name)
        });
        name.flatten().unwrap_or_else(|| "Macintosh HD".to_owned())
    })
    .clone()
}

/// sysinfo stats every mount, so a dead network share can stall the watcher thread (never the UI).
#[cfg(not(target_os = "macos"))]
pub fn load_volumes() -> Vec<Volume> {
    let disks = sysinfo::Disks::new_with_refreshed_list();
    let mut volumes: Vec<Volume> = disks
        .list()
        .iter()
        .filter(|d| d.total_space() > 0 && !system_mount(d.mount_point()))
        .map(|d| {
            let name = d.name().to_string_lossy().into_owned();
            Volume {
                name: if name.is_empty() { d.mount_point().display().to_string() } else { name },
                mount: d.mount_point().to_path_buf(),
                total: d.total_space(),
                available: d.available_space(),
                kind: if d.is_removable() { VolumeKind::External } else { VolumeKind::Internal },
                source: String::new(),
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

/// Open `url` in the default browser.
pub fn open_url(url: &str) {
    let result = if cfg!(target_os = "macos") {
        std::process::Command::new("open").arg(url).spawn()
    } else if cfg!(target_os = "windows") {
        // The empty "" is start's window title, so the URL isn't taken for one.
        std::process::Command::new("cmd").args(["/C", "start", "", url]).spawn()
    } else {
        std::process::Command::new("xdg-open").arg(url).spawn()
    };
    if let Err(e) = result {
        eprintln!("could not open {url}: {e}");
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

#[cfg(test)]
mod tests {
    use super::*;

    const LOCAL: u32 = MNT_LOCAL;
    const NOBROWSE: u32 = MNT_DONTBROWSE;

    fn vol(mount: &str, name: &str, kind: VolumeKind, total: u64, available: u64) -> Volume {
        Volume { name: name.into(), mount: mount.into(), total, available, kind, source: String::new() }
    }

    #[test]
    fn root_volume_is_internal() {
        assert_eq!(classify("apfs", LOCAL, "/dev/disk3s1s1", Some("disk3")), Some(VolumeKind::Internal));
    }

    #[test]
    fn nobrowse_volumes_are_hidden() {
        assert_eq!(classify("apfs", LOCAL | NOBROWSE, "/dev/disk3s5", Some("disk3")), None); // /System/Volumes/Data
        assert_eq!(classify("apfs", LOCAL | NOBROWSE, "/dev/disk3s3", Some("disk3")), None); // /Volumes/Recovery
        assert_eq!(classify("smbfs", NOBROWSE, "//nas/Hidden", Some("disk3")), None);
    }

    #[test]
    fn second_volume_on_the_root_disk_is_internal() {
        assert_eq!(classify("apfs", LOCAL, "/dev/disk3s7", Some("disk3")), Some(VolumeKind::Internal));
    }

    #[test]
    fn other_local_disks_are_external() {
        assert_eq!(classify("exfat", LOCAL, "/dev/disk4s1", Some("disk3")), Some(VolumeKind::External));
        assert_eq!(classify("hfs", LOCAL, "/dev/disk6s1", Some("disk3")), Some(VolumeKind::External)); // mounted .dmg
        assert_eq!(classify("apfs", LOCAL, "/dev/disk6s1", Some("disk3")), Some(VolumeKind::External));
        assert_eq!(classify("apfs", LOCAL, "/dev/disk30s1", Some("disk3")), Some(VolumeKind::External));
    }

    #[test]
    fn local_volume_is_external_when_root_disk_is_unknown() {
        assert_eq!(classify("exfat", LOCAL, "/dev/disk4s1", None), Some(VolumeKind::External));
    }

    #[test]
    fn network_shares_are_network() {
        assert_eq!(classify("smbfs", 0, "//user@nas/Media", Some("disk3")), Some(VolumeKind::Network));
        assert_eq!(classify("nfs", 0, "nas:/export", Some("disk3")), Some(VolumeKind::Network));
        assert_eq!(classify("webdav", 0, "https://dav.example.com/files", Some("disk3")), Some(VolumeKind::Network));
        assert_eq!(classify("afpfs", 0, "//nas/Share", Some("disk3")), Some(VolumeKind::Network));
        // A network fs type wins even if the kernel reports the mount as local.
        assert_eq!(classify("cifs", LOCAL, "//nas/Share", Some("disk3")), Some(VolumeKind::Network));
        // Any other non-local mount is a network one too.
        assert_eq!(classify("macfuse", 0, "sshfs@host", Some("disk3")), Some(VolumeKind::Network));
    }

    #[test]
    fn whole_disk_parses_bsd_device_names() {
        assert_eq!(whole_disk("/dev/disk3s1s1"), Some("disk3"));
        assert_eq!(whole_disk("/dev/disk10s2"), Some("disk10"));
        assert_eq!(whole_disk("/dev/disk3"), Some("disk3"));
        assert_eq!(whole_disk("disk4s1"), None);
        assert_eq!(whole_disk("//user@nas/Media"), None);
        assert_eq!(whole_disk("nas:/export"), None);
        assert_eq!(whole_disk("map auto_home"), None);
        assert_eq!(whole_disk("/dev/disk"), None);
        assert_eq!(whole_disk("/dev/diskXs1"), None);
    }

    #[test]
    fn display_source_strips_the_user() {
        assert_eq!(display_source("//user@nas.local/Media"), "//nas.local/Media");
        assert_eq!(display_source("//nas.local/Media"), "//nas.local/Media");
        assert_eq!(display_source("nas:/export"), "nas:/export");
        assert_eq!(display_source("https://user@dav.example.com/files"), "https://dav.example.com/files");
    }

    #[test]
    fn volume_list_changes_on_mount_added_removed_or_renamed() {
        let root = vol("/", "Macintosh HD", VolumeKind::Internal, 1000, 400);
        let ext = vol("/Volumes/My Passport", "My Passport", VolumeKind::External, 500, 100);
        let before = vec![root.clone()];
        let after = vec![root.clone(), ext.clone()];
        assert!(volumes_changed(&before, &after));
        assert!(volumes_changed(&after, &before));
        let renamed = vec![root.clone(), Volume { name: "Backup".into(), ..ext.clone() }];
        assert!(volumes_changed(&after, &renamed));
        let rekinded = vec![root.clone(), Volume { kind: VolumeKind::Network, ..ext.clone() }];
        assert!(volumes_changed(&after, &rekinded));
        let moved = vec![root.clone(), Volume { mount: "/Volumes/My Passport 1".into(), ..ext.clone() }];
        assert!(volumes_changed(&after, &moved));
    }

    #[test]
    fn volume_list_ignores_tiny_free_space_changes() {
        let a = vec![vol("/", "Macintosh HD", VolumeKind::Internal, 1000, 400)];
        let tiny = vec![vol("/", "Macintosh HD", VolumeKind::Internal, 1000, 395)];
        let big = vec![vol("/", "Macintosh HD", VolumeKind::Internal, 1000, 390)];
        assert!(!volumes_changed(&a, &a));
        assert!(!volumes_changed(&a, &tiny));
        assert!(volumes_changed(&a, &big));
    }
}
