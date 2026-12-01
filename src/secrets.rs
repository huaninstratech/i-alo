//! OS credential storage for app secrets (LLM API key, cloud storage keys).
//!
//! Windows uses Credential Manager (generic credentials persisted per machine, never
//! roaming), macOS the login keychain via `security`, Linux the Secret Service via
//! `secret-tool`. Values come back as [`Zeroizing`] strings and are never logged (ADR 0006).

use std::collections::HashMap;
use std::sync::Mutex;

use anyhow::{anyhow, bail, Result};
use zeroize::Zeroizing;

/// Names one secret: `service` groups the app's items, `account` names the item.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub struct SecretRef {
    pub service: &'static str,
    pub account: &'static str,
}

impl SecretRef {
    /// Credential Manager target name, e.g. `i-alo/llm-api-key`.
    pub fn target(&self) -> String {
        format!("{}/{}", self.service, self.account)
    }
}

/// API key of the OpenAI-compatible LLM provider.
pub const LLM_API_KEY: SecretRef = SecretRef {
    service: "i-alo",
    account: "llm-api-key",
};

/// Largest secret accepted, matching Credential Manager's blob limit.
pub const MAX_SECRET_BYTES: usize = 2560;

/// Reads, writes and deletes secrets in one backing store.
pub trait SecretStore: Send + Sync {
    /// Returns `Ok(None)` when nothing is stored under `r`.
    ///
    /// # Errors
    /// Returns an error when the backing store cannot be reached or holds a non-UTF-8 value.
    fn get(&self, r: SecretRef) -> Result<Option<Zeroizing<String>>>;

    /// Stores `value` under `r`, replacing any previous value.
    ///
    /// # Errors
    /// Returns an error when `value` is blank or longer than [`MAX_SECRET_BYTES`], or the
    /// store rejects the write.
    fn set(&self, r: SecretRef, value: &str) -> Result<()>;

    /// Removes the secret; removing a missing secret succeeds.
    ///
    /// # Errors
    /// Returns an error when the store rejects the deletion.
    fn delete(&self, r: SecretRef) -> Result<()>;

    /// Short Vietnamese name of the store, for status lines.
    fn label(&self) -> &'static str;
}

/// Rejects values no store should hold: blank or over [`MAX_SECRET_BYTES`].
///
/// # Errors
/// Returns a Vietnamese message naming the problem, never the value.
pub fn validate_secret(value: &str) -> Result<()> {
    if value.trim().is_empty() {
        bail!("Khoá trống");
    }
    if value.len() > MAX_SECRET_BYTES {
        bail!("Khoá dài quá {MAX_SECRET_BYTES} byte");
    }
    Ok(())
}

/// Process-local store for tests and platforms without a credential store.
#[derive(Default)]
pub struct MemoryStore {
    items: Mutex<HashMap<SecretRef, Zeroizing<String>>>,
}

impl SecretStore for MemoryStore {
    fn get(&self, r: SecretRef) -> Result<Option<Zeroizing<String>>> {
        let items = self
            .items
            .lock()
            .map_err(|_| anyhow!("Kho khoá tạm bị khoá"))?;
        Ok(items.get(&r).cloned())
    }

    fn set(&self, r: SecretRef, value: &str) -> Result<()> {
        validate_secret(value)?;
        let mut items = self
            .items
            .lock()
            .map_err(|_| anyhow!("Kho khoá tạm bị khoá"))?;
        items.insert(r, Zeroizing::new(value.to_string()));
        Ok(())
    }

    fn delete(&self, r: SecretRef) -> Result<()> {
        let mut items = self
            .items
            .lock()
            .map_err(|_| anyhow!("Kho khoá tạm bị khoá"))?;
        items.remove(&r);
        Ok(())
    }

    fn label(&self) -> &'static str {
        "bộ nhớ tạm"
    }
}

/// The platform credential store.
pub fn default_store() -> &'static dyn SecretStore {
    &PLATFORM_STORE
}

