//! Archive listing and single-entry streaming.
//!
//! ZIP/TAR/TAR.GZ/GZ are read with the pure-Rust crates; 7z through
//! `sevenz-rust`. Entries are streamed through [`crate::pipe`] so a 4 GB movie
//! inside an archive never lands in memory or on disk as a whole.

use std::collections::HashMap;
use std::fs::File;
use std::io::{self, Read, Seek, SeekFrom};
use std::path::{Path, PathBuf};
use std::sync::{Arc, Mutex};

use bzip2::read::BzDecoder;
use flate2::read::GzDecoder;
use serde::Serialize;
use xz2::read::XzDecoder;

use crate::media::{self, ArchiveFormat};
use crate::pipe::{self, ChannelReader, ChannelWriter};

/// Compression wrapper around a raw archive stream.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum Compression {
    None,
    Gzip,
    Bzip2,
    Xz,
}

impl Compression {
    fn wrap(self, file: File) -> Box<dyn Read> {
        match self {
            Self::None => Box::new(file),
            Self::Gzip => Box::new(GzDecoder::new(file)),
            Self::Bzip2 => Box::new(BzDecoder::new(file)),
            Self::Xz => Box::new(XzDecoder::new(file)),
        }
    }

    fn label(self) -> &'static str {
        match self {
            Self::None => "tar",
            Self::Gzip => "gz",
            Self::Bzip2 => "bz2",
            Self::Xz => "xz",
        }
    }

    fn tar_label(self) -> &'static str {
        match self {
            Self::None => "tar",
            Self::Gzip => "tar.gz",
            Self::Bzip2 => "tar.bz2",
            Self::Xz => "tar.xz",
        }
    }
}

/// `photo.jpg.gz` -> `photo.jpg` for the matching compression.
fn strip_suffix(name: &str, compression: Compression) -> String {
    let lower = name.to_ascii_lowercase();
    let suffixes: &[&str] = match compression {
        Compression::None => &[],
        Compression::Gzip => &[".gz"],
        Compression::Bzip2 => &[".bz2"],
        Compression::Xz => &[".xz"],
    };
    for suffix in suffixes {
        if lower.ends_with(suffix) && name.len() > suffix.len() {
            return name[..name.len() - suffix.len()].to_string();
        }
    }
    name.to_string()
}

/// Listing stops here so a hostile archive cannot exhaust memory.
pub const MAX_ENTRIES: usize = 100_000;
const MAX_CACHED: usize = 48;

#[derive(Clone, Debug, Serialize)]
pub struct ArchiveEntry {
    /// Display name with `/` separators and no leading `./`.
    pub name: String,
    /// Exact name to pass back to the streaming endpoint.
    pub raw: String,
    pub kind: &'static str,
    pub size: u64,
    pub compressed: u64,
    pub mime: String,
    pub preview: &'static str,
    pub playable: bool,
}

fn make_entry(raw: String, kind: &'static str, size: u64, compressed: u64) -> ArchiveEntry {
    let name = normalize(&raw);
    let is_file = kind == "file";
    ArchiveEntry {
        mime: if is_file { media::mime(&name) } else { String::new() },
        preview: if is_file { media::preview(&name).as_str() } else { "folder" },
        playable: is_file && media::playable(&name),
        name,
        raw,
        kind,
        size,
        compressed,
    }
}

#[derive(Clone, Debug, Serialize)]
pub struct ArchiveListing {
    pub format: &'static str,
    pub entries: Vec<ArchiveEntry>,
    pub truncated: bool,
    pub total_size: u64,
    pub file_count: usize,
}

struct Cached {
    size: u64,
    modified: u64,
    listing: Arc<ArchiveListing>,
}

/// Small in-memory cache keyed by path and invalidated by size/mtime.
#[derive(Default)]
pub struct ArchiveCache {
    inner: Mutex<HashMap<PathBuf, Cached>>,
}

impl ArchiveCache {
    pub fn new() -> Self {
        Self::default()
    }

    pub fn listing(&self, path: &Path) -> Result<Arc<ArchiveListing>, String> {
        self.listing_with_password(path, "")
    }

