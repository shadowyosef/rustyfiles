//! Streams a folder (or a selection) as a ZIP while the client downloads.
//!
//! Entries are written with data descriptors, so nothing is buffered: each
//! file is deflated straight into the HTTP body. ZIP64 fields are added when
//! an entry or the archive crosses 4 GiB.

use std::fs::File;
use std::io::{self, Read, Write};
use std::path::Path;
use std::time::SystemTime;

use flate2::Compression;
use flate2::write::DeflateEncoder;
use flate2::Crc;
use walkdir::WalkDir;

use crate::files::{self, FsError};
use crate::pipe::{self, ChannelReader, ChannelWriter};

const LOCAL_SIG: u32 = 0x0403_4b50;
const CENTRAL_SIG: u32 = 0x0201_4b50;
const DESCRIPTOR_SIG: u32 = 0x0807_4b50;
const EOCD_SIG: u32 = 0x0605_4b50;
const ZIP64_EOCD_SIG: u32 = 0x0606_4b50;
const ZIP64_LOCATOR_SIG: u32 = 0x0706_4b50;

/// Folder download: the archive keeps the folder's own name.
pub fn folder(root: &Path, rel: &str, show_hidden: bool) -> Result<ChannelReader, FsError> {
    let dir = files::resolve_read(root, rel)?;
    if !dir.is_dir() {
        return Err(FsError::BadPath);
    }
    let base = dir
        .file_name()
        .map(|name| name.to_string_lossy().into_owned())
        .unwrap_or_else(|| "files".into());
    Ok(spawn(move |zip| zip_folder(&dir, &base, show_hidden, zip)))
}

/// Selected files/folders: names are kept relative to the share root.
pub fn selection(root: &Path, paths: &[String], show_hidden: bool) -> Result<ChannelReader, FsError> {
    let mut items = Vec::new();
    for rel in paths {
        let abs = files::resolve_read(root, rel)?;
        let rel_norm = crate::url::normalize_rel(rel).ok_or(FsError::BadPath)?;
        if rel_norm.is_empty() {
            return Err(FsError::BadPath);
        }
        items.push((abs, rel_norm));
    }
    if items.is_empty() {
        return Err(FsError::BadPath);
    }
    Ok(spawn(move |zip| {
        for (abs, rel) in items {
            if abs.is_dir() {
                zip.add_dir(&rel, SystemTime::UNIX_EPOCH)?;
                walk_into(&abs, &rel, show_hidden, zip)?;
            } else {
                zip.add_file(&rel, &abs)?;
            }
        }
        Ok(())
    }))
}

fn spawn<F>(work: F) -> ChannelReader
where
    F: FnOnce(&mut ZipStream) -> io::Result<()> + Send + 'static,
{
    let (mut writer, reader) = pipe::pipe(8);
    std::thread::spawn(move || {
        let mut zip = ZipStream::new(&mut writer);
        let failure = match work(&mut zip) {
            Ok(()) => zip.finish().err(),
            Err(error) => Some(error),
        };
        drop(zip);
        if let Some(error) = failure {
            writer.fail(error);
        }
    });
    reader
}

fn zip_folder(
    dir: &Path,
    base: &str,
    show_hidden: bool,
    zip: &mut ZipStream,
) -> io::Result<()> {
    zip.add_dir(base, modified(dir))?;
    walk_into(dir, base, show_hidden, zip)
}

fn walk_into(
    dir: &Path,
    prefix: &str,
    show_hidden: bool,
    zip: &mut ZipStream,
) -> io::Result<()> {
    for item in WalkDir::new(dir)
        .follow_links(false)
        .into_iter()
        .filter_entry(|entry| entry.depth() == 0 || show_hidden || !is_hidden(entry.path()))
    {
        let Ok(item) = item else { continue };
        if item.path() == dir {
            continue;
        }
        let Ok(rel) = item.path().strip_prefix(dir) else {
            continue;
        };
        let name = format!(
            "{prefix}/{}",
            rel.components()
                .map(|part| part.as_os_str().to_string_lossy().into_owned())
                .collect::<Vec<_>>()
                .join("/")
        );
        if item.file_type().is_dir() {
            zip.add_dir(&name, modified(item.path()))?;
        } else if item.file_type().is_file()
            && let Err(_error) = zip.add_file(&name, item.path())
        {
            // Skip unreadable files instead of killing the whole download.
        }
    }
    Ok(())
}

