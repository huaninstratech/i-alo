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
  `pull_mobile_msg` is sent. It is cleared in these cases:
  - **when a sync run starts**, and again when its phone phase ends;
  - when the request fails;
  - on account switch;
  - once a backup is accepted (like Zalo PC moving to `SUCCESS`).
- `chat::v1_event_is_ours` applies the matching rules to `transfer_msg` / `syncmsgmb` events.
  `transfer_sync2` (V2, iOS) is unchanged.
- V1 `transfer_error` maps as follows:
  - `status` 2 → `SyncV2MobileIdle`;
  - `status` 1 → `MobileActive`;
  - `error_code` 0 → nothing;
  - otherwise → `SyncV2Error` with that code.
- `sync_debug.log` records:
  - `status` and `error_code` of each event;
  - the import counts (files, matched conversations, rows read, new rows);
  - the `delete_snapshot_mobile_msg` result.

## Verification with a real Android phone (2026-12-01, i-alo test build)

The log was read from the real `%LOCALAPPDATA%\i-alo\sync_debug.log`.

> **Caution:** a process started from the Claude desktop app's shell runs inside its MSIX
> package and sees a virtualized AppData. Read logs from a process started by `explorer.exe`.

1. **First sync:** `pull_mobile_msg` → `user_confirm` → `syncmsg_info` 1–2 s later →
   `V1 nhập gói …: 1788 tin`.
2. **Replays:** at every login, and 2–3 s after `cmd 590` of every new sync, Zalo re-sent the
   previous session's events with the same `public_key` and `pc_name`:
   - `user_confirm`;
   - `syncmsg_info` with the old, expired URL;
   - `transfer_error error_code=0`;
   - `transfer_error error_code=-1`.

   A request left over from the previous run accepted them. The result was `HTTP 400` on the
   old URL, and "Điện thoại báo sao lưu tin nhắn thất bại" from the `-1`. Clearing the request
   when a run starts fixed it: the replays arrive during the 5.5 s V2 probe, before
   `pull_mobile_msg`.
3. **Later sync:** `V1 gói: 26 tệp trong mục lục, 26 tệp tách được, 26 khớp hội thoại, 1792 tin
   đọc, 0 tin mới`. The account database already held 1793 messages, so every message was
   already there.
4. **Fields seen:**
   - The real `transfer_error` events carried `error_code` 0 or -1 and no `status`.
   - No control event carried a `ts` field, so stale events cannot be filtered by age.

The phone shows its "preparing" step and then finishes. The upload of an ~1800-message backup
takes about a second, so the upload step is hardly visible.
