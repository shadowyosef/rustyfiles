use anyhow::Result;
use calamine::{open_workbook_auto, Reader};
use quick_xml::events::Event;
use quick_xml::Reader as XmlReader;
use std::fs::File;
use std::io::Read;
use std::path::Path;
use zip::ZipArchive;

pub fn extract_office_text(path: &Path) -> Result<String> {
    let ext = path
        .extension()
        .and_then(|e| e.to_str())
        .unwrap_or("")
        .to_ascii_lowercase();

    match ext.as_str() {
        "docx" => extract_docx(path),
        "pptx" => extract_pptx(path),
        "odt" => extract_odt(path),
        "xlsx" | "xls" | "ods" => extract_spreadsheet(path),
        "epub" => extract_epub(path),
        "doc" | "ppt" | "chm" | "pst" => extract_binary_office_text(path),
        _ => Ok(String::new()),
    }
}

fn extract_docx(path: &Path) -> Result<String> {
    let file = File::open(path)?;
    let mut archive = ZipArchive::new(file)?;
    let mut doc_xml = archive.by_name("word/document.xml")?;
    let mut xml_str = String::new();
    doc_xml.read_to_string(&mut xml_str)?;

    let mut reader = XmlReader::from_str(&xml_str);
    reader.config_mut().trim_text(true);

    let mut out = String::new();
    let mut buf = Vec::new();
    loop {
        match reader.read_event_into(&mut buf) {
            Ok(Event::Text(e)) => {
                if let Ok(t) = e.unescape() {
                    out.push_str(&t);
                    out.push(' ');
                }
            }
            Ok(Event::End(e)) if e.name().as_ref() == b"w:p" => {
                out.push('\n');
            }
            Ok(Event::Eof) => break,
            Err(_) => break,
            _ => {}
        }
        buf.clear();
    }
    Ok(out)
}

fn extract_spreadsheet(path: &Path) -> Result<String> {
    let mut workbook = open_workbook_auto(path)?;
    let mut out = String::new();
    for sheet_name in workbook.sheet_names().to_vec() {
        if let Ok(range) = workbook.worksheet_range(&sheet_name) {
            out.push_str(&format!("[Sheet: {sheet_name}]\n"));
            for row in range.rows() {
                for cell in row {
                    let s = cell.to_string();
                    if !s.is_empty() {
                        out.push_str(&s);
                        out.push(' ');
                    }
                }
                out.push('\n');
            }
        }
    }
    Ok(out)
}

fn extract_epub(path: &Path) -> Result<String> {
    let file = File::open(path)?;
    let mut archive = ZipArchive::new(file)?;
    let mut out = String::new();
    for i in 0..archive.len().min(300) {
        if let Ok(mut entry) = archive.by_index(i) {
            let name = entry.name().to_ascii_lowercase();
            if entry.is_file()
                && entry.size() < 4 * 1024 * 1024
                && (name.ends_with(".xhtml") || name.ends_with(".html") || name.ends_with(".htm"))
            {
                let mut xml_str = String::new();
                if entry.read_to_string(&mut xml_str).is_ok() {
                    let mut reader = XmlReader::from_str(&xml_str);
                    reader.config_mut().trim_text(true);
                    let mut buf = Vec::new();
                    loop {
                        match reader.read_event_into(&mut buf) {
                            Ok(Event::Text(e)) => {
                                if let Ok(t) = e.unescape() {
                                    out.push_str(&t);
                                    out.push(' ');
                                }
                            }
                            Ok(Event::Eof) => break,
                            Err(_) => break,
                            _ => {}
                        }
                        buf.clear();
                    }
                    out.push('\n');
                }
            }
        }
    }
    Ok(out)
}

/// Extracts readable ASCII/UTF-8 and UTF-16LE text runs from legacy binary formats
/// (.doc, .ppt, .chm, .pst).
fn extract_binary_office_text(path: &Path) -> Result<String> {
    let bytes = std::fs::read(path)?;
    let mut out = String::new();
    let mut run = String::new();

    for &b in &bytes {
        if b.is_ascii_graphic() || b == b' ' {
            run.push(b as char);
        } else {
            if run.len() >= 4 {
                out.push_str(&run);
                out.push('\n');
            }
            run.clear();
        }
    }
    if run.len() >= 4 {
        out.push_str(&run);
        out.push('\n');
    }

    // UTF-16LE scan for Unicode/Arabic text in .doc/.ppt/.pst
    let mut u16_run = Vec::new();
    for chunk in bytes.chunks_exact(2) {
        let code = u16::from_le_bytes([chunk[0], chunk[1]]);
        if (0x0020..=0x007E).contains(&code) || (0x0600..=0x06FF).contains(&code) {
            u16_run.push(code);
        } else {
            if u16_run.len() >= 4 {
                if let Ok(s) = String::from_utf16(&u16_run) {
                    out.push_str(&s);
                    out.push('\n');
                }
            }
            u16_run.clear();
        }
    }
    if u16_run.len() >= 4 {
        if let Ok(s) = String::from_utf16(&u16_run) {
            out.push_str(&s);
            out.push('\n');
        }
    }

    Ok(out)
}

fn extract_pptx(path: &Path) -> Result<String> {
    let file = File::open(path)?;
    let mut archive = ZipArchive::new(file)?;
    let mut out = String::new();
    for i in 0..archive.len() {
        if let Ok(mut entry) = archive.by_index(i) {
            let name = entry.name().to_ascii_lowercase();
            if name.starts_with("ppt/slides/slide") && name.ends_with(".xml") {
                let mut xml_str = String::new();
                if entry.read_to_string(&mut xml_str).is_ok() {
                    let mut reader = XmlReader::from_str(&xml_str);
                    reader.config_mut().trim_text(true);
                    let mut buf = Vec::new();
                    loop {
                        match reader.read_event_into(&mut buf) {
                            Ok(Event::Text(e)) => {
                                if let Ok(t) = e.unescape() {
                                    out.push_str(&t);
                                    out.push(' ');
                                }
                            }
                            Ok(Event::Eof) => break,
                            Err(_) => break,
                            _ => {}
                        }
                        buf.clear();
                    }
                    out.push('\n');
                }
            }
        }
    }
    Ok(out)
}

fn extract_odt(path: &Path) -> Result<String> {
    let file = File::open(path)?;
    let mut archive = ZipArchive::new(file)?;
    let mut content_xml = archive.by_name("content.xml")?;
    let mut xml_str = String::new();
    content_xml.read_to_string(&mut xml_str)?;

    let mut reader = XmlReader::from_str(&xml_str);
    reader.config_mut().trim_text(true);
    let mut out = String::new();
    let mut buf = Vec::new();
    loop {
        match reader.read_event_into(&mut buf) {
            Ok(Event::Text(e)) => {
                if let Ok(t) = e.unescape() {
                    out.push_str(&t);
                    out.push(' ');
                }
            }
            Ok(Event::Eof) => break,
            Err(_) => break,
            _ => {}
        }
        buf.clear();
    }
    Ok(out)
}
