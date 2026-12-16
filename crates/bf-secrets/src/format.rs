//! Vault file header, see `docs/architecture/DATABASE_SCHEMA.md` section 3.
//!
//! ```text
//! 0   magic "BFV1"
//! 4   u8 format version (1)
//! 5   u8 key source: 0 = OS keychain, 1 = Argon2id master password
//! 6   salt, 16 bytes (zero for the keychain)
//! 22  Argon2id m (KiB), t, p as u32 little endian (zero for the keychain)
//! 34  XChaCha20-Poly1305 nonce, 24 bytes, new on every write
//! 58  ciphertext + 16-byte tag
//! ```
//! The whole header (bytes 0..58) is the AEAD associated data.

use crate::Error;

pub const MAGIC: &[u8; 4] = b"BFV1";
pub const VERSION: u8 = 1;
pub const HEADER_LEN: usize = 58;

/// Upper bounds for Argon2id parameters read from a file, so a damaged or
/// hostile vault cannot force a huge allocation or a very long derivation.
const MAX_MEMORY_KIB: u32 = 1024 * 1024; // 1 GiB
const MAX_ITERATIONS: u32 = 64;
const MAX_PARALLELISM: u32 = 16;

/// Where the vault key comes from.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum KeySource {
    Keychain,
    Password,
}

/// Argon2id cost parameters for the master-password key.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct KdfParams {
    pub memory_kib: u32,
    pub iterations: u32,
    pub parallelism: u32,
}

impl Default for KdfParams {
    /// m = 64 MiB, t = 3, p = 1 (about 76 ms on the reference PC, ADR-004).
    fn default() -> Self {
        Self {
            memory_kib: 64 * 1024,
            iterations: 3,
            parallelism: 1,
        }
    }
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Header {
    pub key_source: KeySource,
    pub salt: [u8; 16],
    pub kdf: KdfParams,
    pub nonce: [u8; 24],
}

impl Header {
    pub fn encode(&self) -> [u8; HEADER_LEN] {
        let mut h = [0u8; HEADER_LEN];
        h[0..4].copy_from_slice(MAGIC);
        h[4] = VERSION;
        h[5] = match self.key_source {
            KeySource::Keychain => 0,
            KeySource::Password => 1,
        };
        h[6..22].copy_from_slice(&self.salt);
        h[22..26].copy_from_slice(&self.kdf.memory_kib.to_le_bytes());
        h[26..30].copy_from_slice(&self.kdf.iterations.to_le_bytes());
        h[30..34].copy_from_slice(&self.kdf.parallelism.to_le_bytes());
        h[34..58].copy_from_slice(&self.nonce);
        h
    }

    pub fn decode(bytes: &[u8]) -> Result<Self, Error> {
        if bytes.len() < HEADER_LEN || &bytes[0..4] != MAGIC {
            return Err(Error::NotAVault);
        }
        if bytes[4] != VERSION {
            return Err(Error::UnsupportedVersion(bytes[4]));
        }
        let key_source = match bytes[5] {
            0 => KeySource::Keychain,
            1 => KeySource::Password,
            _ => return Err(Error::NotAVault),
        };
        let u32_at =
            |i: usize| u32::from_le_bytes([bytes[i], bytes[i + 1], bytes[i + 2], bytes[i + 3]]);
        let mut salt = [0u8; 16];
        salt.copy_from_slice(&bytes[6..22]);
        let mut nonce = [0u8; 24];
        nonce.copy_from_slice(&bytes[34..58]);
        let kdf = KdfParams {
            memory_kib: u32_at(22),
            iterations: u32_at(26),
            parallelism: u32_at(30),
        };
        if key_source == KeySource::Password
            && (kdf.memory_kib > MAX_MEMORY_KIB
                || kdf.iterations > MAX_ITERATIONS
                || kdf.parallelism > MAX_PARALLELISM)
        {
            return Err(Error::NotAVault);
        }
        Ok(Self {
            key_source,
            salt,
            kdf,
            nonce,
        })
    }
}
