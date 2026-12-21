//! Extracts archive entries into a folder, refusing paths that escape it.

use std::fs::File;
use std::io::{self, Read};
use std::path::{Path, PathBuf};

use bzip2::read::BzDecoder;
use flate2::read::GzDecoder;
use serde::Serialize;
use xz2::read::XzDecoder;

use crate::media::{self, ArchiveFormat};
use crate::url::normalize_rel;

/// Cap on extracted entries, so a zip bomb cannot fill the disk forever.
pub const MAX_FILES: usize = 100_000;

#[derive(Debug, Default, Serialize)]
pub struct ExtractReport {
    pub files: usize,
    pub dirs: usize,
    pub bytes: u64,
    pub skipped: usize,
}

#[derive(Clone, Copy)]
enum Kind {
    Gz,
    Bz2,
    Xz,
}

fn decoder(kind: Option<Kind>, file: File) -> Box<dyn Read> {
    match kind {
        None => Box::new(file),
        Some(Kind::Gz) => Box::new(GzDecoder::new(file)),
        Some(Kind::Bz2) => Box::new(BzDecoder::new(file)),
        Some(Kind::Xz) => Box::new(XzDecoder::new(file)),
    }
}

/// Extracts the whole archive into `dest` (created when missing).
pub fn extract(archive_path: &Path, dest: &Path) -> Result<ExtractReport, String> {
    std::fs::create_dir_all(dest).map_err(|error| error.to_string())?;
    let format = media::archive_format(&archive_path.to_string_lossy())
        .ok_or_else(|| "not an archive".to_string())?;
    let mut report = ExtractReport::default();
    match format {
        ArchiveFormat::Zip => extract_zip(archive_path, dest, &mut report)?,
        ArchiveFormat::Tar => extract_tar(archive_path, dest, &mut report, None)?,
        ArchiveFormat::TarGz => extract_tar(archive_path, dest, &mut report, Some(Kind::Gz))?,
        ArchiveFormat::TarBz2 => extract_tar(archive_path, dest, &mut report, Some(Kind::Bz2))?,
        ArchiveFormat::TarXz => extract_tar(archive_path, dest, &mut report, Some(Kind::Xz))?,
        ArchiveFormat::Gz => extract_single(archive_path, dest, &mut report, Kind::Gz)?,
        ArchiveFormat::Bz2 => extract_single(archive_path, dest, &mut report, Kind::Bz2)?,
        ArchiveFormat::Xz => extract_single(archive_path, dest, &mut report, Kind::Xz)?,
        ArchiveFormat::SevenZ => extract_sevenz(archive_path, dest, &mut report)?,
    }
    Ok(report)
}

/// Destination path, or None for absolute/escaping names.
fn safe_target(dest: &Path, name: &str) -> Option<PathBuf> {
    let rel = normalize_rel(name)?;
    if rel.is_empty() {
        return None;
    }
    let target = dest.join(rel.replace('/', std::path::MAIN_SEPARATOR_STR));
    target.starts_with(dest).then_some(target)
}

fn write_entry(
    dest: &Path,
    name: &str,
    reader: &mut dyn Read,
    report: &mut ExtractReport,
) -> io::Result<()> {
    if report.files >= MAX_FILES {
        return Ok(());
    }
    let Some(target) = safe_target(dest, name) else {
        report.skipped += 1;
        return Ok(());
    };
    if let Some(parent) = target.parent() {
        std::fs::create_dir_all(parent)?;
    }
    let mut file = File::create(&target)?;
    let copied = io::copy(reader, &mut file)?;
    report.files += 1;
    report.bytes += copied;
    Ok(())
}

fn make_dir(dest: &Path, name: &str, report: &mut ExtractReport) {
    if let Some(target) = safe_target(dest, name) {
        let _ = std::fs::create_dir_all(target);
        report.dirs += 1;
    } else {
        report.skipped += 1;
    }
}

fn extract_zip(path: &Path, dest: &Path, report: &mut ExtractReport) -> Result<(), String> {
    let file = File::open(path).map_err(|error| error.to_string())?;
    let mut zip = zip::ZipArchive::new(file).map_err(|error| error.to_string())?;
    for index in 0..zip.len() {
        let mut item = zip.by_index(index).map_err(|error| error.to_string())?;
        let name = item.name().to_string();
        if item.is_dir() {
            make_dir(dest, &name, report);
            continue;
        }
        write_entry(dest, &name, &mut item, report).map_err(|error| error.to_string())?;
    }
    Ok(())
}

