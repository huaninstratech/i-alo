//! Copy Zalo attachments to IDrive e2 and read them back when Zalo links expire (ADR 0008).
//!
//! SQL triggers (schema v4) queue every message whose `raw_json` carries an attachment URL
//! while `cloud_state.mirror_enqueue = '1'`; [`run_mirror_tick`] expands the queue into
//! `media_objects` rows, downloads each file from the Zalo CDN, stores it once per SHA-256
//! under `accounts/<uin>/media/`, and [`fetch_from_mirror`] serves it back.

use std::sync::Arc;

use anyhow::Result;
use rusqlite::{params, Connection, OptionalExtension};

use super::config::{CloudConfig, MirrorConfig};
use super::s3::{S3Client, S3Error};
use super::sigv4::sha256_hex;

/// Queue rows expanded per tick.
pub const QUEUE_BATCH: usize = 200;
/// Files downloaded and uploaded per tick.
pub const UPLOADS_PER_TICK: usize = 8;
/// After this many failed attempts a file is marked `failed`.
pub const MAX_ATTEMPTS: i64 = 8;
const MAX_BACKOFF_MS: i64 = 6 * 3_600_000;

/// Attachment kinds the user can mirror separately.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum MediaKind {
    Photo,
    Voice,
    File,
    Video,
}

impl MediaKind {
    pub fn as_str(self) -> &'static str {
        match self {
            MediaKind::Photo => "photo",
            MediaKind::Voice => "voice",
            MediaKind::File => "file",
            MediaKind::Video => "video",
        }
    }

    fn enabled(self, cfg: &MirrorConfig) -> bool {
        match self {
            MediaKind::Photo => cfg.photos,
            MediaKind::Voice => cfg.voice,
            MediaKind::File => cfg.files,
            MediaKind::Video => cfg.videos,
        }
    }
}

fn looks_like_video(url: &str) -> bool {
    let l = url.to_ascii_lowercase();
    l.contains("video-")
        || l.contains(".dlmd.me")
        || l.contains("/video/")
        || [".mp4", ".mov", ".webm", ".mkv"]
            .iter()
            .any(|e| l.split(['?', '#']).next().unwrap_or_default().ends_with(e))
}

/// Kind of a stored attachment from its `raw_json` fields, or `None` for stickers, link
/// previews of other sites and anything not hosted on the Zalo media CDN.
pub fn classify_attachment(link_url: &str, link_src: &str) -> Option<MediaKind> {
    if !crate::endpoints::is_zalo_media_url(link_url) {
        return None;
    }
    match link_src {
        "Thoại Zalo" => Some(MediaKind::Voice),
        "Video Zalo" => Some(MediaKind::Video),
        "Hình ảnh Zalo" => Some(MediaKind::Photo),
        "Tập tin Zalo" => Some(MediaKind::File),
        _ if looks_like_video(link_url) => Some(MediaKind::Video),
        _ if crate::chat::is_zalo_photo_cdn_url(link_url) => Some(MediaKind::Photo),
        _ => None,
    }
}

/// Zalo answers expired photo links with a 1×1 or 2×2 image instead of an error.
pub fn is_expired_placeholder(bytes: &[u8]) -> bool {
    bytes.len() <= 4096
        && image::load_from_memory(bytes).is_ok_and(|img| img.width() <= 2 && img.height() <= 2)
}

/// Turn mirroring on or off for new messages; the first time it is on with `backfill`,
/// queue every stored message that carries an attachment.
///
/// # Errors
/// Returns an error when a database write fails.
pub fn set_enqueue(conn: &Connection, on: bool, backfill: bool) -> Result<()> {
    conn.execute(
        "INSERT INTO cloud_state (key, value) VALUES ('mirror_enqueue', ?1)
         ON CONFLICT(key) DO UPDATE SET value = ?1",
        params![if on { "1" } else { "0" }],
    )?;
    if !(on && backfill) {
        return Ok(());
    }
    let seeded: Option<String> = conn
        .query_row(
            "SELECT value FROM cloud_state WHERE key = 'backfill_seeded'",
            [],
            |r| r.get(0),
        )
        .optional()?;
    if seeded.as_deref() == Some("1") {
        return Ok(());
    }
    let tx = rusqlite::Transaction::new_unchecked(conn, rusqlite::TransactionBehavior::Immediate)?;
    tx.execute(
        "INSERT OR IGNORE INTO media_mirror_queue (msg_id, ts)
         SELECT msg_id, ts FROM messages
         WHERE raw_json LIKE '%\"link_url\"%' OR raw_json LIKE '%\"link_thumb\"%'",
        [],
    )?;
    tx.execute(
        "INSERT INTO cloud_state (key, value) VALUES ('backfill_seeded', '1')
         ON CONFLICT(key) DO UPDATE SET value = '1'",
        [],
    )?;
    tx.commit()?;
    Ok(())
}

