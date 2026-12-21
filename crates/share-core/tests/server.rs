//! End-to-end HTTP tests for local share roots.

mod common;

use std::io::{Read, Write};

use common::{request, start};
use share_core::AccessMode;

#[test]
fn open_share_serves_browses_and_writes() {
    let running = start(AccessMode::Open);
    let port = running.port();

    let page = request(port, "GET", "/", &[], b"");
    assert_eq!(page.status, 200);
    assert!(page.text().to_lowercase().contains("<!doctype html"));
    assert!(page.header("Content-Security-Policy").is_some());

    assert_eq!(request(port, "GET", "/app.css", &[], b"").status, 200);

    let roots = request(port, "GET", "/api/roots", &[], b"");
    assert_eq!(roots.status, 200);
    assert!(roots.text().contains("shared"));

    let listing = request(port, "GET", "/api/list?path=", &[], b"");
    assert_eq!(listing.status, 200);
    let text = listing.text();
    assert!(text.contains("hello.txt"), "{text}");
    assert!(text.contains("\"kind\":\"dir\""), "{text}");

    let raw = request(port, "GET", "/raw?path=hello.txt", &[], b"");
    assert_eq!(raw.status, 200);
    assert_eq!(raw.text(), "hello world");

    let ranged = request(
        port,
        "GET",
        "/raw?path=hello.txt",
        &[("Range", "bytes=0-4")],
        b"",
    );
    assert_eq!(ranged.status, 206);
    assert_eq!(ranged.text(), "hello");
    assert_eq!(ranged.header("Content-Range"), Some("bytes 0-4/11"));

    let put = request(
        port,
        "PUT",
        "/api/upload/raw?path=&name=up.txt",
        &[],
        b"uploaded",
    );
    assert_eq!(put.status, 200, "{}", put.text());
    assert_eq!(
        std::fs::read_to_string(running.root.join("up.txt")).unwrap(),
        "uploaded"
    );

    let mkdir = request(
        port,
        "POST",
        "/api/mkdir",
        &[("Content-Type", "application/json")],
        br#"{"path":"new"}"#,
    );
    assert_eq!(mkdir.status, 200, "{}", mkdir.text());
    assert!(running.root.join("new").is_dir());

    let rename = request(
        port,
        "POST",
        "/api/rename",
        &[("Content-Type", "application/json")],
        br#"{"from":"up.txt","to":"new/up2.txt"}"#,
    );
    assert_eq!(rename.status, 200, "{}", rename.text());
    assert!(running.root.join("new").join("up2.txt").exists());

    let delete = request(
        port,
        "POST",
        "/api/delete",
        &[("Content-Type", "application/json")],
        br#"{"paths":["new"]}"#,
    );
    assert_eq!(delete.status, 200, "{}", delete.text());
    assert!(!running.root.join("new").exists());

    // Escape attempts must never leak the file outside the root.
    let escape = request(port, "GET", "/raw?path=../secret.txt", &[], b"");
    assert!(escape.status >= 400, "{}", escape.status);
    assert!(!escape.text().contains("TOP SECRET"));

    let qr = request(port, "GET", "/api/qr?data=http%3A%2F%2Fexample", &[], b"");
    assert_eq!(qr.status, 200);
    assert_eq!(&qr.body[..4], &[0x89, b'P', b'N', b'G']);

    let audit = request(port, "GET", "/api/audit", &[], b"");
    assert_eq!(audit.status, 200);
    let trail = audit.text();
    assert!(trail.contains("\"download\""), "{trail}");
    assert!(trail.contains("\"upload\""), "{trail}");
}

