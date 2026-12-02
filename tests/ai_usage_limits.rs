//! Daily token cap and the AI run log (ADR 0007).

use std::io::{Read, Write};
use std::net::TcpListener;

use rusqlite::{params, Connection};
use zalo_rust::ai_tasks::{
    counted_tokens, daily_cap_block, group_digits, is_failed_outcome, is_same_local_day,
    local_day_start_ms, recent_runs, record_failure, run_outcome_label, run_tick,
    set_thread_enabled, summarize_thread, tokens_since, usage_snapshot, AiRuntimeConfig, RunUsage,
};
use zalo_rust::store::MessageStore;

const NOW: i64 = 1_764_576_000_000;
const MIN: i64 = 60_000;
const DAY: i64 = 86_400_000;

fn insert_thread(conn: &Connection, thread: &str, name: &str) {
    conn.execute(
        "INSERT INTO threads (thread_id, name, is_group, last_ts) VALUES (?1, ?2, 1, 0)",
        params![thread, name],
    )
    .unwrap();
}

fn insert_message(conn: &Connection, thread: &str, id: &str, text: &str, ts: i64) {
    conn.execute(
        "INSERT INTO messages (msg_id, thread_id, sender_id, sender_name, text, msg_type, ts, is_outgoing, raw_json)
         VALUES (?1, ?2, 'u1', 'Lan', ?3, 'chat.text', ?4, 0, '')",
        params![id, thread, text, ts],
    )
    .unwrap();
}

struct Run<'a> {
    id: &'a str,
    thread: &'a str,
    at_ms: i64,
    outcome: &'a str,
    tokens: (Option<i64>, Option<i64>),
    prompt_chars: i64,
    msg_count: i64,
    new_tasks: i64,
}

fn run<'a>(id: &'a str, at_ms: i64, tokens: (Option<i64>, Option<i64>)) -> Run<'a> {
    Run {
        id,
        thread: "g1",
        at_ms,
        outcome: "ok",
        tokens,
        prompt_chars: 0,
        msg_count: 0,
        new_tasks: 0,
    }
}

fn insert_run(conn: &Connection, r: &Run<'_>) {
    conn.execute(
        "INSERT INTO ai_runs (run_id, thread_id, started_at_ms, host, model, msg_count,
             prompt_chars, prompt_tokens, completion_tokens, outcome, new_tasks)
         VALUES (?1, ?2, ?3, '127.0.0.1', 'deepseek-v4.1-flash', ?4, ?5, ?6, ?7, ?8, ?9)",
        params![
            r.id,
            r.thread,
            r.at_ms,
            r.msg_count,
            r.prompt_chars,
            r.tokens.0,
            r.tokens.1,
            r.outcome,
            r.new_tasks
        ],
    )
    .unwrap();
}

/// A fresh database file with one consented group that has one unread incoming message.
fn consented_db(tag: &str) -> (std::path::PathBuf, String) {
    let dir = std::env::temp_dir().join(format!("i-alo-ai-cap-{tag}-{}", std::process::id()));
    let _ = std::fs::remove_dir_all(&dir);
    std::fs::create_dir_all(&dir).unwrap();
    let db = dir.join("acc.db").to_string_lossy().to_string();
    let st = MessageStore::open(&db).unwrap();
    let conn = st.connection();
    insert_thread(conn, "g1", "Nhóm dự án");
    insert_message(
        conn,
        "g1",
        "m1",
        "Em gửi báo giá trước 5h chiều mai nhé",
        NOW,
    );
    set_thread_enabled(conn, "g1", true, "127.0.0.1", 5, NOW).unwrap();
    (dir, db)
}

fn cfg(base: String, max_tokens_per_day: u64) -> AiRuntimeConfig {
    AiRuntimeConfig {
        enabled: true,
        base_url: base,
        model: "deepseek-v4.1-flash".into(),
        max_calls_per_hour: 30,
        max_tokens_per_day,
        self_name: String::new(),
    }
}

fn block_on<F: std::future::Future>(f: F) -> F::Output {
    tokio::runtime::Builder::new_multi_thread()
        .enable_all()
        .build()
        .unwrap()
        .block_on(f)
}

/// An endpoint that accepts no request; `accept` tells whether one arrived.
fn idle_endpoint() -> (TcpListener, String) {
    let listener = TcpListener::bind("127.0.0.1:0").unwrap();
    listener.set_nonblocking(true).unwrap();
    let base = format!("http://{}/v1", listener.local_addr().unwrap());
    (listener, base)
}

/// Answer `shots` requests with `body`, one connection each; returns how many it served.
fn replying_server(body: String, shots: usize) -> (String, std::thread::JoinHandle<usize>) {
    let listener = TcpListener::bind("127.0.0.1:0").unwrap();
    let base = format!("http://{}/v1", listener.local_addr().unwrap());
    let handle = std::thread::spawn(move || {
        for _ in 0..shots {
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
            let resp = format!(
                "HTTP/1.1 200 OK\r\nContent-Type: application/json\r\nContent-Length: {}\r\nConnection: close\r\n\r\n{body}",
                body.len()
            );
            sock.write_all(resp.as_bytes()).unwrap();
        }
        shots
    });
    (base, handle)
}

