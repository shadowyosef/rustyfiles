//! Remote roots (Android SAF stand-in) served over the same HTTP API.

mod common;

use std::io::{Read, Write};
use std::path::PathBuf;

use common::request;
use share_core::{Server, ShareConfig};

/// A RemoteSource backed by a local folder, standing in for Android SAF.
#[derive(Debug)]
struct TestRemote {
    root: PathBuf,
}

impl share_core::remote::RemoteSource for TestRemote {
    fn label(&self) -> &str {
        "remote-test"
    }

    fn list(&self, path: &str) -> Result<Vec<share_core::remote::RemoteEntry>, String> {
        let dir = self.root.join(path);
        let mut out = Vec::new();
        for item in std::fs::read_dir(&dir).map_err(|error| error.to_string())? {
            let item = item.map_err(|error| error.to_string())?;
            let name = item.file_name().to_string_lossy().into_owned();
            let meta = item.metadata().map_err(|error| error.to_string())?;
            let rel = if path.is_empty() {
                name.clone()
            } else {
                format!("{path}/{name}")
            };
            out.push(share_core::remote::RemoteEntry::new(
                &name,
                &rel,
                meta.is_dir(),
                meta.len(),
                0,
            ));
        }
        Ok(out)
    }

    fn stat(&self, path: &str) -> Result<share_core::remote::RemoteEntry, String> {
        let target = self.root.join(path);
        let meta = std::fs::metadata(&target).map_err(|error| error.to_string())?;
        let name = target
            .file_name()
            .map(|name| name.to_string_lossy().into_owned())
            .unwrap_or_default();
        Ok(share_core::remote::RemoteEntry::new(
            &name,
            path,
            meta.is_dir(),
            meta.len(),
            0,
        ))
    }

    fn open(&self, path: &str) -> Result<Box<dyn Read + Send>, String> {
        let file = std::fs::File::open(self.root.join(path)).map_err(|error| error.to_string())?;
        Ok(Box::new(file))
    }

    fn create_dir(&self, path: &str) -> Result<(), String> {
        std::fs::create_dir_all(self.root.join(path)).map_err(|error| error.to_string())
    }

    fn create_file(&self, path: &str, data: &mut dyn Read) -> Result<u64, String> {
        let target = self.root.join(path);
        if let Some(parent) = target.parent() {
            std::fs::create_dir_all(parent).map_err(|error| error.to_string())?;
        }
        let mut file = std::fs::File::create(&target).map_err(|error| error.to_string())?;
        std::io::copy(data, &mut file).map_err(|error| error.to_string())
    }

    fn remove(&self, path: &str) -> Result<(), String> {
        let target = self.root.join(path);
        let result = if target.is_dir() {
            std::fs::remove_dir_all(target)
        } else {
            std::fs::remove_file(target)
        };
        result.map_err(|error| error.to_string())
    }

    fn rename(&self, from: &str, to: &str) -> Result<(), String> {
        std::fs::rename(self.root.join(from), self.root.join(to))
            .map_err(|error| error.to_string())
    }
}

