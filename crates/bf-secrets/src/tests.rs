//! Tests use `keyring_core::mock::Store` and temp files only; they never
//! touch the real OS keychain or the app data directory.

use std::path::PathBuf;
use std::sync::Arc;

use bf_core::{SecretId, SecretSource};
use keyring_core::CredentialStore;
use zeroize::Zeroizing;

use crate::format::{HEADER_LEN, Header, MAGIC};
use crate::*;

/// Small Argon2id cost so tests stay fast.
const FAST_KDF: KdfParams = KdfParams {
    memory_kib: 64,
    iterations: 1,
    parallelism: 1,
};

struct TempDir(PathBuf);

impl TempDir {
    fn new() -> Self {
        let dir = std::env::temp_dir().join(format!("bf-secrets-test-{}", bf_core::Id::new()));
        std::fs::create_dir_all(&dir).unwrap();
        Self(dir)
    }

    fn vault(&self) -> PathBuf {
        self.0.join("vault.bfv")
    }
}

impl Drop for TempDir {
    fn drop(&mut self) {
        let _ = std::fs::remove_dir_all(&self.0);
    }
}

fn mock_key() -> KeychainKey {
    let store: Arc<CredentialStore> = keyring_core::mock::Store::new().unwrap();
    KeychainKey::with_store(&store, SERVICE, ACCOUNT).unwrap()
}

#[test]
fn header_layout_matches_the_documented_offsets() {
    let h = Header {
        key_source: KeySource::Password,
        salt: [7; 16],
        kdf: KdfParams {
            memory_kib: 0x0001_0203,
            iterations: 3,
            parallelism: 1,
        },
        nonce: [9; 24],
    };
    let bytes = h.encode();
    assert_eq!(bytes.len(), HEADER_LEN);
    assert_eq!(&bytes[0..4], MAGIC);
    assert_eq!(bytes[4], 1);
    assert_eq!(bytes[5], 1);
    assert_eq!(&bytes[6..22], &[7; 16]);
    assert_eq!(&bytes[22..26], &[3, 2, 1, 0]);
    assert_eq!(&bytes[34..58], &[9; 24]);
    assert_eq!(Header::decode(&bytes).unwrap(), h);
    assert!(matches!(Header::decode(b"nope"), Err(Error::NotAVault)));
}

#[test]
fn keychain_vault_round_trip_and_no_plaintext_on_disk() {
    let dir = TempDir::new();
    let key = mock_key();
    let mut vault = Vault::create_with_keychain(&dir.vault(), &key).unwrap();
    let id = vault.insert(SecretKind::Password, "staging db", "s3cr3t-value");
    vault.save().unwrap();

    let raw = std::fs::read(dir.vault()).unwrap();
    assert!(!raw.windows(12).any(|w| w == b"s3cr3t-value"));
    assert!(!raw.windows(10).any(|w| w == b"staging db"));

    let reopened = Vault::open(&dir.vault(), Unlock::Keychain(&key)).unwrap();
    assert_eq!(reopened.key_source(), KeySource::Keychain);
    assert_eq!(reopened.get(&id), Some("s3cr3t-value"));
    let meta = reopened.list();
    assert_eq!(meta.len(), 1);
    assert_eq!(meta[0].label, "staging db");
    assert!(!format!("{reopened:?}").contains("s3cr3t"));
}

#[test]
fn every_save_uses_a_new_nonce() {
    let dir = TempDir::new();
    let key = mock_key();
    let vault = Vault::create_with_keychain(&dir.vault(), &key).unwrap();
    let first = std::fs::read(dir.vault()).unwrap();
    vault.save().unwrap();
    let second = std::fs::read(dir.vault()).unwrap();
    assert_ne!(&first[34..58], &second[34..58]);
}

#[test]
fn tampering_is_detected_in_header_and_body() {
    let dir = TempDir::new();
    let key = mock_key();
    let mut vault = Vault::create_with_keychain(&dir.vault(), &key).unwrap();
    vault.insert(SecretKind::Token, "t", "value");
    vault.save().unwrap();
    let good = std::fs::read(dir.vault()).unwrap();

    for offset in [10, HEADER_LEN + 3] {
        let mut bad = good.clone();
        bad[offset] ^= 1;
        std::fs::write(dir.vault(), &bad).unwrap();
        assert!(matches!(
            Vault::open(&dir.vault(), Unlock::Keychain(&key)),
            Err(Error::Decrypt)
        ));
    }
}

