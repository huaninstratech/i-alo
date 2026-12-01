use std::path::PathBuf;
use std::sync::atomic::{AtomicU64, Ordering};

use zalo_rust::store::{MessageStore, CURRENT_SCHEMA_VERSION};

static NEXT: AtomicU64 = AtomicU64::new(0);

struct TempDb(PathBuf);

impl TempDb {
    fn new() -> Self {
        Self(std::env::temp_dir().join(format!(
            "i-alo-schema-{}-{}.db",
            std::process::id(),
            NEXT.fetch_add(1, Ordering::Relaxed)
        )))
    }

    fn path(&self) -> &str {
        self.0.to_str().unwrap()
    }

    fn user_version(&self) -> i64 {
        let conn = rusqlite::Connection::open(&self.0).unwrap();
        zalo_rust::store::schema_version(&conn).unwrap()
    }
}

impl Drop for TempDb {
    fn drop(&mut self) {
        for suffix in ["", "-wal", "-shm"] {
            let _ = std::fs::remove_file(format!("{}{suffix}", self.0.display()));
        }
    }
}

#[test]
fn fresh_database_reaches_current_schema() {
    let db = TempDb::new();
    drop(MessageStore::open(db.path()).unwrap());
    assert_eq!(db.user_version(), CURRENT_SCHEMA_VERSION);
}

#[test]
fn reopening_is_idempotent() {
    let db = TempDb::new();
    drop(MessageStore::open(db.path()).unwrap());
    drop(MessageStore::open(db.path()).unwrap());
    assert_eq!(db.user_version(), CURRENT_SCHEMA_VERSION);
}

#[test]
fn newer_schema_is_refused_without_writing() {
    let db = TempDb::new();
    drop(MessageStore::open(db.path()).unwrap());
    {
        let conn = rusqlite::Connection::open(&db.0).unwrap();
        conn.pragma_update(None, "user_version", CURRENT_SCHEMA_VERSION + 1)
            .unwrap();
    }
    let err = MessageStore::open(db.path())
        .err()
        .expect("newer schema must be refused");
    assert!(err.to_string().contains("mới hơn"));
    assert_eq!(db.user_version(), CURRENT_SCHEMA_VERSION + 1);
}

#[test]
fn version_zero_database_runs_every_step() {
    let db = TempDb::new();
    drop(MessageStore::open(db.path()).unwrap());
    {
        let conn = rusqlite::Connection::open(&db.0).unwrap();
        conn.execute(
            "INSERT INTO messages (msg_id, thread_id, sender_id, sender_name, text, msg_type, ts, is_outgoing, raw_json)
             VALUES ('m1', 't1', 's', 'S', 'sendBubbleMessage', 'chat.text', 1, 0, '')",
            [],
        )
        .unwrap();
        conn.pragma_update(None, "user_version", 0).unwrap();
    }
    drop(MessageStore::open(db.path()).unwrap());
    assert_eq!(db.user_version(), CURRENT_SCHEMA_VERSION);
    let conn = rusqlite::Connection::open(&db.0).unwrap();
    let left: i64 = conn
        .query_row(
            "SELECT COUNT(*) FROM messages WHERE msg_id = 'm1'",
            [],
            |r| r.get(0),
        )
        .unwrap();
    assert_eq!(left, 0);
}

#[test]
fn memory_database_reaches_current_schema() {
    let store = MessageStore::open(":memory:").unwrap();
    drop(store);
}

#[test]
fn version_four_database_gains_kanban_columns_and_keeps_its_tasks() {
    let db = TempDb::new();
    drop(MessageStore::open(db.path()).unwrap());
    {
        // Rebuild the pre-Kanban shape: schema 4 had neither column nor `thread_tags`.
        let conn = rusqlite::Connection::open(&db.0).unwrap();
        conn.execute_batch(
            "ALTER TABLE ai_tasks DROP COLUMN is_started;
             ALTER TABLE ai_tasks DROP COLUMN is_mention;
             DROP TABLE thread_tags;
             INSERT INTO ai_tasks (task_id, thread_id, title, created_by, dedupe_key,
                 created_at_ms, updated_at_ms)
             VALUES ('t1', 'g1', 'Gửi báo giá', 'ai', 'k', 1, 1);",
        )
        .unwrap();
        conn.pragma_update(None, "user_version", 4).unwrap();
    }
    let store = MessageStore::open(db.path()).unwrap();
    assert_eq!(db.user_version(), CURRENT_SCHEMA_VERSION);
    let tasks = zalo_rust::ai_tasks::list_tasks(store.connection(), 2).unwrap();
    assert_eq!(tasks.len(), 1);
    assert_eq!(tasks[0].title, "Gửi báo giá");
    assert!(!tasks[0].is_started && !tasks[0].is_mention);
    assert!(tasks[0].tag.is_empty());
    assert!(zalo_rust::ai_tasks::thread_tags(store.connection())
        .unwrap()
        .is_empty());
}
