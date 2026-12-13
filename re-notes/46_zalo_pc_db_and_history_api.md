# 46 — Zalo PC Local DB Encryption & Full Conversation History APIs

Target: Zalo PC `26.11.12` (`%LOCALAPPDATA%\Programs\Zalo\Zalo-26.11.12\resources\app.asar`) and `%APPDATA%\ZaloData\Database\_production\<userId>\`.

Evidence tags: `[O]` = observed directly in shipped `app.asar` bundles or local SQLite headers; `[I]` = inferred from observed call sites.

---

## 1. Local SQLite Encryption Architecture (`preload-sqlite.js`, `compact-app-pc.js`)

1. **Per-account partitioned database layout `[O]`:**
   - Index database: `<ZaloData>/Database/_production/<userId>/Core/Index.db`
     - Tables include `friends_info`, `friend`, `[group]`, `group_info`, and `conversation`.
   - Per-conversation message databases: `<ZaloData>/Database/_production/<userId>/Core/Message/<convId>.db`
     - 1-1 conversations use `<userId>.db`; groups use `g<groupId>.db`; un-checkpointed edits sit in sibling `.db-wal` / `.db-shm` WAL files.
     - Table `message` schema (`compact-app-pc.0cd2e653e67efaa4bf4b.js@17642610`): `msgId` (PK), `cliMsgId`, `fromUid`, `toUid`, `dName`, `msgType` (INTEGER), `sendDttm` (TEXT ms), `message` (JSON/XOR), `quote` (JSON), `act`, `action`, `paramsExt`, etc.
2. **SQLCipher v4 page encryption `[O]`:**
   - `preload-sqlite.js@1605762` (`st()`): opens `node_sqlite3.Database` and executes `PRAGMA key="<cipherKey>";` followed by `WAL`, `journal_size_limit`, `wal_autocheckpoint`, `synchronous`, `busy_timeout`.
   - `compact-app-pc.js@15384632` & `@18897898`: per-user databases pass `getUserScopeKey()` (`authWaiter.promise.UIN`), which is populated during login from `dkey` (`getLoginInfo` / `getStatusQRCode`, `@11813460`, `@11814694`) — a 32-character lowercase hexadecimal string.
   - Standard SQLCipher v4 profile observed in file headers & verified on local `Index.db`:
     - `page_size = 4096`, `reserve = 80`, KDF = PBKDF2-HMAC-SHA512 (256,000 iterations) using the 16-byte page-0 salt, AES-256-CBC with per-page 16-byte IV at `page[4016..4032]`.
   - Sibling `-wal` frames carry standard SQLite WAL headers (`0x377f0682` / `0x377f0683`, 32-byte WAL header + repeated 24-byte frame header + 4096-byte encrypted page with its own `reserve` IV) up to the last frame with `db_size_after_commit > 0`.
3. **Row-level field XOR transform (`BasicEncryption` / `z_ecrp_`) `[O]`:**
   - `compact-app-pc.js@17646800`: `Message` table SQLite transform uses `BasicEncryption` on `sentiveFields: ["message"]`, repeating-XORing UTF-16 code units against the same 32-char `dkey`.
   - Legacy / unencrypted Zalo PC databases have plaintext SQLite (`SQLite format 3\0`) headers and plaintext JSON/string payloads in `message`.
4. **Multi-account offline `dkey` recovery from LevelDB (`z_ecrp_`) `[O]`:**
   - `compact-app-pc.js@16254669`: `Partitions/zalo/Local Storage/leveldb/*.ldb` (Snappy-compressed LevelDB SSTables) and `*.log` store per-slot `z_ecrp_`-prefixed entries keyed as `<slot>_<itemName>` where `z_ecrp_` uses the same repeating 32-char `dkey` XOR.
   - Reliable known-plaintext cribs across slots:
     - `<slot>_citk` decrypts to `"citv"` (first 4 chars).
     - `<slot>_last-time-renew-session` and `<slot>_ttl-v1-saved` are 13-digit epoch timestamps (digits `'0'..='9'`).
     - `<slot>_fas` decrypts to a JSON array starting with `[{"k":"` or `[]`.
     - `<slot>_list_recent_g_search_v2` decrypts to JSON starting with `{"version":<n>,"list_recent":[` or `{"list_recent":[`.
     - Sliding structural JSON cribs (`"list_recent":[`, `","v":"`, `"displayName":"`, `"userId":"`, `"timestamp":`, etc.) + `[0-9a-f]` key alphabet and printable JSON character filtering resolve remaining key positions cleanly without hardcoding any secret key.

---

## 2. Numeric `msgType` Table (`compact-app-pc.js@1696480`) `[O]`

| `msgType` | Constant | Normalized `i-alo` type |
| ---: | :--- | :--- |
| `1` | `MSG_TEXT` | `webchat` |
| `2`, `11` | `MSG_PHOTO`, `MSG_PHOTO_2` | `chat.photo` |
| `3` | `MSG_VOICE` | `chat.voice` |
| `4`, `13`, `401..=404` | `MSG_STICKER`, `MSG_AI_STICKER`, `MSG_FSS_STICKER`, `MSG_NATIVE_STICKER`, `MSG_PHOTO_STICKER`, `MSG_STICKER_2` | `chat.sticker` |
| `5` | `MSG_DOODLE` | `chat.doodle` |
| `6` | `MSG_CONTACT` | `chat.recommended` / `chat.link` |
| `7` | `MSG_GIF` | `chat.gif` |
| `17` | `MSG_LOCATION` | `chat.location.new` |
| `18` | `MSG_VIDEO` | `chat.video.msg` |
| `19`, `23` | `MSG_FILE`, `MSG_FOLDER` | `share.file` |
| `20` | `MSG_UNDO` | `chat.undo` |
| `21` | `MSG_OA` | `chat.list.action` |
| `25` | `MSG_ECARD` | `chat.ecard` |
| `26` | `MSG_POLL` | `group.poll` |
| `-27` | `MSG_DEL_EVERYONE` | `chat.delete.everyone` |
| `601` | `MSG_CALL` | `chat.call` |
| `1805` | `MSG_LINK_CLIENT` | `chat.link` |
| `2506` | `MSG_TODO` | `chat.todo` |

---

## 3. Cloud & Conversation History APIs (`compact-app-pc.js`) `[O]`

1. **Cloud Message endpoints on `group_cloud_message` (`tt-group-cm.api.zaloapp.com`):**
   - `12506` `GET /api/cm/getrecentv2`: newest cloud page (`groupId`, `globalMsgId`, `count`, `msgIds`, `imei`, `src`, optional `isOA=1`). Query appends `&nretry=0`.
   - `12507` `GET /api/cm/getoldv2`: cold-storage older pages (`isOld=1`, `src=3`).
   - `12508` `GET /api/cm/rgetv2`: jump to message (`msgJump=1`) or load bottom (`msgJump=0`).
   - `12504` `GET /api/cm/getpath`: path around a target message (`reverse=0|1`).
   - `12503` `GET /api/cm/mget`: batch first-login cloud sync (`{groupIds: [...]}`).
   - `12300` `GET /api/conv/cm/grOfl`: conversations with offline cloud messages (`{queueInfo, lastActId, lastMsgId}`).
   - `11240` `GET /api/group/history`: legacy group history (`{grid, count}`).
2. **Scope & 1-1 history behavior (`compact-app-pc.js@1609391`, `apiEnable`):**
   - Server cloud history (`/api/cm/*`) is enabled **only** for Group conversations (`g<id>`) and "Cloud của tôi" (`sendToMeId`).
   - Calling `/api/cm/*` for 1-1 chats returns `error_code = 10002` ("not supported / no cloud history"). Complete 1-1 history on desktop comes from either migrating the local Zalo PC SQLite store or running cross-device phone sync (`cmd 590` V2 / `cmd 12000` `pull_mobile_msg` V1).

