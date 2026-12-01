//! Encrypted message-database backups on IDrive e2 (ADR 0008).
//!
//! File format v1: `IALOBAK1` ‖ u32-LE header length ‖ header JSON ‖ chunks. Each chunk is
//! u32-LE ciphertext length ‖ AES-256-GCM(data key, nonce prefix ‖ u32-BE counter) over at
//! most `chunk_size` bytes of the zstd-compressed `VACUUM INTO` snapshot, with AAD =
//! SHA-256(header) ‖ counter ‖ last-chunk flag, so reordering, truncation or header edits
//! fail. Each backup has its own data key, wrapped with the master key kept in the OS
//! credential store; the recovery key is the master key in Crockford base32 with a checksum.

use aes_gcm::aead::{Aead, KeyInit, Payload};
use aes_gcm::{Aes256Gcm, Nonce};
use anyhow::{anyhow, bail, Context, Result};
use serde::{Deserialize, Serialize};
use sha2::{Digest, Sha256};
use zeroize::Zeroizing;

use super::s3::{ObjectInfo, S3Client};
use super::sigv4::hex;
use crate::secrets::{SecretRef, SecretStore};

/// File magic and format version.
pub const MAGIC: &[u8; 8] = b"IALOBAK1";
/// Plaintext bytes per encrypted chunk.
pub const CHUNK_SIZE: usize = 4 * 1024 * 1024;
/// Credential-store entry holding the recovery key text.
pub const MASTER_KEY: SecretRef = SecretRef {
    service: "i-alo",
    account: "backup-master-key",
};
/// Object name suffix of backups.
pub const EXTENSION: &str = ".ialobak";

const WRAP_AAD: &[u8] = b"i-alo backup key wrap v1";
const CROCKFORD: &[u8; 32] = b"0123456789ABCDEFGHJKMNPQRSTVWXYZ";
const MAX_HEADER: usize = 16 * 1024;

/// 256-bit key that is zeroized on drop.
pub type Key32 = Zeroizing<[u8; 32]>;

/// Who and what a backup contains, stored in its authenticated header.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct BackupMeta {
    pub schema_version: i64,
    pub created_at_ms: i64,
    pub uin: String,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
struct Header {
    version: u32,
    meta: BackupMeta,
    key_fingerprint: String,
    wrap_nonce: String,
    wrapped_key: String,
    nonce_prefix: String,
    chunk_size: u32,
    compression: String,
}

fn random<const N: usize>() -> Result<[u8; N]> {
    let mut buf = [0u8; N];
    getrandom::fill(&mut buf).map_err(|e| anyhow!("CSPRNG failed: {e}"))?;
    Ok(buf)
}

fn unhex(text: &str) -> Result<Vec<u8>> {
    if text.len() % 2 != 0 {
        bail!("hex length");
    }
    (0..text.len())
        .step_by(2)
        .map(|i| u8::from_str_radix(&text[i..i + 2], 16).map_err(|_| anyhow!("hex digit")))
        .collect()
}

/// Short public identifier of a master key (never reveals the key).
pub fn key_fingerprint(master: &[u8; 32]) -> String {
    let mut h = Sha256::new();
    h.update(b"i-alo backup key fingerprint");
    h.update(master);
    hex(&h.finalize())[..16].to_string()
}

/// A new random master key.
///
/// # Errors
/// Returns an error when the OS random source fails.
pub fn generate_master_key() -> Result<Key32> {
    Ok(Zeroizing::new(random::<32>()?))
}

/// Recovery key text: key ‖ 2-byte checksum in Crockford base32, groups of five.
pub fn encode_recovery_key(master: &[u8; 32]) -> Zeroizing<String> {
    let mut bytes = Zeroizing::new(master.to_vec());
    bytes.extend_from_slice(&Sha256::digest(master)[..2]);
    let mut out = Zeroizing::new(String::new());
    let (mut acc, mut bits) = (0u32, 0u32);
    let mut chars = 0usize;
    let mut push = |c: u8, out: &mut String| {
        if chars > 0 && chars % 5 == 0 {
            out.push('-');
        }
        out.push(c as char);
        chars += 1;
    };
    for b in bytes.iter() {
        acc = (acc << 8) | u32::from(*b);
        bits += 8;
        while bits >= 5 {
            bits -= 5;
            push(CROCKFORD[((acc >> bits) & 31) as usize], &mut out);
        }
        acc &= (1 << bits) - 1;
    }
    if bits > 0 {
        push(CROCKFORD[((acc << (5 - bits)) & 31) as usize], &mut out);
    }
    out
}