#[cfg(windows)]
static PLATFORM_STORE: windows_store::WinCredStore = windows_store::WinCredStore;
#[cfg(target_os = "macos")]
static PLATFORM_STORE: mac_store::MacKeychainStore = mac_store::MacKeychainStore;
#[cfg(all(unix, not(target_os = "macos")))]
static PLATFORM_STORE: secret_tool_store::SecretToolStore = secret_tool_store::SecretToolStore;

#[cfg(windows)]
pub use windows_store::WinCredStore;

#[cfg(windows)]
mod windows_store {
    use super::{validate_secret, SecretRef, SecretStore};
    use anyhow::{anyhow, bail, Result};
    use windows_sys::Win32::Foundation::{GetLastError, ERROR_NOT_FOUND};
    use windows_sys::Win32::Security::Credentials::{
        CredDeleteW, CredFree, CredReadW, CredWriteW, CREDENTIALW, CRED_PERSIST_LOCAL_MACHINE,
        CRED_TYPE_GENERIC,
    };
    use zeroize::Zeroizing;

    fn wide(s: &str) -> Vec<u16> {
        s.encode_utf16().chain(std::iter::once(0)).collect()
    }

    /// Windows Credential Manager, generic credentials persisted per machine.
    pub struct WinCredStore;

    impl SecretStore for WinCredStore {
        fn get(&self, r: SecretRef) -> Result<Option<Zeroizing<String>>> {
            let target = wide(&r.target());
            let mut cred: *mut CREDENTIALW = std::ptr::null_mut();
            // SAFETY: `target` is NUL-terminated UTF-16 alive for the call; on success the OS owns
            // `cred`, whose blob we copy before releasing it with CredFree exactly once.
            let (blob, err) = unsafe {
                if CredReadW(target.as_ptr(), CRED_TYPE_GENERIC, 0, &mut cred) == 0 {
                    (None, GetLastError())
                } else {
                    let c = &*cred;
                    let bytes = if c.CredentialBlob.is_null() || c.CredentialBlobSize == 0 {
                        Vec::new()
                    } else {
                        std::slice::from_raw_parts(c.CredentialBlob, c.CredentialBlobSize as usize)
                            .to_vec()
                    };
                    CredFree(cred as *const core::ffi::c_void);
                    (Some(Zeroizing::new(bytes)), 0)
                }
            };
            let Some(blob) = blob else {
                if err == ERROR_NOT_FOUND {
                    return Ok(None);
                }
                bail!("Không đọc được Credential Manager (mã {err})");
            };
            let text = std::str::from_utf8(&blob)
                .map_err(|_| anyhow!("Khoá trong Credential Manager không phải UTF-8"))?;
            Ok(Some(Zeroizing::new(text.to_string())))
        }

        fn set(&self, r: SecretRef, value: &str) -> Result<()> {
            validate_secret(value)?;
            let mut target = wide(&r.target());
            let mut user = wide(r.account);
            let mut blob = Zeroizing::new(value.as_bytes().to_vec());
            let cred = CREDENTIALW {
                Type: CRED_TYPE_GENERIC,
                TargetName: target.as_mut_ptr(),
                CredentialBlobSize: blob.len() as u32,
                CredentialBlob: blob.as_mut_ptr(),
                Persist: CRED_PERSIST_LOCAL_MACHINE,
                UserName: user.as_mut_ptr(),
                ..Default::default()
            };
            // SAFETY: every pointer in `cred` borrows a local buffer that outlives the call, and
            // CredWriteW only reads through them.
            let err = unsafe {
                if CredWriteW(&cred, 0) == 0 {
                    GetLastError()
                } else {
                    0
                }
            };
            if err != 0 {
                bail!("Không lưu được vào Credential Manager (mã {err})");
            }
            Ok(())
        }

        fn delete(&self, r: SecretRef) -> Result<()> {
            let target = wide(&r.target());
            // SAFETY: `target` is NUL-terminated UTF-16 alive for the call.
            let err = unsafe {
                if CredDeleteW(target.as_ptr(), CRED_TYPE_GENERIC, 0) == 0 {
                    GetLastError()
                } else {
                    0
                }
            };
            if err != 0 && err != ERROR_NOT_FOUND {
                bail!("Không xoá được khỏi Credential Manager (mã {err})");
            }
            Ok(())
        }

