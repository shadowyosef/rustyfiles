pub mod dwg;
pub mod office;
pub mod pdf;
pub mod text;

use crate::FileKind;
use std::path::Path;

/// Extracts searchable text and optional location hints from a file.
/// Unsupported/binary files return `String::new()` so their metadata
/// (name, path, size, date) is still indexed for instant search.
pub fn extract_text(path: &Path, kind: FileKind, dwg_converter: Option<&Path>) -> String {
    match kind {
        FileKind::Dwg => dwg::extract_text_from_dwg(path, dwg_converter).unwrap_or_default(),
        FileKind::Pdf => pdf::extract_pdf_text(path).unwrap_or_default(),
        FileKind::Office => office::extract_office_text(path).unwrap_or_default(),
        FileKind::Text => text::extract_text_file(path).unwrap_or_default(),
        FileKind::Archive => extract_zip_text(path).unwrap_or_default(),
        FileKind::Other => String::new(),
    }
}

fn extract_zip_text(path: &Path) -> anyhow::Result<String> {
    use std::io::Read;
    let file = std::fs::File::open(path)?;
    let mut archive = zip::ZipArchive::new(file)?;
    let mut out = String::new();
    for i in 0..archive.len().min(200) {
        if let Ok(mut entry) = archive.by_index(i) {
            if entry.is_file() && entry.size() < 2 * 1024 * 1024 {
                let name = entry.name().to_ascii_lowercase();
                if name.ends_with(".txt")
                    || name.ends_with(".md")
                    || name.ends_with(".csv")
                    || name.ends_with(".json")
                    || name.ends_with(".xml")
                    || name.ends_with(".dxf")
                {
                    let mut buf = String::new();
                    if entry.read_to_string(&mut buf).is_ok() {
                        out.push_str(&buf);
                        out.push('\n');
                    }
                }
            }
        }
    }
    Ok(out)
}
