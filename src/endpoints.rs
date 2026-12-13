//! Working endpoint table, taken from a live Zalo Web session (2026-10-21).
//!
//! Replaces guesswork with observed values. Every entry below answered `error_code 0`
//! during a real QR-authenticated session.

/// Service map as returned by `zpw_service_map_v3` on `chat.zalo.me`.
///
/// Note the domains are `*.chat.zalo.me`, **not** `*.zaloapp.com` — the PC bundle's
/// default table is stale for the web/QR session flavour.
pub const SERVICE_MAP_V3: &[(&str, &str)] = &[
    ("profile", "https://tt-profile-wpa.chat.zalo.me"),
    ("friend", "https://tt-friend-wpa.chat.zalo.me"),
    ("conversation", "https://tt-convers-wpa.chat.zalo.me"),
    ("chat", "https://tt-chat3-wpa.chat.zalo.me"),
    ("group", "https://tt-group-wpa.chat.zalo.me"),
    ("sticker", "https://tt-sticker-wpa.chat.zalo.me"),
    ("alias", "https://tt-alias-wpa.chat.zalo.me"),
    ("label", "https://label-wpa.chat.zalo.me"),
    ("reaction", "https://reaction.chat.zalo.me"),
    ("emoji_status", "https://emoji-status.chat.zalo.me"),
    ("zcloud", "https://zcld.chat.zalo.me"),
    ("file", "https://tt-files-wpa.chat.zalo.me"),
    ("voice_call", "https://voicecall-wpa.chat.zalo.me"),
];

/// `zpw_ctrs_new[0]` — conversation control plane.
pub const CONVERS_CTL: &str = "https://p5-ctl-chat.zaloapp.com";

/// `zpw_chts_new[0]` — message plane.
pub const MSG_CHAT: &str = "https://p5-msg-chat.zaloapp.com";

/// Auth host for `reqqr` / password login.
pub const AUTH: &str = "https://wpa.zaloapp.com";

/// Base host that serves `getServerInfo` for an authenticated web session.
pub const WPA_CHAT: &str = "https://wpa.chat.zalo.me";

/// Group board (pinned messages / notes / reminders). Zalo PC resolves this through
/// `apiGroupBoard = https://groupboard-wpa.api.${domain}`; web sessions answer on the
/// `chat.zalo.me` flavour, which is what the live capture came from (`friendboard-wpa.chat.zalo.me`).
pub const GROUP_BOARD: &str = "https://groupboard-wpa.chat.zalo.me";

/// Friend board (pinned messages in a 1-1 chat). Confirmed by a live Zalo Web capture:
/// `GET https://friendboard-wpa.chat.zalo.me/api/friendboard/create?...&params=<AES>`.
pub const FRIEND_BOARD: &str = "https://friendboard-wpa.chat.zalo.me";

/// Legacy board host (`apiBoardDomain`); kept as a fallback for `/api/board/pin`.
pub const BOARD: &str = "https://board-wpa.chat.zalo.me";

/// Group & "Cloud của tôi" message history host (`group_cloud_message`).
pub const GROUP_CLOUD_MSG: &str = "https://tt-group-cm.api.zaloapp.com";

/// Look up a service domain by key.
pub fn service(key: &str) -> Option<&'static str> {
    SERVICE_MAP_V3
        .iter()
        .find(|(k, _)| *k == key)
        .map(|(_, v)| *v)
}

/// Whether `host` is an IDrive e2 S3 endpoint (`*.idrivee2.com` or `*.idrivee2-<n>.com`).
pub fn is_idrive_e2_host(host: &str) -> bool {
    let host = host.trim().trim_end_matches('.').to_ascii_lowercase();
    if host.ends_with(".idrivee2.com") {
        return true;
    }
    let Some(rest) = host.strip_suffix(".com") else {
        return false;
    };
    let Some(label) = rest.rsplit('.').next() else {
        return false;
    };
    rest.contains('.')
        && label
            .strip_prefix("idrivee2-")
            .is_some_and(|n| !n.is_empty() && n.bytes().all(|b| b.is_ascii_digit()))
}

/// Normalize an IDrive e2 endpoint to `https://host`, refusing other schemes, ports,
/// credentials, paths and hosts outside IDrive e2.
///
/// # Errors
/// Returns a Vietnamese message naming what is wrong.
pub fn validate_e2_endpoint(endpoint: &str) -> Result<String, String> {
    let raw = endpoint.trim();
    let with_scheme = if raw.contains("://") {
        raw.to_string()
    } else {
        format!("https://{raw}")
    };
    let url = reqwest::Url::parse(&with_scheme)
        .map_err(|_| "Endpoint e2 không phải URL hợp lệ".to_string())?;
    if url.scheme() != "https" {
        return Err("Endpoint e2 phải dùng https".into());
    }
    if !url.username().is_empty() || url.password().is_some() {
        return Err("Endpoint e2 không được chứa tài khoản/mật khẩu".into());
    }
    if url.port().is_some_and(|p| p != 443) {
        return Err("Endpoint e2 chỉ dùng cổng 443".into());
    }
    if !(url.path() == "/" || url.path().is_empty()) || url.query().is_some() {
        return Err("Endpoint e2 chỉ gồm tên máy chủ, không có đường dẫn".into());
    }
    let host = url.host_str().unwrap_or_default().to_ascii_lowercase();
    if !is_idrive_e2_host(&host) {
        return Err(format!("«{host}» không phải endpoint IDrive e2"));
    }
    Ok(format!("https://{host}"))
}

/// Host suffixes of Zalo's media CDNs; only files from these hosts are mirrored to e2.
pub const ZALO_MEDIA_CDN_SUFFIXES: &[&str] = &["zdn.vn", "zadn.vn", "dlfl.vn", "dlmd.me"];

/// Whether `url` is an http(s) link on a Zalo media CDN host (sticker hosts excluded).
pub fn is_zalo_media_url(url: &str) -> bool {
    let Ok(parsed) = reqwest::Url::parse(url.trim()) else {
        return false;
    };
    if !matches!(parsed.scheme(), "http" | "https") {
        return false;
    }
    let host = parsed.host_str().unwrap_or_default().to_ascii_lowercase();
    !host.starts_with("stc-")
        && ZALO_MEDIA_CDN_SUFFIXES
            .iter()
            .any(|s| host == *s || host.ends_with(&format!(".{s}")))
}
