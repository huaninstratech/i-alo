# Phone sync V1: which control events count

## Goal

Make "Đồng bộ tin nhắn từ điện thoại" on Android (Sync V1, `pull_mobile_msg`) react to the
phone's control events the way Zalo PC does. Before this change every V1 `transfer_error`
ended the sync with "⚠️ Lỗi đồng bộ từ điện thoại (mã -1): Điện thoại báo lỗi đồng bộ".

## Symptom (i-alo 0.1.6, `sync_debug.log`, 2026-11-30 and 2026-12-01)

```text
V2 không phản hồi sau 5.5s (Android / V1) -> chuyển sang pull_mobile_msg (cmd 12000)
V1 pull_mobile_msg response: error_code=0
ctrl syncmsgmb: act=user_confirm user_action=Some(1) has_url=false
ctrl syncmsgmb: act=syncmsg_info user_action=None has_url=true
bỏ qua BackupReady trùng: <md5>.db.crypt
ctrl syncmsgmb: act=transfer_error user_action=None has_url=false
sync v2 error: sync= err=-1 last=false msg=Điện thoại báo lỗi đồng bộ
```

- `err=-1` means the parser found neither `errorCode` nor `err`: V1 names the field
  `error_code`.
- The same `user_confirm` / `syncmsg_info` / `transfer_error` triple, with the same backup
  file, arrived again at every later login (three times), with no sync request sent.

## Source

Zalo PC 26.11.20, `resources/app.asar` (161,764,224 bytes, SHA-256 prefix `b4a0ed52e24ed378`),
installed under `%LOCALAPPDATA%\Programs\Zalo\Zalo-26.11.20`:

| Byte offset | What |
| ---: | :--- |
| 63071811 | module `"+Mel"`: the V1 event predicates |
| 63073077 | `isBackupFail:(e,t)=>"transfer_error"===n&&0!==a.error_code&&e.hostName===a.pc_name&&e.publicKey===a.public_key` |
| 113909522 | `this.handleCtrlEvents=e=>{…}`: returns at once when there is no sync session ("received control event but no session") |
| 113911594 | `if(Mb.a.isBackupFail(t,i))return void this.machine.send("ERR_BACKUP_FAIL")` |

Predicates in `"+Mel"` (`e` = the current session, `t` = the event, `a` = `t.data`):

| Predicate | Condition |
| :--- | :--- |
| `isUserConfirm` | `user_confirm`, `user_action` 1 or 3, `pc_name` and `public_key` match |
| `isUserReject` | `user_confirm`, `user_action` 0, both match |
| `isMobileRestoring` | `user_confirm`, `user_action` 2, both match |
| `isMobileIdle` | `transfer_error`, `status` 2, both match |
| `isMobileActive` | `transfer_error`, `status` 1, both match |
| `isBackupSuccess` | `syncmsg_info`, `public_key` matches (no `pc_name` check) |
| `isBackupFail` | `transfer_error`, `error_code !== 0`, both match |

`handleCtrlEvents` checks them in this order: confirm, reject, idle, active (the last two
behind the `isEnableSyncIdleMobileState` flag), backup success (parses `db_info`, saves the
backup, `SUCCESS`), backup fail, restoring. Anything else is logged as "unknown control
event" and ignored.

## Conclusions

1. `transfer_error` is also the phone's state report. `status` 1 (active) and 2 (idle) are not
   failures; only a non-zero `error_code` is. A missing `error_code` counts as non-zero, as in
   JavaScript `0 !== undefined`.
2. Events of another request are ignored. `pc_name` is the Windows computer name, so Zalo PC
   on the same machine sends the same `pc_name`; only `public_key` tells the two apart.
3. With no request in flight, every V1 event is ignored, so the replay at login does nothing.

## i-alo change

- `history_sync::set_v1_sync_identity` records `(pc_name, public_key)` when
  `pull_mobile_msg` is sent. It is cleared when the request fails, on account switch, and
  once a backup is accepted, like Zalo PC moving to `SUCCESS`.
- `chat::v1_event_is_ours` applies the matching rules to `transfer_msg` / `syncmsgmb`
  events. `transfer_sync2` (V2, iOS) is unchanged.
- V1 `transfer_error` maps as follows:
  - `status` 2 → `SyncV2MobileIdle`;
  - `status` 1 → `MobileActive`;
  - `error_code` 0 → nothing;
  - otherwise → `SyncV2Error` with that code.
- The log line now records `status` and `error_code`, and the outcome of the backup import.

Tests: `tests/protocol_phone_sync_v1.rs`. Frames there are built from the field names above, not
captured from a real phone.

## Still unverified

The real phone's `transfer_error` values (`status`, `error_code`) were not captured: the old
parser did not log them. The next real sync writes them to `sync_debug.log`.