fn is_hidden(path: &Path) -> bool {
    path.file_name()
        .map(|name| name.to_string_lossy().starts_with('.'))
        .unwrap_or(false)
}

fn modified(path: &Path) -> SystemTime {
    std::fs::metadata(path)
        .and_then(|meta| meta.modified())
        .unwrap_or(SystemTime::UNIX_EPOCH)
}

struct EntryMeta {
    name: Vec<u8>,
    method: u16,
    flags: u16,
    crc: u32,
    compressed: u64,
    size: u64,
    offset: u64,
    time: u16,
    date: u16,
}

pub struct ZipStream<'a> {
    out: &'a mut ChannelWriter,
    offset: u64,
    entries: Vec<EntryMeta>,
}

impl<'a> ZipStream<'a> {
    pub fn new(out: &'a mut ChannelWriter) -> Self {
        Self {
            out,
            offset: 0,
            entries: Vec::new(),
        }
    }

    pub fn add_dir(&mut self, name: &str, time: SystemTime) -> io::Result<()> {
        let name = format!("{}/", name.trim_end_matches('/'));
        self.add_dir_entry(&name, time)
    }

    pub fn add_file(&mut self, name: &str, path: &Path) -> io::Result<()> {
        let meta = std::fs::metadata(path)?;
        if !meta.is_file() {
            return Ok(());
        }
        let mut file = File::open(path)?;
        let size = meta.len();
        let time = meta.modified().unwrap_or(SystemTime::UNIX_EPOCH);
        let method = if stored(&name.to_ascii_lowercase()) { 0 } else { 8 };
        let offset = self.offset;
        let (time, date) = dos_time(time);
        let name_bytes = name.as_bytes().to_vec();
        let flags = 0x0808; // data descriptor + UTF-8 names
        self.write_u32(LOCAL_SIG)?;
        self.write_u16(45)?;
        self.write_u16(flags)?;
        self.write_u16(method)?;
        self.write_u16(time)?;
        self.write_u16(date)?;
        self.write_u32(0)?;
        self.write_u32(0)?;
        self.write_u32(0)?;
        self.write_u16(name_bytes.len() as u16)?;
        self.write_u16(0)?;
        self.write_bytes(&name_bytes)?;

        let mut counter = CountWriter::new(self.out);
        let mut crc = Crc::new();
        let mut buffer = [0u8; 64 * 1024];
        if method == 8 {
            let mut encoder = DeflateEncoder::new(&mut counter, Compression::fast());
            loop {
                let read = file.read(&mut buffer)?;
                if read == 0 {
                    break;
                }
                crc.update(&buffer[..read]);
                encoder.write_all(&buffer[..read])?;
            }
            encoder.finish()?;
        } else {
            loop {
                let read = file.read(&mut buffer)?;
                if read == 0 {
                    break;
                }
                crc.update(&buffer[..read]);
                counter.write_all(&buffer[..read])?;
            }
        }
        let crc = crc.sum();
        let compressed = counter.count();
        self.offset += compressed;

        self.write_u32(DESCRIPTOR_SIG)?;
        self.write_u32(crc)?;
        let zip64 = compressed > u32::MAX as u64 || size > u32::MAX as u64;
        if zip64 {
            self.write_u64(compressed)?;
            self.write_u64(size)?;
        } else {
            self.write_u32(compressed as u32)?;
            self.write_u32(size as u32)?;
        }
        self.entries.push(EntryMeta {
            name: name_bytes,
            method,
            flags,
            crc,
            compressed,
            size,
            offset,
            time,
            date,
        });
        Ok(())
    }

    fn add_dir_entry(&mut self, name: &str, time: SystemTime) -> io::Result<()> {
        let (time, date) = dos_time(time);
        let name_bytes = name.as_bytes().to_vec();
        let offset = self.offset;
        self.write_u32(LOCAL_SIG)?;
        self.write_u16(20)?;
        self.write_u16(0)?;
        self.write_u16(0)?;
        self.write_u16(time)?;
        self.write_u16(date)?;
        self.write_u32(0)?;
        self.write_u32(0)?;
        self.write_u32(0)?;
        self.write_u16(name_bytes.len() as u16)?;
        self.write_u16(0)?;
        self.write_bytes(&name_bytes)?;
        self.entries.push(EntryMeta {
            name: name_bytes,
            method: 0,
            flags: 0,
            crc: 0,
            compressed: 0,
            size: 0,
            offset,
            time,
            date,
        });
        Ok(())
    }

