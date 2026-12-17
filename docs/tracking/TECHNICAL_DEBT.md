# Technical Debt

> Status: active (2026-12-16).

**Purpose:** Shortcuts taken on purpose, why, and the planned payoff.

## Items

| Item | Why | Payoff plan |
|---|---|---|
| Copies of secrets inside reqwest/hyper (`HeaderValue` bytes, the `Url` string, the `basic_auth` base64 buffer, the body `Bytes`) are not zeroized | reqwest owns these types; our own copies are wiped (see Paid off) | Only fixable by moving `bf-http` to hyper with our own header buffers (ADR-005 fallback). Revisit if a threat model asks for it |
| `HttpClient` keeps one reqwest client per settings combination (redirects x TLS verify x auto headers, at most 8) | Redirect policy, TLS verification and decompression are client-wide in reqwest | Fine for now; each client has its own connection pool. Revisit with the hyper fallback or if RAM shows it |
| Building the cipher copies the vault key into a temporary array (`Key::from(*key)`) that is not zeroized | `chacha20poly1305` takes the key by value; the copy lives on the stack briefly | Enable the `zeroize` feature of `chacha20poly1305` and keep one cipher instance per open vault instead of rebuilding it per save |
| `KeychainKey::os_default` only works on Windows | Windows is the first target (ADR-004) | Add `apple-native-keyring-store` and a Secret Service store when macOS/Linux are targeted; until then use the master-password vault there |
| Request `checks`/`assertions` kept as raw `serde_json::Value` | Bridge is Phase 3; fields reserved so files need no migration | Replace with typed structs in `bf-bridge` (Phase 3) |
| `SendRequest` carries owned copies of the request, enclosing folders, collection, environment, and globals | The UI holds the workspace tree it got from `WorkspaceLoaded`; `bf-app` only writes files | Keep the tree in `bf-app` and send ids once copies show up in profiles or the tree gets large |
| Every workspace change reloads the whole workspace and sends it to the UI | Simple and always matches the disk, including renames | Send per-item updates when workspaces get large (hundreds of requests) |
| No native file picker: workspace folders and body files are typed as paths | `rfd` adds weight; not needed for the MVP | Add a picker (or a small built-in browser) when users ask |
| Switching a vault-backed field back to text, or deleting a secret variable, leaves the old vault entry | Deleting needs reference counting across workspace files | Vault cleanup command that removes entries no workspace file references |
| cURL import maps `-d` data to form rows: a bare `b` becomes `b=`, spaces are re-encoded as `+` | Rows are easier to edit than a raw string; servers decode both the same way | Keep the raw text instead when exact byte fidelity matters (`--data-raw` with an explicit content type already stays raw) |
| The selected environment is not remembered across restarts | Writing it to the workspace file would create git noise | Store it in `LocalDb` UI state per workspace |
| History writes go through `Arc<Mutex<LocalDb>>` on `spawn_blocking` | Simple and correct for one writer at low volume | A dedicated store thread (like the vault actor) if history or query history gets busy |

## Paid off

| Item | Resolution |
|---|---|
| `bf_core::ResolvedRequest` held secret values in plain `String`s (2026-12-16) | `ResolvedAuth` secret fields are now `Zeroizing<String>`; `ResolvedRequest`, `ResolvedBody`, `ResolvedAuth` implement `Zeroize`. `bf-http` takes the request by value and wipes it right after the wire request is built, also when building fails. Reported headers and URLs mask auth values (`***`) |
| No logging; history grew without limit (2026-12-17) | `tracing` with a plain-text file subscriber in `<app data>/logs/backforge.log` (rotated once at 5 MB); `bf-app` logs job ids, methods, sizes, times, and error messages only. History pruned at startup to 5,000 entries / 30 days |
