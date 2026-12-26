use crate::parsers::extract_text;
use crate::{FileKind, SearchResult};
use anyhow::{Context, Result};
use std::fs;
use std::path::{Path, PathBuf};
use std::time::UNIX_EPOCH;
use tantivy::collector::TopDocs;
use tantivy::query::QueryParser;
use tantivy::schema::{Field, Schema, Value, INDEXED, STORED, STRING, TEXT};
use tantivy::{doc, Index, ReloadPolicy, Term};
use rayon::prelude::*;
use walkdir::WalkDir;

pub const EXCLUDED_DIRS: &[&str] = &[
    "Windows",
    "Program Files",
    "Program Files (x86)",
    "ProgramData",
    "AppData",
    "$Recycle.Bin",
    "System Volume Information",
    ".git",
    ".cargo",
    ".cache",
    "node_modules",
    "target",
    "Temp",
];

pub struct DocFetcherIndex {
    index: Index,
    reader: tantivy::IndexReader,
    name_field: Field,
    path_field: Field,
    kind_field: Field,
    size_field: Field,
    modified_field: Field,
    content_field: Field,
    snippet_cache: std::sync::Mutex<std::collections::HashMap<PathBuf, String>>,
}

impl DocFetcherIndex {
    pub fn open_or_create(index_dir: &Path) -> Result<Self> {
        fs::create_dir_all(index_dir)
            .with_context(|| format!("Failed to create index dir: {}", index_dir.display()))?;

        let mut schema_builder = Schema::builder();
        let name_field = schema_builder.add_text_field("name", TEXT | STORED);
        let path_field = schema_builder.add_text_field("path", STRING | STORED);
        let kind_field = schema_builder.add_text_field("kind", TEXT | STORED);
        let size_field = schema_builder.add_u64_field("size", INDEXED | STORED);
        let modified_field = schema_builder.add_u64_field("modified", INDEXED | STORED);
        let content_field = schema_builder.add_text_field("content", TEXT);
        let schema = schema_builder.build();

        let index = if index_dir.join("meta.json").exists() {
            Index::open_in_dir(index_dir)?
        } else {
            Index::create_in_dir(index_dir, schema)?
        };

        let reader = index
            .reader_builder()
            .reload_policy(ReloadPolicy::OnCommitWithDelay)
            .try_into()?;

        Ok(Self {
            index,
            reader,
            name_field,
            path_field,
            kind_field,
            size_field,
            modified_field,
            content_field,
            snippet_cache: std::sync::Mutex::new(std::collections::HashMap::new()),
        })
    }

    pub fn index_folders(
        &self,
        folders: &[PathBuf],
        dwg_converter: Option<&Path>,
    ) -> Result<usize> {
        self.index_folders_with_progress(folders, dwg_converter, None)
    }

