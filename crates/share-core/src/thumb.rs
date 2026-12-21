//! Cached image thumbnails.
//!
//! The cache key includes path, size, mtime and requested width, so an edited
//! image gets a new thumbnail. Old files are pruned when the cache grows.

use std::path::{Path, PathBuf};
use std::sync::Mutex;
use std::time::UNIX_EPOCH;

use std::io::Read;

use image::imageops::FilterType;
use image::{ImageFormat, ImageReader};

const MAX_CACHE_BYTES: u64 = 512 * 1024 * 1024;
const PRUNE_EVERY: u64 = 128;

pub struct ThumbCache {
    dir: PathBuf,
    writes: Mutex<u64>,
    /// Optional external decoder for video posters and HEIC.
    ffmpeg: Option<PathBuf>,
}

impl ThumbCache {
    pub fn new(dir: PathBuf, ffmpeg: Option<PathBuf>) -> Self {
        let _ = std::fs::create_dir_all(dir.join("thumbs"));
        Self {
            dir,
            writes: Mutex::new(0),
            ffmpeg,
        }
    }

    /// JPEG bytes for the image, at most `width` pixels wide.
    pub fn get(&self, source: &Path, width: u32) -> Result<Vec<u8>, String> {
        let width = width.clamp(32, 1024);
        let key = self.key(source, width)?;
        let cached = self.dir.join("thumbs").join(format!("{key}.jpg"));
        if let Ok(bytes) = std::fs::read(&cached) {
            return Ok(bytes);
        }
        let bytes = match render(source, width) {
            Ok(bytes) => bytes,
            Err(image_error) => match &self.ffmpeg {
                Some(ffmpeg) => render_poster(ffmpeg, source, width).map_err(|_| image_error)?,
                None => return Err(image_error),
            },
        };
        let _ = std::fs::create_dir_all(self.dir.join("thumbs"));
        let temp = cached.with_extension("tmp");
        if std::fs::write(&temp, &bytes).is_ok() {
            let _ = std::fs::rename(&temp, &cached);
        }
        self.maybe_prune();
        Ok(bytes)
    }

    /// Thumbnail from a reader (remote roots), cached by `key`.
    pub fn get_reader(&self, key: &str, reader: &mut dyn Read, width: u32) -> Result<Vec<u8>, String> {
        let width = width.clamp(32, 1024);
        let mut hasher = blake3::Hasher::new();
        hasher.update(key.as_bytes());
        hasher.update(&width.to_le_bytes());
        let hash = hasher.finalize().to_hex()[..24].to_string();
        let cached = self.dir.join("thumbs").join(format!("{hash}.jpg"));
        if let Ok(bytes) = std::fs::read(&cached) {
            return Ok(bytes);
        }
        let mut data = Vec::new();
        reader
            .take(64 * 1024 * 1024)
            .read_to_end(&mut data)
            .map_err(|error| error.to_string())?;
        let image = image::load_from_memory(&data).map_err(|error| error.to_string())?;
        let bytes = encode(image, width)?;
        let _ = std::fs::create_dir_all(self.dir.join("thumbs"));
        let temp = cached.with_extension("tmp");
        if std::fs::write(&temp, &bytes).is_ok() {
            let _ = std::fs::rename(&temp, &cached);
        }
        self.maybe_prune();
        Ok(bytes)
    }

    fn key(&self, source: &Path, width: u32) -> Result<String, String> {
        let meta = std::fs::metadata(source).map_err(|error| error.to_string())?;
        let modified = meta
            .modified()
            .ok()
            .and_then(|time| time.duration_since(UNIX_EPOCH).ok())
            .map(|delta| delta.as_secs())
            .unwrap_or(0);
        let mut hasher = blake3::Hasher::new();
        hasher.update(source.to_string_lossy().as_bytes());
        hasher.update(&meta.len().to_le_bytes());
        hasher.update(&modified.to_le_bytes());
        hasher.update(&width.to_le_bytes());
        Ok(hasher.finalize().to_hex()[..24].to_string())
    }

    fn maybe_prune(&self) {
        let mut writes = self
            .writes
            .lock()
            .unwrap_or_else(|poison| poison.into_inner());
        *writes += 1;
        if !(*writes).is_multiple_of(PRUNE_EVERY) {
            return;
        }
        drop(writes);
        prune(&self.dir.join("thumbs"), MAX_CACHE_BYTES);
    }
}