#[test]
fn remote_roots_browse_stream_and_write() {
    let dir = tempfile::tempdir().unwrap();
    let remote_dir = dir.path().join("remote");
    std::fs::create_dir_all(remote_dir.join("nested")).unwrap();
    std::fs::write(remote_dir.join("hello.txt"), b"remote hello").unwrap();
    std::fs::write(remote_dir.join("nested").join("clip.mp4"), b"0123456789").unwrap();
    let local_dir = dir.path().join("local");
    std::fs::create_dir_all(&local_dir).unwrap();

    let mut config = ShareConfig::for_root(&local_dir);
    config.bind = "127.0.0.1".into();
    config.port = 0;
    config.cache_dir = dir.path().join("cache");
    config.remotes.push(share_core::remote::RemoteRoot::new(
        std::sync::Arc::new(TestRemote {
            root: remote_dir.clone(),
        }),
    ));
    let mut handle = Server::start(config).unwrap();
    let port = handle.port();

    let roots = request(port, "GET", "/api/roots", &[], b"");
    assert_eq!(roots.status, 200);
    assert!(roots.text().contains("remote-test"));
    assert!(roots.text().contains("\"remote\":true"));
    let value: serde_json::Value = serde_json::from_slice(&roots.body).unwrap();
    let remote_id = value["roots"]
        .as_array()
        .unwrap()
        .iter()
        .find(|root| root["label"] == "remote-test")
        .unwrap()["id"]
        .as_str()
        .unwrap()
        .to_string();

    let listing = request(
        port,
        "GET",
        &format!("/api/list?root={remote_id}&path="),
        &[],
        b"",
    );
    assert_eq!(listing.status, 200);
    assert!(listing.text().contains("hello.txt"));

    let raw = request(
        port,
        "GET",
        &format!("/raw?root={remote_id}&path=hello.txt"),
        &[],
        b"",
    );
    assert_eq!(raw.status, 200);
    assert_eq!(raw.text(), "remote hello");

    let ranged = request(
        port,
        "GET",
        &format!("/raw?root={remote_id}&path=hello.txt"),
        &[("Range", "bytes=0-5")],
        b"",
    );
    assert_eq!(ranged.status, 206);
    assert_eq!(ranged.text(), "remote");
    assert_eq!(ranged.header("Content-Range"), Some("bytes 0-5/12"));

    let dav = request(
        port,
        "PROPFIND",
        &format!("/dav/{remote_id}/"),
        &[("Depth", "1")],
        b"",
    );
    assert_eq!(dav.status, 207);
    assert!(dav.text().contains("hello.txt"));
    let dav_get = request(
        port,
        "GET",
        &format!("/dav/{remote_id}/hello.txt"),
        &[],
        b"",
    );
    assert_eq!(dav_get.status, 200);
    assert_eq!(dav_get.text(), "remote hello");

    // WebDAV writes land in the remote tree too.
    let dav_put = request(
        port,
        "PUT",
        &format!("/dav/{remote_id}/dav-upload.txt"),
        &[],
        b"dav body",
    );
    assert_eq!(dav_put.status, 201, "{}", dav_put.text());
    assert_eq!(
        std::fs::read_to_string(remote_dir.join("dav-upload.txt")).unwrap(),
        "dav body"
    );
    let dav_mkcol = request(port, "MKCOL", &format!("/dav/{remote_id}/dav-dir"), &[], b"");
    assert_eq!(dav_mkcol.status, 201, "{}", dav_mkcol.text());
    assert!(remote_dir.join("dav-dir").is_dir());
    let destination = format!("http://127.0.0.1:{port}/dav/{remote_id}/dav-moved.txt");
    let dav_move = request(
        port,
        "MOVE",
        &format!("/dav/{remote_id}/dav-upload.txt"),
        &[("Destination", destination.as_str())],
        b"",
    );
    assert_eq!(dav_move.status, 201, "{}", dav_move.text());
    assert!(remote_dir.join("dav-moved.txt").exists());
    let dav_delete = request(
        port,
        "DELETE",
        &format!("/dav/{remote_id}/dav-moved.txt"),
        &[],
        b"",
    );
    assert_eq!(dav_delete.status, 204);
    assert!(!remote_dir.join("dav-moved.txt").exists());

    let zip = request(
        port,
        "GET",
        &format!("/api/zip?root={remote_id}&path="),
        &[],
        b"",
    );
    assert_eq!(zip.status, 501);

    {
        let file = std::fs::File::create(remote_dir.join("bundle.zip")).unwrap();
        let mut writer = zip::ZipWriter::new(file);
        writer
            .start_file("inside.txt", zip::write::SimpleFileOptions::default())
            .unwrap();
        writer.write_all(b"zipped text").unwrap();
        writer.finish().unwrap();
    }
    let archive = request(
        port,
        "GET",
        &format!("/api/archive?root={remote_id}&path=bundle.zip"),
        &[],
        b"",
    );
    assert_eq!(archive.status, 200, "{}", archive.text());
    assert!(archive.text().contains("inside.txt"));
    let entry = request(
        port,
        "GET",
        &format!("/archive/raw?root={remote_id}&path=bundle.zip&entry=inside.txt"),
        &[],
        b"",
    );
    assert_eq!(entry.status, 200);
    assert_eq!(entry.text(), "zipped text");

    // Writes go through the remote source too.
    let mkdir = request(
        port,
        "POST",
        &format!("/api/mkdir?root={remote_id}"),
        &[("Content-Type", "application/json")],
        br#"{"path":"newdir"}"#,
    );
    assert_eq!(mkdir.status, 200, "{}", mkdir.text());
    assert!(remote_dir.join("newdir").is_dir());

    let put = request(
        port,
        "PUT",
        &format!("/api/upload/raw?root={remote_id}&path=&name=up.txt"),
        &[],
        b"uploaded to saf",
    );
    assert_eq!(put.status, 200, "{}", put.text());
    assert_eq!(
        std::fs::read_to_string(remote_dir.join("up.txt")).unwrap(),
        "uploaded to saf"
    );

    let rename = request(
        port,
        "POST",
        &format!("/api/rename?root={remote_id}"),
        &[("Content-Type", "application/json")],
        br#"{"from":"up.txt","to":"renamed.txt"}"#,
    );
    assert_eq!(rename.status, 200, "{}", rename.text());
    assert!(remote_dir.join("renamed.txt").exists());

    let delete = request(
        port,
        "POST",
        &format!("/api/delete?root={remote_id}"),
        &[("Content-Type", "application/json")],
        br#"{"paths":["newdir","renamed.txt"]}"#,
    );
    assert_eq!(delete.status, 200, "{}", delete.text());
    assert!(!remote_dir.join("newdir").exists());
    assert!(!remote_dir.join("renamed.txt").exists());

    // Resumable chunked upload lands in the remote tree as well.
    let init = request(
        port,
        "POST",
        &format!("/api/upload/init?root={remote_id}"),
        &[("Content-Type", "application/json")],
        br#"{"path":"","name":"chunked.bin","size":11}"#,
    );
    assert_eq!(init.status, 200, "{}", init.text());
    let value: serde_json::Value = serde_json::from_slice(&init.body).unwrap();
    let id = value["id"].as_str().unwrap().to_string();
    let first = request(
        port,
        "PUT",
        &format!("/api/upload/chunk?id={id}&offset=0"),
        &[],
        b"hello ",
    );
    assert_eq!(first.status, 200, "{}", first.text());
    let second = request(
        port,
        "PUT",
        &format!("/api/upload/chunk?id={id}&offset=6"),
        &[],
        b"world",
    );
    assert_eq!(second.status, 200, "{}", second.text());
    let done = request(
        port,
        "POST",
        "/api/upload/complete",
        &[("Content-Type", "application/json")],
        format!("{{\"id\":\"{id}\"}}").as_bytes(),
    );
    assert_eq!(done.status, 200, "{}", done.text());
    assert_eq!(
        std::fs::read_to_string(remote_dir.join("chunked.bin")).unwrap(),
        "hello world"
    );
    handle.stop();
}
