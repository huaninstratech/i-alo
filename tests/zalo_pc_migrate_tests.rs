//! Synthetic integration tests for Zalo PC database discovery, LevelDB `dkey` recovery,
//! SQLCipher v4 + WAL decryption, idempotent migration, `LoginInfo::dkey` persistence,
//! and cloud history cold-storage pagination.

use std::collections::BTreeMap;
use std::io::{Read, Write};
use std::net::TcpListener;
use std::path::{Path, PathBuf};
use std::sync::atomic::AtomicBool;

use aes::cipher::{block_padding::NoPadding, BlockEncryptMut, KeyIvInit};
use rusqlite::Connection;
use serde_json::json;

use zalo_rust::chat::{self, Thread};
use zalo_rust::history_sync;
use zalo_rust::login;
use zalo_rust::session::{LoginInfo, Session};
use zalo_rust::store::{self, MessageStore};
use zalo_rust::zalo_pc_migrate::{
    decode_zalo_row_payload, decrypt_sqlcipher_v4_with_wal, extract_zalo_ecrp_slots,
    import_zalo_pc_account_with_progress, parse_ldb_kv_entries, recover_keys_from_slots,
    scan_zalo_pc_path, snappy_decompress,
};

type Aes256CbcEnc = cbc::Encryptor<aes::Aes256>;

struct TempDirGuard(PathBuf);

impl TempDirGuard {
    fn new(prefix: &str) -> Self {
        let dir = std::env::temp_dir().join(format!(
            "ialo_test_{prefix}_{}_{}",
            std::process::id(),
            zalo_rust::param_cipher::random_hex(4)
        ));
        std::fs::create_dir_all(&dir).unwrap();
        Self(dir)
    }

    fn path(&self) -> &Path {
        &self.0
    }
}

impl Drop for TempDirGuard {
    fn drop(&mut self) {
        let _ = std::fs::remove_dir_all(&self.0);
    }
}

fn push_varint(out: &mut Vec<u8>, mut val: usize) {
    loop {
        let mut b = (val & 0x7f) as u8;
        val >>= 7;
        if val != 0 {
            b |= 0x80;
        }
        out.push(b);
        if val == 0 {
            break;
        }
    }
}

/// Encode raw literal + optional repeat pattern as a Snappy block for SSTable testing.
fn encode_snappy_literals_and_copy(raw: &[u8]) -> Vec<u8> {
    let mut out = Vec::new();
    push_varint(&mut out, raw.len());
    let mut pos = 0usize;
    while pos < raw.len() {
        let chunk = (raw.len() - pos).min(60);
        out.push(((chunk - 1) as u8) << 2);
        out.extend_from_slice(&raw[pos..pos + chunk]);
        pos += chunk;
    }
    out
}

fn encode_leveldb_block(entries: &[(Vec<u8>, Vec<u8>)]) -> Vec<u8> {
    let mut blk = Vec::new();
    for (k, v) in entries {
        push_varint(&mut blk, 0);
        push_varint(&mut blk, k.len());
        push_varint(&mut blk, v.len());
        blk.extend_from_slice(k);
        blk.extend_from_slice(v);
    }
    blk.extend_from_slice(&0u32.to_le_bytes());
    blk.extend_from_slice(&1u32.to_le_bytes());
    blk
}

