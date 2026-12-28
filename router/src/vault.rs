//! File-backed [`SecretVault`] for the router.
//!
//! Upstream Usque keeps WARP private keys in the desktop credential vault
//! (Secret Service on Linux). A router has no Secret Service, so this vault
//! stores one file per (profile, record) under a root-only directory
//! (0700 dirs, 0600 files). The values never leave this directory.
//!
//! This is a deliberate, documented deviation from the desktop design: the
//! secret is protected by Unix permissions on the router's root filesystem,
//! exactly like `/etc/config/usque` (which already holds the WireGuard
//! private key in the Plan B build).

use std::path::{Path, PathBuf};

use async_trait::async_trait;
use usque_platform::{SecretRecord, SecretVault, VaultError};
use uuid::Uuid;
use zeroize::Zeroizing;

pub struct FileVault {
    root: PathBuf,
}

impl FileVault {
    pub fn new(root: impl Into<PathBuf>) -> Self {
        Self { root: root.into() }
    }

    fn path(&self, profile_id: Uuid, record: SecretRecord) -> PathBuf {
        self.root.join(profile_id.to_string()).join(record.key())
    }

    fn ensure_dir(&self, path: &Path) -> Result<(), VaultError> {
        let dir = path
            .parent()
            .ok_or_else(|| VaultError::Unavailable("vault path has no parent".to_string()))?;
        std::fs::create_dir_all(dir).map_err(|e| VaultError::Platform(e.to_string()))?;
        #[cfg(unix)]
        {
            use std::os::unix::fs::PermissionsExt;
            // Root and profile directories are root-only.
            let _ = std::fs::set_permissions(&self.root, std::fs::Permissions::from_mode(0o700));
            let _ = std::fs::set_permissions(dir, std::fs::Permissions::from_mode(0o700));
        }
        Ok(())
    }
}

#[async_trait]
impl SecretVault for FileVault {
    async fn put(
        &self,
        profile_id: Uuid,
        record: SecretRecord,
        value: &[u8],
    ) -> Result<(), VaultError> {
        if value.is_empty() || value.len() > 2560 {
            return Err(VaultError::InvalidSecretSize);
        }
        let path = self.path(profile_id, record);
        self.ensure_dir(&path)?;
        std::fs::write(&path, value).map_err(|e| VaultError::Platform(e.to_string()))?;
        #[cfg(unix)]
        {
            use std::os::unix::fs::PermissionsExt;
            std::fs::set_permissions(&path, std::fs::Permissions::from_mode(0o600))
                .map_err(|e| VaultError::Platform(e.to_string()))?;
        }
        Ok(())
    }

    async fn get(
        &self,
        profile_id: Uuid,
        record: SecretRecord,
    ) -> Result<Option<Zeroizing<Vec<u8>>>, VaultError> {
        let path = self.path(profile_id, record);
        match std::fs::read(&path) {
            Ok(bytes) => Ok(Some(Zeroizing::new(bytes))),
            Err(e) if e.kind() == std::io::ErrorKind::NotFound => Ok(None),
            Err(e) => Err(VaultError::Platform(e.to_string())),
        }
    }

    async fn delete(&self, profile_id: Uuid, record: SecretRecord) -> Result<(), VaultError> {
        let path = self.path(profile_id, record);
        match std::fs::remove_file(&path) {
            Ok(()) => Ok(()),
            Err(e) if e.kind() == std::io::ErrorKind::NotFound => Ok(()),
            Err(e) => Err(VaultError::Platform(e.to_string())),
        }
    }
}
