//! Temporary share links and device sessions.

mod common;

use common::{Reply, request, start};
use share_core::AccessMode;

#[test]
fn share_links_open_without_a_session() {
    let running = start(AccessMode::Password("1234".into()));
    let port = running.port();

    let login = request(
        port,
        "POST",
        "/api/login",
        &[("Content-Type", "application/json")],
        br#"{"password":"1234"}"#,
    );
    let cookie = login
        .header("Set-Cookie")
        .and_then(|value| value.split(';').next())
        .expect("session cookie")
        .to_string();

    let created = request(
        port,
        "POST",
        "/api/links",
        &[("Content-Type", "application/json"), ("Cookie", &cookie)],
        br#"{"path":"sub/clip.mp4","minutes":5}"#,
    );
    assert_eq!(created.status, 200, "{}", created.text());
    let value: serde_json::Value = serde_json::from_slice(&created.body).unwrap();
    let url = value["url"].as_str().expect("url").to_string();
    let after_host = url.split_once("://").unwrap().1;
    let path = &after_host[after_host.find('/').unwrap()..];

    // No cookie: the link itself is the authorization.
    let opened = request(port, "GET", path, &[], b"");
    assert_eq!(opened.status, 200);
    assert_eq!(opened.text(), "0123456789");
    assert_eq!(request(port, "GET", "/s/unknown-token", &[], b"").status, 404);
}

#[test]
fn share_links_need_a_session_to_create() {
    let running = start(AccessMode::Password("1234".into()));
    let denied = request(
        running.port(),
        "POST",
        "/api/links",
        &[("Content-Type", "application/json")],
        br#"{"path":"hello.txt","minutes":5}"#,
    );
    assert_eq!(denied.status, 401);
}

#[test]
fn approval_mode_trusts_devices_one_by_one() {
    let running = start(AccessMode::Approval);
    let port = running.port();
    let device = |id: &str| format!("sn_device={id}");

    let info = request(port, "GET", "/api/info", &[], b"");
    assert!(info.text().contains("\"approval\":true"), "{}", info.text());

    let waiting = request(
        port,
        "GET",
        "/api/list?path=",
        &[("Cookie", &device("dev-a"))],
        b"",
    );
    assert_eq!(waiting.status, 401);
    assert!(waiting.text().contains("pending"));
    assert_eq!(running.handle.state.approvals.pending().len(), 1);

    assert!(running.handle.state.approvals.approve("dev-a"));
    let allowed = request(
        port,
        "GET",
        "/api/list?path=",
        &[("Cookie", &device("dev-a"))],
        b"",
    );
    assert_eq!(allowed.status, 200);

    let other = request(
        port,
        "GET",
        "/api/list?path=",
        &[("Cookie", &device("dev-b"))],
        b"",
    );
    assert_eq!(other.status, 401);
    assert!(running.handle.state.approvals.deny("dev-b"));
    assert_eq!(running.handle.state.approvals.pending().len(), 0);
}

#[test]
fn clearing_sessions_keeps_the_current_device() {
    let running = start(AccessMode::Password("1234".into()));
    let port = running.port();
    let login = |agent: &str| {
        request(
            port,
            "POST",
            "/api/login",
            &[("Content-Type", "application/json"), ("User-Agent", agent)],
            br#"{"password":"1234"}"#,
        )
    };
    let cookie = |reply: &Reply| {
        reply
            .header("Set-Cookie")
            .unwrap()
            .split(';')
            .next()
            .unwrap()
            .to_string()
    };
    let first = login("device-A");
    let second = login("device-B");
    let cookie_a = cookie(&first);
    let cookie_b = cookie(&second);

    assert_eq!(
        request(port, "GET", "/api/list?path=", &[("Cookie", &cookie_a)], b"").status,
        200
    );
    assert_eq!(
        request(port, "GET", "/api/list?path=", &[("Cookie", &cookie_b)], b"").status,
        200
    );

    let cleared = request(
        port,
        "POST",
        "/api/sessions/clear",
        &[("Cookie", &cookie_a)],
        b"",
    );
    assert_eq!(cleared.status, 200);
    assert!(cleared.text().contains("\"removed\":1"), "{}", cleared.text());

    assert_eq!(
        request(port, "GET", "/api/list?path=", &[("Cookie", &cookie_a)], b"").status,
        200
    );
    assert_eq!(
        request(port, "GET", "/api/list?path=", &[("Cookie", &cookie_b)], b"").status,
        401
    );
}
