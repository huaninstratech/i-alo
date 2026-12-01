use std::io::{Read, Write};
use std::net::TcpListener;

use zalo_rust::cloud::config::{CloudConfig, E2_SECRET};
use zalo_rust::cloud::s3::{classify, parse_list, S3Client, S3Error};
use zalo_rust::cloud::sigv4::{sha256_hex, Credentials};
use zalo_rust::endpoints::{is_idrive_e2_host, validate_e2_endpoint};
use zalo_rust::secrets::{MemoryStore, SecretStore};

/// Answer each incoming connection with the next scripted response; returns the requests.
fn scripted_server(responses: Vec<String>) -> (String, std::thread::JoinHandle<Vec<String>>) {
    let listener = TcpListener::bind("127.0.0.1:0").unwrap();
    let base = format!("http://{}", listener.local_addr().unwrap());
    let handle = std::thread::spawn(move || {
        let mut seen = Vec::new();
        for resp in responses {
            let (mut sock, _) = listener.accept().unwrap();
            let mut buf = Vec::new();
            let mut chunk = [0u8; 8192];
            loop {
                let n = sock.read(&mut chunk).unwrap();
                buf.extend_from_slice(&chunk[..n]);
                let text = String::from_utf8_lossy(&buf).to_string();
                if let Some(end) = text.find("\r\n\r\n") {
                    let len = text[..end]
                        .lines()
                        .find_map(|l| {
                            l.to_ascii_lowercase()
                                .strip_prefix("content-length:")
                                .map(|v| v.trim().parse::<usize>().unwrap())
                        })
                        .unwrap_or(0);
                    if buf.len() >= end + 4 + len {
                        break;
                    }
                }
                if n == 0 {
                    break;
                }
            }
            sock.write_all(resp.as_bytes()).unwrap();
            seen.push(String::from_utf8_lossy(&buf).to_string());
        }
        seen
    });
    (base, handle)
}

fn response(status: &str, extra: &str, body: &str) -> String {
    format!(
        "HTTP/1.1 {status}\r\n{extra}Content-Length: {}\r\nConnection: close\r\n\r\n{body}",
        body.len()
    )
}

fn client(base: &str) -> S3Client {
    S3Client::new(
        base,
        "us-west-1",
        "my-bucket",
        true,
        Credentials {
            access_key_id: "AKIDTEST".into(),
            secret_access_key: zeroize::Zeroizing::new("secret-test".into()),
        },
    )
    .unwrap()
}

fn runtime() -> tokio::runtime::Runtime {
    tokio::runtime::Builder::new_current_thread()
        .enable_all()
        .build()
        .unwrap()
}

#[test]
fn put_signs_the_body_hash_and_uses_path_style() {
    let (base, server) = scripted_server(vec![response("200 OK", "", "")]);
    let body = bytes::Bytes::from_static(b"anh-thu");
    runtime()
        .block_on(client(&base).put_object(
            "accounts/1/media/ab/cd.jpg",
            body.clone(),
            "image/jpeg",
        ))
        .unwrap();
    let req = server.join().unwrap().remove(0);
    let lower = req.to_ascii_lowercase();
    assert!(req.starts_with("PUT /my-bucket/accounts/1/media/ab/cd.jpg "));
    assert!(lower.contains(&format!("x-amz-content-sha256: {}", sha256_hex(&body))));
    assert!(lower.contains("credential=akidtest/"));
    assert!(lower.contains("/us-west-1/s3/aws4_request"));
    assert!(lower.contains("signedheaders=host;x-amz-content-sha256;x-amz-date"));
    assert!(!lower.contains("secret-test"));
    assert!(!lower.contains("cookie"));
}

#[test]
fn errors_are_classified_and_missing_keys_are_none() {
    let denied = "<Error><Code>InvalidAccessKeyId</Code><Message>x</Message></Error>";
    let (base, server) = scripted_server(vec![
        response("403 Forbidden", "", denied),
        response("404 Not Found", "", ""),
    ]);
    let c = client(&base);
    let rt = runtime();
    assert_eq!(
        rt.block_on(c.get_object("k")).unwrap_err(),
        S3Error::Auth("InvalidAccessKeyId".into())
    );
    assert_eq!(rt.block_on(c.head_object("missing")).unwrap(), None);
    server.join().unwrap();
}