fn extract_tar(
    path: &Path,
    dest: &Path,
    report: &mut ExtractReport,
    kind: Option<Kind>,
) -> Result<(), String> {
    let file = File::open(path).map_err(|error| error.to_string())?;
    let mut archive = tar::Archive::new(decoder(kind, file));
    for item in archive.entries().map_err(|error| error.to_string())? {
        let mut item = item.map_err(|error| error.to_string())?;
        let kind = item.header().entry_type();
        let name = item
            .path()
            .map(|path| path.to_string_lossy().into_owned())
            .unwrap_or_default();
        if kind.is_dir() {
            make_dir(dest, &name, report);
            continue;
        }
        if !kind.is_file() {
            // Symlinks/hardlinks/devices never land on disk.
            report.skipped += 1;
            continue;
        }
        write_entry(dest, &name, &mut item, report).map_err(|error| error.to_string())?;
    }
    Ok(())
}

fn extract_sevenz(path: &Path, dest: &Path, report: &mut ExtractReport) -> Result<(), String> {
    let mut reader = sevenz_rust::SevenZReader::open(path, sevenz_rust::Password::empty())
        .map_err(|error| error.to_string())?;
    let mut failure: Option<String> = None;
    reader
        .for_each_entries(|entry, content| {
            if entry.is_directory() {
                make_dir(dest, entry.name(), report);
                return Ok(true);
            }
            match write_entry(dest, entry.name(), content, report) {
                Ok(()) => Ok(true),
                Err(error) => {
                    failure = Some(error.to_string());
                    Ok(false)
                }
            }
        })
        .map_err(|error| error.to_string())?;
    match failure {
        Some(message) => Err(message),
        None => Ok(()),
    }
}

fn extract_single(
    path: &Path,
    dest: &Path,
    report: &mut ExtractReport,
    kind: Kind,
) -> Result<(), String> {
    let suffix = match kind {
        Kind::Gz => ".gz",
        Kind::Bz2 => ".bz2",
        Kind::Xz => ".xz",
    };
    let name = path
        .file_name()
        .map(|name| name.to_string_lossy().into_owned())
        .unwrap_or_else(|| format!("file{suffix}"));
    let lower = name.to_ascii_lowercase();
    let inner = if lower.ends_with(suffix) {
        name[..name.len() - suffix.len()].to_string()
    } else {
        format!("{name}.out")
    };
    let file = File::open(path).map_err(|error| error.to_string())?;
    let mut reader = decoder(Some(kind), file);
    write_entry(dest, &inner, &mut reader, report).map_err(|error| error.to_string())
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::io::Write;

    #[test]
    fn extracts_zip_and_refuses_escaping_names() {
        let dir = tempfile::tempdir().unwrap();
        let archive = dir.path().join("test.zip");
        let dest = dir.path().join("out");
        {
            let file = File::create(&archive).unwrap();
            let mut writer = zip::ZipWriter::new(file);
            let options = zip::write::SimpleFileOptions::default();
            writer.start_file("a.txt", options).unwrap();
            writer.write_all(b"alpha").unwrap();
            writer.start_file("dir/b.txt", options).unwrap();
            writer.write_all(b"beta").unwrap();
            writer.start_file("../evil.txt", options).unwrap();
            writer.write_all(b"evil").unwrap();
            writer.finish().unwrap();
        }
        let report = extract(&archive, &dest).unwrap();
        assert!(report.files >= 2, "{report:?}");
        assert!(report.skipped >= 1, "{report:?}");
        assert_eq!(std::fs::read_to_string(dest.join("a.txt")).unwrap(), "alpha");
        assert_eq!(std::fs::read_to_string(dest.join("dir/b.txt")).unwrap(), "beta");
        assert!(!dir.path().join("evil.txt").exists());
    }

    #[test]
    fn extracts_tar_gz() {
        let dir = tempfile::tempdir().unwrap();
        let archive = dir.path().join("test.tar.gz");
        let dest = dir.path().join("out");
        {
            let file = File::create(&archive).unwrap();
            let gz = flate2::write::GzEncoder::new(file, flate2::Compression::fast());
            let mut builder = tar::Builder::new(gz);
            let data = b"tar content";
            let mut header = tar::Header::new_gnu();
            header.set_size(data.len() as u64);
            header.set_mode(0o644);
            header.set_cksum();
            builder.append_data(&mut header, "folder/file.txt", &data[..]).unwrap();
            builder.into_inner().unwrap().finish().unwrap();
        }
        let report = extract(&archive, &dest).unwrap();
        assert_eq!(report.files, 1);
        assert_eq!(
            std::fs::read_to_string(dest.join("folder/file.txt")).unwrap(),
            "tar content"
        );
    }
}
