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
| `SendRequest` carries owned copies of the request, enclosing folders, collection, environment, and globals | `bf-app` does not hold the workspace tree yet; the UI does | Move the open workspace into `bf-app` state when the UI needs save/rename commands (M1 step 6), then send ids instead of copies |
| History writes go through `Arc<Mutex<LocalDb>>` on `spawn_blocking` | Simple and correct for one writer at low volume | A dedicated store thread (like the vault actor) if history or query history gets busy |
| No `tracing` yet: history write failures surface only as `Event::BackgroundError` | Logging crate not added yet | Add `tracing` + file subscriber before M1 closes (TODO) |

## Paid off

| Item | Resolution |
|---|---|
| `bf_core::ResolvedRequest` held secret values in plain `String`s (2026-12-16) | `ResolvedAuth` secret fields are now `Zeroizing<String>`; `ResolvedRequest`, `ResolvedBody`, `ResolvedAuth` implement `Zeroize`. `bf-http` takes the request by value and wipes it right after the wire request is built, also when building fails. Reported headers and URLs mask auth values (`***`) |