/// Parse a recovery key typed by the user (case, dashes, spaces, I/L/O mix-ups tolerated).
///
/// # Errors
/// Returns a Vietnamese message when the text has a wrong length, an invalid character or a
/// checksum mismatch.
pub fn decode_recovery_key(text: &str) -> Result<Key32, String> {
    let mut acc = 0u32;
    let mut bits = 0u32;
    let mut bytes = Zeroizing::new(Vec::with_capacity(34));
    for c in text
        .chars()
        .filter(|c| !matches!(c, '-' | ' ' | '\t' | '\n' | '\r'))
    {
        let c = match c.to_ascii_uppercase() {
            'I' | 'L' => '1',
            'O' => '0',
            other => other,
        };
        let v = CROCKFORD
            .iter()
            .position(|x| *x as char == c)
            .ok_or("Khoá khôi phục có ký tự không hợp lệ")? as u32;
        acc = (acc << 5) | v;
        bits += 5;
        if bits >= 8 {
            bits -= 8;
            bytes.push(((acc >> bits) & 0xff) as u8);
            acc &= (1 << bits) - 1;
        }
    }
    if bytes.len() != 34 {
        return Err("Khoá khôi phục không đúng độ dài".into());
    }
    let mut key = Zeroizing::new([0u8; 32]);
    key.copy_from_slice(&bytes[..32]);
    if Sha256::digest(&key[..])[..2] != bytes[32..34] {
        return Err("Khoá khôi phục sai (checksum không khớp)".into());
    }
    Ok(key)
}

/// Master key from the credential store, if one was created.
///
/// # Errors
/// Returns an error when the store fails or holds a corrupted key.
pub fn load_master_key(store: &dyn SecretStore) -> Result<Option<Key32>> {
    match store.get(MASTER_KEY)? {
        Some(text) => Ok(Some(decode_recovery_key(&text).map_err(|e| anyhow!(e))?)),
        None => Ok(None),
    }
}

/// Save the master key (as its recovery-key text) in the credential store.
///
/// # Errors
/// Returns an error when the store rejects the write.
pub fn save_master_key(store: &dyn SecretStore, master: &[u8; 32]) -> Result<()> {
    store.set(MASTER_KEY, &encode_recovery_key(master))
}

fn nonce_for(prefix: &[u8], counter: u32) -> [u8; 12] {
    let mut n = [0u8; 12];
    n[..8].copy_from_slice(&prefix[..8]);
    n[8..].copy_from_slice(&counter.to_be_bytes());
    n
}

fn chunk_aad(header_hash: &[u8], counter: u32, last: bool) -> Vec<u8> {
    let mut aad = header_hash.to_vec();
    aad.extend_from_slice(&counter.to_be_bytes());
    aad.push(u8::from(last));
    aad
}