#[allow(clippy::too_many_arguments)]
fn upsert_object(
    conn: &Connection,
    msg_id: &str,
    slot: &str,
    thread_id: &str,
    kind: MediaKind,
    url: &str,
    msg_ts: i64,
    now_ms: i64,
) -> Result<()> {
    conn.execute(
        "INSERT INTO media_objects (msg_id, slot, thread_id, kind, source_url, url_hash, status,
             msg_ts, updated_at_ms)
         VALUES (?1, ?2, ?3, ?4, ?5, ?6, 'pending', ?7, ?8)
         ON CONFLICT(msg_id, slot) DO UPDATE SET source_url = ?5, url_hash = ?6,
             status = 'pending', attempts = 0, next_attempt_at_ms = 0, updated_at_ms = ?8
         WHERE media_objects.url_hash <> ?6 AND media_objects.status <> 'uploaded'",
        params![
            msg_id,
            slot,
            thread_id,
            kind.as_str(),
            url,
            sha256_hex(url.as_bytes()),
            msg_ts,
            now_ms
        ],
    )?;
    Ok(())
}

/// Turn queued messages into `media_objects` rows for the enabled kinds, newest first.
/// Returns how many queue rows were consumed.
///
/// # Errors
/// Returns an error when a query or write fails.
pub fn expand_queue(
    conn: &Connection,
    cfg: &MirrorConfig,
    limit: usize,
    now_ms: i64,
) -> Result<usize> {
    let rows: Vec<(String, Option<String>, Option<String>, i64)> = {
        let mut stmt = conn.prepare(
            "SELECT q.msg_id, m.thread_id, m.raw_json, COALESCE(m.ts, q.ts)
             FROM media_mirror_queue q LEFT JOIN messages m ON m.msg_id = q.msg_id
             ORDER BY q.ts DESC LIMIT ?1",
        )?;
        let mapped = stmt.query_map(params![limit as i64], |r| {
            Ok((r.get(0)?, r.get(1)?, r.get(2)?, r.get(3)?))
        })?;
        mapped.collect::<rusqlite::Result<Vec<_>>>()?
    };
    let tx = rusqlite::Transaction::new_unchecked(conn, rusqlite::TransactionBehavior::Immediate)?;
    for (msg_id, thread_id, raw_json, ts) in &rows {
        tx.execute(
            "DELETE FROM media_mirror_queue WHERE msg_id = ?1",
            params![msg_id],
        )?;
        let (Some(thread_id), Some(raw)) = (thread_id, raw_json) else {
            continue;
        };
        let Ok(v) = serde_json::from_str::<serde_json::Value>(raw) else {
            continue;
        };
        if v.get("stickerId").is_some() {
            continue;
        }
        let field = |k: &str| v.get(k).and_then(|x| x.as_str()).unwrap_or_default();
        let (main, thumb, src) = (field("link_url"), field("link_thumb"), field("link_src"));
        let Some(kind) = classify_attachment(main, src) else {
            continue;
        };
        if !kind.enabled(cfg) {
            continue;
        }
        let ts_ms = crate::ai_tasks::ts_to_ms(*ts);
        upsert_object(&tx, msg_id, "main", thread_id, kind, main, ts_ms, now_ms)?;
        let has_thumb = matches!(kind, MediaKind::Photo | MediaKind::Video)
            && !thumb.is_empty()
            && thumb != main
            && crate::endpoints::is_zalo_media_url(thumb);
        if has_thumb {
            upsert_object(&tx, msg_id, "thumb", thread_id, kind, thumb, ts_ms, now_ms)?;
        }
    }
    tx.commit()?;
    Ok(rows.len())
}

/// One file to copy.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct MirrorJob {
    pub msg_id: String,
    pub slot: String,
    pub kind: String,
    pub source_url: String,
    pub attempts: i64,
}

