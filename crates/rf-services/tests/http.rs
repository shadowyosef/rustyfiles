//! The server end to end: a real listener on 127.0.0.1, Basic Auth, a listing,
//! a download and its Range.

use std::io::Read as _;
use std::path::PathBuf;

use rf_services::auth::{basic_header, hash_password};
use rf_services::{ShareConfig, ShareState, start_server};

fn temp_root(tag: &str) -> PathBuf {
    let d = std::env::temp_dir().join(format!("rf-services-http-{tag}-{}", std::process::id()));
    let _ = std::fs::remove_dir_all(&d);
    std::fs::create_dir_all(d.join("sub")).unwrap();
    std::fs::write(d.join("hello.txt"), b"hello world").unwrap();
    d
}

struct Fixture {
    root: PathBuf,
    server: rf_services::RunningServer,
    base: String,
    auth: String,
    agent: ureq::Agent,
}

fn fixture(tag: &str) -> Fixture {
    fixture_with(tag, true)
}

fn fixture_with(tag: &str, read_only: bool) -> Fixture {
    let root = temp_root(tag);
    let config = ShareConfig {
        root: Some(root.clone()),
        port: 0,
        username: "user".into(),
        password_hash: hash_password("secret").unwrap(),
        read_only,
    };
    let state = ShareState::new(&config, "Test PC", "test-pc").unwrap();
    let server = start_server(state, 0).unwrap();
    let base = format!("http://127.0.0.1:{}", server.port());
    let agent: ureq::Agent = ureq::Agent::config_builder().http_status_as_error(false).timeout_global(Some(std::time::Duration::from_secs(10))).build().into();
    Fixture { root, server, base, auth: basic_header("user", "secret"), agent }
}

impl Drop for Fixture {
    fn drop(&mut self) {
        let _ = std::fs::remove_dir_all(&self.root);
        let _ = &self.server;
    }
}

#[test]
fn a_request_without_a_sign_in_is_refused() {
    let f = fixture("noauth");
    let resp = f.agent.get(format!("{}/api/list?path=", f.base)).call().unwrap();
    assert_eq!(resp.status().as_u16(), 401);
    assert!(resp.headers().get("www-authenticate").is_some());
}

#[test]
fn a_wrong_password_is_refused() {
    let f = fixture("wrong");
    let resp = f.agent.get(format!("{}/api/list?path=", f.base)).header("Authorization", basic_header("user", "nope")).call().unwrap();
    assert_eq!(resp.status().as_u16(), 401);
}

#[test]
fn lists_and_downloads() {
    let f = fixture("list");
    let resp = f.agent.get(format!("{}/api/list?path=", f.base)).header("Authorization", &f.auth).call().unwrap();
    assert_eq!(resp.status().as_u16(), 200);
    let body: serde_json::Value = serde_json::from_reader(resp.into_body().into_reader()).unwrap();
    assert_eq!(body["entries"][0]["name"], "sub", "folders come first");
    assert_eq!(body["entries"][1]["name"], "hello.txt");

    let resp = f.agent.get(format!("{}/api/download?path=hello.txt", f.base)).header("Authorization", &f.auth).call().unwrap();
    assert_eq!(resp.status().as_u16(), 200);
    let mut text = String::new();
    resp.into_body().into_reader().read_to_string(&mut text).unwrap();
    assert_eq!(text, "hello world");

    let resp = f
        .agent
        .get(format!("{}/api/download?path=hello.txt", f.base))
        .header("Authorization", &f.auth)
        .header("Range", "bytes=6-10")
        .call()
        .unwrap();
    assert_eq!(resp.status().as_u16(), 206);
    let mut text = String::new();
    resp.into_body().into_reader().read_to_string(&mut text).unwrap();
    assert_eq!(text, "world");
}

