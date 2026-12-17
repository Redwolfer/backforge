//! Opening or creating the vault, and storing secret values. Keychain and
//! Argon2id work is slow and blocking, so it runs on the blocking pool.

use std::path::Path;
use std::sync::Arc;

use crate::command::VaultStatus;
use bf_secrets::{KdfParams, KeySource, KeychainKey, Unlock, Vault, VaultHandle};

/// Opens the vault at `path`, or (with `create`) creates it when missing.
///
/// - Existing keychain vault: opens without a password.
/// - Existing password vault: needs `password`.
/// - Missing: created with the keychain; with `password` instead when no
///   keychain is available.
pub(crate) fn unlock(
    path: &Path,
    keychain: Option<&Arc<KeychainKey>>,
    password: Option<&str>,
    kdf: KdfParams,
    create: bool,
) -> Result<(VaultHandle, KeySource), VaultStatus> {
    let failed = |e: bf_secrets::Error| VaultStatus::Failed {
        message: e.to_string(),
    };
    let vault = if path.exists() {
        match (keychain, password) {
            (_, Some(p)) => {
                Vault::open(path, Unlock::Password(p)).or_else(|e| match (e, keychain) {
                    // A keychain vault ignores the typed password.
                    (bf_secrets::Error::WrongUnlock(KeySource::Keychain), Some(k)) => {
                        Vault::open(path, Unlock::Keychain(k))
                    }
                    (e, _) => Err(e),
                })
            }
            (Some(k), None) => match Vault::open(path, Unlock::Keychain(k)) {
                Err(bf_secrets::Error::WrongUnlock(KeySource::Password)) => {
                    return Err(VaultStatus::NeedsPassword { creating: false });
                }
                other => other,
            },
            (None, None) => return Err(VaultStatus::NeedsPassword { creating: false }),
        }
        .map_err(failed)?
    } else if !create {
        return Err(VaultStatus::NotCreated);
    } else {
        match (keychain, password) {
            (_, Some(p)) => Vault::create_with_password(path, p, kdf).map_err(failed)?,
            (Some(k), None) => Vault::create_with_keychain(path, k).map_err(failed)?,
            (None, None) => return Err(VaultStatus::NeedsPassword { creating: true }),
        }
    };
    let source = vault.key_source();
    let handle = VaultHandle::spawn(vault).map_err(|e| VaultStatus::Failed {
        message: e.to_string(),
    })?;
    Ok((handle, source))
}