/// Pending files whose retry time has come, newest messages first.
///
/// # Errors
/// Returns an error when the query fails.
pub fn next_jobs(conn: &Connection, now_ms: i64, limit: usize) -> Result<Vec<MirrorJob>> {
    let mut stmt = conn.prepare(
        "SELECT msg_id, slot, kind, source_url, attempts FROM media_objects
         WHERE status = 'pending' AND next_attempt_at_ms <= ?1
         ORDER BY msg_ts DESC LIMIT ?2",
    )?;
    let rows = stmt.query_map(params![now_ms, limit as i64], |r| {
        Ok(MirrorJob {
            msg_id: r.get(0)?,
            slot: r.get(1)?,
            kind: r.get(2)?,
            source_url: r.get(3)?,
            attempts: r.get(4)?,
        })
    })?;
    Ok(rows.collect::<rusqlite::Result<Vec<_>>>()?)
}

/// Object key for a file: content-addressed, no file names.
pub fn object_key(uin: &str, sha256: &str, ext: &str) -> String {
    let uin = if uin.is_empty() { "_" } else { uin };
    format!(
        "accounts/{uin}/media/{}/{sha256}.{ext}",
        &sha256[..2.min(sha256.len())]
    )
}

/// File extension from the content type, else the URL path, else `bin`.
pub fn file_ext(url: &str, content_type: &str) -> String {
    let mime = content_type
        .split(';')
        .next()
        .unwrap_or_default()
        .trim()
        .to_ascii_lowercase();
    let from_mime = match mime.as_str() {
        "image/jpeg" | "image/jpg" => Some("jpg"),
        "image/png" => Some("png"),
        "image/webp" => Some("webp"),
        "image/gif" => Some("gif"),
        "image/heic" => Some("heic"),
        "video/mp4" => Some("mp4"),
        "video/quicktime" => Some("mov"),
        "video/webm" => Some("webm"),
        "audio/mp4" | "audio/x-m4a" | "audio/m4a" => Some("m4a"),
        "audio/aac" => Some("aac"),
        "audio/amr" => Some("amr"),
        "audio/mpeg" => Some("mp3"),
        "application/pdf" => Some("pdf"),
        "application/zip" => Some("zip"),
        _ => None,
    };
    if let Some(ext) = from_mime {
        return ext.to_string();
    }
    let path = url.split(['?', '#']).next().unwrap_or_default();
    let last = path.rsplit('/').next().unwrap_or_default();
    match last.rsplit_once('.') {
        Some((stem, ext))
            if !stem.is_empty()
                && (1..=5).contains(&ext.len())
                && ext.bytes().all(|b| b.is_ascii_alphanumeric()) =>
        {
            ext.to_ascii_lowercase()
        }
        _ => "bin".to_string(),
    }
}

/// How downloading from the Zalo CDN ended.
#[derive(Debug)]
pub enum Fetched {
    Ok {
        bytes: Vec<u8>,
        content_type: String,
    },
    /// The link is dead (403/404/410 or an expired-photo placeholder).
    Dead,
    TooLarge,
    /// Worth retrying later.
    Retry(String),
}

/// Download `url` with `http`, refusing more than `max_bytes`.
pub async fn download_capped(
    http: &reqwest::Client,
    url: &str,
    max_bytes: u64,
    photo: bool,
) -> Fetched {
    let resp = match http
        .get(url)
        .timeout(std::time::Duration::from_secs(300))
        .send()
        .await
    {
        Ok(r) => r,
        Err(e) => {
            return Fetched::Retry(
                if e.is_timeout() {
                    "hết thời gian chờ"
                } else {
                    "lỗi mạng"
                }
                .into(),
            )
        }
    };
    let status = resp.status().as_u16();
    if matches!(status, 403 | 404 | 410) {
        return Fetched::Dead;
    }
    if !resp.status().is_success() {
        return Fetched::Retry(format!("Zalo trả HTTP {status}"));
    }
    if resp.content_length().is_some_and(|n| n > max_bytes) {
        return Fetched::TooLarge;
    }
    let content_type = resp
        .headers()
        .get(reqwest::header::CONTENT_TYPE)
        .and_then(|v| v.to_str().ok())
        .unwrap_or_default()
        .to_string();
    let mut resp = resp;
    let mut bytes = Vec::new();
    loop {
        match resp.chunk().await {
            Ok(Some(chunk)) => {
                bytes.extend_from_slice(&chunk);
                if bytes.len() as u64 > max_bytes {
                    return Fetched::TooLarge;
                }
            }
            Ok(None) => break,
            Err(_) => return Fetched::Retry("đứt kết nối khi tải".into()),
        }
    }
    if (photo || content_type.starts_with("image/")) && is_expired_placeholder(&bytes) {
        return Fetched::Dead;
    }
    Fetched::Ok {
        bytes,
        content_type,
    }
}