    /// Same as [`Self::listing`] but decrypts headers when a password is given
    /// (encrypted 7z). Password-protected listings are not cached.
    pub fn listing_with_password(
        &self,
        path: &Path,
        password: &str,
    ) -> Result<Arc<ArchiveListing>, String> {
        let format = media::archive_format(&path.to_string_lossy())
            .ok_or_else(|| "not an archive".to_string())?;
        if !password.is_empty() {
            return Ok(Arc::new(list_with_password(path, format, password)?));
        }
        let meta = std::fs::metadata(path).map_err(|error| error.to_string())?;
        let modified = crate::files::modified_ms(&meta);
        let size = meta.len();
        {
            let map = self.inner.lock().unwrap_or_else(|poison| poison.into_inner());
            if let Some(cached) = map.get(path)
                && cached.size == size
                && cached.modified == modified
            {
                return Ok(cached.listing.clone());
            }
        }
        let listing = Arc::new(list(path, format)?);
        let mut map = self.inner.lock().unwrap_or_else(|poison| poison.into_inner());
        if map.len() >= MAX_CACHED {
            map.clear();
        }
        map.insert(
            path.to_path_buf(),
            Cached {
                size,
                modified,
                listing: listing.clone(),
            },
        );
        Ok(listing)
    }

    pub fn invalidate(&self, path: &Path) {
        self.inner
            .lock()
            .unwrap_or_else(|poison| poison.into_inner())
            .remove(path);
    }
}

pub fn list(path: &Path, format: ArchiveFormat) -> Result<ArchiveListing, String> {
    list_with_password(path, format, "")
}

/// Lists an archive, using the password when the format needs it (7z).
pub fn list_with_password(
    path: &Path,
    format: ArchiveFormat,
    password: &str,
) -> Result<ArchiveListing, String> {
    match format {
        ArchiveFormat::Zip => list_zip(path),
        ArchiveFormat::Tar => list_tar(path, Compression::None),
        ArchiveFormat::TarGz => list_tar(path, Compression::Gzip),
        ArchiveFormat::TarBz2 => list_tar(path, Compression::Bzip2),
        ArchiveFormat::TarXz => list_tar(path, Compression::Xz),
        ArchiveFormat::Gz => list_single(path, Compression::Gzip),
        ArchiveFormat::Bz2 => list_single(path, Compression::Bzip2),
        ArchiveFormat::Xz => list_single(path, Compression::Xz),
        ArchiveFormat::SevenZ => list_sevenz(path, password),
    }
}

fn normalize(name: &str) -> String {
    let name = name.replace('\\', "/");
    let name = name.trim_start_matches("./");
    let name = name.trim_end_matches('/');
    name.to_string()
}

fn finish(mut entries: Vec<ArchiveEntry>, truncated: bool, format: &'static str) -> ArchiveListing {
    entries.sort_by_key(|entry| entry.name.to_lowercase());
    let total_size = entries.iter().filter(|e| e.kind == "file").map(|e| e.size).sum();
    let file_count = entries.iter().filter(|e| e.kind == "file").count();
    ArchiveListing {
        format,
        entries,
        truncated,
        total_size,
        file_count,
    }
}

fn list_zip(path: &Path) -> Result<ArchiveListing, String> {
    let file = File::open(path).map_err(|error| error.to_string())?;
    let mut zip = zip::ZipArchive::new(file).map_err(|error| error.to_string())?;
    let mut entries = Vec::new();
    let mut truncated = false;
    for index in 0..zip.len() {
        if entries.len() >= MAX_ENTRIES {
            truncated = true;
            break;
        }
        let Ok(item) = zip.by_index_raw(index) else {
            continue;
        };
        let raw = item.name().to_string();
        entries.push(make_entry(
            raw,
            if item.is_dir() { "dir" } else { "file" },
            item.size(),
            item.compressed_size(),
        ));
    }
    Ok(finish(entries, truncated, "zip"))
}

fn list_tar(path: &Path, compression: Compression) -> Result<ArchiveListing, String> {
    let file = File::open(path).map_err(|error| error.to_string())?;
    let mut archive = tar::Archive::new(compression.wrap(file));
    let mut entries = Vec::new();
    let mut truncated = false;
    for item in archive.entries().map_err(|error| error.to_string())? {
        if entries.len() >= MAX_ENTRIES {
            truncated = true;
            break;
        }
        let Ok(item) = item else { continue };
        let raw = item
            .path()
            .map(|path| path.to_string_lossy().into_owned())
            .unwrap_or_default();
        let size = item.header().size().unwrap_or(0);
        let is_dir = item.header().entry_type().is_dir();
        entries.push(make_entry(
            raw,
            if is_dir { "dir" } else { "file" },
            size,
            0,
        ));
    }
    Ok(finish(entries, truncated, compression.tar_label()))
}