#[test]
fn clock_skew_is_corrected_once() {
    let skew = "<Error><Code>RequestTimeTooSkewed</Code></Error>";
    let (base, server) = scripted_server(vec![
        response(
            "403 Forbidden",
            "Date: Sat, 05 Dec 2026 10:00:00 GMT\r\n",
            skew,
        ),
        response("200 OK", "", "ok"),
    ]);
    let data = runtime().block_on(client(&base).get_object("k")).unwrap();
    assert_eq!(&data[..], b"ok");
    let reqs = server.join().unwrap();
    assert!(reqs[1].contains("x-amz-date: 20261205T"));
}

#[test]
fn error_bodies_map_to_categories() {
    let region =
        "<Error><Code>AuthorizationHeaderMalformed</Code><Region>us-west-2</Region></Error>";
    assert_eq!(
        classify(400, region),
        S3Error::Config {
            code: "AuthorizationHeaderMalformed".into(),
            region_hint: Some("us-west-2".into())
        }
    );
    assert_eq!(
        classify(503, "<Error><Code>SlowDown</Code></Error>"),
        S3Error::Busy(503)
    );
    assert_eq!(classify(500, ""), S3Error::Busy(500));
    assert_eq!(classify(404, ""), S3Error::NotFound);
    assert!(classify(503, "").is_transient());
    assert!(!classify(403, "").is_transient());
}

#[test]
fn list_response_is_parsed() {
    let body = "<ListBucketResult><Contents><Key>accounts/1/backups/a&amp;b.enc</Key><Size>42</Size><LastModified>2026-12-01T00:00:00.000Z</LastModified></Contents><Contents><Key>x</Key><Size>1</Size></Contents></ListBucketResult>";
    let items = parse_list(body);
    assert_eq!(items.len(), 2);
    assert_eq!(items[0].key, "accounts/1/backups/a&b.enc");
    assert_eq!(items[0].size, 42);
}

#[test]
fn presigned_urls_are_capped_at_fifteen_minutes() {
    let url = client("https://s3.us-west-1.idrivee2.com").presign_get("accounts/1/a b.jpg", 86_400);
    assert!(url.starts_with("https://s3.us-west-1.idrivee2.com/my-bucket/accounts/1/a%20b.jpg?"));
    assert!(url.contains("X-Amz-Expires=900"));
    assert!(url.contains("X-Amz-Signature="));
}

#[test]
fn only_https_idrive_e2_endpoints_are_accepted() {
    assert_eq!(
        validate_e2_endpoint("s3.us-west-1.idrivee2.com").unwrap(),
        "https://s3.us-west-1.idrivee2.com"
    );
    assert!(validate_e2_endpoint("https://abcd.or2.idrivee2-30.com/").is_ok());
    assert!(validate_e2_endpoint("http://s3.us-west-1.idrivee2.com").is_err());
    assert!(validate_e2_endpoint("https://s3.us-west-1.idrivee2.com:8443").is_err());
    assert!(validate_e2_endpoint("https://user:pw@s3.us-west-1.idrivee2.com").is_err());
    assert!(validate_e2_endpoint("https://s3.us-west-1.idrivee2.com/bucket").is_err());
    assert!(validate_e2_endpoint("https://s3.amazonaws.com").is_err());
    assert!(!is_idrive_e2_host("evilidrivee2.com"));
    assert!(!is_idrive_e2_host("idrivee2-30.com"));
}

#[test]
fn config_never_contains_the_secret_and_needs_one() {
    let cfg = CloudConfig {
        endpoint: "https://s3.us-west-1.idrivee2.com".into(),
        region: "us-west-1".into(),
        bucket: "b".into(),
        access_key_id: "AKID".into(),
        ..CloudConfig::default()
    };
    let json = serde_json::to_string(&cfg).unwrap();
    assert!(!json.to_ascii_lowercase().contains("secret"));
    let store = MemoryStore::default();
    assert!(cfg.client(&store).is_err());
    store.set(E2_SECRET, "s3cr3t").unwrap();
    assert!(cfg.client(&store).is_ok());
    let bad = CloudConfig {
        endpoint: "https://example.com".into(),
        ..cfg
    };
    assert!(bad.client(&store).is_err());
}
