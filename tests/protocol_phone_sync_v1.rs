//! Phone sync V1 (`pull_mobile_msg`) control events follow Zalo PC 26.11.20
//! (`re-notes/45_phone_sync_v1_events.md`). Frames are built from Zalo PC's field names; no
//! real phone data.

use serde_json::{json, Value};
use zalo_rust::chat::{
    extract_mobile_sync_controls, extract_mobile_sync_controls_for, v1_event_is_ours,
    MobileSyncControlEvent,
};
use zalo_rust::history_sync::{set_v1_sync_identity, v1_sync_identity};

const PC: &str = "THINKPAD";
const OUR_KEY: &str = "MIIBIjANBgkqhkiG9w0BAQEFAAOCAQ8AMIIBCgKCAQEAour";
const ZALO_PC_KEY: &str = "MIIBIjANBgkqhkiG9w0BAQEFAAOCAQ8AMIIBCgKCAQEAzpc";
const OURS: Option<(&str, &str)> = Some((PC, OUR_KEY));

/// One `lp_control` / WebSocket control payload with a single V1 event.
fn control(act_type: &str, act: &str, data: Value) -> Value {
    json!({
        "controls": [{
            "content": {
                "act_type": act_type,
                "act": act,
                "data": data.to_string(),
            }
        }]
    })
}

fn v1(act: &str, data: Value) -> Value {
    control("syncmsgmb", act, data)
}

fn backup_info(key: &str) -> Value {
    json!({
        "pc_name": PC,
        "public_key": key,
        "url": "https://example.invalid/backup.db.crypt",
        "file_name": "backup.db.crypt",
        "encrypted_key": "ZW5j",
        "checksum_code": "abc",
        "db_info": "{\"backup_db\":{\"msg_thread\":2,\"msg_total\":10}}",
    })
}

#[test]
fn user_confirm_of_our_request_is_accepted() {
    let frame = v1(
        "user_confirm",
        json!({"pc_name": PC, "public_key": OUR_KEY, "user_action": 1}),
    );
    assert_eq!(
        extract_mobile_sync_controls_for(&frame, OURS),
        vec![MobileSyncControlEvent::UserConfirmed]
    );
}

#[test]
fn events_of_zalo_pc_on_the_same_machine_are_ignored() {
    let confirm = v1(
        "user_confirm",
        json!({"pc_name": PC, "public_key": ZALO_PC_KEY, "user_action": 1}),
    );
    let backup = v1("syncmsg_info", backup_info(ZALO_PC_KEY));
    let failed = v1(
        "transfer_error",
        json!({"pc_name": PC, "public_key": ZALO_PC_KEY, "error_code": 3}),
    );
    for frame in [confirm, backup, failed] {
        assert!(extract_mobile_sync_controls_for(&frame, OURS).is_empty());
    }
}

#[test]
fn v1_events_are_ignored_when_no_request_is_in_flight() {
    let backup = v1("syncmsg_info", backup_info(OUR_KEY));
    assert!(extract_mobile_sync_controls_for(&backup, None).is_empty());
    assert!(v1_event_is_ours("syncmsg_info", &backup_info(OUR_KEY), None).is_err());
}

#[test]
fn backup_ready_needs_only_the_public_key() {
    let mut data = backup_info(OUR_KEY);
    data["pc_name"] = json!("ANOTHER-NAME");
    let events = extract_mobile_sync_controls_for(&v1("syncmsg_info", data), OURS);
    assert_eq!(
        events,
        vec![MobileSyncControlEvent::BackupReady {
            url: "https://example.invalid/backup.db.crypt".into(),
            file_name: "backup.db.crypt".into(),
            encrypted_key: "ZW5j".into(),
            checksum: "abc".into(),
        }]
    );
}

