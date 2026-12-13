//! Finding a gateway on the private network and its unauthenticated discovery answer
//! (ADR 0004).

use std::net::{Ipv4Addr, SocketAddr};
use std::path::PathBuf;
use std::sync::Arc;

use serde_json::Value;
use tokio::io::{AsyncReadExt, AsyncWriteExt};
use zalo_rust::gateway;
use zalo_rust::gateway_discovery::{
    is_scannable, normalize_gateway_url, probe, probe_all, probe_client, subnet_hosts,
    subnet_labels, tailscale_peers_from_json, MAX_SCAN_HOSTS,
};
use zalo_rust::session::{LoginInfo, Session};

const REAL_COOKIE: &str = "real-cookie-must-stay-on-gateway";
const ACCOUNT_NAME: &str = "Tài khoản bí mật";

fn temp_dir(test: &str) -> PathBuf {
    let dir = std::env::temp_dir().join(format!(
        "ialo-disc-{test}-{}-{}",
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
        uin: "880011223344".into(),
        zpw_enk: "a2V5LWtleS1rZXkta2V5".into(),
        zpw_sek: REAL_COOKIE.into(),
        display_name: ACCOUNT_NAME.into(),
        ..Default::default()
    });
    s.zpw_sek = Some(REAL_COOKIE.into());
    s.secret_key = Some(vec![7u8; 32]);
    s
}

async fn start_gateway(dir: PathBuf) -> SocketAddr {
    let listener = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
    let addr = listener.local_addr().unwrap();
    let session = Arc::new(tokio::sync::Mutex::new(signed_in_session()));
    tokio::spawn(gateway::serve_gateway(listener, session, dir));
    addr
}

/// An HTTP server that is not a gateway: it answers every request with `body`.
async fn other_server(body: &'static str) -> SocketAddr {
    let listener = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
    let addr = listener.local_addr().unwrap();
    tokio::spawn(async move {
        while let Ok((mut sock, _)) = listener.accept().await {
            let mut buf = [0u8; 2048];
            let _ = sock.read(&mut buf).await;
            let resp = format!(
                "HTTP/1.1 200 OK\r\nContent-Type: application/json\r\nContent-Length: {}\r\nConnection: close\r\n\r\n{body}",
                body.len()
            );
            let _ = sock.write_all(resp.as_bytes()).await;
        }
    });
    addr
}

async fn discover(addr: SocketAddr) -> (u16, String) {
    let resp = reqwest::Client::new()
        .get(format!("http://{addr}/v1/discover"))
        .send()
        .await
        .unwrap();
    (resp.status().as_u16(), resp.text().await.unwrap())
}

#[test]
fn a_scan_only_touches_private_and_tailnet_addresses() {
    for ip in [
        "192.168.1.5",
        "10.0.0.1",
        "172.16.0.1",
        "172.31.255.254",
        "100.64.0.11",
        "100.106.50.92",
    ] {
        assert!(is_scannable(ip.parse().unwrap()), "{ip}");
    }
    for ip in [
        "8.8.8.8",
        "127.0.0.1",
        "169.254.1.1",
        "100.128.0.1",
        "172.32.0.1",
        "192.169.0.1",
    ] {
        assert!(!is_scannable(ip.parse().unwrap()), "{ip}");
    }
}

#[test]
fn scan_candidates_are_the_hosts_around_each_private_address() {
    let local: Vec<Ipv4Addr> = ["192.168.1.229", "192.168.1.7", "100.64.0.11", "8.8.8.8"]
        .iter()
        .map(|ip| ip.parse().unwrap())
        .collect();
    let hosts = subnet_hosts(&local);
    assert_eq!(hosts.len(), 2 * 254, "one /24 per distinct private subnet");
    assert_eq!(hosts[0], Ipv4Addr::new(192, 168, 1, 1));
    assert!(hosts.contains(&Ipv4Addr::new(192, 168, 1, 254)));
    assert!(hosts.contains(&Ipv4Addr::new(100, 64, 0, 200)));
    assert!(!hosts
        .iter()
        .any(|h| h.octets()[3] == 0 || h.octets()[3] == 255));
    assert!(!hosts.iter().any(|h| h.octets()[0] == 8));

    let many: Vec<Ipv4Addr> = (0..9).map(|n| Ipv4Addr::new(10, 0, n, 1)).collect();
    assert_eq!(subnet_hosts(&many).len(), MAX_SCAN_HOSTS);
    assert!(subnet_hosts(&[]).is_empty());
}

#[test]
fn tailnet_peers_are_read_from_the_cli_status() {
    let status = r#"{
        "Self": {"TailscaleIPs": ["100.106.50.92", "fd7a:115c:a1e0::1"]},
        "Peer": {
            "nodekey:aa": {"HostName": "may-a", "TailscaleIPs": ["100.101.102.103", "fd7a:115c:a1e0::2"]},
            "nodekey:bb": {"HostName": "may-b", "TailscaleIPs": ["100.64.0.5"]},
            "nodekey:cc": {"HostName": "odd", "TailscaleIPs": ["8.8.8.8"]},
            "nodekey:dd": {"HostName": "no-ip"}
        }
    }"#;
    assert_eq!(
        tailscale_peers_from_json(status),
        vec![
            Ipv4Addr::new(100, 64, 0, 5),
            Ipv4Addr::new(100, 101, 102, 103)
        ]
    );
    assert!(tailscale_peers_from_json("not json").is_empty());
    assert!(tailscale_peers_from_json("{}").is_empty());
}

