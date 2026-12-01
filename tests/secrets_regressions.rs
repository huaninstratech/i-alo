use zalo_rust::auth::{mask, resolve_key_with, KeySource};
use zalo_rust::secrets::{MemoryStore, SecretStore, LLM_API_KEY, MAX_SECRET_BYTES};

fn env_key_present() -> bool {
    ["I_ALO_LLM_API_KEY", "CTDOZ_API_KEY"]
        .iter()
        .any(|v| std::env::var(v).is_ok_and(|k| !k.trim().is_empty()))
}

#[test]
fn memory_store_round_trips_and_deletes() {
    let store = MemoryStore::default();
    assert!(store.get(LLM_API_KEY).unwrap().is_none());
    store.set(LLM_API_KEY, "sk-test-123").unwrap();
    assert_eq!(
        store.get(LLM_API_KEY).unwrap().unwrap().as_str(),
        "sk-test-123"
    );
    store.delete(LLM_API_KEY).unwrap();
    assert!(store.get(LLM_API_KEY).unwrap().is_none());
    store.delete(LLM_API_KEY).unwrap();
}

#[test]
fn blank_and_oversized_secrets_are_rejected() {
    let store = MemoryStore::default();
    assert!(store.set(LLM_API_KEY, "   ").is_err());
    assert!(store
        .set(LLM_API_KEY, &"x".repeat(MAX_SECRET_BYTES + 1))
        .is_err());
    assert!(store.get(LLM_API_KEY).unwrap().is_none());
}

#[test]
fn stored_key_wins_over_plaintext_settings_key() {
    if env_key_present() {
        return;
    }
    let store = MemoryStore::default();
    store.set(LLM_API_KEY, "sk-from-store").unwrap();
    let (key, source) = resolve_key_with(&store, "sk-from-settings", None);
    assert_eq!(
        (key.as_str(), source),
        ("sk-from-store", KeySource::Keychain)
    );
}

#[test]
fn settings_key_is_used_until_it_is_migrated() {
    if env_key_present() {
        return;
    }
    let store = MemoryStore::default();
    let (key, source) = resolve_key_with(&store, " sk-from-settings ", None);
    assert_eq!(
        (key.as_str(), source),
        ("sk-from-settings", KeySource::Settings)
    );
    let (key, source) = resolve_key_with(&store, "", None);
    assert_eq!((key.as_str(), source), ("", KeySource::None));
}

#[test]
fn mask_never_panics_on_multibyte_keys() {
    assert_eq!(mask(""), "(trống)");
    assert_eq!(mask("abc"), "••••");
    assert_eq!(mask("khoábímậtdàihơntám"), "khoá…ntám");
}

#[cfg(windows)]
#[test]
#[ignore = "writes to the real Windows Credential Manager; run manually"]
fn windows_credential_manager_round_trip() {
    let account: &'static str = Box::leak(format!("test-{}", std::process::id()).into_boxed_str());
    let r = zalo_rust::secrets::SecretRef {
        service: "i-alo-test",
        account,
    };
    let store = zalo_rust::secrets::WinCredStore;
    store.delete(r).unwrap();
    assert!(store.get(r).unwrap().is_none());
    store.set(r, "giá-trị-thử-ü").unwrap();
    assert_eq!(store.get(r).unwrap().unwrap().as_str(), "giá-trị-thử-ü");
    store.delete(r).unwrap();
    assert!(store.get(r).unwrap().is_none());
}