/// The stored blob for a URL that was mirrored: (object_key, sha256, mime).
///
/// # Errors
/// Returns an error when the query fails.
pub fn lookup_blob(conn: &Connection, url: &str) -> Result<Option<(String, String, String)>> {
    Ok(conn
        .query_row(
            "SELECT b.object_key, b.sha256, b.mime FROM media_objects o
             JOIN media_blobs b ON b.sha256 = o.sha256
             WHERE o.url_hash = ?1 AND o.status = 'uploaded' LIMIT 1",
            params![sha256_hex(url.as_bytes())],
            |r| Ok((r.get(0)?, r.get(1)?, r.get(2)?)),
        )
        .optional()?)
}

/// Remember that Zalo no longer serves `url`.
///
/// # Errors
/// Returns an error when the update fails.
pub fn mark_zalo_dead(conn: &Connection, url: &str, now_ms: i64) -> Result<()> {
    conn.execute(
        "UPDATE media_objects SET zalo_dead_at_ms = ?2 WHERE url_hash = ?1 AND zalo_dead_at_ms IS NULL",
        params![sha256_hex(url.as_bytes()), now_ms],
    )?;
    Ok(())
}

fn finish_job(
    conn: &Connection,
    job: &MirrorJob,
    status: &str,
    sha: Option<&str>,
    error: &str,
    now_ms: i64,
) -> Result<()> {
    conn.execute(
        "UPDATE media_objects SET status = ?3, sha256 = COALESCE(?4, sha256), last_error = ?5,
             updated_at_ms = ?6,
             zalo_dead_at_ms = CASE WHEN ?3 = 'gone' THEN ?6 ELSE zalo_dead_at_ms END
         WHERE msg_id = ?1 AND slot = ?2",
        params![job.msg_id, job.slot, status, sha, error, now_ms],
    )?;
    Ok(())
}

fn retry_job(conn: &Connection, job: &MirrorJob, error: &str, now_ms: i64) -> Result<()> {
    let attempts = job.attempts + 1;
    if attempts >= MAX_ATTEMPTS {
        return finish_job(conn, job, "failed", None, error, now_ms);
    }
    let backoff = (30_000i64 << attempts.min(20)).min(MAX_BACKOFF_MS);
    conn.execute(
        "UPDATE media_objects SET attempts = ?3, next_attempt_at_ms = ?4, last_error = ?5,
             updated_at_ms = ?6 WHERE msg_id = ?1 AND slot = ?2",
        params![
            job.msg_id,
            job.slot,
            attempts,
            now_ms + backoff,
            error,
            now_ms
        ],
    )?;
    Ok(())
}

/// Counts shown in Settings.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct MirrorStats {
    pub queued: i64,
    pub pending: i64,
    pub uploaded: i64,
    pub gone: i64,
    pub failed: i64,
    pub stored_bytes: i64,
}

/// Current mirror counters of one account database.
///
/// # Errors
/// Returns an error when a query fails.
pub fn stats(conn: &Connection) -> Result<MirrorStats> {
    let count = |sql: &str| -> rusqlite::Result<i64> { conn.query_row(sql, [], |r| r.get(0)) };
    let by_status = |s: &str| -> rusqlite::Result<i64> {
        conn.query_row(
            "SELECT COUNT(*) FROM media_objects WHERE status = ?1",
            params![s],
            |r| r.get(0),
        )
    };
    Ok(MirrorStats {
        queued: count("SELECT COUNT(*) FROM media_mirror_queue")?,
        pending: by_status("pending")?,
        uploaded: by_status("uploaded")?,
        gone: by_status("gone")?,
        failed: by_status("failed")?,
        stored_bytes: count("SELECT COALESCE(SUM(bytes), 0) FROM media_blobs")?,
    })
}