        fn label(&self) -> &'static str {
            "Windows Credential Manager"
        }
    }
}

#[cfg(target_os = "macos")]
mod mac_store {
    use super::{validate_secret, SecretRef, SecretStore};
    use anyhow::{bail, Context, Result};
    use zeroize::Zeroizing;

    /// macOS login keychain through the `security` tool.
    pub struct MacKeychainStore;

    impl SecretStore for MacKeychainStore {
        fn get(&self, r: SecretRef) -> Result<Option<Zeroizing<String>>> {
            let out = std::process::Command::new("security")
                .args([
                    "find-generic-password",
                    "-s",
                    r.service,
                    "-a",
                    r.account,
                    "-w",
                ])
                .output()
                .context("Không gọi được security")?;
            if !out.status.success() {
                return Ok(None);
            }
            let raw = Zeroizing::new(out.stdout);
            Ok(Some(Zeroizing::new(
                String::from_utf8_lossy(&raw).trim().to_string(),
            )))
        }

        fn set(&self, r: SecretRef, value: &str) -> Result<()> {
            validate_secret(value)?;
            let st = std::process::Command::new("security")
                .args([
                    "add-generic-password",
                    "-U",
                    "-s",
                    r.service,
                    "-a",
                    r.account,
                    "-w",
                    value,
                ])
                .status()
                .context("Không gọi được security")?;
            if !st.success() {
                bail!("Không lưu được vào Keychain");
            }
            Ok(())
        }

        fn delete(&self, r: SecretRef) -> Result<()> {
            std::process::Command::new("security")
                .args(["delete-generic-password", "-s", r.service, "-a", r.account])
                .output()
                .context("Không gọi được security")?;
            Ok(())
        }

        fn label(&self) -> &'static str {
            "macOS Keychain"
        }
    }
}

#[cfg(all(unix, not(target_os = "macos")))]
mod secret_tool_store {
    use super::{validate_secret, SecretRef, SecretStore};
    use anyhow::{bail, Context, Result};
    use std::io::Write;
    use zeroize::Zeroizing;

    /// Secret Service (GNOME Keyring, KWallet) through `secret-tool`.
    pub struct SecretToolStore;

    impl SecretStore for SecretToolStore {
        fn get(&self, r: SecretRef) -> Result<Option<Zeroizing<String>>> {
            let out = std::process::Command::new("secret-tool")
                .args(["lookup", "service", r.service, "account", r.account])
                .output()
                .context("Chưa cài secret-tool (libsecret-tools)")?;
            if !out.status.success() || out.stdout.is_empty() {
                return Ok(None);
            }
            let raw = Zeroizing::new(out.stdout);
            Ok(Some(Zeroizing::new(
                String::from_utf8_lossy(&raw)
                    .trim_end_matches('\n')
                    .to_string(),
            )))
        }

        fn set(&self, r: SecretRef, value: &str) -> Result<()> {
            validate_secret(value)?;
            let label = format!("i-alo {}", r.account);
            let mut child = std::process::Command::new("secret-tool")
                .args([
                    "store", "--label", &label, "service", r.service, "account", r.account,
                ])
                .stdin(std::process::Stdio::piped())
                .spawn()
                .context("Chưa cài secret-tool (libsecret-tools)")?;
            if let Some(mut stdin) = child.stdin.take() {
                stdin
                    .write_all(value.as_bytes())
                    .context("Không gửi được khoá cho secret-tool")?;
            }
            if !child
                .wait()
                .context("secret-tool dừng bất thường")?
                .success()
            {
                bail!("Không lưu được vào Secret Service");
            }
            Ok(())
        }

        fn delete(&self, r: SecretRef) -> Result<()> {
            std::process::Command::new("secret-tool")
                .args(["clear", "service", r.service, "account", r.account])
                .output()
                .context("Chưa cài secret-tool (libsecret-tools)")?;
            Ok(())
        }

        fn label(&self) -> &'static str {
            "Secret Service (secret-tool)"
        }
    }
}
