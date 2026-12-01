//! API key storage for LLM providers (i-alo's own auth, NOT opencode's).
//!
//! Priority: env (`CTDOZ_API_KEY` / per-vendor `<NAME>_API_KEY`) → OS credential store
//! (`i-alo/llm-api-key`, see [`crate::secrets`]) → settings field. Never reads another
//! app's auth files.
//!
//! Commands (via `i-alo --auth ...`):
//! - `status` [provider] : where the key would come from (value masked).
//! - `set <key>` : store in the OS credential store.
//! - `clear` : delete from the OS credential store.

use anyhow::Result;

use crate::secrets::{SecretStore, LLM_API_KEY};

pub const SERVICE: &str = LLM_API_KEY.service;
pub const ACCOUNT: &str = LLM_API_KEY.account;

/// Where the effective key came from (value never logged).
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum KeySource {
    Env,
    Keychain,
    Settings,
    None,
}

/// Resolve the effective key against `store`. `settings_key`: value from app_settings.json.
/// If `env_name` is Some, that env var wins over generic `CTDOZ_API_KEY`.
pub fn resolve_key_with(
    store: &dyn SecretStore,
    settings_key: &str,
    env_name: Option<&str>,
) -> (String, KeySource) {
    if let Some(name) = env_name {
        if let Ok(k) = std::env::var(name) {
            if !k.trim().is_empty() {
                return (k, KeySource::Env);
            }
        }
    }
    if let Ok(k) = std::env::var("CTDOZ_API_KEY") {
        if !k.trim().is_empty() {
            return (k, KeySource::Env);
        }
    }
    if let Ok(Some(k)) = store.get(LLM_API_KEY) {
        if !k.trim().is_empty() {
            return (k.trim().to_string(), KeySource::Keychain);
        }
    }
    if !settings_key.trim().is_empty() {
        return (settings_key.trim().to_string(), KeySource::Settings);
    }
    (String::new(), KeySource::None)
}

/// Resolve the effective key against the platform credential store.
pub fn resolve_key_for(settings_key: &str, env_name: Option<&str>) -> (String, KeySource) {
    resolve_key_with(crate::secrets::default_store(), settings_key, env_name)
}

/// Back-compat: generic resolution without vendor env.
pub fn resolve_key(settings_key: &str) -> (String, KeySource) {
    resolve_key_for(settings_key, None)
}

pub fn describe_source(s: KeySource) -> &'static str {
    match s {
        KeySource::Env => "biến môi trường",
        KeySource::Keychain => "kho khoá hệ điều hành (i-alo/llm-api-key)",
        KeySource::Settings => "app_settings.json (chưa chuyển sang kho khoá)",
        KeySource::None => "chưa có",
    }
}

/// Read the key stored in the OS credential store.
///
/// # Errors
/// Returns an error when the store is unreachable or holds no key.
pub fn keychain_get() -> Result<String> {
    match crate::secrets::default_store().get(LLM_API_KEY)? {
        Some(k) => Ok(k.to_string()),
        None => anyhow::bail!("Chưa lưu API key (dùng --auth set)"),
    }
}

/// Store the key in the OS credential store.
///
/// # Errors
/// Returns an error when the key is blank or the store rejects the write.
pub fn keychain_set(key: &str) -> Result<()> {
    crate::secrets::default_store().set(LLM_API_KEY, key.trim())
}

/// Delete the key from the OS credential store.
///
/// # Errors
/// Returns an error when the store rejects the deletion.
pub fn keychain_clear() -> Result<()> {
    crate::secrets::default_store().delete(LLM_API_KEY)
}

/// Show at most the first and last four characters of a key.
pub fn mask(key: &str) -> String {
    let chars: Vec<char> = key.chars().collect();
    if chars.is_empty() {
        "(trống)".to_string()
    } else if chars.len() <= 8 {
        "••••".to_string()
    } else {
        let head: String = chars[..4].iter().collect();
        let tail: String = chars[chars.len() - 4..].iter().collect();
        format!("{head}…{tail}")
    }
}
