use rusqlite::params;
use zalo_rust::cloud::backup::{
    backup_due, backup_key, backup_prefix, build_backup, decode_recovery_key, encode_recovery_key,
    key_fingerprint, open, peek_meta, restore_into, seal, BackupMeta, MAGIC,
};
use zalo_rust::store::MessageStore;

const NOW: i64 = 1_764_576_000_000;

fn key(byte: u8) -> [u8; 32] {
    [byte; 32]
}

fn meta() -> BackupMeta {
    BackupMeta {
        schema_version: 4,
        created_at_ms: NOW,
        uin: "123".into(),
    }
}

#[test]
fn recovery_key_round_trips_and_tolerates_typing() {
    let master = key(7);
    let text = encode_recovery_key(&master);
    assert_eq!(text.len(), 55 + 10);
    assert_eq!(text.split('-').count(), 11);
    assert_eq!(*decode_recovery_key(&text).unwrap(), master);
    let sloppy = text
        .to_lowercase()
        .replace('-', " ")
        .replace('1', "l")
        .replace('0', "o");
    assert_eq!(*decode_recovery_key(&sloppy).unwrap(), master);
}

#[test]
fn damaged_recovery_keys_are_rejected() {
    let text = encode_recovery_key(&key(9)).to_string();
    let mut chars: Vec<char> = text.chars().collect();
    chars[3] = if chars[3] == 'A' { 'B' } else { 'A' };
    let typo: String = chars.into_iter().collect();
    assert!(decode_recovery_key(&typo).is_err());
    assert!(decode_recovery_key(&text[..20]).is_err());
    assert!(decode_recovery_key("@@@@").is_err());
}

#[test]
fn sealed_backups_round_trip_across_chunks() {
    let data: Vec<u8> = (0..10_000u32).map(|i| (i * 7 % 251) as u8).collect();
    let blob = seal(&data, &key(1), meta(), 1024).unwrap();
    assert_eq!(&blob[..8], MAGIC);
    let (m, plain) = open(&blob, &key(1)).unwrap();
    assert_eq!(m, meta());
    assert_eq!(&plain[..], &data[..]);
    let (peeked, fp) = peek_meta(&blob).unwrap();
    assert_eq!(peeked, meta());
    assert_eq!(fp, key_fingerprint(&key(1)));
    let empty = seal(&[], &key(1), meta(), 1024).unwrap();
    assert!(open(&empty, &key(1)).unwrap().1.is_empty());
}

#[test]
fn two_backups_of_the_same_data_differ() {
    let a = seal(b"same", &key(1), meta(), 1024).unwrap();
    let b = seal(b"same", &key(1), meta(), 1024).unwrap();
    assert_ne!(a, b);
}

#[test]
fn wrong_key_and_any_tampering_fail() {
    let data = vec![42u8; 5000];
    let blob = seal(&data, &key(1), meta(), 1000).unwrap();
    assert!(open(&blob, &key(2)).is_err());

    let header_len = u32::from_le_bytes([blob[8], blob[9], blob[10], blob[11]]) as usize;
    let mut header_edit = blob.clone();
    let i = 12 + header_len / 2;
    header_edit[i] = header_edit[i].wrapping_add(1);
    assert!(open(&header_edit, &key(1)).is_err());

    let mut chunk_edit = blob.clone();
    let last = chunk_edit.len() - 5;
    chunk_edit[last] ^= 0x01;
    assert!(open(&chunk_edit, &key(1)).is_err());

    let first_chunk = 12 + header_len;
    let first_len = u32::from_le_bytes([
        blob[first_chunk],
        blob[first_chunk + 1],
        blob[first_chunk + 2],
        blob[first_chunk + 3],
    ]) as usize;
    let truncated = &blob[..first_chunk + 4 + first_len];
    assert!(open(truncated, &key(1)).is_err());

    let mut dropped = blob[..first_chunk].to_vec();
    dropped.extend_from_slice(&blob[first_chunk + 4 + first_len..]);
    assert!(open(&dropped, &key(1)).is_err());

    assert!(open(b"not a backup", &key(1)).is_err());
}

#[test]
fn snapshot_restores_into_another_database() {
    let dir = std::env::temp_dir().join(format!("i-alo-backup-test-{}", std::process::id()));
    std::fs::create_dir_all(&dir).unwrap();
    let src = dir.join("src.db").to_string_lossy().to_string();
    let dst = dir.join("dst.db").to_string_lossy().to_string();
    {
        let st = MessageStore::open(&src).unwrap();
        let conn = st.connection();
        conn.execute(
            "INSERT INTO threads (thread_id, name, is_group, last_ts) VALUES ('g1', 'Nhóm', 1, ?1)",
            params![NOW],
        )
        .unwrap();
        for i in 0..3 {
            conn.execute(
                "INSERT INTO messages (msg_id, thread_id, sender_id, sender_name, text, msg_type, ts, is_outgoing, raw_json)
                 VALUES (?1, 'g1', 'u1', 'Lan', ?2, 'chat.text', ?3, 0, '')",
                params![format!("m{i}"), format!("tin {i}"), NOW + i],
            )
            .unwrap();
        }
    }
    let master = key(5);
    let blob = build_backup(&src, "123", &master, NOW).unwrap();
    assert_eq!(
        peek_meta(&blob).unwrap().0.schema_version,
        zalo_rust::store::CURRENT_SCHEMA_VERSION
    );
    let report = restore_into(&blob, &master, &dst).unwrap();
    assert!(report.messages_imported >= 3);
    let st = MessageStore::open(&dst).unwrap();
    let count: i64 = st
        .connection()
        .query_row(
            "SELECT COUNT(*) FROM messages WHERE thread_id = 'g1'",
            [],
            |r| r.get(0),
        )
        .unwrap();
    assert_eq!(count, 3);
    assert!(restore_into(&blob, &key(6), &dst).is_err());
    drop(st);
    let _ = std::fs::remove_dir_all(&dir);
}

#[test]
fn schedule_needs_interval_and_new_messages() {
    let hour = 3_600_000;
    assert!(backup_due(None, None, "3:10", 24, NOW));
    assert!(!backup_due(Some(NOW - hour), Some("2:9"), "3:10", 24, NOW));
    assert!(backup_due(
        Some(NOW - 25 * hour),
        Some("2:9"),
        "3:10",
        24,
        NOW
    ));
    assert!(!backup_due(
        Some(NOW - 25 * hour),
        Some("3:10"),
        "3:10",
        24,
        NOW
    ));
}

#[test]
fn backup_keys_stay_under_the_account_prefix() {
    let k = backup_key("123", NOW);
    assert!(k.starts_with(&backup_prefix("123")));
    assert!(k.starts_with("accounts/123/backups/20251201T"));
    assert!(k.ends_with(".ialobak"));
    assert_eq!(backup_prefix(""), "accounts/_/backups/");
}