#[test]
fn user_confirm_with_another_pc_name_is_ignored() {
    let frame = v1(
        "user_confirm",
        json!({"pc_name": "OTHER", "public_key": OUR_KEY, "user_action": 1}),
    );
    assert!(extract_mobile_sync_controls_for(&frame, OURS).is_empty());
}

#[test]
fn transfer_error_status_reports_are_not_failures() {
    let active = v1(
        "transfer_error",
        json!({"pc_name": PC, "public_key": OUR_KEY, "status": 1, "error_code": 0}),
    );
    let idle = v1(
        "transfer_error",
        json!({"pc_name": PC, "public_key": OUR_KEY, "status": "2"}),
    );
    let no_error = v1(
        "transfer_error",
        json!({"pc_name": PC, "public_key": OUR_KEY, "error_code": 0}),
    );
    assert_eq!(
        extract_mobile_sync_controls_for(&active, OURS),
        vec![MobileSyncControlEvent::MobileActive]
    );
    assert_eq!(
        extract_mobile_sync_controls_for(&idle, OURS),
        vec![MobileSyncControlEvent::SyncV2MobileIdle {
            sync_id: String::new()
        }]
    );
    assert!(extract_mobile_sync_controls_for(&no_error, OURS).is_empty());
}

#[test]
fn transfer_error_with_a_non_zero_error_code_fails_the_backup() {
    let frame = v1(
        "transfer_error",
        json!({"pc_name": PC, "public_key": OUR_KEY, "error_code": "7"}),
    );
    let missing = v1(
        "transfer_error",
        json!({"pc_name": PC, "public_key": OUR_KEY}),
    );
    let failure = |err: i64| MobileSyncControlEvent::SyncV2Error {
        sync_id: String::new(),
        err,
        message: "Điện thoại báo sao lưu tin nhắn thất bại".into(),
        is_last: true,
    };
    assert_eq!(
        extract_mobile_sync_controls_for(&frame, OURS),
        vec![failure(7)]
    );
    assert_eq!(
        extract_mobile_sync_controls_for(&missing, OURS),
        vec![failure(-1)]
    );
}

#[test]
fn sync_v2_transfer_error_is_unchanged() {
    let frame = control(
        "transfer_sync2",
        "transfer_error",
        json!({"syncId": "s1", "errorCode": 502, "isLast": 0}),
    );
    assert_eq!(
        extract_mobile_sync_controls_for(&frame, None),
        vec![MobileSyncControlEvent::SyncV2Error {
            sync_id: "s1".into(),
            err: 502,
            message: "Điện thoại báo lỗi đồng bộ".into(),
            is_last: false,
        }]
    );
}

#[test]
fn process_wide_identity_gates_v1_events() {
    let frame = v1(
        "user_confirm",
        json!({"pc_name": PC, "public_key": OUR_KEY, "user_action": 1}),
    );
    set_v1_sync_identity(Some((PC.to_string(), OUR_KEY.to_string())));
    assert_eq!(
        v1_sync_identity(),
        Some((PC.to_string(), OUR_KEY.to_string()))
    );
    assert_eq!(
        extract_mobile_sync_controls(&frame),
        vec![MobileSyncControlEvent::UserConfirmed]
    );
    set_v1_sync_identity(None);
    assert!(extract_mobile_sync_controls(&frame).is_empty());
}

#[test]
fn a_leftover_request_is_cleared_before_the_next_sync_replays_arrive() {
    // Zalo replays the previous session's events (same key, same pc_name) when a new sync
    // starts. The run clears the request first, so they are ignored until pull_mobile_msg
    // is sent again (re-notes/45, real log 2026-12-01 16:55).
    let replayed_failure = v1(
        "transfer_error",
        json!({"pc_name": PC, "public_key": OUR_KEY, "error_code": -1}),
    );
    set_v1_sync_identity(Some((PC.to_string(), OUR_KEY.to_string())));
    set_v1_sync_identity(None);
    assert!(extract_mobile_sync_controls(&replayed_failure).is_empty());
}
