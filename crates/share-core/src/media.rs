//! File classification: MIME types, preview kinds, playable media and
//! archive detection. One place so the server, the docs and the web UI agree.

use crate::url::extension;

/// What the web UI should do when the user opens a file.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Preview {
    Image,
    Video,
    Audio,
    Pdf,
    Text,
    Markdown,
    Code,
    Json,
    Csv,
    Archive,
    Document,
    Other,
}

impl Preview {
    pub fn as_str(self) -> &'static str {
        match self {
            Self::Image => "image",
            Self::Video => "video",
            Self::Audio => "audio",
            Self::Pdf => "pdf",
            Self::Text => "text",
            Self::Markdown => "markdown",
            Self::Code => "code",
            Self::Json => "json",
            Self::Csv => "csv",
            Self::Archive => "archive",
            Self::Document => "document",
            Self::Other => "other",
        }
    }
}

/// Archive containers we can list and stream without extracting everything.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum ArchiveFormat {
    Zip,
    Tar,
    TarGz,
    Gz,
    Bz2,
    Xz,
    TarBz2,
    TarXz,
    SevenZ,
}

impl ArchiveFormat {
    pub fn as_str(self) -> &'static str {
        match self {
            Self::Zip => "zip",
            Self::Tar => "tar",
            Self::TarGz => "tar.gz",
            Self::Gz => "gz",
            Self::Bz2 => "bz2",
            Self::Xz => "xz",
            Self::TarBz2 => "tar.bz2",
            Self::TarXz => "tar.xz",
            Self::SevenZ => "7z",
        }
    }
}

pub fn archive_format(path: &str) -> Option<ArchiveFormat> {
    let lower = path.to_ascii_lowercase();
    for (suffix, format) in [
        (".tar.gz", ArchiveFormat::TarGz),
        (".tar.bz2", ArchiveFormat::TarBz2),
        (".tar.xz", ArchiveFormat::TarXz),
    ] {
        if lower.ends_with(suffix) {
            return Some(format);
        }
    }
    let ext = extension(path);
    match ext.as_str() {
        "zip" | "jar" | "apk" | "cbz" | "xpi" | "vsix" => Some(ArchiveFormat::Zip),
        "7z" => Some(ArchiveFormat::SevenZ),
        "tar" => Some(ArchiveFormat::Tar),
        "tgz" => Some(ArchiveFormat::TarGz),
        "tbz" | "tbz2" => Some(ArchiveFormat::TarBz2),
        "txz" => Some(ArchiveFormat::TarXz),
        "gz" => Some(ArchiveFormat::Gz),
        "bz2" => Some(ArchiveFormat::Bz2),
        "xz" => Some(ArchiveFormat::Xz),
        _ => None,
    }
}

pub fn is_archive(path: &str) -> bool {
    archive_format(path).is_some()
}

/// MIME type by extension, with a few overrides `mime_guess` gets wrong or
/// leaves generic for media containers.
pub fn mime(path: &str) -> String {
    let ext = extension(path);
    match ext.as_str() {
        "mkv" => return "video/x-matroska".into(),
        "avi" => return "video/x-msvideo".into(),
        "mov" => return "video/quicktime".into(),
        "m4v" => return "video/mp4".into(),
        "ts" => return "video/mp2t".into(),
        "flac" => return "audio/flac".into(),
        "opus" => return "audio/ogg".into(),
        "m4a" => return "audio/mp4".into(),
        "aac" => return "audio/aac".into(),
        "wma" => return "audio/x-ms-wma".into(),
        "heic" | "heif" => return "image/heic".into(),
        "avif" => return "image/avif".into(),
        "md" => return "text/markdown; charset=utf-8".into(),
        "vtt" => return "text/vtt; charset=utf-8".into(),
        "srt" => return "application/x-subrip; charset=utf-8".into(),
        "rs" | "toml" | "slint" | "kt" | "kts" => {
            return "text/plain; charset=utf-8".into();
        }
        _ => {}
    }
    mime_guess::from_ext(&ext)
        .first_raw()
        .unwrap_or("application/octet-stream")
        .to_string()
}

/// True when the browser itself can likely play this file. The browser still
/// checks the codec at runtime; the UI shows a fallback when it cannot.
pub fn playable(path: &str) -> bool {
    matches!(
        extension(path).as_str(),
        "mp4" | "m4v" | "webm" | "ogv" | "ogg" | "oga" | "mp3" | "m4a" | "aac" | "wav" | "flac"
            | "opus" | "mov"
    )
}