fn run_count(conn: &Connection) -> i64 {
    conn.query_row("SELECT COUNT(*) FROM ai_runs", [], |r| r.get(0))
        .unwrap()
}

#[test]
fn a_run_counts_reported_tokens_or_an_estimate_from_the_prompt() {
    assert_eq!(counted_tokens(Some(120), Some(30), 9_000), (150, false));
    assert_eq!(counted_tokens(Some(120), None, 9_000), (120, false));
    assert_eq!(counted_tokens(None, Some(30), 9_000), (30, false));
    assert_eq!(
        counted_tokens(None, None, 9_000),
        (4_500, true),
        "a provider without usage numbers still moves the counter"
    );
    assert_eq!(
        counted_tokens(None, None, 0),
        (0, false),
        "a call that got no answer costs nothing"
    );
}

#[test]
fn the_local_day_starts_at_local_midnight() {
    let start = local_day_start_ms(NOW);
    assert!(start <= NOW);
    assert!(NOW - start < DAY + 3_600_000);
    assert!(is_same_local_day(start, NOW));
    assert!(!is_same_local_day(start - 1, NOW));
    assert_eq!(local_day_start_ms(start), start);
}

#[test]
fn daily_usage_counts_only_runs_of_the_local_day() {
    let st = MessageStore::open(":memory:").unwrap();
    let conn = st.connection();
    let day_start = local_day_start_ms(NOW);
    insert_run(conn, &run("today", NOW, (Some(120), Some(30))));
    insert_run(conn, &run("at-midnight", day_start, (Some(40), None)));
    insert_run(
        conn,
        &Run {
            prompt_chars: 1_000,
            ..run("no-usage", NOW, (None, None))
        },
    );
    insert_run(
        conn,
        &run("yesterday", day_start - 1, (Some(5_000), Some(5_000))),
    );

    assert_eq!(tokens_since(conn, day_start).unwrap(), 150 + 40 + 500);
    assert_eq!(usage_snapshot(conn, NOW).unwrap().tokens_today, 690);
    assert_eq!(tokens_since(conn, 0).unwrap(), 10_690);
}

#[test]
fn hourly_usage_counts_calls_of_the_last_hour() {
    let st = MessageStore::open(":memory:").unwrap();
    let conn = st.connection();
    insert_run(conn, &run("recent", NOW - 10 * MIN, (None, None)));
    insert_run(conn, &run("old", NOW - 61 * MIN, (None, None)));
    assert_eq!(usage_snapshot(conn, NOW).unwrap().calls_last_hour, 1);
}

#[test]
fn the_daily_cap_applies_from_the_first_token_at_the_cap_until_the_next_day() {
    let st = MessageStore::open(":memory:").unwrap();
    let conn = st.connection();
    insert_run(conn, &run("today", NOW, (Some(1_000), Some(500))));

    assert_eq!(daily_cap_block(conn, 0, NOW).unwrap(), None, "0 = no cap");
    assert_eq!(daily_cap_block(conn, 1_501, NOW).unwrap(), None);
    let reason = daily_cap_block(conn, 1_500, NOW)
        .unwrap()
        .expect("the cap is reached");
    assert!(reason.contains("1.500 token hôm nay"), "{reason}");
    assert!(reason.contains("trần 1.500 token"), "{reason}");
    assert_eq!(
        daily_cap_block(conn, 1_500, NOW + DAY).unwrap(),
        None,
        "yesterday's tokens do not count"
    );
}

#[test]
fn a_reached_cap_stops_ticks_and_summaries_before_any_request() {
    if zalo_rust::llm::llm_env("BASE_URL").is_some() {
        return;
    }
    std::env::set_var("CTDOZ_API_KEY", "sk-test-tick");
    let (dir, db) = consented_db("blocked");
    {
        let st = MessageStore::open(&db).unwrap();
        insert_run(st.connection(), &run("spent", NOW, (Some(900), Some(600))));
    }
    let (listener, base) = idle_endpoint();

    let outcome = block_on(run_tick(
        db.clone(),
        cfg(base.clone(), 1_000),
        Some("g1".into()),
        NOW,
    ));
    assert!(!outcome.tasks_changed);
    let status = outcome.status.expect("the tick says why it did not run");
    assert!(status.contains("trần 1.000 token"), "{status}");

    let err = block_on(summarize_thread(
        db.clone(),
        cfg(base, 1_000),
        "g1".into(),
        NOW,
    ))
    .unwrap_err();
    assert!(err.contains("trần 1.000 token"), "{err}");

    assert_eq!(
        listener.accept().unwrap_err().kind(),
        std::io::ErrorKind::WouldBlock,
        "no request may leave once the cap is reached"
    );
    let st = MessageStore::open(&db).unwrap();
    assert_eq!(run_count(st.connection()), 1, "a blocked call is not a run");
    drop(st);
    let _ = std::fs::remove_dir_all(&dir);
}

