//! The encrypted vault file and its in-memory contents.

use std::collections::{BTreeMap, HashMap};
use std::fs;
use std::io::Write;
use std::path::{Path, PathBuf};
use std::time::{SystemTime, UNIX_EPOCH};

use argon2::{Algorithm, Argon2, Params, Version};
use bf_core::SecretId;
use chacha20poly1305::aead::{Aead, Generate, Key, KeyInit, Payload};
use chacha20poly1305::{XChaCha20Poly1305, XNonce};
use serde::{Deserialize, Serialize};
use zeroize::{Zeroize, Zeroizing};

use crate::Error;
use crate::format::{HEADER_LEN, Header, KdfParams, KeySource};
use crate::keychain::KeychainKey;

/// What a secret is, for display and export decisions.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub enum SecretKind {
    Password,
    Token,
    ApiKey,
    Certificate,
    SshKey,
    Other,
}

/// A secret without its value, for listing in the UI.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct SecretMeta {
    pub id: SecretId,
    pub kind: SecretKind,
    pub label: String,
    pub updated_at_ms: u64,
}

#[derive(Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
struct SecretEntry {
    kind: SecretKind,
    label: String,
    value: String,
    updated_at_ms: u64,
}

impl Drop for SecretEntry {
    fn drop(&mut self) {
        self.value.zeroize();
    }
}

#[derive(Default, Serialize, Deserialize)]
struct VaultData {
    secrets: BTreeMap<SecretId, SecretEntry>,
}

/// How to unlock an existing vault.
pub enum Unlock<'a> {
    Keychain(&'a KeychainKey),
    Password(&'a str),
}

/// An unlocked vault. Mutations change memory only; call [`Vault::save`].
pub struct Vault {
    path: PathBuf,
    key: Zeroizing<[u8; 32]>,
    key_source: KeySource,
    salt: [u8; 16],
    kdf: KdfParams,
    data: VaultData,
}

impl std::fmt::Debug for Vault {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("Vault")
            .field("path", &self.path)
            .field("key_source", &self.key_source)
            .field("secrets", &self.data.secrets.len())
            .finish_non_exhaustive()
    }
}

fn now_ms() -> u64 {
    SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .map_or(0, |d| d.as_millis() as u64)
}

/// 24 random bytes from the OS RNG (via the AEAD nonce generator).
fn random_24() -> [u8; 24] {
    let n = XNonce::generate();
    let mut out = [0u8; 24];
    out.copy_from_slice(n.as_slice());
    out
}

fn derive_key(
    password: &str,
    salt: &[u8; 16],
    kdf: KdfParams,
) -> Result<Zeroizing<[u8; 32]>, Error> {
    let params = Params::new(kdf.memory_kib, kdf.iterations, kdf.parallelism, Some(32))
        .map_err(|e| Error::Kdf(e.to_string()))?;
    let mut key = Zeroizing::new([0u8; 32]);
    Argon2::new(Algorithm::Argon2id, Version::V0x13, params)
        .hash_password_into(password.as_bytes(), salt, key.as_mut())
        .map_err(|e| Error::Kdf(e.to_string()))?;
    Ok(key)
}

impl Vault {
    /// Creates a new vault whose key lives in the keychain. Fails if the file
    /// already exists. Overwrites any previous key in that keychain entry.
    pub fn create_with_keychain(path: &Path, keychain: &KeychainKey) -> Result<Self, Error> {
        ensure_absent(path)?;
        let generated = Key::<XChaCha20Poly1305>::generate();
        let mut key = Zeroizing::new([0u8; 32]);
        key.copy_from_slice(generated.as_slice());
        keychain.store(&key)?;
        let vault = Self {
            path: path.to_owned(),
            key,
            key_source: KeySource::Keychain,
            salt: [0; 16],
            kdf: KdfParams {
                memory_kib: 0,
                iterations: 0,
                parallelism: 0,
            },
            data: VaultData::default(),
        };
        vault.save()?;
        Ok(vault)
    }

    /// Creates a new vault whose key comes from a master password.
    pub fn create_with_password(
        path: &Path,
        password: &str,
        kdf: KdfParams,
    ) -> Result<Self, Error> {
        ensure_absent(path)?;
        let mut salt = [0u8; 16];
        salt.copy_from_slice(&random_24()[..16]);
        let key = derive_key(password, &salt, kdf)?;
        let vault = Self {
            path: path.to_owned(),
            key,
            key_source: KeySource::Password,
            salt,
            kdf,
            data: VaultData::default(),
        };
        vault.save()?;
        Ok(vault)
    }

