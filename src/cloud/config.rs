//! Cloud storage settings in `cloud_config.json` (data folder); the secret access key lives
//! in the OS credential store (ADR 0006), never in this file.

use std::path::Path;

use anyhow::{anyhow, Result};
use serde::{Deserialize, Serialize};
use zeroize::Zeroizing;

use super::s3::S3Client;
use super::sigv4::Credentials;
use crate::secrets::{SecretRef, SecretStore};

/// File name inside the data folder.
pub const CONFIG_FILE: &str = "cloud_config.json";

/// Credential-store entry of the e2 secret access key.
pub const E2_SECRET: SecretRef = SecretRef {
    service: "i-alo",
    account: "e2-secret-access-key",
};

/// Which attachments are copied to e2 (used by the media mirror).
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(default)]
pub struct MirrorConfig {
    pub enabled: bool,
    pub photos: bool,
    pub voice: bool,
    pub files: bool,
    pub videos: bool,
    /// Also copy attachments of messages already in history.
    pub backfill: bool,
    /// Larger files are skipped.
    pub max_file_mb: u32,
}

impl Default for MirrorConfig {
    fn default() -> Self {
        Self {
            enabled: false,
            photos: true,
            voice: true,
            files: true,
            videos: true,
            backfill: true,
            max_file_mb: 200,
        }
    }
}

/// Encrypted message-database backups (used by the backup job).
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(default)]
pub struct BackupConfig {
    pub enabled: bool,
    pub interval_hours: u32,
    pub keep: u32,
}

impl Default for BackupConfig {
    fn default() -> Self {
        Self {
            enabled: false,
            interval_hours: 24,
            keep: 7,
        }
    }
}

/// Connection and feature settings for IDrive e2.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(default)]
pub struct CloudConfig {
    pub endpoint: String,
    pub region: String,
    pub bucket: String,
    pub access_key_id: String,
    pub path_style: bool,
    pub mirror: MirrorConfig,
    pub backup: BackupConfig,
}

impl Default for CloudConfig {
    fn default() -> Self {
        Self {
            endpoint: String::new(),
            region: String::new(),
            bucket: String::new(),
            access_key_id: String::new(),
            path_style: true,
            mirror: MirrorConfig::default(),
            backup: BackupConfig::default(),
        }
    }
}

impl CloudConfig {
    /// Endpoint, bucket and access key id are filled in.
    pub fn is_configured(&self) -> bool {
        !self.endpoint.trim().is_empty()
            && !self.bucket.trim().is_empty()
            && !self.access_key_id.trim().is_empty()
    }

    /// Read `path`; a missing or unreadable file yields the defaults.
    pub fn load_from(path: &Path) -> Self {
        std::fs::read_to_string(path)
            .ok()
            .and_then(|s| serde_json::from_str(&s).ok())
            .unwrap_or_default()
    }

    /// Write `path` atomically with private permissions.
    ///
    /// # Errors
    /// Returns an error when serialization or the write fails.
    pub fn save_to(&self, path: &Path) -> Result<()> {
        let json = serde_json::to_string_pretty(self)?;
        crate::data_dir::write_private_atomic(path, json.as_bytes())
    }

    /// Build a client using the secret from `store`.
    ///
    /// # Errors
    /// Returns a Vietnamese error when settings are incomplete, the endpoint is not an
    /// IDrive e2 https endpoint, or no secret key is stored.
    pub fn client(&self, store: &dyn SecretStore) -> Result<S3Client> {
        if !self.is_configured() {
            return Err(anyhow!("Chưa nhập đủ endpoint, bucket và access key"));
        }
        let endpoint =
            crate::endpoints::validate_e2_endpoint(&self.endpoint).map_err(|e| anyhow!(e))?;
        let secret = store
            .get(E2_SECRET)?
            .ok_or_else(|| anyhow!("Chưa lưu secret key e2"))?;
        S3Client::new(
            &endpoint,
            &self.region,
            &self.bucket,
            self.path_style,
            Credentials {
                access_key_id: self.access_key_id.trim().to_string(),
                secret_access_key: Zeroizing::new(secret.trim().to_string()),
            },
        )
    }
}
