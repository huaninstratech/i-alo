//! Gateway mode (ADR 0004): listen policy, relay allow-list, pairing, device tokens,
//! the session handed to devices, the HTTP/WebSocket server, and the client relay path.

use std::io::{Read, Write};
use std::net::SocketAddr;
use std::path::PathBuf;
use std::sync::Arc;
use std::time::Duration;

use futures_util::StreamExt;
use serde_json::{json, Value};
use zalo_rust::gateway::{self, RemoteGateway};
use zalo_rust::session::{LoginInfo, Session, SessionError};
use zalo_rust::socket::{self, WsEvent};

const REAL_COOKIE: &str = "real-cookie-must-stay-on-gateway";

fn temp_dir(test: &str) -> PathBuf {
    let dir = std::env::temp_dir().join(format!(
        "zl-gateway-{test}-{}-{}",
        std::process::id(),
        std::time::SystemTime::now()
            .duration_since(std::time::UNIX_EPOCH)
            .map(|d| d.as_nanos())
            .unwrap_or(0)
    ));
    std::fs::create_dir_all(&dir).unwrap();
    dir
}

fn signed_in_session() -> Session {
    let mut s = Session::new(false, false, false).unwrap();
    s.login = Some(LoginInfo {
        uin: "1001".into(),
        zpw_enk: "a2V5LWtleS1rZXkta2V5".into(),
        zpw_sek: REAL_COOKIE.into(),
        display_name: "Gateway".into(),
        ..Default::default()
    });
    s.zpw_sek = Some(REAL_COOKIE.into());
    s.secret_key = Some(vec![7u8; 32]);
    s
}

#[test]
fn listen_address_is_accepted_when_it_is_private_or_tailnet() {
    for addr in [
        "127.0.0.1:17900",
        "10.1.2.3:17900",
        "172.16.0.9:17900",
        "192.168.1.20:17900",
        "100.64.0.13:17900",
        "100.127.255.1:17900",
        "[::1]:17900",
        "[fd7a:115c:a1e0::1]:17900",
    ] {
        let a: SocketAddr = addr.parse().unwrap();
        assert!(gateway::is_allowed_listen_addr(&a), "{addr}");
    }
}

#[test]
fn listen_address_is_refused_when_it_is_unspecified_or_public() {
    for addr in [
        "0.0.0.0:17900",
        "[::]:17900",
        "8.8.8.8:17900",
        "100.128.0.1:17900",
        "36.50.176.31:17900",
        "[2001:db8::1]:17900",
    ] {
        let a: SocketAddr = addr.parse().unwrap();
        assert!(!gateway::is_allowed_listen_addr(&a), "{addr}");
    }
}

#[test]
fn relay_target_is_accepted_when_it_is_https_on_a_zalo_domain() {
    for url in [
        "https://tt-chat1-wpa.chat.zalo.me/api/message/sms?zpw_ver=694",
        "https://wpa.zaloapp.com/api/login/getServerInfo",
        "https://zalo.me/x",
        "https://photo-stal.zdn.vn/jpg/a.jpg",
        "https://res-zalo.zadn.vn/upload/a.png",
        "https://chat.zalo.me:443/x",
    ] {
        assert!(gateway::is_relay_target_allowed(url), "{url}");
    }
}

#[test]
fn relay_target_is_refused_when_it_leaves_zalo_or_https() {
    for url in [
        "http://tt-chat1-wpa.chat.zalo.me/api",
        "https://evil.example/zalo.me",
        "https://zalo.me.evil.example/x",
        "https://evilzalo.me/x",
        "https://user@chat.zalo.me/x",
        "https://chat.zalo.me:8443/x",
        "https://127.0.0.1/x",
        "https://[::1]/x",
        "file:///etc/passwd",
        "not a url",
    ] {
        assert!(!gateway::is_relay_target_allowed(url), "{url}");
    }
}

#[test]
fn pairing_code_works_once_when_redeemed_before_expiry() {
    let dir = temp_dir("pair-once");
    let (code, expires_at) = gateway::create_pairing_code(&dir, 1_000).unwrap();
    assert_eq!(code.len(), 8);
    assert!(code.chars().all(|c| c.is_ascii_digit()));
    assert_eq!(expires_at, 1_000 + gateway::PAIRING_TTL_SECS);

    assert!(!gateway::redeem_pairing_code(&dir, "00000000x", 1_001).unwrap());
    assert!(gateway::redeem_pairing_code(&dir, &code, 1_002).unwrap());
    assert!(!gateway::redeem_pairing_code(&dir, &code, 1_003).unwrap());
    let _ = std::fs::remove_dir_all(&dir);
}