#[test]
fn extracts_archives_through_the_api() {
    let running = start(AccessMode::Open);
    let port = running.port();
    {
        let file = std::fs::File::create(running.root.join("bundle.zip")).unwrap();
        let mut writer = zip::ZipWriter::new(file);
        writer
            .start_file("inside/nested.txt", zip::write::SimpleFileOptions::default())
            .unwrap();
        writer.write_all(b"nested text").unwrap();
        writer.finish().unwrap();
    }
    let reply = request(
        port,
        "POST",
        "/api/archive/extract",
        &[("Content-Type", "application/json")],
        br#"{"path":"bundle.zip","dest":"out"}"#,
    );
    assert_eq!(reply.status, 200, "{}", reply.text());
    assert!(reply.text().contains("\"files\":1"), "{}", reply.text());
    assert_eq!(
        std::fs::read_to_string(
            running.root.join("out").join("inside").join("nested.txt")
        )
        .unwrap(),
        "nested text"
    );
}

#[test]
fn password_share_requires_login_or_basic() {
    let running = start(AccessMode::Password("1234".into()));
    let port = running.port();

    let info = request(port, "GET", "/api/info", &[], b"");
    assert_eq!(info.status, 200);
    assert!(info.text().contains("password"));

    let denied = request(port, "GET", "/api/list?path=", &[], b"");
    assert_eq!(denied.status, 401);
    assert!(denied.text().contains("login"));

    let wrong = request(
        port,
        "POST",
        "/api/login",
        &[("Content-Type", "application/json")],
        br#"{"password":"nope"}"#,
    );
    assert_eq!(wrong.status, 401);

    let good = request(
        port,
        "POST",
        "/api/login",
        &[("Content-Type", "application/json")],
        br#"{"password":"1234"}"#,
    );
    assert_eq!(good.status, 200, "{}", good.text());
    let cookie = good
        .header("Set-Cookie")
        .and_then(|value| value.split(';').next())
        .expect("session cookie")
        .to_string();
    let listing = request(port, "GET", "/api/list?path=", &[("Cookie", &cookie)], b"");
    assert_eq!(listing.status, 200);

    // WebDAV / curl style Basic auth (u:1234).
    let basic = request(
        port,
        "GET",
        "/api/list?path=",
        &[("Authorization", "Basic dToxMjM0")],
        b"",
    );
    assert_eq!(basic.status, 200);

    let dav = request(port, "PROPFIND", "/dav/", &[("Depth", "0")], b"");
    assert_eq!(dav.status, 401);
    let dav_authed = request(
        port,
        "PROPFIND",
        "/dav/",
        &[("Depth", "0"), ("Authorization", "Basic dToxMjM0")],
        b"",
    );
    assert_eq!(dav_authed.status, 207, "{}", dav_authed.text());
    assert!(dav_authed.text().contains("multistatus"));
}

#[test]
fn read_only_share_refuses_writes() {
    let dir = tempfile::tempdir().unwrap();
    let root = dir.path().join("shared");
    std::fs::create_dir_all(&root).unwrap();
    std::fs::write(root.join("a.txt"), b"a").unwrap();
    let mut config = share_core::ShareConfig::for_root(&root);
    config.bind = "127.0.0.1".into();
    config.port = 0;
    config.cache_dir = dir.path().join("cache");
    config.permissions = share_core::Permissions::read_only();
    let mut handle = share_core::Server::start(config).unwrap();
    let port = handle.port();

    let put = request(
        port,
        "PUT",
        "/api/upload/raw?path=&name=b.txt",
        &[],
        b"nope",
    );
    assert_eq!(put.status, 403);
    assert!(!root.join("b.txt").exists());
    assert_eq!(request(port, "GET", "/api/list?path=", &[], b"").status, 200);
    handle.stop();
}

#[test]
fn zip_download_streams_a_valid_archive() {
    let running = start(AccessMode::Open);
    let port = running.port();
    let reply = request(port, "GET", "/api/zip?path=", &[], b"");
    assert_eq!(reply.status, 200);
    assert!(reply.header("Content-Type").unwrap().contains("zip"));
    let mut archive =
        zip::ZipArchive::new(std::io::Cursor::new(reply.body)).expect("valid zip");
    let mut text = String::new();
    archive
        .by_name("shared/hello.txt")
        .unwrap()
        .read_to_string(&mut text)
        .unwrap();
    assert_eq!(text, "hello world");
}