fn render(source: &Path, width: u32) -> Result<Vec<u8>, String> {
    let image = ImageReader::open(source)
        .map_err(|error| error.to_string())?
        .with_guessed_format()
        .map_err(|error| error.to_string())?
        .decode()
        .map_err(|error| error.to_string())?;
    encode(image, width)
}

fn encode(image: image::DynamicImage, width: u32) -> Result<Vec<u8>, String> {    let (source_width, source_height) = (image.width().max(1), image.height().max(1));
    let scale = (width as f32 / source_width as f32).min(1.0);
    let target_width = ((source_width as f32 * scale).round() as u32).max(1);
    let target_height = ((source_height as f32 * scale).round() as u32).max(1);
    let resized = image.resize_exact(target_width, target_height, FilterType::Triangle);
    let mut out = std::io::Cursor::new(Vec::new());
    resized
        .write_to(&mut out, ImageFormat::Jpeg)
        .map_err(|error| error.to_string())?;
    Ok(out.into_inner())
}

/// First video frame as a JPEG poster, through the optional ffmpeg.
fn render_poster(ffmpeg: &Path, source: &Path, width: u32) -> Result<Vec<u8>, String> {
    let filter = format!("scale={width}:-2");
    let output = crate::tools::command(ffmpeg)
        .args(["-v", "error", "-ss", "1", "-i"])
        .arg(source)
        .args([
            "-frames:v",
            "1",
            "-vf",
            &filter,
            "-f",
            "image2pipe",
            "-vcodec",
            "mjpeg",
            "-",
        ])
        .stdin(std::process::Stdio::null())
        .stderr(std::process::Stdio::null())
        .output()
        .map_err(|error| error.to_string())?;
    if !output.status.success() || output.stdout.is_empty() {
        return Err("ffmpeg could not make a poster".into());
    }
    Ok(output.stdout)
}

fn prune(dir: &Path, max_bytes: u64) {
    let Ok(items) = std::fs::read_dir(dir) else {
        return;
    };
    let mut files = items
        .filter_map(|item| item.ok())
        .filter_map(|item| {
            let meta = item.metadata().ok()?;
            if !meta.is_file() {
                return None;
            }
            Some((
                meta.modified().unwrap_or(UNIX_EPOCH),
                meta.len(),
                item.path(),
            ))
        })
        .collect::<Vec<_>>();
    let total: u64 = files.iter().map(|(_, len, _)| *len).sum();
    if total <= max_bytes {
        return;
    }
    files.sort_by_key(|(modified, _, _)| *modified);
    let mut remaining = total;
    for (_, len, path) in files {
        if remaining <= max_bytes {
            break;
        }
        if std::fs::remove_file(&path).is_ok() {
            remaining = remaining.saturating_sub(len);
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn renders_and_caches_jpeg() {
        let dir = tempfile::tempdir().unwrap();
        let source = dir.path().join("image.png");
        let image = image::RgbaImage::from_pixel(200, 100, image::Rgba([200, 30, 30, 255]));
        image.save(&source).unwrap();

        let cache = ThumbCache::new(dir.path().join("cache"), None);
        let first = cache.get(&source, 64).unwrap();
        assert_eq!(&first[..2], &[0xFF, 0xD8]); // JPEG magic
        let cached = std::fs::read_dir(dir.path().join("cache").join("thumbs"))
            .unwrap()
            .count();
        assert_eq!(cached, 1);
        let second = cache.get(&source, 64).unwrap();
        assert_eq!(first, second);
    }

    #[cfg(windows)]
    #[test]
    fn video_poster_comes_from_ffmpeg() {
        let dir = tempfile::tempdir().unwrap();
        let fixture = dir.path().join("fixture.jpg");
        let image = image::RgbImage::from_pixel(64, 32, image::Rgb([10, 200, 10]));
        image.save(&fixture).unwrap();
        let fake = dir.path().join("ffmpeg.cmd");
        std::fs::write(
            &fake,
            format!("@echo off\r\ntype \"{}\"\r\n", fixture.display()),
        )
        .unwrap();
        let video = dir.path().join("clip.mp4");
        std::fs::write(&video, b"not really a video").unwrap();
        let cache = ThumbCache::new(dir.path().join("cache"), Some(fake));
        let bytes = cache.get(&video, 48).unwrap();
        assert_eq!(&bytes[..2], &[0xFF, 0xD8]);
    }
}