#[test]
fn password_vault_round_trip_and_wrong_password() {
    let dir = TempDir::new();
    let mut vault = Vault::create_with_password(&dir.vault(), "correct horse", FAST_KDF).unwrap();
    let id = vault.insert(SecretKind::ApiKey, "k", "abc");
    vault.save().unwrap();

    let ok = Vault::open(&dir.vault(), Unlock::Password("correct horse")).unwrap();
    assert_eq!(ok.get(&id), Some("abc"));
    assert_eq!(ok.key_source(), KeySource::Password);
    assert!(matches!(
        Vault::open(&dir.vault(), Unlock::Password("wrong")),
        Err(Error::Decrypt)
    ));
}

#[test]
fn unlock_method_must_match_the_vault() {
    let dir = TempDir::new();
    Vault::create_with_password(&dir.vault(), "pw", FAST_KDF).unwrap();
    assert!(matches!(
        Vault::open(&dir.vault(), Unlock::Keychain(&mock_key())),
        Err(Error::WrongUnlock(KeySource::Password))
    ));
}

#[test]
fn missing_keychain_entry_is_reported() {
    let dir = TempDir::new();
    let key = mock_key();
    Vault::create_with_keychain(&dir.vault(), &key).unwrap();
    key.delete().unwrap();
    assert!(matches!(
        Vault::open(&dir.vault(), Unlock::Keychain(&key)),
        Err(Error::KeyMissing)
    ));
}

#[test]
fn create_refuses_to_overwrite() {
    let dir = TempDir::new();
    let key = mock_key();
    Vault::create_with_keychain(&dir.vault(), &key).unwrap();
    assert!(matches!(
        Vault::create_with_keychain(&dir.vault(), &key),
        Err(Error::AlreadyExists)
    ));
    assert!(matches!(
        Vault::create_with_password(&dir.vault(), "x", FAST_KDF),
        Err(Error::AlreadyExists)
    ));
}

#[test]
fn update_remove_and_get_many() {
    let dir = TempDir::new();
    let mut vault = Vault::create_with_keychain(&dir.vault(), &mock_key()).unwrap();
    let a = vault.insert(SecretKind::Password, "a", "1");
    let b = vault.insert(SecretKind::Password, "b", "2");
    vault.update(&a, "1b").unwrap();
    assert!(matches!(
        vault.update(&SecretId::from("nope"), "x"),
        Err(Error::NotFound)
    ));
    assert!(vault.remove(&b));
    assert!(!vault.remove(&b));

    let got = vault.get_many(&[a.clone(), b.clone()]);
    assert_eq!(got.len(), 1);
    assert_eq!(got.secret(&a), Some("1b"));
    assert_eq!(got.secret(&b), None);
}

#[test]
fn actor_serves_async_callers_and_persists() {
    let dir = TempDir::new();
    let key = mock_key();
    let vault = Vault::create_with_keychain(&dir.vault(), &key).unwrap();
    let handle = VaultHandle::spawn(vault).unwrap();
    let rt = tokio::runtime::Builder::new_current_thread()
        .build()
        .unwrap();

    let id = rt.block_on(async {
        let id = handle
            .insert(SecretKind::Token, "api", Zeroizing::new("tok-1".to_owned()))
            .await
            .unwrap();
        handle
            .update(id.clone(), Zeroizing::new("tok-2".to_owned()))
            .await
            .unwrap();
        let got = handle.get_many(vec![id.clone()]).await.unwrap();
        assert_eq!(got.secret(&id), Some("tok-2"));
        assert_eq!(handle.list().await.unwrap().len(), 1);
        id
    });
    drop(handle);

    // Written to disk by the actor: a fresh open sees it.
    let reopened = Vault::open(&dir.vault(), Unlock::Keychain(&key)).unwrap();
    assert_eq!(reopened.get(&id), Some("tok-2"));
}

#[test]
fn oversized_kdf_parameters_are_rejected() {
    let h = Header {
        key_source: KeySource::Password,
        salt: [0; 16],
        kdf: KdfParams {
            memory_kib: u32::MAX,
            iterations: 1,
            parallelism: 1,
        },
        nonce: [0; 24],
    };
    assert!(matches!(Header::decode(&h.encode()), Err(Error::NotAVault)));
}
