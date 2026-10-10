# Folder Size

A small DaisyDisk / TreeSize style disk usage analyzer written in Rust with [egui](https://github.com/emilk/egui).

## Features

- Scan any folder (picker, Home button, drag-and-drop, or `folder-size <path>`) or a whole disk from the sidebar
- Parallel scanning (rayon) with live progress (a progress bar with percentage and time left when the size is known) and a Stop button that keeps partial results
- Counts allocated size on disk and counts hard-linked files only once
- Views:
  - **Sunburst**: radial chart, one ring per folder level; click a wedge to zoom in, click the centre to go up
  - **Treemap**: squarified, nested treemap coloured as a heat map by size or by last-modified date, or coloured by file type
  - **Outline**: TreeSize-style expandable outline with size, % of parent, file count and modified date
  - **File types**: breakdown by category and by extension; click a category or extension to list its files
  - **Largest files**: the 200 biggest files in the current folder
  - **Repos**: every git repository in the scan with its lines of code and top languages
- "Graphite" interface: bundled Geist fonts, unified toolbar with back/forward and a clickable path, a sidebar with your disks (external and network drives appear as they connect), common folders and recent scans (earlier scans stay available for the session, so switching back to one is instant), and a details panel for the selected item
- Search (⌘F) for files and folders below the current folder
- Git repos are detected automatically after a scan; lines of code (via tokei, counting the files git tracks or doesn't ignore) are counted in the background and shown in the Outline, the details panel, hover cards and a Repos view, with counts for every file and folder inside a repo
- The footer shows scan totals and scan speed (files/s and bytes/s), live while a scan is running
- Shortcuts: ⌘[ / ⌘] back and forward, ⌘↑ or Backspace go up, ⌘R rescan, Esc clear search

## Run

```sh
cargo run --release
cargo run --release -- ~/Downloads   # start scanning a folder right away
```

On macOS, give the app (or your terminal) **Full Disk Access** to scan protected folders. Items that can't be read are counted and shown in the footer.

## Building a Debian package

Requires Docker. Build packages for both amd64 and arm64, or for one of them:

```sh
scripts/build-deb.sh          # both
scripts/build-deb.sh amd64    # or arm64
```

The packages are written to `dist/`. Install one with:

```sh
sudo apt install ./dist/folder-size_*_amd64.deb    # or _arm64
```

Building for an architecture other than your machine's runs under emulation and takes longer.

## Fonts

The Geist and Geist Mono fonts in `assets/fonts` are by Vercel and licensed under the SIL Open Font License (see `assets/fonts/OFL.txt`).

## License

Folder Size is released under the [MIT License](LICENSE). The bundled fonts keep their own license (see above).