fn build_synthetic_ldb(entries: &[(Vec<u8>, Vec<u8>)], compress_snappy: bool) -> Vec<u8> {
    let mut internal_entries: Vec<(Vec<u8>, Vec<u8>)> = entries
        .iter()
        .enumerate()
        .map(|(i, (k, v))| {
            let mut ik = k.clone();
            let trailer = ((i as u64 + 1) << 8) | 1u64;
            ik.extend_from_slice(&trailer.to_le_bytes());
            (ik, v.clone())
        })
        .collect();
    internal_entries.sort_by(|a, b| a.0.cmp(&b.0));

    let raw_data_blk = encode_leveldb_block(&internal_entries);
    let (data_payload, btype) = if compress_snappy {
        (encode_snappy_literals_and_copy(&raw_data_blk), 1u8)
    } else {
        (raw_data_blk, 0u8)
    };

    let mut file = Vec::new();
    let data_off = 0usize;
    let data_sz = data_payload.len();
    file.extend_from_slice(&data_payload);
    file.push(btype);
    file.extend_from_slice(&0u32.to_le_bytes());

    let meta_off = file.len();
    let meta_blk = encode_leveldb_block(&[]);
    let meta_sz = meta_blk.len();
    file.extend_from_slice(&meta_blk);
    file.push(0u8);
    file.extend_from_slice(&0u32.to_le_bytes());

    let mut handle = Vec::new();
    push_varint(&mut handle, data_off);
    push_varint(&mut handle, data_sz);
    let last_key = internal_entries
        .last()
        .map(|(k, _)| k.clone())
        .unwrap_or_default();
    let index_blk = encode_leveldb_block(&[(last_key, handle)]);
    let index_off = file.len();
    let index_sz = index_blk.len();
    file.extend_from_slice(&index_blk);
    file.push(0u8);
    file.extend_from_slice(&0u32.to_le_bytes());

    let mut footer = Vec::with_capacity(48);
    push_varint(&mut footer, meta_off);
    push_varint(&mut footer, meta_sz);
    push_varint(&mut footer, index_off);
    push_varint(&mut footer, index_sz);
    footer.resize(40, 0);
    footer.extend_from_slice(b"\x57\xfb\x80\x8b\x24\x75\x47\xdb");
    file.extend_from_slice(&footer);
    file
}

fn xor_zalo_ecrp(plain: &str, key: &str) -> String {
    let kb = key.as_bytes();
    let enc: String = plain
        .chars()
        .enumerate()
        .filter_map(|(i, c)| char::from_u32((c as u32) ^ (kb[i % kb.len()] as u32)))
        .collect();
    format!("z_ecrp_{enc}")
}

fn ls_kv(name: &str, val: &str, utf16_val: bool) -> (Vec<u8>, Vec<u8>) {
    let mut k = b"_file://".to_vec();
    k.extend_from_slice(&[0u8, 1u8]);
    k.extend_from_slice(name.as_bytes());
    let mut v = Vec::new();
    if utf16_val {
        v.push(0u8);
        for u in val.encode_utf16() {
            v.extend_from_slice(&u.to_le_bytes());
        }
    } else {
        v.push(1u8);
        v.extend_from_slice(val.as_bytes());
    }
    (k, v)
}

fn pbkdf2_sha512_test(password: &[u8], salt: &[u8], iterations: u32) -> [u8; 32] {
    use sha2::{Digest, Sha512};
    let mut k = [0u8; 128];
    if password.len() > 128 {
        k[..64].copy_from_slice(&Sha512::digest(password));
    } else {
        k[..password.len()].copy_from_slice(password);
    }
    let mut ipad = [0x36u8; 128];
    let mut opad = [0x5cu8; 128];
    for i in 0..128 {
        ipad[i] ^= k[i];
        opad[i] ^= k[i];
    }
    let hmac = |data: &[u8]| -> [u8; 64] {
        let mut h1 = Sha512::new();
        h1.update(ipad);
        h1.update(data);
        let d1 = h1.finalize();
        let mut h2 = Sha512::new();
        h2.update(opad);
        h2.update(d1);
        let mut res = [0u8; 64];
        res.copy_from_slice(&h2.finalize());
        res
    };
    let mut s1 = Vec::with_capacity(salt.len() + 4);
    s1.extend_from_slice(salt);
    s1.extend_from_slice(&1u32.to_be_bytes());
    let mut u = hmac(&s1);
    let mut t = u;
    for _ in 1..iterations {
        u = hmac(&u);
        for j in 0..64 {
            t[j] ^= u[j];
        }
    }
    let mut out = [0u8; 32];
    out.copy_from_slice(&t[..32]);
    out
}

fn encrypt_sqlcipher_v4_page(
    derived_key: &[u8; 32],
    page: &[u8],
    page_no: u32,
    salt: &[u8; 16],
) -> Vec<u8> {
    assert_eq!(page.len(), 4096);
    let mut iv = [0u8; 16];
    for (i, b) in iv.iter_mut().enumerate() {
        *b = (page_no as u8).wrapping_mul(31).wrapping_add(i as u8);
    }
    let body_start = if page_no == 1 { 16 } else { 0 };
    let mut buf = page[body_start..4016].to_vec();
    let buf_len = buf.len();
    let enc = Aes256CbcEnc::new(derived_key.into(), (&iv).into());
    enc.encrypt_padded_mut::<NoPadding>(&mut buf, buf_len)
        .unwrap();

    let mut out = Vec::with_capacity(4096);
    if page_no == 1 {
        out.extend_from_slice(salt);
    }
    out.extend_from_slice(&buf);
    out.extend_from_slice(&iv);
    out.resize(4096, 0);
    out
}