#[test]
fn pairing_code_is_refused_when_expired() {
    let dir = temp_dir("pair-expired");
    let (code, expires_at) = gateway::create_pairing_code(&dir, 1_000).unwrap();
    assert!(!gateway::redeem_pairing_code(&dir, &code, expires_at + 1).unwrap());
    assert!(!dir.join(gateway::PAIRING_FILE).exists());
    let _ = std::fs::remove_dir_all(&dir);
}

#[test]
fn pairing_code_is_discarded_when_too_many_wrong_codes_are_tried() {
    let dir = temp_dir("pair-attempts");
    let (code, _) = gateway::create_pairing_code(&dir, 1_000).unwrap();
    for _ in 0..gateway::PAIRING_MAX_ATTEMPTS {
        assert!(!gateway::redeem_pairing_code(&dir, "wrong", 1_001).unwrap());
    }
    assert!(!gateway::redeem_pairing_code(&dir, &code, 1_002).unwrap());
    let _ = std::fs::remove_dir_all(&dir);
}

#[test]
fn device_token_is_stored_only_as_a_hash_when_a_device_registers() {
    let dir = temp_dir("devices");
    let (device, token) = gateway::register_device(&dir, "Laptop\u{7}", 5).unwrap();
    assert_eq!(device.name, "Laptop");
    let raw = std::fs::read_to_string(dir.join(gateway::DEVICES_FILE)).unwrap();
    assert!(!raw.contains(&token));

    let store = gateway::load_devices(&dir);
    assert_eq!(
        store.find_by_token(&token).map(|d| d.id.clone()),
        Some(device.id.clone())
    );
    assert!(store.find_by_token("not-the-token").is_none());

    assert!(gateway::revoke_device(&dir, &device.id).unwrap());
    assert!(gateway::load_devices(&dir).find_by_token(&token).is_none());
    let _ = std::fs::remove_dir_all(&dir);
}

#[test]
fn client_snapshot_drops_the_cookie_when_built_from_a_signed_in_session() {
    let snapshot = gateway::client_session_snapshot(&signed_in_session());
    let text = serde_json::to_string(&snapshot).unwrap();
    assert!(!text.contains(REAL_COOKIE));
    assert_eq!(
        snapshot.zpw_sek.as_deref(),
        Some(gateway::REMOTE_SESSION_COOKIE)
    );
    assert!(snapshot.secret_key_b64.is_some());
    assert_eq!(snapshot.login.map(|l| l.uin), Some("1001".to_string()));
}

#[test]
fn client_pairing_is_refused_when_the_folder_has_its_own_sign_in() {
    let dir = temp_dir("own-session");
    signed_in_session()
        .save_to_file(dir.join("session.json").to_str().unwrap())
        .unwrap();
    let cfg = gateway::ClientConfig {
        url: "http://100.64.0.13:17900".into(),
        device_id: "abc".into(),
        token: "t".into(),
    };
    let snapshot = gateway::client_session_snapshot(&signed_in_session());
    assert!(gateway::dir_has_active_own_session(&dir));
    assert!(gateway::save_client_pairing(&dir, &cfg, &snapshot).is_err());
    let _ = std::fs::remove_dir_all(&dir);
}

#[test]
fn client_pairing_is_allowed_when_existing_session_is_expired() {
    let dir = temp_dir("expired-session");
    let mut expired = signed_in_session();
    expired.mark_expired();
    expired
        .save_to_file(dir.join("session.json").to_str().unwrap())
        .unwrap();
    let cfg = gateway::ClientConfig {
        url: "http://100.64.0.13:17900".into(),
        device_id: "abc".into(),
        token: "t".into(),
    };
    let snapshot = gateway::client_session_snapshot(&signed_in_session());
    assert!(!gateway::dir_has_active_own_session(&dir));
    gateway::save_client_pairing(&dir, &cfg, &snapshot).unwrap();
    let _ = std::fs::remove_dir_all(&dir);
}

#[test]
fn client_pairing_is_allowed_when_existing_session_has_no_login() {
    let dir = temp_dir("incomplete-session");
    let mut incomplete = Session::new(false, false, false).unwrap();
    incomplete.zpw_sek = Some("leftover-cookie-without-login".into());
    incomplete
        .save_to_file(dir.join("session.json").to_str().unwrap())
        .unwrap();
    let cfg = gateway::ClientConfig {
        url: "http://100.64.0.13:17900".into(),
        device_id: "abc".into(),
        token: "t".into(),
    };
    let snapshot = gateway::client_session_snapshot(&signed_in_session());
    assert!(!gateway::dir_has_active_own_session(&dir));
    gateway::save_client_pairing(&dir, &cfg, &snapshot).unwrap();
    let _ = std::fs::remove_dir_all(&dir);
}

