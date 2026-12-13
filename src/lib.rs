pub mod account_manager;
/// Application passcode lock config, PBKDF2-HMAC-SHA256 verification, and sleep/idle policy.
pub mod app_lock;
pub mod audio;
pub mod background_accounts;
pub mod call;
pub mod chat;
pub mod clock;
pub mod crypto;
pub mod doc_preview;
pub mod endpoints;
pub mod feed;
/// Gateway mode: one machine keeps the Zalo session, paired devices relay through it (ADR 0004).
pub mod gateway;
/// Scan of the private network for gateways waiting to be paired (ADR 0004).
pub mod gateway_discovery;
pub mod gui;
pub mod history_sync;
pub mod logger;
pub mod login;
pub mod media;
pub mod message_model;
/// Exact quoted-message references in loaded conversations.
pub mod message_navigation;
pub mod param_cipher;
/// Group poll detail, vote state and request params.
pub mod poll;
pub mod qr;
pub mod reactions;
pub mod session;
/// One GUI process per data folder: instance lock and "show window" requests.
pub mod single_instance;
pub mod socket;
pub mod storage_manager;
pub mod store;
pub mod group_llm;
pub mod group_stats;
pub mod group_watch;
pub mod tui;
pub mod ui;
pub mod unread;
pub mod voip_log;
pub mod zalo_pc_migrate;
pub mod zproto_host;

/// Writable storage selection and private atomic session writes.
pub mod data_dir;
/// Bounded media downloads, cache isolation, and resource admission.
pub mod media_resources;
/// Bounded release downloads and transactional installation.
pub mod updater;
/// Scheduled message queue backed by SQLite (#38, #24).
pub mod scheduler;
/// Local HTTP REST API, MCP JSON-RPC 2.0 server, and auto-reply rules (#35).
pub mod agent;
pub mod api_mcp;
pub mod auth;
pub mod llm;
/// OS credential storage (Windows Credential Manager, macOS Keychain, Secret Service).
pub mod secrets;
/// AI task extraction from conversations the user enabled (ADR 0007).
pub mod ai_tasks;
/// IDrive e2 (S3-compatible) storage client and settings (ADR 0008).
pub mod cloud;
/// Fire-and-forget OS desktop banners + notification sound for chat events.
/// Shared backend for chat/message/reaction banners
/// (DailyNotifier is intentionally NOT used: its payload is hardcoded generic).
pub mod os_notify;
pub mod thread_script;
pub mod tg_bridge;

/// Native notification authorization without delivery.
pub mod native_notifications;

#[cfg(any(windows, test))]
mod clipboard_dib;