#[test]
fn an_unreadable_answer_still_counts_the_tokens_of_both_attempts() {
    if zalo_rust::llm::llm_env("BASE_URL").is_some() {
        return;
    }
    std::env::set_var("CTDOZ_API_KEY", "sk-test-tick");
    let (dir, db) = consented_db("unreadable");
    let body = serde_json::json!({
        "model": "deepseek-v4.1-flash",
        "choices": [{"message": {"content": "Xin lỗi, tôi chưa rõ yêu cầu."}}],
        "usage": {"prompt_tokens": 700, "completion_tokens": 8_000},
    })
    .to_string();
    let (base, server) = replying_server(body, 2);

    let outcome = block_on(run_tick(db.clone(), cfg(base, 0), Some("g1".into()), NOW));
    assert_eq!(
        server.join().unwrap(),
        2,
        "one corrective retry after the first answer"
    );
    assert!(!outcome.tasks_changed);
    let status = outcome.status.expect("the failure is reported");
    assert!(status.contains("AI lỗi"), "{status}");

    let st = MessageStore::open(&db).unwrap();
    let conn = st.connection();
    let runs = recent_runs(conn, 10).unwrap();
    assert_eq!(runs.len(), 1);
    let failed = &runs[0];
    assert_eq!(failed.outcome, "invalid");
    assert_eq!(failed.thread_name, "Nhóm dự án");
    assert_eq!(failed.msg_count, 1);
    assert_eq!((failed.tokens, failed.is_token_estimate), (17_400, false));
    assert_eq!(tokens_since(conn, local_day_start_ms(NOW)).unwrap(), 17_400);
    assert!(
        daily_cap_block(conn, 10_000, NOW).unwrap().is_some(),
        "failed answers use up the daily cap too"
    );
    drop(st);
    let _ = std::fs::remove_dir_all(&dir);
}

#[test]
fn the_run_log_lists_newest_runs_first_with_conversation_names() {
    let st = MessageStore::open(":memory:").unwrap();
    let conn = st.connection();
    insert_thread(conn, "g1", "Nhóm dự án");
    insert_run(
        conn,
        &Run {
            msg_count: 5,
            new_tasks: 2,
            ..run("tasks", NOW - 3 * MIN, (Some(100), Some(20)))
        },
    );
    insert_run(
        conn,
        &Run {
            outcome: "summary",
            ..run("summary", NOW - 2 * MIN, (Some(300), Some(90)))
        },
    );
    record_failure(
        conn,
        "g2",
        "127.0.0.1",
        "deepseek-v4.1-flash",
        "lỗi mạng",
        false,
        None,
        None,
        RunUsage::default(),
        NOW - MIN,
    )
    .unwrap();

    let newest = recent_runs(conn, 2).unwrap();
    assert_eq!(
        newest
            .iter()
            .map(|r| r.outcome.as_str())
            .collect::<Vec<_>>(),
        vec!["error", "summary"]
    );
    assert_eq!(newest[0].thread_id, "g2");
    assert_eq!(
        newest[0].thread_name, "",
        "a conversation that is not stored has no name"
    );
    assert_eq!((newest[0].tokens, newest[0].is_token_estimate), (0, false));

    let all = recent_runs(conn, 10).unwrap();
    assert_eq!(all.len(), 3);
    let tasks = &all[2];
    assert_eq!(tasks.thread_name, "Nhóm dự án");
    assert_eq!(tasks.model, "deepseek-v4.1-flash");
    assert_eq!(
        (tasks.msg_count, tasks.new_tasks, tasks.tokens),
        (5, 2, 120)
    );
}

#[test]
fn run_outcomes_have_vietnamese_labels_and_a_failure_flag() {
    assert_eq!(run_outcome_label("ok"), "Tách việc");
    assert_eq!(run_outcome_label("summary"), "Tóm tắt");
    assert_eq!(run_outcome_label("invalid"), "AI trả lời không đọc được");
    assert_eq!(run_outcome_label("summary_error"), "Tóm tắt lỗi");
    assert_eq!(run_outcome_label("error"), "Gọi AI lỗi");
    for ok in ["ok", "summary"] {
        assert!(!is_failed_outcome(ok), "{ok}");
    }
    for failed in ["invalid", "error", "summary_error"] {
        assert!(is_failed_outcome(failed), "{failed}");
    }
}

#[test]
fn large_numbers_are_grouped_the_vietnamese_way() {
    assert_eq!(group_digits(0), "0");
    assert_eq!(group_digits(999), "999");
    assert_eq!(group_digits(1_000), "1.000");
    assert_eq!(group_digits(17_400), "17.400");
    assert_eq!(group_digits(2_000_000), "2.000.000");
}
