//! Streams a folder as a TAR archive (no compression, no temp file).

use std::path::Path;

use walkdir::WalkDir;

use crate::files::{self, FsError};
use crate::pipe::{self, ChannelReader};

pub fn folder(root: &Path, rel: &str, show_hidden: bool) -> Result<ChannelReader, FsError> {
    let dir = files::resolve_read(root, rel)?;
    if !dir.is_dir() {
        return Err(FsError::BadPath);
    }
    let base = dir
        .file_name()
        .map(|name| name.to_string_lossy().into_owned())
        .unwrap_or_else(|| "files".into());
    let (mut writer, reader) = pipe::pipe(8);
    std::thread::spawn(move || {
        let result = (|| -> std::io::Result<()> {
            let mut builder = tar::Builder::new(&mut writer);
            builder.follow_symlinks(false);
            for item in WalkDir::new(&dir)
                .follow_links(false)
                .into_iter()
                .filter_entry(|entry| {
                    entry.depth() == 0 || show_hidden || !hidden(entry.path())
                })
            {
                let Ok(item) = item else { continue };
                if item.path() == dir {
                    continue;
                }
                let Ok(relative) = item.path().strip_prefix(&dir) else {
                    continue;
                };
                let name = format!(
                    "{base}/{}",
                    relative
                        .components()
                        .map(|part| part.as_os_str().to_string_lossy().into_owned())
                        .collect::<Vec<_>>()
                        .join("/")
                );
                if item.file_type().is_dir() {
                    builder.append_dir(&name, item.path())?;
                } else if item.file_type().is_file() {
                    // Skip unreadable files instead of failing the whole tar.
                    let _ = builder.append_path_with_name(item.path(), &name);
                }
            }
            builder.finish()?;
            Ok(())
        })();
        if let Err(error) = result {
            writer.fail(error);
        }
    });
    Ok(reader)
}

fn hidden(path: &Path) -> bool {
    path.file_name()
        .map(|name| name.to_string_lossy().starts_with('.'))
        .unwrap_or(false)
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::io::Read;

    #[test]
    fn folder_streams_a_valid_tar() {
        let dir = tempfile::tempdir().unwrap();
        let root = dir.path().canonicalize().unwrap();
        std::fs::create_dir_all(root.join("stuff/nested")).unwrap();
        std::fs::write(root.join("stuff/a.txt"), b"alpha").unwrap();
        std::fs::write(root.join("stuff/nested/b.bin"), vec![3u8; 70_000]).unwrap();
        std::fs::write(root.join("stuff/.hidden"), b"no").unwrap();

        let mut reader = folder(&root, "stuff", false).unwrap();
        let mut bytes = Vec::new();
        reader.read_to_end(&mut bytes).unwrap();
        let mut tar = tar::Archive::new(std::io::Cursor::new(bytes));
        let names = tar
            .entries()
            .unwrap()
            .filter_map(|entry| entry.ok()?.path().ok().map(|p| p.to_string_lossy().into_owned()))
            .collect::<Vec<_>>();
        assert!(names.contains(&"stuff/a.txt".to_string()));
        assert!(names.contains(&"stuff/nested/b.bin".to_string()));
        assert!(!names.iter().any(|name| name.contains(".hidden")));
    }
}