/// Put `failed` files back in the queue.
///
/// # Errors
/// Returns an error when the update fails.
pub fn retry_failed(conn: &Connection) -> Result<usize> {
    Ok(conn.execute(
        "UPDATE media_objects SET status = 'pending', attempts = 0, next_attempt_at_ms = 0
         WHERE status = 'failed'",
        [],
    )?)
}

/// What one mirror tick did.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct MirrorTickOutcome {
    pub uploaded: usize,
    pub stats: MirrorStats,
    /// Set when e2 rejected the key or bucket; mirroring should pause until settings change.
    pub paused: Option<String>,
}

fn log_db<T>(result: Result<T>) {
    if let Err(e) = result {
        crate::logger::log_error("cloud.mirror.db", &e.to_string());
    }
}

async fn blocking<T: Send + 'static>(f: impl FnOnce() -> Result<T> + Send + 'static) -> Result<T> {
    tokio::task::spawn_blocking(f)
        .await
        .map_err(|_| anyhow::anyhow!("database task panicked"))?
}

async fn with_db<T: Send + 'static>(
    db: &str,
    f: impl FnOnce(&Connection) -> Result<T> + Send + 'static,
) -> Result<T> {
    let db = db.to_string();
    blocking(move || {
        let store = crate::store::MessageStore::open(&db)?;
        f(store.connection())
    })
    .await
}

async fn upload_one(
    db: &str,
    uin: &str,
    s3: &S3Client,
    http: &reqwest::Client,
    job: &MirrorJob,
    max_bytes: u64,
    now_ms: i64,
) -> Result<bool, S3Error> {
    let fetched = download_capped(http, &job.source_url, max_bytes, job.kind == "photo").await;
    let job_c = job.clone();
    let (bytes, content_type) = match fetched {
        Fetched::Ok {
            bytes,
            content_type,
        } => (bytes, content_type),
        Fetched::Dead => {
            log_db(
                with_db(db, move |c| {
                    finish_job(c, &job_c, "gone", None, "link Zalo đã hết hạn", now_ms)
                })
                .await,
            );
            return Ok(false);
        }
        Fetched::TooLarge => {
            log_db(
                with_db(db, move |c| {
                    finish_job(c, &job_c, "skipped", None, "tệp quá lớn", now_ms)
                })
                .await,
            );
            return Ok(false);
        }
        Fetched::Retry(e) => {
            log_db(with_db(db, move |c| retry_job(c, &job_c, &e, now_ms)).await);
            return Ok(false);
        }
    };
    let sha = sha256_hex(&bytes);
    let sha_c = sha.clone();
    let known: Option<String> = with_db(db, move |c| {
        Ok(c.query_row(
            "SELECT object_key FROM media_blobs WHERE sha256 = ?1",
            params![sha_c],
            |r| r.get(0),
        )
        .optional()?)
    })
    .await
    .unwrap_or(None);
    if known.is_none() {
        let key = object_key(uin, &sha, &file_ext(&job.source_url, &content_type));
        let len = bytes.len() as i64;
        let mime = if content_type.is_empty() {
            "application/octet-stream".to_string()
        } else {
            content_type.clone()
        };
        let exists = match s3.head_object(&key).await {
            Ok(found) => found.is_some(),
            Err(e) if e.is_transient() => {
                let job_c = job.clone();
                let text = e.to_string();
                log_db(with_db(db, move |c| retry_job(c, &job_c, &text, now_ms)).await);
                return Ok(false);
            }
            Err(e) => return Err(e),
        };
        if !exists {
            if let Err(e) = s3.put_object(&key, bytes::Bytes::from(bytes), &mime).await {
                if !e.is_transient() && !matches!(e, S3Error::TooLarge) {
                    return Err(e);
                }
                let job_c = job.clone();
                let text = e.to_string();
                log_db(with_db(db, move |c| retry_job(c, &job_c, &text, now_ms)).await);
                return Ok(false);
            }
        }
        let (sha_c, key_c, mime_c) = (sha.clone(), key.clone(), mime.clone());
        log_db(
            with_db(db, move |c| {
                c.execute(
                "INSERT OR IGNORE INTO media_blobs (sha256, object_key, bytes, mime, uploaded_at_ms)
                 VALUES (?1, ?2, ?3, ?4, ?5)",
                params![sha_c, key_c, len, mime_c, now_ms],
            )?;
                Ok(())
            })
            .await,
        );
    }
    let job_c = job.clone();
    log_db(
        with_db(db, move |c| {
            finish_job(c, &job_c, "uploaded", Some(&sha), "", now_ms)
        })
        .await,
    );
    Ok(true)
}