/// Encrypt `plaintext` (already compressed) into the backup format.
///
/// # Errors
/// Returns an error when randomness or encryption fails.
pub fn seal(
    plaintext: &[u8],
    master: &[u8; 32],
    meta: BackupMeta,
    chunk_size: usize,
) -> Result<Vec<u8>> {
    let chunk_size = chunk_size.max(1);
    let data_key: Key32 = Zeroizing::new(random::<32>()?);
    let wrap_nonce = random::<12>()?;
    let nonce_prefix = random::<8>()?;
    let wrapper = Aes256Gcm::new_from_slice(master).map_err(|_| anyhow!("master key length"))?;
    let wrapped = wrapper
        .encrypt(
            Nonce::from_slice(&wrap_nonce),
            Payload {
                msg: &data_key[..],
                aad: WRAP_AAD,
            },
        )
        .map_err(|_| anyhow!("key wrap failed"))?;
    let header = serde_json::to_vec(&Header {
        version: 1,
        meta,
        key_fingerprint: key_fingerprint(master),
        wrap_nonce: hex(&wrap_nonce),
        wrapped_key: hex(&wrapped),
        nonce_prefix: hex(&nonce_prefix),
        chunk_size: chunk_size as u32,
        compression: "zstd".into(),
    })?;
    let header_hash = Sha256::digest(&header);
    let cipher =
        Aes256Gcm::new_from_slice(&data_key[..]).map_err(|_| anyhow!("data key length"))?;
    let mut out =
        Vec::with_capacity(plaintext.len() + plaintext.len() / chunk_size * 20 + 64 + header.len());
    out.extend_from_slice(MAGIC);
    out.extend_from_slice(&(header.len() as u32).to_le_bytes());
    out.extend_from_slice(&header);
    let chunks: Vec<&[u8]> = if plaintext.is_empty() {
        vec![&[][..]]
    } else {
        plaintext.chunks(chunk_size).collect()
    };
    let last_index = chunks.len() - 1;
    for (i, chunk) in chunks.iter().enumerate() {
        let counter = u32::try_from(i).context("backup too large")?;
        let ct = cipher
            .encrypt(
                Nonce::from_slice(&nonce_for(&nonce_prefix, counter)),
                Payload {
                    msg: chunk,
                    aad: &chunk_aad(&header_hash, counter, i == last_index),
                },
            )
            .map_err(|_| anyhow!("chunk encryption failed"))?;
        out.extend_from_slice(&(ct.len() as u32).to_le_bytes());
        out.extend_from_slice(&ct);
    }
    Ok(out)
}

fn read_u32(blob: &[u8], at: usize) -> Result<u32> {
    let bytes = blob
        .get(at..at + 4)
        .ok_or_else(|| anyhow!("Bản sao lưu bị cắt cụt"))?;
    Ok(u32::from_le_bytes([bytes[0], bytes[1], bytes[2], bytes[3]]))
}

/// Header metadata of a backup without decrypting it.
///
/// # Errors
/// Returns an error for a foreign or damaged file.
pub fn peek_meta(blob: &[u8]) -> Result<(BackupMeta, String)> {
    let header = parse_header(blob)?.0;
    Ok((header.meta, header.key_fingerprint))
}

fn parse_header(blob: &[u8]) -> Result<(Header, &[u8], usize)> {
    if blob.len() < 12 || &blob[..8] != MAGIC {
        bail!("Không phải tệp sao lưu i-alo");
    }
    let len = read_u32(blob, 8)? as usize;
    if len > MAX_HEADER {
        bail!("Header sao lưu quá lớn");
    }
    let raw = blob
        .get(12..12 + len)
        .ok_or_else(|| anyhow!("Bản sao lưu bị cắt cụt"))?;
    let header: Header = serde_json::from_slice(raw).context("Header sao lưu hỏng")?;
    if header.version != 1 {
        bail!("Phiên bản sao lưu {} chưa được hỗ trợ", header.version);
    }
    Ok((header, raw, 12 + len))
}

/// Decrypt a backup made by [`seal`].
///
/// # Errors
/// Returns a Vietnamese error for a wrong key, any modified byte, or a truncated file.
pub fn open(blob: &[u8], master: &[u8; 32]) -> Result<(BackupMeta, Zeroizing<Vec<u8>>)> {
    let (header, raw_header, mut pos) = parse_header(blob)?;
    if header.key_fingerprint != key_fingerprint(master) {
        bail!("Bản sao lưu được mã hoá bằng khoá khác");
    }
    let wrapper = Aes256Gcm::new_from_slice(master).map_err(|_| anyhow!("master key length"))?;
    let data_key = Zeroizing::new(
        wrapper
            .decrypt(
                Nonce::from_slice(&unhex(&header.wrap_nonce)?),
                Payload {
                    msg: &unhex(&header.wrapped_key)?,
                    aad: WRAP_AAD,
                },
            )
            .map_err(|_| anyhow!("Không mở được khoá dữ liệu của bản sao lưu"))?,
    );
    let prefix = unhex(&header.nonce_prefix)?;
    if prefix.len() != 8 || data_key.len() != 32 {
        bail!("Header sao lưu hỏng");
    }
    let header_hash = Sha256::digest(raw_header);
    let cipher =
        Aes256Gcm::new_from_slice(&data_key[..]).map_err(|_| anyhow!("data key length"))?;
    let mut out = Zeroizing::new(Vec::new());
    let mut counter = 0u32;
    loop {
        let len = read_u32(blob, pos)? as usize;
        let ct = blob
            .get(pos + 4..pos + 4 + len)
            .ok_or_else(|| anyhow!("Bản sao lưu bị cắt cụt"))?;
        pos += 4 + len;
        let last = pos == blob.len();
        let plain = cipher
            .decrypt(
                Nonce::from_slice(&nonce_for(&prefix, counter)),
                Payload {
                    msg: ct,
                    aad: &chunk_aad(&header_hash, counter, last),
                },
            )
            .map_err(|_| anyhow!("Bản sao lưu bị sửa hoặc cắt cụt (khúc {counter})"))?;
        out.extend_from_slice(&plain);
        if last {
            break;
        }
        counter = counter
            .checked_add(1)
            .ok_or_else(|| anyhow!("too many chunks"))?;
    }
    Ok((header.meta, out))
}

