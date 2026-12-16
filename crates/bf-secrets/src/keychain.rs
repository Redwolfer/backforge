//! The vault key in the OS keychain (service `backforge`, account
//! `vault-key`). Only the vault code calls this, from one thread.

use std::sync::Arc;

use keyring_core::{CredentialStore, Entry};
use zeroize::Zeroizing;

use crate::Error;

pub const SERVICE: &str = "backforge";
pub const ACCOUNT: &str = "vault-key";

/// Handle to the keychain entry that holds the 32-byte vault key.
pub struct KeychainKey {
    entry: Entry,
}

impl std::fmt::Debug for KeychainKey {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.write_str("KeychainKey")
    }
}

impl KeychainKey {
    /// The OS keychain entry `backforge` / `vault-key`.
    #[cfg(windows)]
    pub fn os_default() -> Result<Self, Error> {
        let store: Arc<CredentialStore> =
            windows_native_keyring_store::Store::new().map_err(keychain_error)?;
        Self::with_store(&store, SERVICE, ACCOUNT)
    }

    /// No keychain support on this platform yet (ADR-004: added later).
    #[cfg(not(windows))]
    pub fn os_default() -> Result<Self, Error> {
        Err(Error::Keychain(
            "no OS keychain support on this platform yet".into(),
        ))
    }

    /// An entry in a specific store (tests use `keyring_core::mock::Store`).
    pub fn with_store(
        store: &Arc<CredentialStore>,
        service: &str,
        account: &str,
    ) -> Result<Self, Error> {
        let entry = store
            .build(service, account, None)
            .map_err(keychain_error)?;
        Ok(Self { entry })
    }

    /// The stored key, or `None` if the entry does not exist.
    pub(crate) fn load(&self) -> Result<Option<Zeroizing<[u8; 32]>>, Error> {
        match self.entry.get_secret() {
            Ok(bytes) => {
                let bytes = Zeroizing::new(bytes);
                let key: [u8; 32] = bytes
                    .as_slice()
                    .try_into()
                    .map_err(|_| Error::Keychain("vault key has the wrong length".into()))?;
                Ok(Some(Zeroizing::new(key)))
            }
            Err(keyring_core::Error::NoEntry) => Ok(None),
            Err(e) => Err(keychain_error(e)),
        }
    }

    pub(crate) fn store(&self, key: &[u8; 32]) -> Result<(), Error> {
        self.entry.set_secret(key).map_err(keychain_error)
    }

    /// Removes the key. The vault file becomes unreadable afterwards.
    pub fn delete(&self) -> Result<(), Error> {
        match self.entry.delete_credential() {
            Ok(()) | Err(keyring_core::Error::NoEntry) => Ok(()),
            Err(e) => Err(keychain_error(e)),
        }
    }
}

/// Converts a keychain error without ever printing stored bytes.
fn keychain_error(e: keyring_core::Error) -> Error {
    use keyring_core::Error as K;
    let msg = match e {
        K::BadEncoding(_) | K::BadDataFormat(..) => {
            "keychain entry has an unexpected format".to_owned()
        }
        K::Ambiguous(_) => "more than one matching keychain entry".to_owned(),
        other => other.to_string(),
    };
    Error::Keychain(msg)
}
