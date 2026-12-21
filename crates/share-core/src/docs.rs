//! Text extraction for document previews (DOCX, PPTX, XLSX, ODT, EPUB).
//!
//! Everything is read as a ZIP container and parsed with `quick-xml`; no
//! external office suite is needed. PDF is left to the browser's own viewer.

use std::fs::File;
use std::io::Read;
use std::path::Path;

use quick_xml::Reader;
use quick_xml::events::Event;
use serde::Serialize;

use crate::url::extension;

/// Cap on extracted text, so a 5000-page document cannot freeze the UI.
pub const MAX_CHARS: usize = 400_000;

#[derive(Debug, Clone, Serialize)]
pub struct DocPreview {
    pub kind: &'static str,
    pub title: String,
    pub text: String,
    pub truncated: bool,
}

/// Extracts a preview for container documents. Plain text is served as-is by
/// the router and never reaches this function.
pub fn extract(path: &Path) -> Result<DocPreview, String> {
    let ext = extension(&path.to_string_lossy());
    let title = path
        .file_name()
        .map(|name| name.to_string_lossy().into_owned())
        .unwrap_or_default();
    let file = File::open(path).map_err(|error| error.to_string())?;
    let mut zip = zip::ZipArchive::new(file).map_err(|error| error.to_string())?;
    let (kind, text) = match ext.as_str() {
        "docx" => ("docx", docx(&mut zip)?),
        "pptx" => ("pptx", pptx(&mut zip)?),
        "xlsx" => ("xlsx", xlsx(&mut zip)?),
        "odt" | "ods" | "odp" => ("odt", odt(&mut zip)?),
        "epub" => ("epub", epub(&mut zip)?),
        _ => return Err("unsupported document".into()),
    };
    let mut preview = DocPreview {
        kind,
        title,
        text,
        truncated: false,
    };
    if preview.text.chars().count() > MAX_CHARS {
        preview.text = preview.text.chars().take(MAX_CHARS).collect();
        preview.truncated = true;
    }
    Ok(preview)
}

fn read_entry(zip: &mut zip::ZipArchive<File>, name: &str) -> Result<Vec<u8>, String> {
    let item = zip.by_name(name).map_err(|error| error.to_string())?;
    let mut out = Vec::new();
    item.take(8 * 1024 * 1024)
        .read_to_end(&mut out)
        .map_err(|error| error.to_string())?;
    Ok(out)
}

fn local_name(name: &[u8]) -> String {
    let text = String::from_utf8_lossy(name);
    text.rsplit(':').next().unwrap_or(&text).to_ascii_lowercase()
}

/// Collects text nodes, inserting a newline after each `break_on` element.
fn xml_text(xml: &[u8], break_on: &[&str]) -> Result<String, String> {
    let mut reader = Reader::from_reader(xml);
    reader.config_mut().trim_text(false);
    let mut out = String::new();
    let mut buffer = Vec::new();
    loop {
        match reader.read_event_into(&mut buffer) {
            Ok(Event::Text(text)) => {
                let text = text.unescape().unwrap_or_default();
                if text.chars().any(|c| !c.is_whitespace()) {
                    out.push_str(&text);
                }
            }
            Ok(Event::End(end)) => {
                if break_on.contains(&local_name(end.name().as_ref()).as_str()) {
                    out.push('\n');
                }
            }
            Ok(Event::Empty(empty)) => {
                if local_name(empty.name().as_ref()) == "br" {
                    out.push('\n');
                }
            }
            Ok(Event::Eof) => break,
            Err(error) => return Err(error.to_string()),
            _ => {}
        }
        buffer.clear();
    }
    Ok(clean(&out))
}

fn clean(text: &str) -> String {
    let mut out = String::with_capacity(text.len());
    let mut blank = 0;
    for line in text.replace('\r', "").lines() {
        let line = line.trim_end();
        if line.trim().is_empty() {
            blank += 1;
            if blank > 1 {
                continue;
            }
        } else {
            blank = 0;
        }
        out.push_str(line);
        out.push('\n');
    }
    out.trim().to_string()
}