#[test]
fn a_typed_address_becomes_a_gateway_url() {
    let ok = |input: &str| normalize_gateway_url(input).unwrap();
    assert_eq!(ok("192.168.1.10"), "http://192.168.1.10:17900");
    assert_eq!(ok("  192.168.1.10:18000/ "), "http://192.168.1.10:18000");
    assert_eq!(ok("http://may-a:17900"), "http://may-a:17900");
    assert_eq!(ok("http://100.64.0.11"), "http://100.64.0.11:17900");
    assert_eq!(ok("https://gw.example.com"), "https://gw.example.com:443");
    for bad in [
        "",
        "   ",
        "ftp://192.168.1.10",
        "http://user:pw@192.168.1.10",
        "192.168.1.10 extra",
    ] {
        assert_eq!(normalize_gateway_url(bad), None, "{bad:?}");
    }
}

#[test]
fn pairing_is_open_only_while_a_usable_code_waits() {
    let dir = temp_dir("open");
    let now = 1_800_000_000;
    assert!(!gateway::is_pairing_open(&dir, now));
    let (code, expires_at) = gateway::create_pairing_code(&dir, now).unwrap();
    assert!(gateway::is_pairing_open(&dir, now));
    assert!(gateway::is_pairing_open(&dir, expires_at));
    assert!(!gateway::is_pairing_open(&dir, expires_at + 1));

    for _ in 0..gateway::PAIRING_MAX_ATTEMPTS {
        assert!(!gateway::redeem_pairing_code(&dir, "00000000", now).unwrap());
    }
    assert!(
        !gateway::is_pairing_open(&dir, now),
        "too many wrong codes close the window"
    );

    let (code2, _) = gateway::create_pairing_code(&dir, now).unwrap();
    assert_ne!(code, code2);
    assert!(gateway::redeem_pairing_code(&dir, &code2, now).unwrap());
    assert!(
        !gateway::is_pairing_open(&dir, now),
        "a used code closes the window"
    );
}

#[tokio::test]
async fn discovery_says_who_and_whether_pairing_is_open_and_nothing_about_the_account() {
    let dir = temp_dir("discover");
    let addr = start_gateway(dir.clone()).await;

    let (status, body) = discover(addr).await;
    assert_eq!(status, 200);
    let info: Value = serde_json::from_str(&body).unwrap();
    assert_eq!(info["app"], "i-alo");
    assert_eq!(info["pairing"], false);
    assert!(!info["name"].as_str().unwrap().is_empty());
    let mut keys: Vec<&str> = info
        .as_object()
        .unwrap()
        .keys()
        .map(String::as_str)
        .collect();
    keys.sort_unstable();
    assert_eq!(keys, vec!["app", "name", "pairing"]);
    for secret in [REAL_COOKIE, ACCOUNT_NAME, "880011223344"] {
        assert!(!body.contains(secret), "discovery leaked {secret}");
    }

    gateway::create_pairing_code(&dir, gateway::now_secs()).unwrap();
    let (_, body) = discover(addr).await;
    let info: Value = serde_json::from_str(&body).unwrap();
    assert_eq!(info["pairing"], true);

    let relay = reqwest::Client::new()
        .post(format!("http://{addr}/v1/relay"))
        .send()
        .await
        .unwrap();
    assert_eq!(
        relay.status().as_u16(),
        401,
        "every other route still needs a paired device"
    );
}

#[tokio::test]
async fn a_probe_recognises_gateways_and_ignores_everything_else() {
    let dir = temp_dir("probe");
    let gw = start_gateway(dir.clone()).await;
    let http = probe_client().unwrap();
    let localhost = Ipv4Addr::LOCALHOST;

    let found = probe(&http, localhost, gw.port()).await.expect("a gateway");
    assert_eq!(found.url, format!("http://127.0.0.1:{}", gw.port()));
    assert!(!found.is_pairing);
    assert!(!found.name.is_empty());

    gateway::create_pairing_code(&dir, gateway::now_secs()).unwrap();
    let listed = probe_all(vec![localhost], gw.port()).await;
    assert_eq!(listed.len(), 1);
    assert!(listed[0].is_pairing);

    let other = other_server(r#"{"app":"something-else","name":"x","pairing":true}"#).await;
    assert!(probe(&http, localhost, other.port()).await.is_none());
    let not_json = other_server("hello").await;
    assert!(probe(&http, localhost, not_json.port()).await.is_none());

    let closed = {
        let listener = std::net::TcpListener::bind("127.0.0.1:0").unwrap();
        listener.local_addr().unwrap().port()
    };
    assert!(probe(&http, localhost, closed).await.is_none());
    assert!(probe_all(Vec::new(), gw.port()).await.is_empty());
}

#[test]
fn subnet_labels_deduplicates_private_prefixes() {
    let local: Vec<Ipv4Addr> = [
        "192.168.1.229",
        "192.168.1.7",
        "100.64.0.11",
        "127.0.0.1",
        "8.8.8.8",
    ]
    .iter()
    .map(|ip| ip.parse().unwrap())
    .collect();
    assert_eq!(
        subnet_labels(&local),
        vec!["192.168.1.0/24", "100.64.0.0/24"]
    );
}