fn reserve_80_bytes_in_sqlite_pages(db_bytes: &mut [u8]) {
    let n_pages = db_bytes.len() / 4096;
    for p in 0..n_pages {
        let page = &mut db_bytes[p * 4096..(p + 1) * 4096];
        let hdr_off = if p == 0 {
            page[20] = 80;
            100usize
        } else {
            0usize
        };
        if !matches!(page[hdr_off], 0x0d | 0x0a) {
            continue;
        }
        let num_cells = u16::from_be_bytes([page[hdr_off + 3], page[hdr_off + 4]]) as usize;
        let content_start = u16::from_be_bytes([page[hdr_off + 5], page[hdr_off + 6]]) as usize;
        let ptr_off = hdr_off + 8;
        if content_start > 80
            && content_start <= 4096
            && content_start - 80 >= ptr_off + num_cells * 2
        {
            page.copy_within(content_start..4096, content_start - 80);
            page[4016..4096].fill(0);
            let new_start = (content_start - 80) as u16;
            page[hdr_off + 5..hdr_off + 7].copy_from_slice(&new_start.to_be_bytes());
            for i in 0..num_cells {
                let c_ptr = u16::from_be_bytes([page[ptr_off + 2 * i], page[ptr_off + 2 * i + 1]]);
                let shifted = c_ptr - 80;
                page[ptr_off + 2 * i..ptr_off + 2 * i + 2].copy_from_slice(&shifted.to_be_bytes());
            }
        }
    }
}

fn encrypt_sqlite_file_with_optional_wal(
    plain_db: &[u8],
    wal_pages: &[(u32, u32, &[u8])],
    uncommitted_tail: Option<(u32, &[u8])>,
    passphrase: &str,
) -> (Vec<u8>, Vec<u8>) {
    let mut reserved_db = plain_db.to_vec();
    reserve_80_bytes_in_sqlite_pages(&mut reserved_db);
    let salt: [u8; 16] = *b"0123456789abcdef";
    let dk = pbkdf2_sha512_test(passphrase.as_bytes(), &salt, 256_000);
    let num_pages = reserved_db.len() / 4096;
    let mut enc_db = Vec::with_capacity(num_pages * 4096);
    for p in 0..num_pages {
        let slice = &reserved_db[p * 4096..(p + 1) * 4096];
        enc_db.extend_from_slice(&encrypt_sqlcipher_v4_page(
            &dk,
            slice,
            (p + 1) as u32,
            &salt,
        ));
    }

    let mut wal = Vec::new();
    let salt1 = 0x1122_3344u32;
    let salt2 = 0x5566_7788u32;
    wal.extend_from_slice(&0x377f_0682u32.to_be_bytes());
    wal.extend_from_slice(&3_007_000u32.to_be_bytes());
    wal.extend_from_slice(&4096u32.to_be_bytes());
    wal.extend_from_slice(&0u32.to_be_bytes());
    wal.extend_from_slice(&salt1.to_be_bytes());
    wal.extend_from_slice(&salt2.to_be_bytes());
    wal.extend_from_slice(&0u32.to_be_bytes());
    wal.extend_from_slice(&0u32.to_be_bytes());

    let push_frame = |dst: &mut Vec<u8>, pgno: u32, commit_sz: u32, raw_page: &[u8]| {
        let mut page_copy = raw_page.to_vec();
        if pgno == 1 {
            reserve_80_bytes_in_sqlite_pages(&mut page_copy);
        } else if matches!(page_copy[0], 0x0d | 0x0a) {
            let num_cells = u16::from_be_bytes([page_copy[3], page_copy[4]]) as usize;
            let content_start = u16::from_be_bytes([page_copy[5], page_copy[6]]) as usize;
            if content_start > 80
                && content_start <= 4096
                && content_start - 80 >= 8 + num_cells * 2
            {
                page_copy.copy_within(content_start..4096, content_start - 80);
                page_copy[4016..4096].fill(0);
                let new_start = (content_start - 80) as u16;
                page_copy[5..7].copy_from_slice(&new_start.to_be_bytes());
                for i in 0..num_cells {
                    let c_ptr = u16::from_be_bytes([page_copy[8 + 2 * i], page_copy[9 + 2 * i]]);
                    let shifted = c_ptr - 80;
                    page_copy[8 + 2 * i..10 + 2 * i].copy_from_slice(&shifted.to_be_bytes());
                }
            }
        }
        dst.extend_from_slice(&pgno.to_be_bytes());
        dst.extend_from_slice(&commit_sz.to_be_bytes());
        dst.extend_from_slice(&salt1.to_be_bytes());
        dst.extend_from_slice(&salt2.to_be_bytes());
        dst.extend_from_slice(&0u32.to_be_bytes());
        dst.extend_from_slice(&0u32.to_be_bytes());
        dst.extend_from_slice(&encrypt_sqlcipher_v4_page(&dk, &page_copy, pgno, &salt));
    };

    for &(pgno, commit_sz, raw_page) in wal_pages {
        push_frame(&mut wal, pgno, commit_sz, raw_page);
    }
    if let Some((pgno, raw_page)) = uncommitted_tail {
        push_frame(&mut wal, pgno, 0, raw_page);
    }
    (enc_db, wal)
}