fn list_single(path: &Path, compression: Compression) -> Result<ArchiveListing, String> {
    let name = path
        .file_name()
        .map(|name| name.to_string_lossy().into_owned())
        .unwrap_or_else(|| format!("file.{}", compression.label()));
    let inner = strip_suffix(&name, compression);
    // The gzip trailer holds the uncompressed size modulo 2^32.
    let size = if compression == Compression::Gzip {
        gz_trailer_size(path).unwrap_or(0)
    } else {
        0
    };
    let compressed = std::fs::metadata(path).map(|meta| meta.len()).unwrap_or(0);
    let entry = make_entry(inner, "file", size, compressed);
    Ok(finish(vec![entry], false, compression.label()))
}

fn gz_trailer_size(path: &Path) -> Option<u64> {
    let mut file = File::open(path).ok()?;
    let len = file.metadata().ok()?.len();
    if len < 4 {
        return None;
    }
    file.seek(SeekFrom::End(-4)).ok()?;
    let mut buf = [0u8; 4];
    file.read_exact(&mut buf).ok()?;
    Some(u32::from_le_bytes(buf) as u64)
}

fn list_sevenz(path: &Path, password: &str) -> Result<ArchiveListing, String> {
    let reader = sevenz_rust::SevenZReader::open(
        path,
        sevenz_rust::Password::from(password),
    )
    .map_err(|error| format!("{error} (maybe password protected)"))?;
    let mut entries = Vec::new();
    let mut truncated = false;
    for item in reader.archive().files.iter() {
        if entries.len() >= MAX_ENTRIES {
            truncated = true;
            break;
        }
        let raw = item.name().to_string();
        entries.push(make_entry(
            raw,
            if item.is_directory() { "dir" } else { "file" },
            item.size(),
            0,
        ));
    }
    Ok(finish(entries, truncated, "7z"))
}

/// Opens one archive entry as a streaming HTTP body.
pub fn entry_reader(path: &Path, entry: &str, password: &str) -> io::Result<ChannelReader> {
    let (writer, reader) = pipe::pipe(8);
    let path = path.to_path_buf();
    let entry = entry.to_string();
    let password = password.to_string();
    std::thread::spawn(move || {
        let mut writer = writer;
        if let Err(message) = stream_entry(&path, &entry, &password, &mut writer) {
            writer.fail(io::Error::other(message));
        }
    });
    Ok(reader)
}

fn stream_entry(
    path: &Path,
    entry: &str,
    password: &str,
    writer: &mut ChannelWriter,
) -> Result<(), String> {
    let format = media::archive_format(&path.to_string_lossy())
        .ok_or_else(|| "not an archive".to_string())?;
    match format {
        ArchiveFormat::Zip => stream_zip(path, entry, writer, password),
        ArchiveFormat::Tar => stream_tar(path, entry, writer, Compression::None),
        ArchiveFormat::TarGz => stream_tar(path, entry, writer, Compression::Gzip),
        ArchiveFormat::TarBz2 => stream_tar(path, entry, writer, Compression::Bzip2),
        ArchiveFormat::TarXz => stream_tar(path, entry, writer, Compression::Xz),
        ArchiveFormat::Gz => stream_single(path, entry, writer, Compression::Gzip),
        ArchiveFormat::Bz2 => stream_single(path, entry, writer, Compression::Bzip2),
        ArchiveFormat::Xz => stream_single(path, entry, writer, Compression::Xz),
        ArchiveFormat::SevenZ => stream_sevenz(path, entry, writer, password),
    }
}

fn stream_zip(
    path: &Path,
    entry: &str,
    writer: &mut ChannelWriter,
    password: &str,
) -> Result<(), String> {
    let file = File::open(path).map_err(|error| error.to_string())?;
    let mut zip = zip::ZipArchive::new(file).map_err(|error| error.to_string())?;
    let mut item = if password.is_empty() {
        zip.by_name(entry)
    } else {
        zip.by_name_decrypt(entry, password.as_bytes())
    }
    .map_err(|_| "entry not found or wrong password".to_string())?;
    if item.is_dir() {
        return Err("entry is a directory".into());
    }
    io::copy(&mut item, writer)
        .map(|_| ())
        .map_err(|error| error.to_string())
}