fn docx(zip: &mut zip::ZipArchive<File>) -> Result<String, String> {
    let xml = read_entry(zip, "word/document.xml")?;
    xml_text(&xml, &["p", "tr"])
}

fn pptx(zip: &mut zip::ZipArchive<File>) -> Result<String, String> {
    let mut slides = (0..zip.len())
        .filter_map(|index| {
            let item = zip.by_index(index).ok()?;
            let name = item.name().to_string();
            let number = name
                .strip_prefix("ppt/slides/slide")
                .and_then(|rest| rest.strip_suffix(".xml"))
                .and_then(|number| number.parse::<u32>().ok())?;
            Some((number, name))
        })
        .collect::<Vec<_>>();
    slides.sort_by_key(|(number, _)| *number);
    let mut out = String::new();
    for (number, name) in slides {
        let xml = read_entry(zip, &name)?;
        out.push_str(&format!("--- slide {} ---\n", number));
        out.push_str(&xml_text(&xml, &["p"])?);
        out.push('\n');
    }
    Ok(out.trim().to_string())
}

fn xlsx(zip: &mut zip::ZipArchive<File>) -> Result<String, String> {
    let shared = match read_entry(zip, "xl/sharedStrings.xml") {
        Ok(xml) => strings_table(&xml),
        Err(_) => Vec::new(),
    };
    let mut sheets = (0..zip.len())
        .filter_map(|index| {
            let item = zip.by_index(index).ok()?;
            let name = item.name().to_string();
            (name.starts_with("xl/worksheets/sheet") && name.ends_with(".xml")).then_some(name)
        })
        .collect::<Vec<_>>();
    sheets.sort();
    let mut out = String::new();
    for name in sheets {
        let xml = read_entry(zip, &name)?;
        out.push_str(&format!("--- {} ---\n", name.rsplit('/').next().unwrap_or(&name)));
        out.push_str(&sheet_rows(&xml, &shared));
        out.push('\n');
    }
    Ok(out.trim().to_string())
}

fn strings_table(xml: &[u8]) -> Vec<String> {
    let mut reader = Reader::from_reader(xml);
    let mut out = Vec::new();
    let mut current = String::new();
    let mut in_si = false;
    let mut buffer = Vec::new();
    loop {
        match reader.read_event_into(&mut buffer) {
            Ok(Event::Start(start)) if local_name(start.name().as_ref()) == "si" => {
                in_si = true;
                current.clear();
            }
            Ok(Event::Text(text)) if in_si => {
                current.push_str(&text.unescape().unwrap_or_default());
            }
            Ok(Event::End(end)) if local_name(end.name().as_ref()) == "si" => {
                in_si = false;
                out.push(current.clone());
            }
            Ok(Event::Eof) | Err(_) => break,
            _ => {}
        }
        buffer.clear();
    }
    out
}

fn sheet_rows(xml: &[u8], shared: &[String]) -> String {
    let mut reader = Reader::from_reader(xml);
    let mut out = String::new();
    let mut row: Vec<String> = Vec::new();
    let mut cell_type = String::new();
    let mut value = String::new();
    let mut in_value = false;
    let mut buffer = Vec::new();
    loop {
        match reader.read_event_into(&mut buffer) {
            Ok(Event::Start(start)) => match local_name(start.name().as_ref()).as_str() {
                "row" => row.clear(),
                "c" => {
                    cell_type = start
                        .attributes()
                        .flatten()
                        .find(|attr| attr.key.as_ref() == b"t")
                        .map(|attr| String::from_utf8_lossy(&attr.value).into_owned())
                        .unwrap_or_default();
                }
                "v" | "t" => {
                    in_value = true;
                    value.clear();
                }
                _ => {}
            },
            Ok(Event::Text(text)) if in_value => {
                value.push_str(&text.unescape().unwrap_or_default());
            }
            Ok(Event::End(end)) => match local_name(end.name().as_ref()).as_str() {
                "v" | "t" => in_value = false,
                "c" => {
                    let resolved = if cell_type == "s" {
                        value
                            .parse::<usize>()
                            .ok()
                            .and_then(|index| shared.get(index).cloned())
                            .unwrap_or_default()
                    } else {
                        value.clone()
                    };
                    row.push(resolved);
                }
                "row" if row.iter().any(|cell| !cell.is_empty()) => {
                    out.push_str(&row.join("\t"));
                    out.push('\n');
                }
                _ => {}
            },
            Ok(Event::Eof) | Err(_) => break,
            _ => {}
        }
        buffer.clear();
    }
    out
}