    pub fn index_folders_with_progress(
        &self,
        folders: &[PathBuf],
        dwg_converter: Option<&Path>,
        on_progress: Option<&(dyn Fn(usize, usize) + Send + Sync)>,
    ) -> Result<usize> {
        let searcher = self.reader.searcher();
        let mut writer = self.index.writer(128_000_000)?;
        let mut count = 0usize;
        let mut processed = 0usize;
        let mut discovered = 0usize;
        let mut uncommitted = 0usize;
        let mut batch: Vec<PathBuf> = Vec::with_capacity(200);

        let process_batch = |chunk: &[PathBuf],
                                 writer: &mut tantivy::IndexWriter,
                                 count: &mut usize,
                                 processed: &mut usize,
                                 uncommitted: &mut usize,
                                 discovered: usize|
         -> Result<()> {
            if chunk.is_empty() {
                return Ok(());
            }
            let extracted: Vec<(String, String, FileKind, u64, u64, String)> = chunk
                .par_iter()
                .filter_map(|path| {
                    let name = path
                        .file_name()
                        .and_then(|n| n.to_str())
                        .unwrap_or_default()
                        .to_string();
                    let ext = path.extension().and_then(|e| e.to_str()).unwrap_or("");
                    let kind = FileKind::from_extension(ext);

                    let (size, modified_secs) = match fs::metadata(path) {
                        Ok(m) => {
                            let secs = m
                                .modified()
                                .ok()
                                .and_then(|t| t.duration_since(UNIX_EPOCH).ok())
                                .map(|d| d.as_secs())
                                .unwrap_or(0);
                            (m.len(), secs)
                        }
                        Err(_) => (0, 0),
                    };

                    let path_str = path.to_string_lossy().to_string();
                    // Incremental skip: if exact path + modified_secs + size already indexed, skip
                    let term = Term::from_field_text(self.path_field, &path_str);
                    if let Ok(top) = searcher.search(
                        &tantivy::query::TermQuery::new(term, tantivy::schema::IndexRecordOption::Basic),
                        &TopDocs::with_limit(1),
                    ) {
                        if let Some((_, addr)) = top.first() {
                            if let Ok(existing) = searcher.doc::<tantivy::TantivyDocument>(*addr) {
                                let ex_size = existing.get_first(self.size_field).and_then(|v| v.as_u64()).unwrap_or(u64::MAX);
                                let ex_mod = existing.get_first(self.modified_field).and_then(|v| v.as_u64()).unwrap_or(u64::MAX);
                                if ex_size == size && ex_mod == modified_secs {
                                    return None;
                                }
                            }
                        }
                    }

                    let content = if kind == FileKind::Other || size > 50 * 1024 * 1024 {
                        String::new()
                    } else {
                        normalize_arabic(&extract_text(path, kind, dwg_converter))
                    };
                    Some((name, path_str, kind, size, modified_secs, content))
                })
                .collect();

            let added = extracted.len();
            *count += added;
            *uncommitted += added;
            for (name, path_str, kind, size, modified_secs, content) in extracted {
                writer.delete_term(Term::from_field_text(self.path_field, &path_str));
                writer.add_document(doc!(
                    self.name_field => name,
                    self.path_field => path_str,
                    self.kind_field => kind.label(),
                    self.size_field => size,
                    self.modified_field => modified_secs,
                    self.content_field => content,
                ))?;
            }

            if *uncommitted >= 2000 {
                writer.commit()?;
                let _ = self.reader.reload();
                *uncommitted = 0;
            }
            *processed += chunk.len();
            if let Some(cb) = on_progress {
                cb(*processed, discovered);
            }
            Ok(())
        };

        for folder in folders {
            let walker = WalkDir::new(folder).into_iter().filter_entry(|e| {
                if e.file_type().is_dir() {
                    if let Some(name) = e.file_name().to_str() {
                        return !EXCLUDED_DIRS
                            .iter()
                            .any(|ex| ex.eq_ignore_ascii_case(name));
                    }
                }
                true
            });

            for entry in walker.filter_map(|e| e.ok()) {
                let path = entry.path();
                if path.is_file() {
                    discovered += 1;
                    batch.push(path.to_path_buf());
                    if batch.len() >= 200 {
                        process_batch(
                            &batch,
                            &mut writer,
                            &mut count,
                            &mut processed,
                            &mut uncommitted,
                            discovered,
                        )?;
                        batch.clear();
                    }
                }
            }
        }

        if !batch.is_empty() {
            process_batch(
                &batch,
                &mut writer,
                &mut count,
                &mut processed,
                &mut uncommitted,
                discovered,
            )?;
            batch.clear();
        }
        if uncommitted > 0 {
            writer.commit()?;
            let _ = self.reader.reload();
        }
        Ok(count)
    }