    pub fn finish(&mut self) -> io::Result<()> {
        let central_start = self.offset;
        let entries = std::mem::take(&mut self.entries);
        for entry in &entries {
            let needs_zip64 = entry.compressed > u32::MAX as u64
                || entry.size > u32::MAX as u64
                || entry.offset > u32::MAX as u64;
            let extra_len = if needs_zip64 {
                let mut fields = 0u16;
                if entry.size > u32::MAX as u64 {
                    fields += 8;
                }
                if entry.compressed > u32::MAX as u64 {
                    fields += 8;
                }
                if entry.offset > u32::MAX as u64 {
                    fields += 8;
                }
                4 + fields
            } else {
                0
            };
            self.write_u32(CENTRAL_SIG)?;
            self.write_u16(if needs_zip64 { 45 } else { 20 })?;
            self.write_u16(if needs_zip64 { 45 } else { 20 })?;
            self.write_u16(entry.flags)?;
            self.write_u16(entry.method)?;
            self.write_u16(entry.time)?;
            self.write_u16(entry.date)?;
            self.write_u32(entry.crc)?;
            self.write_u32(if entry.compressed > u32::MAX as u64 {
                u32::MAX
            } else {
                entry.compressed as u32
            })?;
            self.write_u32(if entry.size > u32::MAX as u64 {
                u32::MAX
            } else {
                entry.size as u32
            })?;
            self.write_u16(entry.name.len() as u16)?;
            self.write_u16(extra_len)?;
            self.write_u16(0)?;
            self.write_u16(0)?;
            self.write_u16(0)?;
            self.write_u32(0)?;
            self.write_u32(if entry.offset > u32::MAX as u64 {
                u32::MAX
            } else {
                entry.offset as u32
            })?;
            self.write_bytes(&entry.name)?;
            if needs_zip64 {
                self.write_u16(0x0001)?;
                self.write_u16(extra_len - 4)?;
                if entry.size > u32::MAX as u64 {
                    self.write_u64(entry.size)?;
                }
                if entry.compressed > u32::MAX as u64 {
                    self.write_u64(entry.compressed)?;
                }
                if entry.offset > u32::MAX as u64 {
                    self.write_u64(entry.offset)?;
                }
            }
        }
        let central_size = self.offset - central_start;
        let count = entries.len() as u64;
        let needs_zip64 = count > u16::MAX as u64
            || central_size > u32::MAX as u64
            || central_start > u32::MAX as u64;
        if needs_zip64 {
            let zip64_start = self.offset;
            self.write_u32(ZIP64_EOCD_SIG)?;
            self.write_u64(44)?;
            self.write_u16(45)?;
            self.write_u16(45)?;
            self.write_u32(0)?;
            self.write_u32(0)?;
            self.write_u64(count)?;
            self.write_u64(count)?;
            self.write_u64(central_size)?;
            self.write_u64(central_start)?;
            self.write_u32(ZIP64_LOCATOR_SIG)?;
            self.write_u32(0)?;
            self.write_u64(zip64_start)?;
            self.write_u32(1)?;
        }
        self.write_u32(EOCD_SIG)?;
        self.write_u16(0)?;
        self.write_u16(0)?;
        self.write_u16(count.min(u16::MAX as u64) as u16)?;
        self.write_u16(count.min(u16::MAX as u64) as u16)?;
        self.write_u32(central_size.min(u32::MAX as u64) as u32)?;
        self.write_u32(central_start.min(u32::MAX as u64) as u32)?;
        self.write_u16(0)?;
        Ok(())
    }

    fn write_u16(&mut self, value: u16) -> io::Result<()> {
        self.offset += 2;
        self.out.write_all(&value.to_le_bytes())
    }

    fn write_u32(&mut self, value: u32) -> io::Result<()> {
        self.offset += 4;
        self.out.write_all(&value.to_le_bytes())
    }

