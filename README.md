# Roomy

A small DaisyDisk / TreeSize style disk usage analyzer written in Rust with [egui](https://github.com/emilk/egui).

## Download

Get the latest build from the [Releases page](https://github.com/sauravkoli31/roomy/releases/latest):

| Platform | File |
| --- | --- |
| macOS 11 or later (Apple Silicon and Intel) | `roomy-<version>-macos-universal.dmg` |
| Windows 10/11 (x86_64) | `roomy-<version>-windows-x86_64.zip` |
| Debian / Ubuntu (x86_64 or ARM) | `roomy_<version>-1_amd64.deb` or `_arm64.deb` |
| Other Linux (x86_64 or ARM) | `roomy-<version>-linux-x86_64.tar.gz` or `-linux-aarch64.tar.gz` |

`SHA256SUMS.txt` lists the checksum of every file.

The builds are not signed, so each system asks once before running them:

- **macOS**: open the .dmg and drag Roomy to Applications. The first time, right-click the app and choose **Open** (or go to System Settings › Privacy & Security and click **Open Anyway**).
- **Windows**: unzip and run `roomy.exe`. If SmartScreen warns you, click **More info › Run anyway**.
- **Linux**: install the package with `sudo apt install ./roomy_*_amd64.deb` (or `_arm64`), or extract the tar.gz and run `roomy`.

## Features

- Scan any folder (picker, Home button, drag-and-drop, or `roomy <path>`) or a whole disk; the first screen offers to scan your Home folder
- Parallel scanning (rayon) with a progress bar showing percentage and time left when the size is known, and a Stop button that keeps partial results
- Stays on one filesystem: volumes mounted inside a folder are shown but not entered
- Faster scans of network shares (SMB, NFS, AFP, WebDAV): more folders are listed at once while waiting on the server, about 1.6x faster on a cold SMB share
- Counts size on disk, so online-only cloud files, compressed files and sparse files count for what they really use, and counts hard-linked files and APFS clones only once
- Views:
  - **Sunburst**: radial chart, one ring per folder level; click a wedge to zoom in, click the centre to go up
  - **Treemap**: squarified, nested treemap coloured as a heat map by size or by last-modified date, or coloured by file type
  - **Outline**: TreeSize-style expandable outline with folder and file icons, size, % of parent, file count and modified date; sort by any column
  - **File types**: breakdown by category and by extension; click a category or extension to list its files
  - **Largest files**: the 200 biggest files in the current folder
  - **Repos**: every git repository in the scan with its lines of code and top languages
- "Graphite" interface: bundled Geist fonts, a unified toolbar with back/forward, Up and a clickable path, and long paths shortened without cutting file or repo names
- Sidebar with your disks grouped as This Mac, External and Network (drives appear as they connect), common folders and recent scans
- Scans stay in memory for the session, so switching back to one is instant; Rescan (⌘R) refreshes it
- Details panel for the selected item: a By type breakdown, lines of code for folders containing repos, and the full path, selectable for copying
- Search (⌘F) for files and folders below the current folder
- Git repos are detected automatically after a scan; lines of code (via tokei, counting the files git tracks or doesn't ignore) are counted in the background and shown in the Outline, the details panel, hover cards and the Repos view, with counts for every file and folder inside a repo
- The footer shows scan totals (hover the scan time for its speed) and a Grant Full Disk Access button on macOS when items couldn't be read
- Tells you in the footer when a newer release is out: Roomy asks GitHub for the latest release once per launch and sends nothing else. Set `ROOMY_NO_UPDATE_CHECK=1` to turn the check off
- Shortcuts: ⌘[ / ⌘] back and forward, ⌘↑ or Backspace go up, ⌘R rescan, Esc clear search (use Ctrl instead of ⌘ on Windows and Linux)

## Run

```sh
cargo run --release
cargo run --release -- ~/Downloads   # start scanning a folder right away
```

On macOS, give the app (or your terminal) **Full Disk Access** to scan protected folders. Items that can't be read are counted and shown in the footer, with a button that opens the Full Disk Access settings.

## Building a Debian package

Requires Docker. Build packages for both amd64 and arm64, or for one of them:

```sh
scripts/build-deb.sh          # both
scripts/build-deb.sh amd64    # or arm64
```

The packages are written to `dist/`. Install one with:

```sh
sudo apt install ./dist/roomy_*_amd64.deb    # or _arm64
```

Building for an architecture other than your machine's runs under emulation and takes longer.

## Making a release

Every push to `main` is released automatically: the Release workflow bumps the patch version (0.2.0 → 0.2.1), commits "Release X.Y.Z" with a `vX.Y.Z` tag, builds the macOS, Windows and Linux files and publishes them as a GitHub Release.

- **Minor or major release**: set the new `version` in `Cargo.toml` in your push (for example 0.3.0 or 1.0.0); a version that hasn't been released yet is published as is.
- **Push without releasing**: put `[skip release]` in the commit message.
- **Build without publishing**: click **Run workflow** on the workflow's page in the Actions tab; the files are attached to the run as artifacts.

Because the workflow adds a release commit to `main`, run `git pull` before your next push.

## Fonts

The Geist and Geist Mono fonts in `assets/fonts` are by Vercel and licensed under the SIL Open Font License (see `assets/fonts/OFL.txt`).

## License

Roomy is released under the [MIT License](LICENSE). The bundled fonts keep their own license (see above).
