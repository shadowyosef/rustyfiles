//! The small page a phone's browser opens: one folder, its rows, and the links
//! to go into folders and download files. No script, so it works in every
//! browser; the JSON API is what the app itself uses.

use percent_encoding::{NON_ALPHANUMERIC, utf8_percent_encode};

use crate::fs::Entry;

/// The page's language, from the browser's `Accept-Language` (Arabic when it
/// asks for it first, English otherwise).
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Lang {
    Ar,
    En,
}

impl Lang {
    pub fn of(accept_language: Option<&str>) -> Lang {
        let Some(value) = accept_language else { return Lang::En };
        let first = value.split(',').next().unwrap_or_default().trim().to_ascii_lowercase();
        if first.starts_with("ar") { Lang::Ar } else { Lang::En }
    }

    fn dir(self) -> &'static str {
        match self {
            Lang::Ar => "rtl",
            Lang::En => "ltr",
        }
    }

    fn say(self, ar: &'static str, en: &'static str) -> &'static str {
        match self {
            Lang::Ar => ar,
            Lang::En => en,
        }
    }
}

/// The whole page for one folder.
pub fn render(name: &str, path: &str, entries: &[Entry], lang: Lang) -> String {
    let title = if path.is_empty() { name.to_string() } else { format!("{name} · {path}") };
    let mut rows = String::new();
    if !path.is_empty() {
        let up = parent(path);
        rows.push_str(&row(&format!("/?path={}", query(&up)), ICON_UP, lang.say("رجوع", "Up"), "", "up"));
    }
    for e in entries {
        let href = if e.dir { format!("/?path={}", query(&join(path, &e.name))) } else { format!("/api/download?path={}", query(&join(path, &e.name))) };
        let icon = if e.dir { ICON_DIR } else { ICON_FILE };
        let note = if e.dir { String::new() } else { human(e.size) };
        rows.push_str(&row(&href, icon, &e.name, &note, if e.dir { "dir" } else { "file" }));
    }
    if entries.is_empty() {
        rows.push_str(&format!("<p class=\"empty\">{}</p>", esc(lang.say("المجلد فارغ.", "This folder is empty."))));
    }
    format!(
        r#"<!doctype html>
<html lang="{lang_code}" dir="{dir}">
<head>
<meta charset="utf-8">
<meta name="viewport" content="width=device-width, initial-scale=1">
<title>{title}</title>
<style>
:root {{ color-scheme: light dark; }}
* {{ box-sizing: border-box; }}
body {{ margin: 0; font: 15px/1.45 system-ui, -apple-system, "Segoe UI", sans-serif;
  background: light-dark(#f7f7f8, #1b1b1d); color: light-dark(#1c1c1e, #ececee); }}
header {{ position: sticky; top: 0; z-index: 1; padding: 12px 16px 8px; display: flex; align-items: center; gap: 10px;
  background: inherit; border-bottom: 1px solid light-dark(#e3e3e6, #2e2e31); }}
header .badge {{ width: 30px; height: 30px; border-radius: 8px; display: grid; place-items: center; flex: none;
  background: light-dark(#e8e8ef, #2a2a30); }}
header h1 {{ margin: 0; font-size: 16px; font-weight: 600; overflow: hidden; text-overflow: ellipsis; white-space: nowrap; }}
header small {{ color: light-dark(#6b6b70, #a0a0a6); font-size: 12px; display: block; overflow: hidden; text-overflow: ellipsis; white-space: nowrap; }}
nav {{ padding: 8px 16px; display: flex; flex-wrap: wrap; align-items: center; gap: 4px; font-size: 13px; }}
nav a, nav span {{ color: light-dark(#4b4b50, #b4b4ba); text-decoration: none; padding: 4px 6px; border-radius: 6px; }}
nav a:hover {{ background: light-dark(#ececf0, #2a2a2e); }}
main {{ padding: 4px 8px 24px; max-width: 820px; margin: 0 auto; }}
a.row {{ display: flex; align-items: center; gap: 12px; min-height: 44px; padding: 8px 12px; border-radius: 8px;
  color: inherit; text-decoration: none; }}
a.row:hover {{ background: light-dark(#ececf0, #29292d); }}
a.row .ico {{ flex: none; display: grid; place-items: center; width: 20px; height: 20px; color: light-dark(#5a5a60, #b0b0b6); }}
a.row .nm {{ flex: 1; min-width: 0; overflow: hidden; text-overflow: ellipsis; white-space: nowrap; }}
a.row .sz {{ flex: none; font-size: 12px; color: light-dark(#77777d, #98989e); font-variant-numeric: tabular-nums; }}
a.row.dir .nm {{ font-weight: 500; }}
.empty {{ text-align: center; color: light-dark(#77777d, #98989e); padding: 32px 0; }}
footer {{ text-align: center; padding: 16px; font-size: 12px; color: light-dark(#8a8a90, #808086); }}
</style>
</head>
<body>
<header>
  <span class="badge">{logo}</span>
  <div style="min-width:0">
    <h1>{name}</h1>
    <small>Web Share · {sub}</small>
  </div>
</header>
<nav>{crumbs}</nav>
<main>{rows}</main>
<footer>{foot}</footer>
</body>
</html>"#,
        lang_code = match lang { Lang::Ar => "ar", Lang::En => "en" },
        dir = lang.dir(),
        title = esc(&title),
        logo = ICON_SHARE,
        name = esc(name),
        sub = esc(lang.say("مشاركة الملفات على الشبكة المحلية", "files over the local network")),
        crumbs = crumbs(path, lang),
        rows = rows,
        foot = esc(lang.say("مقدَّم من rustyfiles", "served by rustyfiles")),
    )
}

fn row(href: &str, icon: &str, name: &str, note: &str, kind: &str) -> String {
    format!(
        "<a class=\"row {kind}\" href=\"{href}\"><span class=\"ico\">{icon}</span><span class=\"nm\" dir=\"auto\">{name}</span><span class=\"sz\">{note}</span></a>",
        name = esc(name),
        note = esc(note),
        href = esc(href),
    )
}

fn crumbs(path: &str, lang: Lang) -> String {
    let mut out = format!("<span>{}</span>", esc(lang.say("المجلد المشترك", "Shared folder")));
    let mut so_far = String::new();
    for part in path.split('/').filter(|p| !p.is_empty()) {
        if !so_far.is_empty() {
            so_far.push('/');
        }
        so_far.push_str(part);
        out.push_str(&format!("<span>›</span><a href=\"/?path={}\" dir=\"auto\">{}</a>", query(&so_far), esc(part)));
    }
    out
}

fn join(base: &str, name: &str) -> String {
    if base.is_empty() { name.to_string() } else { format!("{base}/{name}") }
}

fn parent(path: &str) -> String {
    path.rsplit_once('/').map(|(p, _)| p.to_string()).unwrap_or_default()
}

fn query(path: &str) -> String {
    utf8_percent_encode(path, NON_ALPHANUMERIC).to_string()
}

fn human(size: u64) -> String {
    const UNITS: [&str; 5] = ["B", "KB", "MB", "GB", "TB"];
    let mut v = size as f64;
    let mut unit = 0;
    while v >= 1024.0 && unit + 1 < UNITS.len() {
        v /= 1024.0;
        unit += 1;
    }
    if unit == 0 { format!("{size} B") } else { format!("{v:.1} {}", UNITS[unit]) }
}

/// Text in the page is a file name from the network: never markup.
pub fn esc(s: &str) -> String {
    let mut out = String::with_capacity(s.len());
    for c in s.chars() {
        match c {
            '&' => out.push_str("&amp;"),
            '<' => out.push_str("&lt;"),
            '>' => out.push_str("&gt;"),
            '"' => out.push_str("&quot;"),
            '\'' => out.push_str("&#39;"),
            c => out.push(c),
        }
    }
    out
}

const ICON_SHARE: &str = r#"<svg width="18" height="18" viewBox="0 0 24 24" fill="none" stroke="currentColor" stroke-width="2" stroke-linecap="round" stroke-linejoin="round"><circle cx="18" cy="5" r="3"/><circle cx="6" cy="12" r="3"/><circle cx="18" cy="19" r="3"/><path d="m8.6 13.5 6.8 4M15.4 6.5l-6.8 4"/></svg>"#;
const ICON_DIR: &str = r#"<svg width="18" height="18" viewBox="0 0 24 24" fill="none" stroke="currentColor" stroke-width="2" stroke-linejoin="round"><path d="M3 7a2 2 0 0 1 2-2h4l2 2h8a2 2 0 0 1 2 2v8a2 2 0 0 1-2 2H5a2 2 0 0 1-2-2Z"/></svg>"#;
const ICON_FILE: &str = r#"<svg width="18" height="18" viewBox="0 0 24 24" fill="none" stroke="currentColor" stroke-width="2" stroke-linejoin="round"><path d="M14 3H7a2 2 0 0 0-2 2v14a2 2 0 0 0 2 2h10a2 2 0 0 0 2-2V8Z"/><path d="M14 3v5h5"/></svg>"#;
const ICON_UP: &str = r#"<svg width="18" height="18" viewBox="0 0 24 24" fill="none" stroke="currentColor" stroke-width="2" stroke-linecap="round" stroke-linejoin="round"><path d="M12 19V5M5 12l7-7 7 7"/></svg>"#;

#[cfg(test)]
mod tests {
    use super::*;

    fn entry(name: &str, dir: bool, size: u64) -> Entry {
        Entry { name: name.into(), dir, size, modified: 0 }
    }

    #[test]
    fn names_are_never_markup() {
        let rows = [entry("<img src=x onerror=alert(1)>.txt", false, 10)];
        let html = render("PC", "", &rows, Lang::En);
        assert!(!html.contains("<img"));
        assert!(html.contains("&lt;img"));
    }

    #[test]
    fn a_folder_links_back_into_the_page_and_a_file_to_the_download() {
        let rows = [entry("docs", true, 0), entry("a b.txt", false, 2)];
        let html = render("PC", "", &rows, Lang::En);
        assert!(html.contains("/?path=docs"));
        assert!(html.contains("/api/download?path=a%20b%2Etxt"));
    }

    #[test]
    fn the_language_follows_the_browser() {
        assert_eq!(Lang::of(Some("ar-SA,ar;q=0.9,en;q=0.8")), Lang::Ar);
        assert_eq!(Lang::of(Some("en-US,en;q=0.9")), Lang::En);
        assert_eq!(Lang::of(None), Lang::En);
        let html = render("PC", "", &[], Lang::Ar);
        assert!(html.contains("dir=\"rtl\""));
        assert!(html.contains("المجلد المشترك"));
    }

    #[test]
    fn sizes_read_well() {
        assert_eq!(human(999), "999 B");
        assert_eq!(human(1536), "1.5 KB");
        assert_eq!(human(3 * 1024 * 1024), "3.0 MB");
    }
}
