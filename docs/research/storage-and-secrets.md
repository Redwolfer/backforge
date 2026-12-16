# Secret and Workspace Storage

> Status: done (2026-12-16). Research matrix row R10 in [README.md](README.md). Decision: [ADR-004](../decisions/ADR-004.md).

## Question

1. Where and how are secrets (DB passwords, API tokens, OAuth refresh tokens, SSH keys) stored so they are never plaintext on disk (REQ-NF-01)?
2. What file layout makes collections, environments, and connections diffable and safe to commit (REQ-NF-04)?
3. Where does machine-local data (history, query history, UI state) live?

## Method

Docs (crates.io READMEs, Microsoft Credential Manager limits) plus a spike: `research-scratch/spikes/secrets-vault/` (git-ignored) with `keyring-core` 1.1.0, `windows-native-keyring-store` 1.1.0 (no default features), `chacha20poly1305` 0.11.0, `argon2` 0.6.0, `zeroize` 1.9.2. The spike used throwaway values only and deleted its keychain entries.

## Answer

### OS keychain via the keyring ecosystem

- `keyring` 4.x is now a thin wrapper. The API lives in **`keyring-core`**; each OS store is its own crate: `windows-native-keyring-store` (Credential Manager), `apple-native-keyring-store` (Keychain), `zbus-secret-service-keyring-store` / `dbus-secret-service-keyring-store` (Linux Secret Service), `linux-keyutils-keyring-store` (kernel keyring, not persistent across reboot). Apps should depend on `keyring-core` plus the stores they need.
- `windows-native-keyring-store` enables a `search` feature by default that pulls in `regex` (over 1 MB). Disable default features.
- Its README warns that operations on the **same entry from several threads** are not reliably ordered. Access the keychain from one place only.
- Spike results on Windows 11:

| Check | Result |
|---|---|
| Set / get a 32-byte key | ok, 2.0 ms set, 0.4 ms get |
| Max entry size | **2,560 bytes**; 2,561 fails with "longer than the platform limit" |
| Delete | ok |
| XChaCha20-Poly1305 encrypt + decrypt of a small vault | 0.015 ms; 16-byte tag + 24-byte nonce overhead; a flipped byte is rejected |
| Argon2id (m = 64 MiB, t = 3, p = 1) | 76 ms |
| Release binary with all of the above | 296 KB, 39 crates |

- Credential Manager protects entries per Windows user (DPAPI). Any process running as the same user can read them; there is no per-app isolation. macOS Keychain ties items to the app's code signature and may prompt. Linux needs a running Secret Service (often absent on headless machines and WSL).

### Consequence: envelope encryption

Storing every secret as its own keychain entry hits the 2,560-byte limit (client certificates, SSH private keys, large OAuth tokens) and multiplies keychain calls. Instead:

- **One random 256-bit vault key** in the keychain (service `backforge`, account `vault-key`).
- **All secrets in one encrypted vault file** in the app data directory (XChaCha20-Poly1305, new random nonce on every write, atomic replace).
- **Fallback when no keychain is available** (or if the user prefers a portable vault): derive the vault key from a master password with Argon2id; store only salt and parameters.
- Secrets are referenced from workspace files by an opaque id; values never appear in workspace files, logs, history, or exports.

### Workspace files (committable)

- `serde_yaml` is **deprecated** (archived 2024). Use **JSON** (`serde_json`), pretty-printed with a stable key order and a trailing newline, so diffs stay small.
- One file per request, environment, and connection; folders map to directories. This keeps merge conflicts local to one item.
- Very large request bodies may later move to a sidecar file next to the request; not needed for v1.

### Machine-local data (not committed)

History, query history, recent workspaces, window/tab state, and the response cache are per machine, append-heavy, and need search and pruning. **SQLite via `rusqlite`** (feature `bundled`) fits; it is also reusable when SQLite becomes a supported database. History rows must be **redacted before writing**: auth headers, cookies, and resolved secret variables are stored as references or masked.

## Confidence

High for the Windows behavior (measured). Medium for macOS and Linux (docs only); test there when those platforms are targeted.

## Implications for Backforge

1. `bf-secrets` owns one vault actor (a single task) that reads the vault key once at startup and serves get/put by secret id. No other crate calls the keychain.
2. Dependencies: `keyring-core`, `windows-native-keyring-store` (`default-features = false`), later the Apple and zbus stores; `chacha20poly1305`, `argon2`, `zeroize`. Hold decrypted values in `Zeroizing` buffers.
3. `bf-store` writes workspace JSON files and the local SQLite database; it never sees secret values, only secret ids.
4. Workspace sharing via git works: a teammate opening the workspace gets "missing secret" prompts instead of someone else's passwords.
5. Exports (Postman, cURL) resolve secrets only when the user explicitly asks, with a warning.
6. Layout details: [DATABASE_SCHEMA.md](../architecture/DATABASE_SCHEMA.md).

## Sources

- crates.io READMEs: `keyring` 4.2.0, `windows-native-keyring-store` 1.1.0; dependency list of `keyring` 4.2.0.
- RustCrypto `chacha20poly1305` 0.11.0 and `argon2` 0.6.0 docs.
- `serde_yaml` 0.9.34+deprecated on crates.io.
- Spike output (Windows 11, 2026-12-16), reproduced above.
