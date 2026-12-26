pub mod indexer;
pub mod parsers;

use serde::{Deserialize, Serialize};
use std::path::PathBuf;

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
pub enum FileKind {
    Dwg,
    Pdf,
    Office,
    Text,
    Archive,
    Other,
}

impl FileKind {
    pub fn from_extension(ext: &str) -> Self {
        match ext.to_ascii_lowercase().as_str() {
            "dwg" => Self::Dwg,
            "pdf" => Self::Pdf,
            "docx" | "xlsx" | "xls" | "pptx" | "odt" | "ods" | "odp" | "doc" | "ppt"
            | "epub" | "chm" | "pst" => Self::Office,
            "zip" => Self::Archive,
            "txt" | "md" | "json" | "xml" | "csv" | "log" | "dxf" | "html" | "htm" | "rs"
            | "toml" | "rtf" => Self::Text,
            _ => Self::Other,
        }
    }

    pub fn label(&self) -> &'static str {
        match self {
            Self::Dwg => "DWG",
            Self::Pdf => "PDF",
            Self::Office => "Office",
            Self::Text => "Text",
            Self::Archive => "Archive",
            Self::Other => "File",
        }
    }
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct SearchResult {
    pub name: String,
    pub path: PathBuf,
    pub size: u64,
    pub kind: FileKind,
    pub modified_secs: u64,
    pub match_location: String,
    pub match_snippet: String,
    pub score: f32,
}

#[derive(Debug, Clone, Default)]
pub struct IndexProgress {
    pub total_files: usize,
    pub indexed_files: usize,
    pub is_indexing: bool,
    pub last_error: Option<String>,
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::indexer::DocFetcherIndex;
    use std::fs;

    #[test]
    fn indexes_and_searches_text_and_dwg() {
        let base = std::env::temp_dir().join("rf_docfetcher_test_suite");
        let _ = fs::remove_dir_all(&base);
        let docs_dir = base.join("docs");
        let idx_dir = base.join("index");
        fs::create_dir_all(&docs_dir).unwrap();

        fs::write(docs_dir.join("notes.txt"), "Hello RustyFiles\nLine two has blueprint").unwrap();
        fs::write(docs_dir.join("plan.dwg"), b"AC1027\x00\x00ELECTRICAL_PANEL_A1\x00\x00").unwrap();

        let index = DocFetcherIndex::open_or_create(&idx_dir).unwrap();
        let count = index.index_folders(&[docs_dir], None).unwrap();
        assert_eq!(count, 2);

        let res_txt = index.search("blueprint", 10).unwrap();
        assert_eq!(res_txt.len(), 1);
        assert_eq!(res_txt[0].name, "notes.txt");
        assert_eq!(res_txt[0].match_location, "Line 2");

        let res_dwg = index.search("ELECTRICAL_PANEL_A1", 10).unwrap();
        assert_eq!(res_dwg.len(), 1);
        assert_eq!(res_dwg[0].name, "plan.dwg");
        assert_eq!(res_dwg[0].kind, FileKind::Dwg);

        let _ = fs::remove_dir_all(&base);
    }
}