    /// Opens and decrypts an existing vault.
    pub fn open(path: &Path, unlock: Unlock<'_>) -> Result<Self, Error> {
        let bytes = Zeroizing::new(fs::read(path)?);
        let header = Header::decode(&bytes)?;
        let key = match (header.key_source, unlock) {
            (KeySource::Keychain, Unlock::Keychain(k)) => k.load()?.ok_or(Error::KeyMissing)?,
            (KeySource::Password, Unlock::Password(p)) => derive_key(p, &header.salt, header.kdf)?,
            (KeySource::Keychain, Unlock::Password(_)) => {
                return Err(Error::WrongUnlock(KeySource::Keychain));
            }
            (KeySource::Password, Unlock::Keychain(_)) => {
                return Err(Error::WrongUnlock(KeySource::Password));
            }
        };
        let cipher = XChaCha20Poly1305::new(&Key::<XChaCha20Poly1305>::from(*key));
        let nonce = XNonce::from(header.nonce);
        let plain = Zeroizing::new(
            cipher
                .decrypt(
                    &nonce,
                    Payload {
                        msg: &bytes[HEADER_LEN..],
                        aad: &bytes[..HEADER_LEN],
                    },
                )
                .map_err(|_| Error::Decrypt)?,
        );
        let data: VaultData = serde_json::from_slice(&plain).map_err(|_| Error::Decrypt)?;
        Ok(Self {
            path: path.to_owned(),
            key,
            key_source: header.key_source,
            salt: header.salt,
            kdf: header.kdf,
            data,
        })
    }

    /// Where the key comes from (so the UI knows whether to ask for a password).
    pub fn key_source(&self) -> KeySource {
        self.key_source
    }

    pub fn path(&self) -> &Path {
        &self.path
    }

    pub fn get(&self, id: &SecretId) -> Option<&str> {
        self.data.secrets.get(id).map(|e| e.value.as_str())
    }

    /// Copies of the requested values; ids not in the vault are left out.
    pub fn get_many(&self, ids: &[SecretId]) -> HashMap<SecretId, Zeroizing<String>> {
        ids.iter()
            .filter_map(|id| {
                self.get(id)
                    .map(|v| (id.clone(), Zeroizing::new(v.to_owned())))
            })
            .collect()
    }

    /// Adds a secret and returns its new id.
    pub fn insert(&mut self, kind: SecretKind, label: &str, value: &str) -> SecretId {
        let id = SecretId::new();
        self.data.secrets.insert(
            id.clone(),
            SecretEntry {
                kind,
                label: label.to_owned(),
                value: value.to_owned(),
                updated_at_ms: now_ms(),
            },
        );
        id
    }

    /// Replaces the value of an existing secret.
    pub fn update(&mut self, id: &SecretId, value: &str) -> Result<(), Error> {
        let entry = self.data.secrets.get_mut(id).ok_or(Error::NotFound)?;
        entry.value.zeroize();
        entry.value = value.to_owned();
        entry.updated_at_ms = now_ms();
        Ok(())
    }

    /// Removes a secret; returns whether it existed.
    pub fn remove(&mut self, id: &SecretId) -> bool {
        self.data.secrets.remove(id).is_some()
    }

    pub fn list(&self) -> Vec<SecretMeta> {
        self.data
            .secrets
            .iter()
            .map(|(id, e)| SecretMeta {
                id: id.clone(),
                kind: e.kind,
                label: e.label.clone(),
                updated_at_ms: e.updated_at_ms,
            })
            .collect()
    }

    /// Encrypts with a fresh nonce and atomically replaces the file.
    pub fn save(&self) -> Result<(), Error> {
        let header = Header {
            key_source: self.key_source,
            salt: self.salt,
            kdf: self.kdf,
            nonce: random_24(),
        }
        .encode();
        let plain = Zeroizing::new(serde_json::to_vec(&self.data).map_err(|_| Error::Encrypt)?);
        let cipher = XChaCha20Poly1305::new(&Key::<XChaCha20Poly1305>::from(*self.key));
        let mut nonce_bytes = [0u8; 24];
        nonce_bytes.copy_from_slice(&header[34..58]);
        let ct = cipher
            .encrypt(
                &XNonce::from(nonce_bytes),
                Payload {
                    msg: &plain,
                    aad: &header,
                },
            )
            .map_err(|_| Error::Encrypt)?;

        if let Some(dir) = self.path.parent() {
            fs::create_dir_all(dir)?;
        }
        let tmp = self.path.with_extension("bfv.tmp");
        {
            let mut f = fs::File::create(&tmp)?;
            f.write_all(&header)?;
            f.write_all(&ct)?;
            f.sync_all()?;
        }
        fs::rename(&tmp, &self.path)?;
        Ok(())
    }
}

fn ensure_absent(path: &Path) -> Result<(), Error> {
    if path.exists() {
        Err(Error::AlreadyExists)
    } else {
        Ok(())
    }
}