#[test]
fn snappy_and_leveldb_multi_slot_dkey_recovery() {
    let mut copy_block = Vec::new();
    let sample = b"zalo_history_snappy_block_payload_test_";
    for _ in 0..4 {
        copy_block.extend_from_slice(sample);
    }
    let mut encoded = Vec::new();
    push_varint(&mut encoded, copy_block.len());
    encoded.push(((sample.len() - 1) as u8) << 2);
    encoded.extend_from_slice(sample);
    let mut remaining = copy_block.len() - sample.len();
    while remaining > 0 {
        let chunk = remaining.min(64);
        encoded.push((((chunk - 1) as u8) << 2) | 2);
        encoded.extend_from_slice(&(sample.len() as u16).to_le_bytes());
        remaining -= chunk;
    }

    let decompressed = snappy_decompress(&encoded).unwrap();
    assert_eq!(decompressed, copy_block);

    let key0 = "a1b2c3d4e5f60718293a4b5c6d7e8f90";
    let key1 = "0987654321fedcba0123456789abcdef";

    let entries = vec![
        ls_kv("0_citk", &xor_zalo_ecrp("citv", key0), false),
        ls_kv(
            "0_fas",
            &xor_zalo_ecrp(r#"[{"k":"1001","v":"https://example.invalid/a"}]"#, key0),
            false,
        ),
        ls_kv(
            "0_list_recent_g_search_v2",
            &xor_zalo_ecrp(
                r#"{"version":2,"list_recent":[{"userId":"1001","displayName":"Nguyễn Văn A"}]}"#,
                key0,
            ),
            true,
        ),
        ls_kv("1_citk", &xor_zalo_ecrp("citv", key1), false),
        ls_kv(
            "1_ttl-v1-saved",
            &xor_zalo_ecrp("1794644019852", key1),
            false,
        ),
        ls_kv(
            "1_fas",
            &xor_zalo_ecrp(r#"[{"k":"2002","v":"https://example.invalid/b"}]"#, key1),
            false,
        ),
        ls_kv(
            "1_list_recent_g_search_v2",
            &xor_zalo_ecrp(
                r#"{"list_recent":[{"userId":"2002","displayName":"Trần Thị B","timestamp":1794600000}]}"#,
                key1,
            ),
            true,
        ),
    ];

    let tmp = TempDirGuard::new("ldb");
    let ldb_bytes = build_synthetic_ldb(&entries, true);
    let parsed_kv = parse_ldb_kv_entries(&ldb_bytes);
    assert_eq!(parsed_kv.len(), entries.len());

    let ldb_dir = tmp.path().join("leveldb");
    std::fs::create_dir_all(&ldb_dir).unwrap();
    std::fs::write(ldb_dir.join("000005.ldb"), &ldb_bytes).unwrap();

    let slots = extract_zalo_ecrp_slots(&ldb_dir);
    assert_eq!(slots.len(), 2);
    let recovered = recover_keys_from_slots(&slots);
    assert!(
        recovered.contains(&key0.to_string()),
        "missing key0 in {recovered:?}"
    );
    assert!(
        recovered.contains(&key1.to_string()),
        "missing key1 in {recovered:?}"
    );
}

#[test]
fn sqlcipher_v4_and_wal_overlay_recovers_committed_rows_only() {
    let tmp = TempDirGuard::new("sqlcipher_wal");
    let src_path = tmp.path().join("msg_base.db");
    let conn = Connection::open(&src_path).unwrap();
    conn.execute_batch(
        "PRAGMA page_size = 4096;
         PRAGMA journal_mode = DELETE;
         CREATE TABLE message (
             msgId TEXT PRIMARY KEY,
             cliMsgId TEXT,
             fromUid TEXT,
             toUid TEXT,
             dName TEXT,
             msgType INTEGER,
             sendDttm TEXT,
             message TEXT,
             quote TEXT
         );
         INSERT INTO message VALUES ('100', 'c100', '555', '999', 'Khách A', 1, '1700000001000', 'Tin trong file chính', NULL);",
    )
    .unwrap();
    drop(conn);
    let base_db_bytes = std::fs::read(&src_path).unwrap();

    conn_update_and_test_wal(&tmp, &base_db_bytes);
}

fn conn_update_and_test_wal(tmp: &TempDirGuard, base_db_bytes: &[u8]) {
    let wal_src_path = tmp.path().join("msg_wal_src.db");
    std::fs::write(&wal_src_path, base_db_bytes).unwrap();
    let conn2 = Connection::open(&wal_src_path).unwrap();
    conn2
        .execute_batch(
            "PRAGMA journal_mode = DELETE;
             INSERT INTO message VALUES ('101', 'c101', '0', '555', 'Tôi', 1, '1700000002000', 'Tin trong WAL đã commit', NULL);",
        )
        .unwrap();
    drop(conn2);
    let updated_db_bytes = std::fs::read(&wal_src_path).unwrap();

    let uncomm_src_path = tmp.path().join("msg_uncomm_src.db");
    std::fs::write(&uncomm_src_path, &updated_db_bytes).unwrap();
    let conn3 = Connection::open(&uncomm_src_path).unwrap();
    conn3
        .execute_batch(
            "PRAGMA journal_mode = DELETE;
             INSERT INTO message VALUES ('102', 'c102', '555', '999', 'Khách A', 1, '1700000003000', 'Tin chưa commit', NULL);",
        )
        .unwrap();
    drop(conn3);
    let uncommitted_db_bytes = std::fs::read(&uncomm_src_path).unwrap();

    let mut wal_frames: Vec<(u32, u32, &[u8])> = Vec::new();
    let total_pages = (updated_db_bytes.len() / 4096) as u32;
    for p in 1..=total_pages {
        let start = (p as usize - 1) * 4096;
        let commit_sz = if p == total_pages { total_pages } else { 0 };
        wal_frames.push((p, commit_sz, &updated_db_bytes[start..start + 4096]));
    }
    let last_uncomm_start = uncommitted_db_bytes.len() - 4096;
    let uncomm_tail = (
        (uncommitted_db_bytes.len() / 4096) as u32,
        &uncommitted_db_bytes[last_uncomm_start..],
    );

    let key = "fedcba98765432100123456789abcdef";
    let (enc_db, enc_wal) =
        encrypt_sqlite_file_with_optional_wal(base_db_bytes, &wal_frames, Some(uncomm_tail), key);

    assert!(decrypt_sqlcipher_v4_with_wal(&enc_db, Some(&enc_wal), b"wrongkey").is_none());

    let decrypted = decrypt_sqlcipher_v4_with_wal(&enc_db, Some(&enc_wal), key.as_bytes()).unwrap();
    let out_path = tmp.path().join("decrypted.db");
    std::fs::write(&out_path, &decrypted).unwrap();
    let dec_conn = Connection::open(&out_path).unwrap();
    let mut stmt = dec_conn
        .prepare("SELECT msgId, message FROM message ORDER BY CAST(msgId AS INTEGER) ASC")
        .unwrap();
    let rows: Vec<(String, String)> = stmt
        .query_map([], |r| Ok((r.get(0)?, r.get(1)?)))
        .unwrap()
        .flatten()
        .collect();
    assert_eq!(
        rows,
        vec![
            ("100".to_string(), "Tin trong file chính".to_string()),
            ("101".to_string(), "Tin trong WAL đã commit".to_string()),
        ]
    );
}

#[test]
fn end_to_end_zalo_pc_directory_scan_and_idempotent_import() {
    let tmp = TempDirGuard::new("full_zalo_pc_migrate");
    let root = tmp.path().join("ZaloData");
    let acct_id = "9000111122223333";
    let core_dir = root
        .join("Database")
        .join("_production")
        .join(acct_id)
        .join("Core");
    let msg_dir = core_dir.join("Message");
    let ldb_dir = root
        .join("Partitions")
        .join("zalo")
        .join("Local Storage")
        .join("leveldb");
    std::fs::create_dir_all(&msg_dir).unwrap();
    std::fs::create_dir_all(&ldb_dir).unwrap();

    let key = "1234567890abcdef1234567890abcdef";
    let ldb_bytes = build_synthetic_ldb(
        &[
            ls_kv("0_citk", &xor_zalo_ecrp("citv", key), false),
            ls_kv(
                "0_ttl-v1-saved",
                &xor_zalo_ecrp("1794644019852", key),
                false,
            ),
            ls_kv(
                "0_fas",
                &xor_zalo_ecrp(r#"[{"k":"555","v":"https://example.invalid/a"}]"#, key),
                false,
            ),
            ls_kv(
                "0_list_recent_g_search_v2",
                &xor_zalo_ecrp(
                    r#"{"version":1,"list_recent":[{"userId":"555","displayName":"Lan"}]}"#,
                    key,
                ),
                true,
            ),
        ],
        true,
    );
    std::fs::write(ldb_dir.join("000001.ldb"), ldb_bytes).unwrap();

    let idx_plain_p = tmp.path().join("idx_plain.db");
    let idx_conn = Connection::open(&idx_plain_p).unwrap();
    idx_conn
        .execute_batch(
            "PRAGMA page_size = 4096;
             PRAGMA journal_mode = DELETE;
             CREATE TABLE friends_info (userId TEXT, displayName TEXT, zaloName TEXT);
             INSERT INTO friends_info VALUES ('555', 'Chị Lan Khách Hàng', 'Lan');
             CREATE TABLE [group] (userId TEXT, displayName TEXT);
             INSERT INTO [group] VALUES ('888', 'Nhóm Dự Án Alpha');",
        )
        .unwrap();
    drop(idx_conn);
    let idx_plain_bytes = std::fs::read(&idx_plain_p).unwrap();
    let (enc_idx, _) = encrypt_sqlite_file_with_optional_wal(&idx_plain_bytes, &[], None, key);
    std::fs::write(core_dir.join("Index.db"), enc_idx).unwrap();

    let xor_msg = |pt: &str| -> String {
        let kb = key.as_bytes();
        let x: String = pt
            .encode_utf16()
            .enumerate()
            .map(|(i, u)| char::from_u32((u as u32) ^ (kb[i % kb.len()] as u32)).unwrap())
            .collect();
        serde_json::Value::String(x).to_string()
    };

    let dm_plain_p = tmp.path().join("dm_plain.db");
    let dm_conn = Connection::open(&dm_plain_p).unwrap();
    dm_conn
        .execute_batch(
            "PRAGMA page_size = 4096;
             PRAGMA journal_mode = DELETE;
             CREATE TABLE message (
                 msgId TEXT PRIMARY KEY,
                 cliMsgId TEXT,
                 fromUid TEXT,
                 toUid TEXT,
                 dName TEXT,
                 msgType INTEGER,
                 sendDttm TEXT,
                 message TEXT,
                 quote TEXT
             );",
        )
        .unwrap();
    dm_conn
        .execute(
            "INSERT INTO message VALUES (?1, ?2, ?3, ?4, ?5, ?6, ?7, ?8, ?9)",
            rusqlite::params![
                "5001",
                "c5001",
                "555",
                acct_id,
                "Chị Lan",
                1i64,
                "1700001000000",
                xor_msg("Em gửi anh báo giá mới nhất nhé"),
                Option::<String>::None
            ],
        )
        .unwrap();
    dm_conn
        .execute(
            "INSERT INTO message VALUES (?1, ?2, ?3, ?4, ?5, ?6, ?7, ?8, ?9)",
            rusqlite::params![
                "5002",
                "c5002",
                acct_id,
                "555",
                "Tôi",
                2i64,
                "1700002000000",
                xor_msg(r#"{"oriUrl":"https://f.zdn.vn/jxl/demo.jxl?jxlstatus=1","title":"Bản vẽ kỹ thuật"}"#),
                Option::<String>::None
            ],
        )
        .unwrap();
    drop(dm_conn);
    let dm_plain_bytes = std::fs::read(&dm_plain_p).unwrap();
    let (enc_dm, _) = encrypt_sqlite_file_with_optional_wal(&dm_plain_bytes, &[], None, key);
    std::fs::write(msg_dir.join("555.db"), enc_dm).unwrap();

    // Unencrypted legacy group DB in the same folder
    let grp_conn = Connection::open(msg_dir.join("g888.db")).unwrap();
    grp_conn
        .execute_batch(
            "CREATE TABLE message (
                 msgId TEXT PRIMARY KEY,
                 cliMsgId TEXT,
                 fromUid TEXT,
                 toUid TEXT,
                 dName TEXT,
                 msgType INTEGER,
                 sendDttm TEXT,
                 message TEXT
             );
             INSERT INTO message VALUES ('6001', 'c6001', '0', 'g888', '', 1, '1700003000000', 'Đã chốt lịch họp sáng mai');",
        )
        .unwrap();
    drop(grp_conn);

    let discovered = scan_zalo_pc_path(&root, &[]).unwrap();
    assert_eq!(discovered.len(), 1);
    let acct = &discovered[0];
    assert_eq!(acct.account_id, acct_id);
    assert!(acct.encrypted);
    assert!(acct.key_available);
    assert_eq!(acct.conv_db_count, 2);

    let dst_db_path = tmp.path().join("ialo_target.db");
    let dst_str = dst_db_path.to_string_lossy().to_string();
    let report1 =
        import_zalo_pc_account_with_progress(acct, &dst_str, &AtomicBool::new(false), |_| {})
            .unwrap();
    assert_eq!(report1.threads_imported, 2);
    assert_eq!(report1.messages_imported, 3);

    // Second run must be idempotent (0 new messages inserted)
    let report2 =
        import_zalo_pc_account_with_progress(acct, &dst_str, &AtomicBool::new(false), |_| {})
            .unwrap();
    assert_eq!(report2.messages_imported, 0);

    // Also test generic import_history_from_path on the ZaloData root
    let dst_db2 = tmp.path().join("ialo_target2.db");
    let report3 =
        store::import_history_from_path(&root, dst_db2.to_string_lossy().as_ref()).unwrap();
    assert_eq!(report3.messages_imported, 3);

    let st = MessageStore::open(&dst_str).unwrap();
    let threads = st.all_threads().unwrap();
    assert_eq!(threads.len(), 2);
    let dm = threads.iter().find(|t| t.thread_id == "555").unwrap();
    assert_eq!(dm.name, "Chị Lan Khách Hàng");
    assert!(!dm.is_group);
    let grp = threads.iter().find(|t| t.thread_id == "888").unwrap();
    assert_eq!(grp.name, "Nhóm Dự Án Alpha");
    assert!(grp.is_group);

    let dm_msgs = st.messages_for("555", 10).unwrap();
    assert_eq!(dm_msgs.len(), 2);
    assert_eq!(dm_msgs[0].text, "Em gửi anh báo giá mới nhất nhé");
    assert!(!dm_msgs[0].is_outgoing);
    assert_eq!(dm_msgs[1].msg_type, "chat.photo");
    assert!(dm_msgs[1].is_outgoing);
    assert!(dm_msgs[1].raw_json.contains("/jpg/demo.jpg"));

    let grp_msgs = st.messages_for("888", 10).unwrap();
    assert_eq!(grp_msgs.len(), 1);
    assert_eq!(grp_msgs[0].text, "Đã chốt lịch họp sáng mai");
    assert!(grp_msgs[0].is_outgoing);

    // Plaintext detector must not corrupt JSON with XOR
    let (plain_txt, _) = decode_zalo_row_payload(r#"{"title":"Ảnh cũ"}"#, key, 2);
    assert_eq!(plain_txt, "Ảnh cũ");
}

#[test]
fn login_info_captures_dkey_and_preserves_backward_compat() {
    let legacy_json =
        r#"{"uin":"123","zpw_enk":"abc","zpw_sek":"def","display_name":"A","send2me_id":"s"}"#;
    let parsed: LoginInfo = serde_json::from_str(legacy_json).unwrap();
    assert_eq!(parsed.uin, "123");
    assert!(parsed.dkey.is_empty());

    let mut s = Session::new(false, false, false).unwrap();
    let cfg = json!({
        "uid": "999888777",
        "dkey": "abcdef0123456789abcdef0123456789",
        "zpw_sek": "sek_token",
        "zpw_enk": "MTIzNDU2Nzg5MDEyMzQ1Njc4OTAxMjM0NTY3ODkwMTI="
    });
    login::apply_login_config(&mut s, &cfg);
    let li = s.login.as_ref().unwrap();
    assert_eq!(li.uin, "999888777");
    assert_eq!(li.dkey, "abcdef0123456789abcdef0123456789");
}

#[tokio::test]
async fn cloud_history_cold_storage_transition_and_mget() {
    let listener = TcpListener::bind("127.0.0.1:0").unwrap();
    let addr = listener.local_addr().unwrap();

    let server_handle = std::thread::spawn(move || {
        for _ in 0..3 {
            let Ok((mut stream, _)) = listener.accept() else {
                break;
            };
            let mut buf = [0u8; 4096];
            let n = stream.read(&mut buf).unwrap_or(0);
            let req = String::from_utf8_lossy(&buf[..n]);
            let first_line = req.lines().next().unwrap_or("");

            let body = if first_line.contains("/api/cm/getrecentv2") {
                json!({
                    "error_code": 0,
                    "data": {
                        "hasMore": 1,
                        "isOld": 1,
                        "lastMsgId": "500",
                        "groupMsgs": [
                            {
                                "msgId": "500",
                                "cliMsgId": "c500",
                                "uidFrom": "222",
                                "dName": "Bạn A",
                                "content": "Tin mới trên cloud",
                                "msgType": "webchat",
                                "ts": "1700002000000"
                            }
                        ]
                    }
                })
            } else if first_line.contains("/api/cm/getoldv2") {
                json!({
                    "error_code": 0,
                    "data": {
                        "hasMore": 0,
                        "isOld": 1,
                        "lastMsgId": "400",
                        "groupMsgs": [
                            {
                                "msgId": "400",
                                "cliMsgId": "c400",
                                "uidFrom": "222",
                                "dName": "Bạn A",
                                "content": "Tin cũ trong kho lạnh",
                                "msgType": "webchat",
                                "ts": "1700001000000"
                            }
                        ]
                    }
                })
            } else if first_line.contains("/api/cm/mget") {
                json!({ "error_code": 0, "data": { "g888": [] } })
            } else {
                json!({ "error_code": 0, "data": {} })
            };

            let body_str = body.to_string();
            let resp = format!(
                "HTTP/1.1 200 OK\r\nContent-Type: application/json\r\nContent-Length: {}\r\nConnection: close\r\n\r\n{}",
                body_str.len(),
                body_str
            );
            let _ = stream.write_all(resp.as_bytes());
        }
    });

    let mut s = Session::new(false, false, false).unwrap();
    s.login = Some(LoginInfo {
        uin: format!("test_cloud_{}", std::process::id()),
        zpw_sek: "sek".into(),
        ..Default::default()
    });
    s.zpw_sek = Some("sek".into());
    s.secret_key = Some(vec![7u8; 32]);
    s.domains.cloud_msg = format!("http://{addr}");

    let mut t = Thread {
        id: "g888".into(),
        name: "Nhóm Test Cloud".into(),
        is_group: true,
        ..Default::default()
    };

    let (added, reached_start) =
        history_sync::sync_thread_with_options(&s, &mut t, 5, |_, _, _| {})
            .await
            .unwrap();
    assert!(reached_start);
    assert!(added >= 2);
    assert!(t.messages.iter().any(|m| m.id == "500"));
    assert!(t.messages.iter().any(|m| m.id == "400"));

    let mget_resp = chat::sync_cloud_msg_first_login(&s, &["g888".to_string()], 0)
        .await
        .unwrap();
    assert_eq!(mget_resp["error_code"], 0);

    // Verify helper on cold-storage metadata
    let meta = chat::parse_cloud_page_meta(&json!({
        "data": { "hasMore": 1, "isOld": 1, "lastMsgId": 123456u64 }
    }));
    assert_eq!(meta, (true, true, Some("123456".to_string())));

    // Clean up account history file created by sync_thread_with_options
    let db_cleanup = store::db_path_for_account(&s.login.as_ref().unwrap().uin);
    let _ = std::fs::remove_file(db_cleanup);

    let _ = server_handle.join();
    let _ = BTreeMap::<String, String>::new();
}