pub fn preview(path: &str) -> Preview {
    if is_archive(path) {
        return Preview::Archive;
    }
    let ext = extension(path);
    match ext.as_str() {
        "png" | "jpg" | "jpeg" | "gif" | "webp" | "bmp" | "ico" | "tif" | "tiff" | "avif"
        | "heic" | "heif" | "svg" => Preview::Image,
        "mp4" | "m4v" | "webm" | "ogv" | "mkv" | "avi" | "mov" | "wmv" | "flv" => {
            Preview::Video
        }
        "mp3" | "m4a" | "aac" | "wav" | "flac" | "ogg" | "oga" | "opus" | "wma" => Preview::Audio,
        "pdf" => Preview::Pdf,
        "md" | "markdown" => Preview::Markdown,
        "json" | "jsonl" | "geojson" => Preview::Json,
        "csv" | "tsv" => Preview::Csv,
        "docx" | "doc" | "pptx" | "ppt" | "xlsx" | "xls" | "odt" | "ods" | "odp" | "epub"
        | "rtf" => Preview::Document,
        "txt" | "log" | "ini" | "cfg" | "conf" | "env" | "properties" | "gitignore" => {
            Preview::Text
        }
        "xml" | "html" | "htm" | "css" | "scss" | "less" | "yaml" | "yml" | "toml" | "sql"
        | "rs" | "js" | "mjs" | "cjs" | "ts" | "tsx" | "jsx" | "py" | "java" | "kt" | "kts"
        | "c" | "h" | "cpp" | "hpp" | "cs" | "go" | "php" | "rb" | "sh" | "ps1" | "bat"
        | "gradle" | "slint" | "lock" | "vue" | "svelte" | "dart" | "lua" | "swift" => {
            Preview::Code
        }
        _ => Preview::Other,
    }
}

/// True for files we can show as text (with a size cap applied by the caller).
pub fn is_textual(path: &str) -> bool {
    matches!(
        preview(path),
        Preview::Text | Preview::Markdown | Preview::Code | Preview::Json | Preview::Csv
    )
}

pub fn is_image(path: &str) -> bool {
    matches!(preview(path), Preview::Image)
}

/// Renders a `Content-Disposition` value that survives non-ASCII names.
pub fn content_disposition(name: &str, inline: bool) -> String {
    let kind = if inline { "inline" } else { "attachment" };
    let ascii: String = name
        .chars()
        .map(|c| match c {
            '"' | '\\' => '_',
            c if c.is_ascii() && !c.is_ascii_control() => c,
            _ => '_',
        })
        .collect();
    let encoded = crate::url::encode_segment(name);
    format!("{kind}; filename=\"{ascii}\"; filename*=UTF-8''{encoded}")
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn media_kinds() {
        assert_eq!(preview("movie.mp4"), Preview::Video);
        assert_eq!(preview("song.FLAC"), Preview::Audio);
        assert_eq!(preview("photo.jpeg"), Preview::Image);
        assert_eq!(preview("notes.md"), Preview::Markdown);
        assert_eq!(preview("main.rs"), Preview::Code);
        assert_eq!(preview("data.json"), Preview::Json);
        assert_eq!(preview("backup.zip"), Preview::Archive);
        assert_eq!(preview("report.pdf"), Preview::Pdf);
    }

    #[test]
    fn archive_detection() {
        assert_eq!(archive_format("a.tar.gz"), Some(ArchiveFormat::TarGz));
        assert_eq!(archive_format("a.tgz"), Some(ArchiveFormat::TarGz));
        assert_eq!(archive_format("a.7z"), Some(ArchiveFormat::SevenZ));
        assert_eq!(archive_format("a.apk"), Some(ArchiveFormat::Zip));
        assert_eq!(archive_format("a.mkv"), None);
    }

    #[test]
    fn playable_list() {
        assert!(playable("a.mp4"));
        assert!(playable("a.webm"));
        assert!(!playable("a.mkv"));
        assert!(!playable("a.pdf"));
    }

    #[test]
    fn disposition_handles_arabic() {
        let value = content_disposition("صور 1.jpg", true);
        assert!(value.starts_with("inline;"));
        assert!(value.contains("filename*=UTF-8''%D8%B5%D9%88%D8%B1%201.jpg"));
    }

    #[test]
    fn mime_overrides() {
        assert_eq!(mime("a.mkv"), "video/x-matroska");
        assert_eq!(mime("a.md"), "text/markdown; charset=utf-8");
        assert_eq!(mime("a.unknown"), "application/octet-stream");
    }
}