fn stream_tar(
    path: &Path,
    entry: &str,
    writer: &mut ChannelWriter,
    compression: Compression,
) -> Result<(), String> {
    let file = File::open(path).map_err(|error| error.to_string())?;
    let mut archive = tar::Archive::new(compression.wrap(file));
    for item in archive.entries().map_err(|error| error.to_string())? {
        let mut item = item.map_err(|error| error.to_string())?;
        let raw = item
            .path()
            .map(|path| path.to_string_lossy().into_owned())
            .unwrap_or_default();
        if normalize(&raw) != normalize(entry) {
            continue;
        }
        if item.header().entry_type().is_dir() {
            return Err("entry is a directory".into());
        }
        return io::copy(&mut item, writer)
            .map(|_| ())
            .map_err(|error| error.to_string());
    }
    Err("entry not found".into())
}

fn stream_single(
    path: &Path,
    entry: &str,
    writer: &mut ChannelWriter,
    compression: Compression,
) -> Result<(), String> {
    let name = path
        .file_name()
        .map(|name| name.to_string_lossy().into_owned())
        .unwrap_or_default();
    let inner = strip_suffix(&name, compression);
    if normalize(entry) != normalize(&inner) {
        return Err("entry not found".into());
    }
    let file = File::open(path).map_err(|error| error.to_string())?;
    let mut decoder = compression.wrap(file);
    io::copy(&mut decoder, writer)
        .map(|_| ())
        .map_err(|error| error.to_string())
}