/// Consistent copy of `db_path` via `VACUUM INTO`, read into memory; the temp file is
/// removed whatever happens.
///
/// # Errors
/// Returns an error when SQLite or the file system fails.
pub fn snapshot_db(db_path: &str) -> Result<(Zeroizing<Vec<u8>>, i64)> {
    let tmp = std::env::temp_dir().join(format!(
        "i-alo-backup-{}-{}.db",
        std::process::id(),
        hex(&random::<6>()?)
    ));
    let result = (|| -> Result<(Zeroizing<Vec<u8>>, i64)> {
        let conn = rusqlite::Connection::open(db_path)?;
        let version = crate::store::schema_version(&conn)?;
        conn.execute(
            "VACUUM INTO ?1",
            rusqlite::params![tmp.to_string_lossy().to_string()],
        )?;
        drop(conn);
        Ok((Zeroizing::new(std::fs::read(&tmp)?), version))
    })();
    if tmp.exists() {
        std::fs::remove_file(&tmp).ok();
    }
    result
}

fn device_tag() -> String {
    let name = std::env::var("COMPUTERNAME")
        .or_else(|_| std::env::var("HOSTNAME"))
        .unwrap_or_default();
    hex(&Sha256::digest(name.as_bytes()))[..8].to_string()
}

/// Object key of a new backup for `uin`.
pub fn backup_key(uin: &str, now_ms: i64) -> String {
    let stamp = chrono::DateTime::from_timestamp_millis(now_ms)
        .map(|d| d.format("%Y%m%dT%H%M%SZ").to_string())
        .unwrap_or_default();
    format!("{}{stamp}-{}{EXTENSION}", backup_prefix(uin), device_tag())
}

/// Prefix of all backups of `uin`.
pub fn backup_prefix(uin: &str) -> String {
    format!(
        "accounts/{}/backups/",
        if uin.is_empty() { "_" } else { uin }
    )
}

/// Snapshot, compress and encrypt one account database.
///
/// # Errors
/// Returns an error when snapshotting, compression or encryption fails.
pub fn build_backup(db_path: &str, uin: &str, master: &[u8; 32], now_ms: i64) -> Result<Vec<u8>> {
    let (db, schema_version) = snapshot_db(db_path)?;
    let compressed = Zeroizing::new(zstd::encode_all(&db[..], 10)?);
    seal(
        &compressed,
        master,
        BackupMeta {
            schema_version,
            created_at_ms: now_ms,
            uin: uin.to_string(),
        },
        CHUNK_SIZE,
    )
}

/// Upload a sealed backup and delete the oldest ones beyond `keep`.
///
/// # Errors
/// Returns a Vietnamese error when e2 rejects the upload.
pub async fn upload_and_rotate(
    client: &S3Client,
    uin: &str,
    sealed: Vec<u8>,
    keep: u32,
    now_ms: i64,
) -> Result<String> {
    let key = backup_key(uin, now_ms);
    client
        .put_object(&key, bytes::Bytes::from(sealed), "application/octet-stream")
        .await
        .map_err(|e| anyhow!("{e}"))?;
    let mut existing = list_backups(client, uin).await?;
    existing.sort_by(|a, b| b.key.cmp(&a.key));
    for old in existing.iter().skip(keep.max(1) as usize) {
        if let Err(e) = client.delete_object(&old.key).await {
            crate::logger::log_error("cloud.backup.rotate", &e.to_string());
        }
    }
    Ok(key)
}