#[test]
fn client_pairing_is_saved_and_forgotten_when_the_folder_is_empty() {
    let dir = temp_dir("client-files");
    let cfg = gateway::ClientConfig {
        url: "http://100.64.0.13:17900".into(),
        device_id: "abc".into(),
        token: "t".into(),
    };
    let snapshot = gateway::client_session_snapshot(&signed_in_session());
    gateway::save_client_pairing(&dir, &cfg, &snapshot).unwrap();
    assert_eq!(
        gateway::load_client_config(&dir).map(|c| c.device_id),
        Some("abc".to_string())
    );

    gateway::leave_gateway(&dir).unwrap();
    assert!(gateway::load_client_config(&dir).is_none());
    assert!(!dir.join("session.json").exists());
    let _ = std::fs::remove_dir_all(&dir);
}

#[test]
fn socket_event_survives_json_when_sent_to_a_device() {
    let ev = WsEvent {
        cmd: 501,
        sub_cmd: 0,
        version: 1,
        payload: json!({ "data": { "msgs": [{ "content": "xin chào" }] } }),
    };
    let back: WsEvent = serde_json::from_str(&serde_json::to_string(&ev).unwrap()).unwrap();
    assert_eq!((back.cmd, back.sub_cmd, back.version), (501, 0, 1));
    assert_eq!(back.payload, ev.payload);
}

async fn start_gateway(dir: PathBuf) -> String {
    let listener = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
    let addr = listener.local_addr().unwrap();
    let session = Arc::new(tokio::sync::Mutex::new(signed_in_session()));
    tokio::spawn(gateway::serve_gateway(listener, session, dir));
    format!("http://{addr}")
}

async fn post_json(url: &str, token: Option<&str>, body: Value) -> (u16, Value) {
    let mut rb = reqwest::Client::new().post(url).json(&body);
    if let Some(t) = token {
        rb = rb.bearer_auth(t);
    }
    let resp = rb.send().await.unwrap();
    let status = resp.status().as_u16();
    (status, resp.json().await.unwrap_or(Value::Null))
}

#[tokio::test]
async fn gateway_refuses_requests_when_the_device_is_not_paired() {
    let base = start_gateway(temp_dir("srv-unpaired")).await;
    let resp = reqwest::Client::new()
        .post(format!("{base}/v1/relay"))
        .header("x-ctdoz-url", "https://chat.zalo.me/x")
        .send()
        .await
        .unwrap();
    assert_eq!(resp.status().as_u16(), 401);

    let (status, _) = post_json(
        &format!("{base}/v1/pair"),
        None,
        json!({ "code": "12345678", "device_name": "x" }),
    )
    .await;
    assert_eq!(status, 403);
}

#[tokio::test]
async fn gateway_pairs_a_device_without_handing_out_the_cookie_when_the_code_matches() {
    let dir = temp_dir("srv-pair");
    let base = start_gateway(dir.clone()).await;
    let (code, _) = gateway::create_pairing_code(&dir, gateway::now_secs()).unwrap();

    let (cfg, session) = gateway::pair_with_gateway(&base, &code, "Laptop")
        .await
        .unwrap();
    let text = serde_json::to_string(&session).unwrap();
    assert!(!text.contains(REAL_COOKIE));
    assert_eq!(
        session.zpw_sek.as_deref(),
        Some(gateway::REMOTE_SESSION_COOKIE)
    );

    let health = reqwest::Client::new()
        .get(format!("{base}/v1/health"))
        .bearer_auth(&cfg.token)
        .send()
        .await
        .unwrap();
    assert_eq!(health.status().as_u16(), 200);

    let remote = RemoteGateway::new(&base, &cfg.token).unwrap();
    let err = remote
        .relay("GET", "https://evil.example/x", None, Vec::new(), false)
        .await
        .unwrap_err();
    assert!(err.to_string().contains("403"), "{err}");

    assert!(gateway::revoke_device(&dir, &cfg.device_id).unwrap());
    let after = reqwest::Client::new()
        .get(format!("{base}/v1/health"))
        .bearer_auth(&cfg.token)
        .send()
        .await
        .unwrap();
    assert_eq!(after.status().as_u16(), 401);
    let _ = std::fs::remove_dir_all(&dir);
}

