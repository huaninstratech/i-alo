use std::io::{Read, Write};
use std::net::TcpListener;
use std::sync::Arc;

use rusqlite::{params, Connection};
use zalo_rust::cloud::config::{CloudConfig, MirrorConfig};
use zalo_rust::cloud::mirror::{
    classify_attachment, expand_queue, file_ext, is_expired_placeholder, lookup_blob, object_key,
    run_mirror_tick, set_enqueue, stats, MediaKind,
};
use zalo_rust::cloud::s3::S3Client;
use zalo_rust::cloud::sigv4::{sha256_hex, Credentials};
use zalo_rust::endpoints::is_zalo_media_url;
use zalo_rust::store::MessageStore;

const NOW: i64 = 1_764_576_000_000;
const PHOTO: &str = "https://photo-stal-12.zdn.vn/jpg/abc.jpg";

fn insert_message(conn: &Connection, id: &str, raw: &str, ts: i64) {
    conn.execute(
        "INSERT INTO messages (msg_id, thread_id, sender_id, sender_name, text, msg_type, ts, is_outgoing, raw_json)
         VALUES (?1, 'g1', 'u1', 'Lan', '[Hình ảnh]', 'chat.photo', ?2, 0, ?3)",
        params![id, ts, raw],
    )
    .unwrap();
}

fn queued(conn: &Connection) -> i64 {
    conn.query_row("SELECT COUNT(*) FROM media_mirror_queue", [], |r| r.get(0))
        .unwrap()
}

fn photo_raw(url: &str) -> String {
    serde_json::json!({"link_url": url, "link_src": "Hình ảnh Zalo"}).to_string()
}

#[test]
fn triggers_queue_attachments_only_while_enabled() {
    let st = MessageStore::open(":memory:").unwrap();
    let conn = st.connection();
    insert_message(conn, "m0", &photo_raw(PHOTO), NOW);
    assert_eq!(queued(conn), 0);
    set_enqueue(conn, true, false).unwrap();
    insert_message(conn, "m1", &photo_raw(PHOTO), NOW);
    insert_message(conn, "m2", r#"{"reactions":[]}"#, NOW);
    assert_eq!(queued(conn), 1);
    conn.execute("DELETE FROM media_mirror_queue", []).unwrap();
    conn.execute(
        "UPDATE messages SET raw_json = raw_json WHERE msg_id = 'm1'",
        [],
    )
    .unwrap();
    assert_eq!(queued(conn), 0);
    conn.execute(
        "UPDATE messages SET raw_json = ?1 WHERE msg_id = 'm1'",
        params![photo_raw("https://photo-stal-12.zdn.vn/jpg/new.jpg")],
    )
    .unwrap();
    assert_eq!(queued(conn), 1);
}

#[test]
fn backfill_seeds_history_once() {
    let st = MessageStore::open(":memory:").unwrap();
    let conn = st.connection();
    insert_message(conn, "old", &photo_raw(PHOTO), NOW - 1000);
    set_enqueue(conn, true, true).unwrap();
    assert_eq!(queued(conn), 1);
    conn.execute("DELETE FROM media_mirror_queue", []).unwrap();
    set_enqueue(conn, true, true).unwrap();
    assert_eq!(queued(conn), 0);
}

#[test]
fn only_zalo_cdn_attachments_are_classified() {
    assert!(is_zalo_media_url(PHOTO));
    assert!(is_zalo_media_url("https://f21-zpc.zdn.vn/1/2/file.pdf"));
    assert!(!is_zalo_media_url("https://stc-chat.zdn.vn/sticker.webp"));
    assert!(!is_zalo_media_url("https://example.com/a.jpg"));
    assert!(!is_zalo_media_url("local://C:/a.jpg"));
    assert_eq!(
        classify_attachment(PHOTO, "Hình ảnh Zalo"),
        Some(MediaKind::Photo)
    );
    assert_eq!(
        classify_attachment("https://voice-x.zdn.vn/a.m4a", "Thoại Zalo"),
        Some(MediaKind::Voice)
    );
    assert_eq!(
        classify_attachment("https://x.dlmd.me/v.mp4", ""),
        Some(MediaKind::Video)
    );
    assert_eq!(
        classify_attachment("https://news.example.com/a", "Báo"),
        None
    );
}

#[test]
fn expanding_the_queue_respects_kinds_and_stickers() {
    let st = MessageStore::open(":memory:").unwrap();
    let conn = st.connection();
    set_enqueue(conn, true, false).unwrap();
    let video = serde_json::json!({
        "link_url": "https://x.dlmd.me/v.mp4",
        "link_thumb": "https://photo-stal-12.zdn.vn/jpg/thumb.jpg",
        "link_src": "Video Zalo"
    })
    .to_string();
    insert_message(conn, "p1", &photo_raw(PHOTO), NOW);
    insert_message(conn, "v1", &video, NOW + 1);
    insert_message(
        conn,
        "s1",
        &serde_json::json!({"stickerId": 5, "link_url": PHOTO}).to_string(),
        NOW + 2,
    );
    let cfg = MirrorConfig {
        enabled: true,
        photos: false,
        ..MirrorConfig::default()
    };
    assert_eq!(expand_queue(conn, &cfg, 50, NOW).unwrap(), 3);
    let rows: Vec<(String, String, String)> = conn
        .prepare("SELECT msg_id, slot, kind FROM media_objects ORDER BY msg_id, slot")
        .unwrap()
        .query_map([], |r| Ok((r.get(0)?, r.get(1)?, r.get(2)?)))
        .unwrap()
        .map(Result::unwrap)
        .collect();
    assert_eq!(
        rows,
        vec![
            ("v1".into(), "main".into(), "video".into()),
            ("v1".into(), "thumb".into(), "video".into())
        ]
    );
    assert_eq!(queued(conn), 0);
}

#[test]
fn keys_and_extensions_are_safe() {
    let sha = sha256_hex(b"x");
    assert_eq!(
        object_key("123", &sha, "jpg"),
        format!("accounts/123/media/{}/{sha}.jpg", &sha[..2])
    );
    assert_eq!(file_ext("https://a.zdn.vn/x", "image/jpeg; q=1"), "jpg");
    assert_eq!(file_ext("https://a.zdn.vn/f/report.PDF?x=1", ""), "pdf");
    assert_eq!(file_ext("https://a.zdn.vn/f/../../evil", ""), "bin");
    assert_eq!(file_ext("https://a.zdn.vn/f/a.verylongext", ""), "bin");
}

fn png(w: u32, h: u32) -> Vec<u8> {
    let img = image::RgbaImage::from_pixel(w, h, image::Rgba([10, 20, 30, 255]));
    let mut out = std::io::Cursor::new(Vec::new());
    img.write_to(&mut out, image::ImageFormat::Png).unwrap();
    out.into_inner()
}

#[test]
fn tiny_images_are_expired_placeholders() {
    assert!(is_expired_placeholder(&png(1, 1)));
    assert!(!is_expired_placeholder(&png(8, 8)));
    assert!(!is_expired_placeholder(b"%PDF-1.4"));
}

fn scripted_server(responses: Vec<Vec<u8>>) -> (String, std::thread::JoinHandle<Vec<String>>) {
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
            sock.write_all(&resp).unwrap();
            let head = String::from_utf8_lossy(&buf);
            seen.push(head.lines().next().unwrap_or_default().to_string());
        }
        seen
    });
    (base, handle)
}