/// One mirror pass for an account: queue → rows → copies on e2.
pub async fn run_mirror_tick(
    db_path: String,
    uin: String,
    cfg: CloudConfig,
    s3: Arc<S3Client>,
    http: reqwest::Client,
    now_ms: i64,
) -> MirrorTickOutcome {
    let mut outcome = MirrorTickOutcome::default();
    let mirror_cfg = cfg.mirror.clone();
    let prepared = with_db(&db_path, move |c| {
        set_enqueue(c, true, mirror_cfg.backfill)?;
        expand_queue(c, &mirror_cfg, QUEUE_BATCH, now_ms)?;
        next_jobs(c, now_ms, UPLOADS_PER_TICK)
    })
    .await;
    let jobs = match prepared {
        Ok(j) => j,
        Err(e) => {
            crate::logger::log_error("cloud.mirror.prepare", &e.to_string());
            Vec::new()
        }
    };
    let max_bytes = u64::from(cfg.mirror.max_file_mb.max(1)) * 1024 * 1024;
    for job in &jobs {
        match upload_one(&db_path, &uin, &s3, &http, job, max_bytes, now_ms).await {
            Ok(true) => outcome.uploaded += 1,
            Ok(false) => {}
            Err(e) => {
                outcome.paused = Some(format!("Đã tạm dừng chép lên e2: {e}"));
                break;
            }
        }
    }
    outcome.stats = with_db(&db_path, stats).await.unwrap_or_default();
    outcome
}

/// Read a mirrored copy of `url` from e2 for the active account, checking its SHA-256.
/// Also records that Zalo no longer serves the URL.
pub async fn fetch_from_mirror(url: String) -> Option<(Vec<u8>, String)> {
    let uin = crate::account_manager::active_uin();
    if uin.is_empty() || !(url.starts_with("http://") || url.starts_with("https://")) {
        return None;
    }
    let db = crate::store::db_path_for_account(&uin);
    let now = crate::ai_tasks::now_ms();
    let found = blocking(move || {
        let store = crate::store::MessageStore::open(&db)?;
        let blob = lookup_blob(store.connection(), &url)?;
        if blob.is_some() {
            mark_zalo_dead(store.connection(), &url, now)?;
        }
        let Some(blob) = blob else {
            return Ok(None);
        };
        let cfg = CloudConfig::load_from(std::path::Path::new(super::config::CONFIG_FILE));
        let client = cfg.client(crate::secrets::default_store())?;
        Ok(Some((blob, client)))
    })
    .await
    .ok()
    .flatten()?;
    let ((key, sha, mime), client) = found;
    let bytes = client.get_object(&key).await.ok()?;
    if sha256_hex(&bytes) != sha {
        crate::logger::log_error("cloud.mirror.fetch", "sha256 mismatch on mirrored object");
        return None;
    }
    Some((bytes.to_vec(), mime))
}

/// GET `url` from Zalo; when that fails or yields an expired placeholder, use the e2 copy.
///
/// # Errors
/// Returns the Zalo error (Vietnamese) when no mirrored copy exists either.
pub async fn fetch_or_mirror(
    http: &reqwest::Client,
    url: &str,
) -> Result<(Vec<u8>, String), String> {
    let direct = async {
        let resp = http
            .get(url)
            .send()
            .await
            .map_err(|e| format!("Không thể tải tập tin: {e}"))?;
        if !resp.status().is_success() {
            return Err(format!("Máy chủ trả về mã HTTP {}", resp.status()));
        }
        let content_type = resp
            .headers()
            .get(reqwest::header::CONTENT_TYPE)
            .and_then(|v| v.to_str().ok())
            .unwrap_or_default()
            .to_string();
        let bytes = resp
            .bytes()
            .await
            .map_err(|e| format!("Lỗi đọc dữ liệu tập tin: {e}"))?;
        if content_type.starts_with("image/") && is_expired_placeholder(&bytes) {
            return Err("Tệp đã hết hạn trên Zalo".to_string());
        }
        Ok((bytes.to_vec(), content_type))
    }
    .await;
    match direct {
        Ok(v) => Ok(v),
        Err(e) => fetch_from_mirror(url.to_string()).await.ok_or(e),
    }
}