#[test]
fn the_page_shows_the_files() {
    let f = fixture("page");
    let resp = f.agent.get(format!("{}/", f.base)).header("Authorization", &f.auth).header("Accept-Language", "ar").call().unwrap();
    assert_eq!(resp.status().as_u16(), 200);
    let mut html = String::new();
    resp.into_body().into_reader().read_to_string(&mut html).unwrap();
    assert!(html.contains("hello.txt"));
    assert!(html.contains("/api/download?path=hello%2Etxt"));
    assert!(html.contains("dir=\"rtl\""));
}

#[test]
fn a_path_out_of_the_root_is_forbidden() {
    let f = fixture("escape");
    let resp = f.agent.get(format!("{}/api/download?path=../Cargo.toml", f.base)).header("Authorization", &f.auth).call().unwrap();
    assert_eq!(resp.status().as_u16(), 403);
}

#[test]
fn a_read_only_server_writes_nothing() {
    let f = fixture("readonly");
    let resp = f
        .agent
        .put(format!("{}/api/upload?path=new.txt", f.base))
        .header("Authorization", &f.auth)
        .header("X-RustyFiles", "1")
        .send(b"nope".as_slice())
        .unwrap();
    assert_eq!(resp.status().as_u16(), 403);
    assert!(!f.root.join("new.txt").exists());
}

#[test]
fn a_writable_server_uploads_makes_folders_and_deletes() {
    let f = fixture_with("writable", false);
    let resp = f
        .agent
        .put(format!("{}/api/upload?path=from%20phone.txt", f.base))
        .header("Authorization", &f.auth)
        .header("X-RustyFiles", "1")
        .send(b"hello from the phone".as_slice())
        .unwrap();
    assert_eq!(resp.status().as_u16(), 200);
    assert_eq!(std::fs::read_to_string(f.root.join("from phone.txt")).unwrap(), "hello from the phone");

    let resp = f
        .agent
        .post(format!("{}/api/mkdir?path=from%20phone", f.base))
        .header("Authorization", &f.auth)
        .header("X-RustyFiles", "1")
        .send_empty()
        .unwrap();
    assert_eq!(resp.status().as_u16(), 200);
    assert!(f.root.join("from phone").is_dir());

    let resp = f
        .agent
        .delete(format!("{}/api/delete?path=from%20phone.txt", f.base))
        .header("Authorization", &f.auth)
        .header("X-RustyFiles", "1")
        .call()
        .unwrap();
    assert_eq!(resp.status().as_u16(), 200);
    assert!(!f.root.join("from phone.txt").exists());
}

#[test]
fn a_write_without_the_app_header_is_refused() {
    // Basic Auth alone is not enough: a browser may send it for a page of another site.
    let f = fixture_with("writable-noheader", false);
    let resp = f
        .agent
        .put(format!("{}/api/upload?path=x.txt", f.base))
        .header("Authorization", &f.auth)
        .send(b"x".as_slice())
        .unwrap();
    assert_eq!(resp.status().as_u16(), 403);
    assert!(!f.root.join("x.txt").exists());
}

#[test]
fn a_write_out_of_the_root_is_forbidden() {
    let f = fixture_with("writable-escape", false);
    let resp = f
        .agent
        .put(format!("{}/api/upload?path=../outside.txt", f.base))
        .header("Authorization", &f.auth)
        .header("X-RustyFiles", "1")
        .send(b"x".as_slice())
        .unwrap();
    assert_eq!(resp.status().as_u16(), 403);
    assert!(!f.root.parent().unwrap().join("outside.txt").exists());
}

#[test]
fn the_client_uploads_and_lists_it() {
    let f = fixture_with("client-upload", false);
    let client = rf_services::client::RemoteClient::new(f.base.clone()).with_auth("user", "secret");
    let src = f.root.join("local.txt");
    std::fs::write(&src, b"sent from the app").unwrap();
    let target = client.upload("sub", &src).unwrap();
    assert_eq!(target, "sub/local.txt");
    assert_eq!(std::fs::read(f.root.join("sub").join("local.txt")).unwrap(), b"sent from the app");
    assert!(client.list("sub").unwrap().iter().any(|e| e.name == "local.txt"));
}
