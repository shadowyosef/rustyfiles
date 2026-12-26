use anyhow::Result;
use std::path::Path;

pub fn extract_pdf_text(path: &Path) -> Result<String> {
    let pages = pdf_extract::extract_text_by_pages(path)?;
    let mut out = String::new();
    for (idx, page_text) in pages.into_iter().enumerate() {
        out.push_str(&format!("[Page {}]\n{}\n", idx + 1, page_text));
    }
    Ok(out)
}
