//! The only crate that touches the OS keychain and the encrypted vault file.
//!
//! Design (ADR-004): a random vault key in the keychain, all secret values in
//! one XChaCha20-Poly1305 vault file, Argon2id master password as fallback.
//! The app opens the vault once, then hands it to [`VaultHandle::spawn`] so a
//! single thread owns it.

mod actor;
pub mod format;
mod keychain;
mod vault;

#[cfg(test)]
mod tests;

pub use actor::VaultHandle;
pub use format::{KdfParams, KeySource};
pub use keychain::{ACCOUNT, KeychainKey, SERVICE};
pub use vault::{SecretKind, SecretMeta, Unlock, Vault};

/// Vault errors. Messages never contain secret values or key bytes.
#[derive(Debug, thiserror::Error)]
pub enum Error {
    #[error("vault file I/O failed: {0}")]
    Io(#[from] std::io::Error),
    #[error("file is not a Backforge vault")]
    NotAVault,
    #[error("vault format version {0} is not supported")]
    UnsupportedVersion(u8),
    #[error("vault cannot be decrypted (wrong password or key, or the file was changed)")]
    Decrypt,
    #[error("vault could not be encrypted")]
    Encrypt,
    #[error("the vault key is missing from the OS keychain")]
    KeyMissing,
    #[error("this vault is unlocked with {0:?}, not the method given")]
    WrongUnlock(KeySource),
    #[error("OS keychain error: {0}")]
    Keychain(String),
    #[error("key derivation failed: {0}")]
    Kdf(String),
    #[error("a vault file already exists at this path")]
    AlreadyExists,
    #[error("secret not found in the vault")]
    NotFound,
    #[error("the vault thread has stopped")]
    ActorStopped,
}