fn odt(zip: &mut zip::ZipArchive<File>) -> Result<String, String> {
    let xml = read_entry(zip, "content.xml")?;
    xml_text(&xml, &["p", "h"])
}

fn epub(zip: &mut zip::ZipArchive<File>) -> Result<String, String> {
    let names = (0..zip.len())
        .filter_map(|index| {
            let item = zip.by_index(index).ok()?;
            let name = item.name().to_string();
            (name.ends_with(".xhtml") || name.ends_with(".html") || name.ends_with(".htm"))
                .then_some(name)
        })
        .take(200)
        .collect::<Vec<_>>();
    let mut out = String::new();
    for name in names {
        let xml = read_entry(zip, &name)?;
        out.push_str(&xml_text(&xml, &["p", "h1", "h2", "h3", "div"])?);
        out.push_str("\n\n");
        if out.chars().count() > MAX_CHARS {
            break;
        }
    }
    Ok(out.trim().to_string())
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::io::Write;

    fn write_zip(path: &Path, files: &[(&str, &[u8])]) {
        let file = File::create(path).unwrap();
        let mut writer = zip::ZipWriter::new(file);
        let options = zip::write::SimpleFileOptions::default();
        for (name, data) in files {
            writer.start_file(*name, options).unwrap();
            writer.write_all(data).unwrap();
        }
        writer.finish().unwrap();
    }

    #[test]
    fn extracts_docx_paragraphs() {
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("a.docx");
        let xml = br#"<?xml version="1.0"?><w:document xmlns:w="x"><w:body>
            <w:p><w:r><w:t>Hello</w:t></w:r><w:r><w:t> world</w:t></w:r></w:p>
            <w:p><w:r><w:t>Second line</w:t></w:r></w:p></w:body></w:document>"#;
        write_zip(&path, &[("word/document.xml", xml)]);
        let preview = extract(&path).unwrap();
        assert_eq!(preview.kind, "docx");
        assert_eq!(preview.text, "Hello world\nSecond line");
    }

    #[test]
    fn extracts_xlsx_rows_with_shared_strings() {
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("a.xlsx");
        let shared = br#"<sst><si><t>Name</t></si><si><t>Ahmed</t></si></sst>"#;
        let sheet = br#"<worksheet><sheetData>
            <row><c t="s"><v>0</v></c><c t="s"><v>1</v></c></row>
            <row><c><v>42</v></c></row></sheetData></worksheet>"#;
        write_zip(
            &path,
            &[
                ("xl/sharedStrings.xml", shared),
                ("xl/worksheets/sheet1.xml", sheet),
            ],
        );
        let preview = extract(&path).unwrap();
        assert!(preview.text.contains("Name\tAhmed"));
        assert!(preview.text.contains("42"));
    }

    #[test]
    fn extracts_odt_paragraphs() {
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("a.odt");
        let xml = br#"<office><text:p>First</text:p><text:h>Title</text:h></office>"#;
        write_zip(&path, &[("content.xml", xml)]);
        let preview = extract(&path).unwrap();
        assert_eq!(preview.text, "First\nTitle");
    }
}