    fn write_u64(&mut self, value: u64) -> io::Result<()> {
        self.offset += 8;
        self.out.write_all(&value.to_le_bytes())
    }

    fn write_bytes(&mut self, value: &[u8]) -> io::Result<()> {
        self.offset += value.len() as u64;
        self.out.write_all(value)
    }
}

fn stored(name: &str) -> bool {
    matches!(
        name.rsplit('.').next().unwrap_or(""),
        "mp4" | "mkv" | "webm" | "avi" | "mov" | "mp3" | "m4a" | "aac" | "flac" | "ogg" | "opus"
            | "jpg" | "jpeg" | "png" | "gif" | "webp" | "zip" | "7z" | "gz" | "rar" | "pdf"
    )
}

fn dos_time(time: SystemTime) -> (u16, u16) {
    use chrono::{Datelike, Timelike};
    let local = chrono::DateTime::<chrono::Utc>::from(time).with_timezone(&chrono::Local);
    let year = local.year().clamp(1980, 2107) as u16;
    let date = ((year - 1980) << 9) | ((local.month() as u16) << 5) | local.day() as u16;
    let clock = ((local.hour() as u16) << 11)
        | ((local.minute() as u16) << 5)
        | (local.second() as u16 / 2);
    (clock, date)
}

/// Counts bytes while forwarding to the pipe.
struct CountWriter<'a> {
    out: &'a mut ChannelWriter,
    count: u64,
}

impl<'a> CountWriter<'a> {
    fn new(out: &'a mut ChannelWriter) -> Self {
        Self { out, count: 0 }
    }

    fn count(&self) -> u64 {
        self.count
    }
}

impl Write for CountWriter<'_> {
    fn write(&mut self, data: &[u8]) -> io::Result<usize> {
        let written = self.out.write(data)?;
        self.count += written as u64;
        Ok(written)
    }

    fn flush(&mut self) -> io::Result<()> {
        self.out.flush()
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::io::Read;

    #[test]
    fn folder_streams_a_valid_zip() {
        let dir = tempfile::tempdir().unwrap();
        let root = dir.path().canonicalize().unwrap();
        let stuff = root.join("stuff");
        std::fs::create_dir_all(stuff.join("nested")).unwrap();
        std::fs::write(stuff.join("a.txt"), b"alpha").unwrap();
        std::fs::write(stuff.join("nested").join("b.bin"), vec![7u8; 200_000]).unwrap();

        let mut reader = folder(&root, "stuff", false).unwrap();
        let mut bytes = Vec::new();
        reader.read_to_end(&mut bytes).unwrap();

        let mut zip = zip::ZipArchive::new(std::io::Cursor::new(bytes)).unwrap();
        let mut names = (0..zip.len())
            .map(|index| zip.by_index(index).unwrap().name().to_string())
            .collect::<Vec<_>>();
        names.sort();
        assert!(names.contains(&"stuff/a.txt".to_string()));
        assert!(names.contains(&"stuff/nested/b.bin".to_string()));
        let mut text = String::new();
        zip.by_name("stuff/a.txt").unwrap().read_to_string(&mut text).unwrap();
        assert_eq!(text, "alpha");
        let mut big = Vec::new();
        zip.by_name("stuff/nested/b.bin").unwrap().read_to_end(&mut big).unwrap();
        assert_eq!(big.len(), 200_000);
        assert!(big.iter().all(|byte| *byte == 7));
    }

    #[test]
    fn selection_keeps_relative_names() {
        let dir = tempfile::tempdir().unwrap();
        let root = dir.path().canonicalize().unwrap();
        std::fs::write(root.join("one.txt"), b"1").unwrap();
        std::fs::write(root.join("two.txt"), b"2").unwrap();
        let mut reader = selection(&root, &["one.txt".into(), "two.txt".into()], false).unwrap();
        let mut bytes = Vec::new();
        reader.read_to_end(&mut bytes).unwrap();
        let mut zip = zip::ZipArchive::new(std::io::Cursor::new(bytes)).unwrap();
        assert_eq!(zip.len(), 2);
        assert!(zip.by_name("one.txt").is_ok());
        assert!(zip.by_name("two.txt").is_ok());
    }
}
