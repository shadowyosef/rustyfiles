//! Tiny URL helpers: query parsing, percent coding and relative path
//! normalisation. Deliberately dependency-free.

/// A request target split into a decoded path and decoded query pairs.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct Url {
    pub path: String,
    pub query: Vec<(String, String)>,
}

impl Url {
    pub fn parse(target: &str) -> Self {
        let (path, query) = match target.split_once('?') {
            Some((path, query)) => (path, query),
            None => (target, ""),
        };
        let mut pairs = Vec::new();
        for part in query.split('&').filter(|part| !part.is_empty()) {
            let (key, value) = part.split_once('=').unwrap_or((part, ""));
            // Standard form encoding: '+' is a space in the query string.
            pairs.push((decode(&key.replace('+', " ")), decode(&value.replace('+', " "))));
        }
        Self {
            path: decode(path),
            query: pairs,
        }
    }

    pub fn get(&self, key: &str) -> Option<&str> {
        self.query
            .iter()
            .find(|(name, _)| name == key)
            .map(|(_, value)| value.as_str())
    }

    /// Every value for a repeated key (`?sel=a&sel=b`).
    pub fn all(&self, key: &str) -> Vec<&str> {
        self.query
            .iter()
            .filter(|(name, _)| name == key)
            .map(|(_, value)| value.as_str())
            .collect()
    }

    pub fn flag(&self, key: &str) -> bool {
        matches!(self.get(key), Some("1" | "true" | "yes" | ""))
    }

    pub fn u64(&self, key: &str) -> Option<u64> {
        self.get(key).and_then(|value| value.parse().ok())
    }
}

/// Percent-decodes UTF-8; `+` stays literal (paths) unless `plus_space`.
pub fn decode(input: &str) -> String {
    let bytes = input.as_bytes();
    let mut out = Vec::with_capacity(bytes.len());
    let mut i = 0;
    while i < bytes.len() {
        match bytes[i] {
            b'%' if i + 2 < bytes.len() => {
                match (hex(bytes[i + 1]), hex(bytes[i + 2])) {
                    (Some(hi), Some(lo)) => {
                        out.push(hi << 4 | lo);
                        i += 3;
                    }
                    _ => {
                        out.push(b'%');
                        i += 1;
                    }
                }
            }
            byte => {
                out.push(byte);
                i += 1;
            }
        }
    }
    String::from_utf8_lossy(&out).into_owned()
}

fn hex(byte: u8) -> Option<u8> {
    match byte {
        b'0'..=b'9' => Some(byte - b'0'),
        b'a'..=b'f' => Some(byte - b'a' + 10),
        b'A'..=b'F' => Some(byte - b'A' + 10),
        _ => None,
    }
}

/// Encodes one path segment (keeps `/` out).
pub fn encode_segment(input: &str) -> String {
    let mut out = String::with_capacity(input.len());
    for byte in input.bytes() {
        match byte {
            b'A'..=b'Z' | b'a'..=b'z' | b'0'..=b'9' | b'-' | b'_' | b'.' | b'~' => {
                out.push(byte as char);
            }
            _ => out.push_str(&format!("%{byte:02X}")),
        }
    }
    out
}

/// Encodes a relative path, keeping the slashes.
pub fn encode_path(input: &str) -> String {
    input
        .split('/')
        .map(encode_segment)
        .collect::<Vec<_>>()
        .join("/")
}

/// Normalises a client-supplied relative path.
///
/// Returns `None` for anything that could escape the root: absolute paths,
/// drive/UNC prefixes, `..`, or NUL bytes. Empty and `.` mean the root itself.
pub fn normalize_rel(input: &str) -> Option<String> {
    if input.contains('\0') {
        return None;
    }
    // UNC shares arrive as \\server\share or //server/share.
    if input.starts_with("\\\\") || input.starts_with("//") {
        return None;
    }
    let trimmed = input.trim_matches('/');
    if trimmed.is_empty() || trimmed == "." {
        return Some(String::new());
    }
    let bytes = trimmed.as_bytes();
    if bytes.len() >= 2 && bytes[1] == b':' {
        return None;
    }
    let mut parts = Vec::new();
    for part in trimmed.split(['/', '\\']) {
        match part {
            "" | "." => continue,
            ".." => return None,
            other => parts.push(other),
        }
    }
    Some(parts.join("/"))
}

/// Joins a normalised relative path onto a root, for display.
pub fn join_rel(base: &str, name: &str) -> String {
    if base.is_empty() {
        name.to_string()
    } else {
        format!("{base}/{name}")
    }
}

/// Parent of a relative path ("" for top level entries).
pub fn parent_rel(path: &str) -> String {
    path.rsplit_once('/')
        .map(|(parent, _)| parent.to_string())
        .unwrap_or_default()
}

/// File name of a relative path.
pub fn file_name(path: &str) -> &str {
    path.rsplit('/').next().unwrap_or(path)
}

/// Lowercase extension without the dot.
pub fn extension(path: &str) -> String {
    file_name(path)
        .rsplit_once('.')
        .filter(|(stem, _)| !stem.is_empty())
        .map(|(_, ext)| ext.to_ascii_lowercase())
        .unwrap_or_default()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn parses_query_and_decodes() {
        let url = Url::parse("/api/list?root=abc&path=My%20Files%2F%D8%B5%D9%88%D8%B1&flag=1");
        assert_eq!(url.path, "/api/list");
        assert_eq!(url.get("root"), Some("abc"));
        assert_eq!(url.get("path"), Some("My Files/صور"));
        assert!(url.flag("flag"));
    }

    #[test]
    fn rejects_escaping_paths() {
        assert_eq!(normalize_rel("a/b").as_deref(), Some("a/b"));
        assert_eq!(normalize_rel("/a//b/").as_deref(), Some("a/b"));
        assert_eq!(normalize_rel("").as_deref(), Some(""));
        assert_eq!(normalize_rel(".."), None);
        assert_eq!(normalize_rel("a/../../b"), None);
        assert_eq!(normalize_rel("C:/Windows"), None);
        assert_eq!(normalize_rel("\\\\server\\share"), None);
        assert_eq!(normalize_rel("a\0b"), None);
    }

    #[test]
    fn plus_is_space_in_queries_but_not_paths() {
        let url = Url::parse("/raw?path=a+b%2Bc.txt");
        assert_eq!(url.get("path"), Some("a b+c.txt"));
        assert_eq!(Url::parse("/raw?path=a+b").path, "/raw");
        assert_eq!(Url::parse("/a+b/file.txt").path, "/a+b/file.txt");
    }

    #[test]
    fn encodes_segments_roundtrip() {
        for name in ["plain.txt", "a b", "صور 1.jpg", "100%#?.mkv"] {
            assert_eq!(decode(&encode_segment(name)), name);
        }
        assert_eq!(encode_path("a b/c"), "a%20b/c");
    }

    #[test]
    fn path_helpers() {
        assert_eq!(parent_rel("a/b/c"), "a/b");
        assert_eq!(parent_rel("c"), "");
        assert_eq!(file_name("a/b/c"), "c");
        assert_eq!(extension("a/B.TAR.GZ"), "gz");
        assert_eq!(extension("noext"), "");
        assert_eq!(join_rel("", "x"), "x");
        assert_eq!(join_rel("a", "x"), "a/x");
    }
}
