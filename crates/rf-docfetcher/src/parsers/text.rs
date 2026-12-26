use anyhow::Result;
use std::fs;
use std::path::Path;

const MAX_TEXT_BYTES: u64 = 20 * 1024 * 1024;

pub fn extract_text_file(path: &Path) -> Result<String> {
    if let Ok(meta) = fs::metadata(path) {
        if meta.len() > MAX_TEXT_BYTES {
            return Ok(String::new());
        }
    }
    let bytes = fs::read(path).unwrap_or_default();
    let raw = match String::from_utf8(bytes) {
        Ok(s) => s,
        Err(e) => {
            let b = e.as_bytes();
            if b.starts_with(&[0xFF, 0xFE]) {
                let (cow, _, _) = encoding_rs::UTF_16LE.decode(&b[2..]);
                cow.into_owned()
            } else if b.starts_with(&[0xFE, 0xFF]) {
                let (cow, _, _) = encoding_rs::UTF_16BE.decode(&b[2..]);
                cow.into_owned()
            } else {
                let (cow, _, _) = encoding_rs::WINDOWS_1256.decode(b);
                cow.into_owned()
            }
        }
    };
    let is_rtf = path
        .extension()
        .and_then(|e| e.to_str())
        .is_some_and(|e| e.eq_ignore_ascii_case("rtf"));
    if is_rtf {
        return Ok(strip_rtf(&raw));
    }
    Ok(raw)
}

fn strip_rtf(input: &str) -> String {
    let mut out = String::with_capacity(input.len() / 2);
    let mut chars = input.chars().peekable();
    while let Some(c) = chars.next() {
        match c {
            '{' | '}' => {}
            '\\' => {
                if let Some(&next) = chars.peek() {
                    if next == '\\' || next == '{' || next == '}' {
                        out.push(next);
                        chars.next();
                    } else {
                        while let Some(&ch) = chars.peek() {
                            if ch.is_ascii_alphanumeric() || ch == '-' {
                                chars.next();
                            } else {
                                if ch == ' ' {
                                    chars.next();
                                }
                                break;
                            }
                        }
                    }
                }
            }
            '\r' => {}
            _ => out.push(c),
        }
    }
    out
}