#[tokio::test]
async fn gateway_streams_socket_events_when_a_paired_device_listens() {
    let dir = temp_dir("srv-events");
    let base = start_gateway(dir.clone()).await;
    let (_, token) = gateway::register_device(&dir, "Laptop", 1).unwrap();
    let remote = RemoteGateway::new(&base, &token).unwrap();
    let (mut ws, _) = tokio_tungstenite::connect_async(remote.events_request().unwrap())
        .await
        .unwrap();

    let event = WsEvent {
        cmd: 521,
        sub_cmd: 0,
        version: 1,
        payload: json!({ "marker": "gateway-events-test" }),
    };
    let received = tokio::time::timeout(Duration::from_secs(10), async {
        loop {
            socket::publish_event(&event);
            if let Ok(Some(Ok(msg))) =
                tokio::time::timeout(Duration::from_millis(200), ws.next()).await
            {
                if let Ok(text) = msg.into_text() {
                    if let Ok(ev) = serde_json::from_str::<WsEvent>(&text) {
                        if ev.payload["marker"] == "gateway-events-test" {
                            return ev;
                        }
                    }
                }
            }
        }
    })
    .await
    .unwrap();
    assert_eq!(received.cmd, 521);
    let _ = std::fs::remove_dir_all(&dir);
}

/// One-shot fake gateway: answers the first request with `status` / `body` and hands
/// back the raw request it received.
fn fake_gateway(status: u16, body: &'static str) -> (String, std::sync::mpsc::Receiver<String>) {
    let listener = std::net::TcpListener::bind("127.0.0.1:0").unwrap();
    let addr = listener.local_addr().unwrap();
    let (tx, rx) = std::sync::mpsc::channel();
    std::thread::spawn(move || {
        let (mut stream, _) = listener.accept().unwrap();
        stream
            .set_read_timeout(Some(Duration::from_secs(5)))
            .unwrap();
        let mut buf = Vec::new();
        let mut chunk = [0u8; 4096];
        loop {
            let n = stream.read(&mut chunk).unwrap_or(0);
            if n == 0 {
                break;
            }
            buf.extend_from_slice(&chunk[..n]);
            let text = String::from_utf8_lossy(&buf).to_string();
            if let Some(head_end) = text.find("\r\n\r\n") {
                let len = text[..head_end]
                    .lines()
                    .find_map(|l| {
                        l.to_ascii_lowercase()
                            .strip_prefix("content-length:")
                            .map(|v| v.trim().parse::<usize>().unwrap_or(0))
                    })
                    .unwrap_or(0);
                if buf.len() >= head_end + 4 + len {
                    break;
                }
            }
        }
        let _ = tx.send(String::from_utf8_lossy(&buf).to_string());
        let _ = write!(
            stream,
            "HTTP/1.1 200 OK\r\nx-ctdoz-status: {status}\r\nContent-Length: {}\r\nConnection: close\r\n\r\n{body}",
            body.len()
        );
    });
    (format!("http://{addr}"), rx)
}

fn client_session(base: &str) -> Session {
    let mut s = Session::new(false, false, false).unwrap();
    s.login = Some(LoginInfo {
        uin: "1001".into(),
        zpw_sek: gateway::REMOTE_SESSION_COOKIE.into(),
        ..Default::default()
    });
    s.zpw_sek = Some(gateway::REMOTE_SESSION_COOKIE.into());
    s.remote = Some(Arc::new(RemoteGateway::new(base, "device-token").unwrap()));
    s
}

#[tokio::test]
async fn client_request_goes_through_the_gateway_when_the_session_is_remote() {
    let (base, seen) = fake_gateway(200, r#"{"error_code":0,"data":{"ok":1}}"#);
    let s = client_session(&base);

    let v = s
        .post_form(
            "https://tt-chat1-wpa.chat.zalo.me/api/message/sms",
            "params=abc".into(),
        )
        .await
        .unwrap();
    assert_eq!(v["data"]["ok"], 1);

    let raw = seen
        .recv_timeout(Duration::from_secs(5))
        .unwrap()
        .to_ascii_lowercase();
    assert!(raw.starts_with("post /v1/relay "));
    assert!(raw.contains("authorization: bearer device-token"));
    assert!(raw.contains("x-ctdoz-url: https://tt-chat1-wpa.chat.zalo.me/api/message/sms"));
    assert!(raw.contains("x-ctdoz-method: post"));
    assert!(raw.ends_with("params=abc"));
    assert!(!raw.contains("zpw_sek"));
}

#[tokio::test]
async fn client_request_reports_an_expired_session_when_zalo_answers_600_through_the_gateway() {
    let (base, _seen) = fake_gateway(200, r#"{"error_code":600,"error_message":"expired"}"#);
    let s = client_session(&base);

    let err = s.get("https://wpa.chat.zalo.me/api/x").await.unwrap_err();
    let session_err = err.downcast_ref::<SessionError>().unwrap();
    assert!(session_err.is_auth());
}