fn http_response(status: &str, content_type: &str, body: &[u8]) -> Vec<u8> {
    let mut out = format!(
        "HTTP/1.1 {status}\r\nContent-Type: {content_type}\r\nContent-Length: {}\r\nConnection: close\r\n\r\n",
        body.len()
    )
    .into_bytes();
    out.extend_from_slice(body);
    out
}

fn insert_object(conn: &Connection, msg_id: &str, kind: &str, url: &str, msg_ts: i64) {
    conn.execute(
        "INSERT INTO media_objects (msg_id, slot, thread_id, kind, source_url, url_hash, status, msg_ts, updated_at_ms)
         VALUES (?1, 'main', 'g1', ?2, ?3, ?4, 'pending', ?5, 0)",
        params![msg_id, kind, url, sha256_hex(url.as_bytes()), msg_ts],
    )
    .unwrap();
}

#[test]
fn a_tick_uploads_once_per_content_and_marks_dead_links() {
    let pdf = b"%PDF-1.4 bao gia".to_vec();
    let (base, server) = scripted_server(vec![
        http_response("200 OK", "application/pdf", &pdf),
        http_response("404 Not Found", "application/xml", b""),
        http_response("200 OK", "application/xml", b""),
        http_response("200 OK", "application/pdf", &pdf),
        http_response("404 Not Found", "text/plain", b""),
        http_response("200 OK", "image/png", &png(1, 1)),
    ]);
    let dir = std::env::temp_dir().join(format!("i-alo-mirror-{}", std::process::id()));
    std::fs::create_dir_all(&dir).unwrap();
    let db = dir.join("acc.db").to_string_lossy().to_string();
    {
        let st = MessageStore::open(&db).unwrap();
        let conn = st.connection();
        insert_object(conn, "a", "file", &format!("{base}/cdn/a.pdf"), 6);
        insert_object(conn, "b", "file", &format!("{base}/cdn/b.pdf"), 5);
        insert_object(conn, "c", "file", &format!("{base}/cdn/c.pdf"), 4);
        insert_object(conn, "d", "photo", &format!("{base}/cdn/d.jpg"), 3);
    }
    let s3 = S3Client::new(
        &base,
        "us-east-1",
        "bkt",
        true,
        Credentials {
            access_key_id: "AKID".into(),
            secret_access_key: zeroize::Zeroizing::new("s".into()),
        },
    )
    .unwrap();
    let cfg = CloudConfig {
        mirror: MirrorConfig {
            enabled: true,
            backfill: false,
            ..MirrorConfig::default()
        },
        ..CloudConfig::default()
    };
    let rt = tokio::runtime::Builder::new_multi_thread()
        .enable_all()
        .build()
        .unwrap();
    let outcome = rt.block_on(run_mirror_tick(
        db.clone(),
        "123".into(),
        cfg,
        Arc::new(s3),
        reqwest::Client::new(),
        NOW,
    ));
    let requests = server.join().unwrap();
    assert_eq!(outcome.paused, None);
    assert_eq!(outcome.uploaded, 2);
    assert_eq!(requests.iter().filter(|r| r.starts_with("PUT ")).count(), 1);
    let st = MessageStore::open(&db).unwrap();
    let s = stats(st.connection()).unwrap();
    assert_eq!((s.uploaded, s.gone, s.pending), (2, 2, 0));
    let (key, sha, mime) = lookup_blob(st.connection(), &format!("{base}/cdn/b.pdf"))
        .unwrap()
        .unwrap();
    assert_eq!(sha, sha256_hex(&pdf));
    assert_eq!(key, format!("accounts/123/media/{}/{sha}.pdf", &sha[..2]));
    assert_eq!(mime, "application/pdf");
    drop(st);
    let _ = std::fs::remove_dir_all(&dir);
}