    pub fn search(&self, query_str: &str, limit: usize) -> Result<Vec<SearchResult>> {
        if query_str.trim().is_empty() {
            return Ok(Vec::new());
        }

        let searcher = self.reader.searcher();
        let normalized_q = normalize_arabic(query_str);
        let effective_q = if !normalized_q.contains(' ')
            && !normalized_q.contains('*')
            && !normalized_q.contains('"')
        {
            format!("{normalized_q}*")
        } else {
            normalized_q
        };

        let mut query_parser = QueryParser::for_index(
            &self.index,
            vec![self.name_field, self.path_field, self.content_field],
        );
        query_parser.set_field_boost(self.name_field, 3.0);
        let (query, _) = query_parser.parse_query_lenient(&effective_q);
        let top_docs = searcher.search(&query, &TopDocs::with_limit(limit))?;

        let mut results = Vec::with_capacity(top_docs.len());
        let q_lower = query_str.to_ascii_lowercase();

        for (score, doc_address) in top_docs {
            let doc: tantivy::TantivyDocument = searcher.doc(doc_address)?;
            let name = doc
                .get_first(self.name_field)
                .and_then(|v| v.as_str())
                .unwrap_or_default()
                .to_string();
            let path_str = doc
                .get_first(self.path_field)
                .and_then(|v| v.as_str())
                .unwrap_or_default();
            let kind_str = doc
                .get_first(self.kind_field)
                .and_then(|v| v.as_str())
                .unwrap_or("File");
            let size = doc
                .get_first(self.size_field)
                .and_then(|v| v.as_u64())
                .unwrap_or(0);
            let modified_secs = doc
                .get_first(self.modified_field)
                .and_then(|v| v.as_u64())
                .unwrap_or(0);
            let path = PathBuf::from(path_str);
            let ext = path.extension().and_then(|e| e.to_str()).unwrap_or("");
            let kind = match kind_str {
                "DWG" => FileKind::Dwg,
                "PDF" => FileKind::Pdf,
                "Office" => FileKind::Office,
                "Text" => FileKind::Text,
                _ => FileKind::from_extension(ext),
            };
            let content = if let Some(cached) = self
                .snippet_cache
                .lock()
                .ok()
                .and_then(|c| c.get(&path).cloned())
            {
                cached
            } else if path.is_file()
                && std::fs::metadata(&path).map(|m| m.len()).unwrap_or(0) <= 10 * 1024 * 1024
            {
                let extracted = extract_text(&path, kind, None);
                if let Ok(mut cache) = self.snippet_cache.lock() {
                    if cache.len() >= 200 {
                        cache.clear();
                    }
                    cache.insert(path.clone(), extracted.clone());
                }
                extracted
            } else {
                String::new()
            };

            let (match_location, match_snippet) = find_location_and_snippet(&content, &q_lower);

            results.push(SearchResult {
                name,
                path,
                size,
                kind,
                modified_secs,
                match_location,
                match_snippet,
                score,
            });
        }

        Ok(results)
    }
}

fn find_location_and_snippet(content: &str, query_lower: &str) -> (String, String) {
    let mut current_page: Option<&str> = None;
    for (idx, line) in content.lines().enumerate() {
        let trimmed = line.trim();
        if trimmed.starts_with("[Page ") && trimmed.ends_with(']') {
            current_page = Some(&trimmed[1..trimmed.len() - 1]);
            continue;
        }
        if trimmed.to_ascii_lowercase().contains(query_lower) {
            let snippet = if trimmed.chars().count() > 120 {
                let s: String = trimmed.chars().take(120).collect();
                format!("{s}...")
            } else {
                trimmed.to_string()
            };
            let loc = match current_page {
                Some(p) => format!("{p}, Line {}", idx + 1),
                None => format!("Line {}", idx + 1),
            };
            return (loc, snippet);
        }
    }
    ("Filename / Path".to_string(), String::new())
}

/// Normalizes Arabic characters (alef variants, teh marbuta, alef maksura, diacritics)
/// so search matches regardless of spelling variations.
pub fn normalize_arabic(input: &str) -> String {
    let mut out = String::with_capacity(input.len());
    for ch in input.chars() {
        match ch {
            '\u{064B}'..='\u{065F}' | '\u{0670}' => {} // strip diacritics
            'أ' | 'إ' | 'آ' => out.push('ا'),
            'ة' => out.push('ه'),
            'ى' => out.push('ي'),
            _ => out.push(ch),
        }
    }
    out
}
