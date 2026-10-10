/// The extension of `name` as written (original case), if it has one.
pub fn extension_of(name: &str) -> Option<&str> {
    match name.rsplit_once('.') {
        Some((stem, ext)) if !stem.is_empty() && ext.len() <= 10 => Some(ext),
        _ => None,
    }
}

/// The lowercased extension of `name`, or "(none)".
pub fn extension(name: &str) -> String {
    extension_of(name).map_or_else(|| "(none)".into(), str::to_ascii_lowercase)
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
        Self::of_ext(&extension(name), is_dir)
    }

    /// The category for a lowercased extension as returned by `extension`.
    pub fn of_ext(ext: &str, is_dir: bool) -> Self {
        if is_dir {
            return if matches!(ext, "app" | "framework" | "bundle") {
                Category::Application
            } else {
                Category::Folder
            };
        }
        match ext {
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
}
