use anyhow::{Context, Result};
use std::fs;
use std::path::{Path, PathBuf};
use std::process::Command;

/// Extracts searchable text from a `.dwg` file.
///
/// 1. If `converter` (e.g. `dwg2dxf` or `ODAFileConverter`) is provided, converts
///    `.dwg` -> `.dxf` and extracts `TEXT`, `MTEXT`, and `ATTRIB` entities.
/// 2. Otherwise, falls back to a built-in binary string scanner.
pub fn extract_text_from_dwg(dwg_path: &Path, converter: Option<&Path>) -> Result<String> {
    if let Some(conv_bin) = converter {
        if let Ok(text) = extract_via_dwg2dxf(dwg_path, conv_bin) {
            if !text.trim().is_empty() {
                return Ok(text);
            }
        }
    }

    extract_printable_strings(dwg_path)
}

fn extract_via_dwg2dxf(dwg_path: &Path, converter: &Path) -> Result<String> {
    let temp_dir = std::env::temp_dir().join("rf_docfetcher_dwg");
    fs::create_dir_all(&temp_dir)?;

    let stem = dwg_path
        .file_stem()
        .and_then(|s| s.to_str())
        .unwrap_or("output");
    let dxf_path: PathBuf = temp_dir.join(format!("{stem}.dxf"));

    let status = Command::new(converter)
        .arg("-o")
        .arg(&dxf_path)
        .arg(dwg_path)
        .status()
        .with_context(|| format!("Failed to run converter: {}", converter.display()))?;

    if !status.success() || !dxf_path.exists() {
        anyhow::bail!("Converter exited with status {status}");
    }

    let dxf_content = fs::read_to_string(&dxf_path).unwrap_or_default();
    let _ = fs::remove_file(&dxf_path);

    Ok(extract_text_from_dxf(&dxf_content))
}

fn extract_text_from_dxf(dxf: &str) -> String {
    let mut lines = dxf.lines();
    let mut out = String::new();

    while let Some(code_line) = lines.next() {
        let code = code_line.trim();
        if let Some(val_line) = lines.next() {
            if code == "1" || code == "3" {
                let val = val_line.trim();
                if !val.is_empty() {
                    out.push_str(val);
                    out.push('\n');
                }
            }
        }
    }
    out
}

fn extract_printable_strings(path: &Path) -> Result<String> {
    const MAX_DWG_BYTES: u64 = 100 * 1024 * 1024;
    if let Ok(meta) = fs::metadata(path) {
        if meta.len() > MAX_DWG_BYTES {
            return Ok(String::new());
        }
    }

    let bytes = fs::read(path).with_context(|| format!("Failed to read {}", path.display()))?;
    let mut out = String::new();
    let mut current = Vec::new();

    for &b in &bytes {
        if (0x20..=0x7E).contains(&b) {
            current.push(b);
        } else {
            if current.len() >= 4 {
                if let Ok(s) = std::str::from_utf8(&current) {
                    out.push_str(s);
                    out.push(' ');
                }
            }
            current.clear();
        }
    }

    if current.len() >= 4 {
        if let Ok(s) = std::str::from_utf8(&current) {
            out.push_str(s);
            out.push(' ');
        }
    }

    // Also scan for UTF-16LE printable runs (common in Windows/AutoCAD Unicode strings)
    let mut utf16_run = Vec::new();
    for pair in bytes.chunks_exact(2) {
        let ch = u16::from_le_bytes([pair[0], pair[1]]);
        if (0x0020..=0x007E).contains(&ch) || (0x0600..=0x06FF).contains(&ch) {
            utf16_run.push(ch);
        } else {
            if utf16_run.len() >= 4 {
                out.push_str(&String::from_utf16_lossy(&utf16_run));
                out.push(' ');
            }
            utf16_run.clear();
        }
    }
    if utf16_run.len() >= 4 {
        out.push_str(&String::from_utf16_lossy(&utf16_run));
    }

    Ok(out)
}