fn stream_sevenz(
    path: &Path,
    entry: &str,
    writer: &mut ChannelWriter,
    password: &str,
) -> Result<(), String> {
    let mut reader = sevenz_rust::SevenZReader::open(
        path,
        sevenz_rust::Password::from(password),
    )
    .map_err(|error| error.to_string())?;
    let target = normalize(entry);
    let mut found = false;
    let mut io_error: Option<io::Error> = None;
    reader
        .for_each_entries(|item, content| {
            if normalize(item.name()) == target {
                found = true;
                if let Err(error) = io::copy(content, &mut *writer) {
                    io_error = Some(error);
                }
                return Ok(false);
            }
            Ok(true)
        })
        .map_err(|error| error.to_string())?;
    if let Some(error) = io_error {
        return Err(error.to_string());
    }
    if !found {
        return Err("entry not found".into());
    }
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::io::Write;

    fn zip_fixture(path: &Path) {
        let file = File::create(path).unwrap();
        let mut writer = zip::ZipWriter::new(file);
        let options = zip::write::SimpleFileOptions::default()
            .compression_method(zip::CompressionMethod::Deflated);
        writer.start_file("docs/hello.txt", options).unwrap();
        writer.write_all(b"hello from zip").unwrap();
        writer.start_file("media/clip.mp4", options).unwrap();
        writer.write_all(&[0u8; 1000]).unwrap();
        writer.finish().unwrap();
    }

    fn tar_gz_fixture(path: &Path) {
        let file = File::create(path).unwrap();
        let gz = flate2::write::GzEncoder::new(file, flate2::Compression::fast());
        let mut builder = tar::Builder::new(gz);
        let data = b"tar entry data";
        let mut header = tar::Header::new_gnu();
        header.set_size(data.len() as u64);
        header.set_mode(0o644);
        header.set_cksum();
        builder
            .append_data(&mut header, "folder/file.txt", &data[..])
            .unwrap();
        builder.into_inner().unwrap().finish().unwrap();
    }

    fn tar_bytes() -> Vec<u8> {
        let mut builder = tar::Builder::new(Vec::new());
        let data = b"compressed entry";
        let mut header = tar::Header::new_gnu();
        header.set_size(data.len() as u64);
        header.set_mode(0o644);
        header.set_cksum();
        builder
            .append_data(&mut header, "z/file.txt", &data[..])
            .unwrap();
        builder.into_inner().unwrap()
    }

    #[test]
    fn lists_and_streams_tar_bz2_and_xz() {
        let dir = tempfile::tempdir().unwrap();
        let payload = tar_bytes();

        let bz_path = dir.path().join("a.tar.bz2");
        let mut bz = bzip2::write::BzEncoder::new(
            File::create(&bz_path).unwrap(),
            bzip2::Compression::fast(),
        );
        bz.write_all(&payload).unwrap();
        bz.finish().unwrap();
        assert_eq!(list(&bz_path, ArchiveFormat::TarBz2).unwrap().entries[0].name, "z/file.txt");
        let mut reader = entry_reader(&bz_path, "z/file.txt", "").unwrap();
        let mut out = String::new();
        reader.read_to_string(&mut out).unwrap();
        assert_eq!(out, "compressed entry");

        let xz_path = dir.path().join("a.tar.xz");
        let mut xz = xz2::write::XzEncoder::new(File::create(&xz_path).unwrap(), 1);
        xz.write_all(&payload).unwrap();
        xz.finish().unwrap();
        assert_eq!(list(&xz_path, ArchiveFormat::TarXz).unwrap().entries[0].name, "z/file.txt");
        let mut reader = entry_reader(&xz_path, "z/file.txt", "").unwrap();
        let mut out = String::new();
        reader.read_to_string(&mut out).unwrap();
        assert_eq!(out, "compressed entry");
    }

    #[test]
    fn lists_and_streams_zip() {
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("a.zip");
        zip_fixture(&path);
        let listing = list(&path, ArchiveFormat::Zip).unwrap();
        assert_eq!(listing.file_count, 2);
        assert_eq!(listing.format, "zip");
        assert!(listing.entries.iter().any(|entry| entry.name == "docs/hello.txt"));

        let mut reader = entry_reader(&path, "docs/hello.txt", "").unwrap();
        let mut out = String::new();
        reader.read_to_string(&mut out).unwrap();
        assert_eq!(out, "hello from zip");
    }

    #[test]
    fn lists_and_streams_tar_gz() {
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("a.tar.gz");
        tar_gz_fixture(&path);
        let listing = list(&path, ArchiveFormat::TarGz).unwrap();
        assert_eq!(listing.entries[0].name, "folder/file.txt");
        let mut reader = entry_reader(&path, "folder/file.txt", "").unwrap();
        let mut out = String::new();
        reader.read_to_string(&mut out).unwrap();
        assert_eq!(out, "tar entry data");
    }

    #[test]
    fn lists_and_streams_sevenz() {
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("a.7z");
        let mut writer = sevenz_rust::SevenZWriter::create(&path).unwrap();
        let entry = sevenz_rust::SevenZArchiveEntry::from_path(
            Path::new("note.txt"),
            "note.txt".to_string(),
        );
        writer
            .push_archive_entry(entry, Some(&b"seven data"[..]))
            .unwrap();
        writer.finish().unwrap();

        let listing = list(&path, ArchiveFormat::SevenZ).unwrap();
        assert_eq!(listing.entries[0].name, "note.txt");
        let mut reader = entry_reader(&path, "note.txt", "").unwrap();
        let mut out = String::new();
        reader.read_to_string(&mut out).unwrap();
        assert_eq!(out, "seven data");
    }

    #[test]
    fn cache_invalidates_on_change() {
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("a.zip");
        zip_fixture(&path);
        let cache = ArchiveCache::new();
        let first = cache.listing(&path).unwrap();
        assert_eq!(first.file_count, 2);
        cache.invalidate(&path);
        let second = cache.listing(&path).unwrap();
        assert_eq!(second.file_count, 2);
    }

    #[test]
    fn streams_encrypted_zip_with_the_password() {
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("secret.zip");
        {
            let file = File::create(&path).unwrap();
            let mut writer = zip::ZipWriter::new(file);
            let options = zip::write::SimpleFileOptions::default()
                .compression_method(zip::CompressionMethod::Deflated)
                .with_aes_encryption(zip::AesMode::Aes256, "hunter2");
            writer.start_file("secret.txt", options).unwrap();
            writer.write_all(b"top secret text").unwrap();
            writer.finish().unwrap();
        }
        // Listing needs no password: the central directory is readable.
        let listing = list(&path, ArchiveFormat::Zip).unwrap();
        assert!(listing.entries.iter().any(|entry| entry.name == "secret.txt"));

        let mut wrong = entry_reader(&path, "secret.txt", "nope").unwrap();
        let mut out = Vec::new();
        assert!(wrong.read_to_end(&mut out).is_err());

        let mut reader = entry_reader(&path, "secret.txt", "hunter2").unwrap();
        let mut text = String::new();
        reader.read_to_string(&mut text).unwrap();
        assert_eq!(text, "top secret text");
    }

    #[test]
    fn missing_entry_errors() {
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("a.zip");
        zip_fixture(&path);
        let mut reader = entry_reader(&path, "nope.txt", "").unwrap();
        let mut out = Vec::new();
        assert!(reader.read_to_end(&mut out).is_err());
    }
}