/// Backups of `uin` on e2, newest first.
///
/// # Errors
/// Returns a Vietnamese error when listing fails.
pub async fn list_backups(client: &S3Client, uin: &str) -> Result<Vec<ObjectInfo>> {
    let mut items: Vec<ObjectInfo> = client
        .list_objects(&backup_prefix(uin), 1000)
        .await
        .map_err(|e| anyhow!("{e}"))?
        .into_iter()
        .filter(|o| o.key.ends_with(EXTENSION))
        .collect();
    items.sort_by(|a, b| b.key.cmp(&a.key));
    Ok(items)
}

/// Decrypt a downloaded backup, verify it, and merge its messages into `dst_db_path`.
///
/// # Errors
/// Returns a Vietnamese error for a wrong key, a damaged file, a database that fails
/// `integrity_check`, or one written by a newer i-alo.
pub fn restore_into(
    blob: &[u8],
    master: &[u8; 32],
    dst_db_path: &str,
) -> Result<crate::store::ImportReport> {
    let (_, compressed) = open(blob, master)?;
    let db =
        Zeroizing::new(zstd::decode_all(&compressed[..]).context("Giải nén bản sao lưu thất bại")?);
    let tmp = std::env::temp_dir().join(format!(
        "i-alo-restore-{}-{}.db",
        std::process::id(),
        hex(&random::<6>()?)
    ));
    let result = (|| -> Result<crate::store::ImportReport> {
        std::fs::write(&tmp, &db[..])?;
        {
            let conn = rusqlite::Connection::open(&tmp)?;
            let check: String = conn.query_row("PRAGMA integrity_check", [], |r| r.get(0))?;
            if check != "ok" {
                bail!("Bản sao lưu không vượt qua kiểm tra toàn vẹn");
            }
            crate::store::ensure_supported_schema(crate::store::schema_version(&conn)?)?;
        }
        crate::store::import_history_from_path(&tmp, dst_db_path)
    })();
    if tmp.exists() {
        std::fs::remove_file(&tmp).ok();
    }
    result
}

/// `count:max_ts` of messages; a backup is skipped when this did not change.
///
/// # Errors
/// Returns an error when the query fails.
pub fn change_marker(conn: &rusqlite::Connection) -> Result<String> {
    Ok(conn.query_row(
        "SELECT COUNT(*) || ':' || COALESCE(MAX(ts), 0) FROM messages",
        [],
        |r| r.get(0),
    )?)
}

/// Read one `cloud_state` value.
///
/// # Errors
/// Returns an error when the query fails.
pub fn state_get(conn: &rusqlite::Connection, key: &str) -> Result<Option<String>> {
    use rusqlite::OptionalExtension;
    Ok(conn
        .query_row(
            "SELECT value FROM cloud_state WHERE key = ?1",
            rusqlite::params![key],
            |r| r.get(0),
        )
        .optional()?)
}

/// Write one `cloud_state` value.
///
/// # Errors
/// Returns an error when the write fails.
pub fn state_set(conn: &rusqlite::Connection, key: &str, value: &str) -> Result<()> {
    conn.execute(
        "INSERT INTO cloud_state (key, value) VALUES (?1, ?2)
         ON CONFLICT(key) DO UPDATE SET value = ?2",
        rusqlite::params![key, value],
    )?;
    Ok(())
}

/// Whether a scheduled backup should run: enabled interval elapsed and messages changed.
pub fn backup_due(
    last_at_ms: Option<i64>,
    last_marker: Option<&str>,
    marker: &str,
    interval_hours: u32,
    now_ms: i64,
) -> bool {
    let interval = i64::from(interval_hours.max(1)) * 3_600_000;
    let elapsed = last_at_ms.is_none_or(|t| now_ms - t >= interval);
    elapsed && last_marker != Some(marker)
}
