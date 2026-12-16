# Handoff

Last updated: 2026-12-16

## State

- **Phase 1 (API client MVP) started 2026-12-16.** User confirmed ADR-002 (egui + glow), ADR-004 (storage/secrets), ADR-005 (reqwest), and the directory layout. Git repo `main`; first commit `e122572` (docs + M1 steps 1-4, 2026-12-16).
- **M1 step 5 done (2026-12-16):** `bf-app`, committed after `e122572`. `Backend::start(Services, repaint)`; `Services::os_default()` opens `AppPaths` + history DB (vault unlocked later via `Command::SetVault`). `Backend::send_request(SendRequest) -> JobId`; `Backend::send(Command)` for `Cancel(job)`, `CloseTab(tab)`, `SetVault`, `LoadHistory`; `Backend::events()` is a `std::sync::mpsc::Receiver<Event>` (UI drains with `try_iter()` each frame). One command loop owns state; jobs report to it, so a job ends with exactly one of `Http(Done)`, `Http(Failed)`, `Cancelled`, `RequestFailed`, followed by `HistoryAdded` when recorded. A new send in a tab cancels the running one. Spill files are owned per tab (deleted on replace/close; stale ones deleted at startup via `bf_http::is_spill_file`). One `HttpClient` per workspace id (scratch requests share one). `SendRequest` carries owned copies of request, folders, collection, environment, globals, locals (see TECHNICAL_DEBT). 8 windowless tests (password vault in temp dir, in-memory history, blocking local server). Desktop `main` now starts the backend with `Services::os_default()` (smoke-run OK; it creates `%LOCALAPPDATA%\Backforge\data\local.sqlite`).
- **M1 step 4 done (2026-12-16):** `bf-http` on reqwest 0.13.5 (native-tls, ADR-005 features; `reqwest`, `url` now in `[workspace.dependencies]`, `cap` as a test-only allocator). API: `HttpClient` (one per workspace: shared cookie jar, one reqwest client per redirects/TLS/auto-headers combination, `ClientConfig { system_proxy }`), `run(ResolvedRequest, SendOptions, UnboundedSender<HttpEvent>)` and `spawn(..) -> RunningRequest` (drop or `abort()` cancels; `abort_handle()` for the job registry). Events: `Sent(RequestInfo)` (method, URL with query, headers as sent incl. automatic `host`/`accept`/`accept-encoding`/`content-type`/`content-length`/`cookie`, body text capped at 64 KiB), `Head(ResponseHead)` (status, reason, version, headers, final URL, TTFB), `Progress { bytes }` (throttled), `Done(ResponseBody)` (preview capped by `SendOptions::preview_limit`, default 10 MiB; past the cap the **whole** body is written to `spill_dir`, which the caller owns and deletes; body and header sizes; total time) or `Failed { error, elapsed }`. Errors never contain URL, header values, or bodies; auth values show as `***` in reported headers and URLs. Body modes: raw (default content type when auto headers on), urlencoded, multipart (text, files with guessed MIME, per-part content type), binary file (streamed with explicit `content-length`). Relative file paths need `SendOptions::base_dir`. TECHNICAL_DEBT zeroize item paid: `ResolvedAuth` secrets are `Zeroizing`, `ResolvedRequest` implements `Zeroize` and is wiped right after the wire request is built. 26 tests (6 unit, 19 against an in-process server, 1 flat-heap test: 64 MiB body grows the heap by preview cap + ~1-1.4 MiB). Limitations in [KNOWN_ISSUES.md](KNOWN_ISSUES.md) (`accept: */*` always sent, decompressed responses lose `content-encoding`/`content-length`, form-style query encoding).
- **M1 step 1 done (2026-12-16):** `bf-core` has the workspace file types (`Request`, `Container` for collection/folder, `Environment`, `Globals`, `WorkspaceFile`), `{{var}}` resolution with scopes, cycles, secrets, and `resolve_request` (path variables, disabled rows dropped, auth inheritance). 18 unit tests pass; `Debug` of resolved values never prints secrets. Rules recorded in DATABASE_SCHEMA.md.
- **M1 step 3 done (2026-12-16):** `bf-store` loads a workspace folder into a tree (`Workspace::open`; broken/too-new/stray files become `LoadProblem`s instead of failing), saves requests/folders/collections/environments/globals with slug names, renames on name change, and writes atomic, stable, pretty JSON. `LocalDb` (rusqlite bundled) runs versioned migrations and stores redacted HTTP history (sensitive headers masked, secret values masked everywhere, 64 KB caps), with paging, pruning, recent workspaces, and UI state. `AppPaths` gives `%LOCALAPPDATA%\Backforge\data`. 18 tests (temp dirs, in-memory SQLite).
- **M1 step 2 done (2026-12-16):** `bf-secrets` has the vault file format (58-byte header as AEAD associated data, fresh nonce per save, atomic replace), `Vault` (create with keychain or Argon2id password, open, insert/update/remove/list/get_many), `KeychainKey` (`keyring-core`, Windows store, errors never echo stored bytes), and `VaultHandle` (dedicated `bf-vault` thread, async methods; `get_many` result implements `bf_core::SecretSource`). 11 tests on the mock keychain and temp files; the real keychain is never touched by tests.
- **Skeleton built:** Cargo workspace (`crates/bf-core`, `bf-http`, `bf-secrets`, `bf-store`, `bf-app`, `apps/desktop`), toolchain pinned to 1.100. `cargo fmt`, clippy `-D warnings`, and tests pass (1 test in `bf-app`). `backforge.exe` release: 7.3 MB, opens an empty window; idle **67.5 MB** working set (the first launch after a new build measured 135 MB while the NVIDIA driver built its shader cache).
- Decided: Rust ([ADR-001](../decisions/ADR-001.md)). First database: **MySQL / MariaDB**. Hard requirement: **low RAM**, plain standard UI.
- Decided: MySQL/MariaDB driver **`mysql_async`** ([ADR-003](../decisions/ADR-003.md), 2026-12-16).
- Decided: **egui + glow** UI shell ([ADR-002](../decisions/ADR-002.md)), storage/secrets ([ADR-004](../decisions/ADR-004.md)), `reqwest` ([ADR-005](../decisions/ADR-005.md)).
- Reference apps installed: Navicat Premium Lite 18.0.8 and Postman 12.40.3. See [research/README.md](../research/README.md#reference-apps-installed-on-this-pc).
- Test database: XAMPP **MariaDB 10.11.19**, `C:\xampp\mysql`, port 3306 (running when checked on 2026-12-16).
- **Navicat EULA reviewed (2026-12-16):** [navicat-eula-review.md](../research/navicat-eula-review.md). 3(b) forbids reverse engineering with no interoperability exception; 3(l) forbids using the Software to develop an app with the same primary function; 3(g)(D) forbids disclosing Lite benchmarks.
- **Navicat investigation plan written:** [navicat-investigation-plan.md](../research/navicat-investigation-plan.md), questions R5.1-R8.6, each with method, REA tools (none planned), evidence path, and output file. R5-R8 files updated (template kept).
- Lab prepared in `research-scratch/` (not loaded yet): `fixtures/navicat_lab.sql` (database `bf_lab`, 100k-row table, no-PK table, type zoo, view/procedure/function/trigger/event), `fixtures/import_good.csv`, `fixtures/import_bad.csv`, evidence folders `evidence/navicat/{raw,r5,r6,r7,r8}`, notes `notes/navicat.md`.
- **G1 decided by the user (2026-12-16): scoped go for REA**, after Claude advised no-go because of EULA 3(b). Scope and never-list: plan section "REA scope (G1)".
- **REA X1 done:** Navicat loads MariaDB Connector/C 3.4.8 dynamically from `libcc.dll`; it references `mysql_use_result` (streaming fetch), `mysql_real_query` (text protocol), `mysql_thread_id`, `mysql_ping`, `mysql_next_result`; no `mysql_store_result`, no `mysql_stmt_*`, no non-blocking API, no `mysql_kill`. Finding in [navicat-connections.md](../research/navicat-connections.md); evidence in `research-scratch/evidence/navicat/rea/`. Only PE import tables and a `mysql_*` name search were used; no decompilation.

- **R9 done (docs only, 2026-12-16):** [rust-db-drivers.md](../research/rust-db-drivers.md) chose **`mysql_async`** (raw text-protocol values, streaming, cancel via `Conn::id()` + `KILL QUERY`, MariaDB `client_ed25519`). `sqlx` lacks raw value access and ed25519; `diesel` needs the C client. Spike passed; decided in ADR-003.
- **Dev tools ready (2026-12-16):** Build Tools 2022, Windows SDK, Rust 1.100.1 (MSVC). Lab database `bf_lab` works: the spike logged in as `bf_lab` and read all 100k rows. The `bf_lab` password is known only to the user and is not stored in the repo.

- **Driver spike done (2026-12-16):** `mysql_async` 0.37.1 against `bf_lab`. Streaming 1M rows with no RAM growth (~11 MB process); `collect` of 100k rows +22.5 MB. `KILL QUERY` cancel works, but the 1317 error surfaces on the next query unless the result is finished explicitly. Text protocol returns exact values. Multi-result works. ed25519 and TLS not testable (server has neither). Details in [rust-db-drivers.md](../research/rust-db-drivers.md#spike-results-2026-12-16). Spike code in `research-scratch/spikes/driver-mysql-async/` (git-ignored); it prompts for the `bf_lab` password and stores nothing.

- **Pre-coding work done (2026-12-16), confirmed by the user:**
  - R12 egui spike: glow renderer ~71 MB idle, 7.2 MB exe; 100k-row virtualized grid +12 MB; `TextEdit` editor fine up to ~2k lines; wgpu 180-381 MB idle. [ui-spike-egui.md](../research/ui-spike-egui.md), ADR-002 updated (proposed: egui + glow).
  - R10: keychain entry limit 2,560 bytes on Windows; proposed envelope encryption (vault key in keychain, XChaCha20-Poly1305 vault file, Argon2id fallback), workspace = JSON files, history = SQLite. [ADR-004](../decisions/ADR-004.md).
  - R13: `reqwest` 0.13 + `native-tls`: cancel by drop, flat streaming, HTTP/2 via ALPN; header names go out lowercase. [ADR-005](../decisions/ADR-005.md).
  - R1, R3, R4 from public specs (Postman v2.1 schema, OpenAPI 3.2.1, HAR 1.2). R11 bridge design v1 (DB checks with bound params, read-only, declarative assertions).
  - [ARCHITECTURE.md](../architecture/ARCHITECTURE.md), [DATABASE_SCHEMA.md](../architecture/DATABASE_SCHEMA.md), [DIRECTORY_STRUCTURE.md](../architecture/DIRECTORY_STRUCTURE.md) v2 (adds `bf-app`, egui shell).
  - Spikes in `research-scratch/spikes/{ui-egui,secrets-vault,http-reqwest}/`, reports in `research-scratch/evidence/ui-spike/` and `evidence/r1-r4/`. The secrets spike created and deleted test entries `backforge-spike/*` in Windows Credential Manager.

## Waiting on the user

- **G2** (Navicat hands-on vs open-source clients) and turning on the general log: needed for Sessions A-D before Phase 2. Not a Phase 1 blocker.
- Later: license and team sync remain undecided (CLAUDE.md, Decisions).

## Next step

Milestone M1 step 6: `apps/desktop` (egui, glow) per MILESTONES.md:
- open a workspace folder (bf-store `Workspace::open`, recent workspaces from `LocalDb`) and show the collections tree and environments in a sidebar; environment selector;
- request tabs: method, URL, params, headers, body (all modes), auth; build `SendRequest` from the tab plus its folders/collection/environment/globals; Send/Cancel buttons wired to `Backend::send_request` / `Command::Cancel`;
- response viewer: status, time (TTFB/total), size, headers, body pretty/raw from the preview; "body truncated" note with the spill file for large bodies;
- history list (`Command::LoadHistory`); vault unlock dialog (keychain, master-password fallback) feeding `Command::SetVault`;
- decide whether the open workspace moves into `bf-app` state now (TECHNICAL_DEBT) and add save commands if so;
- RAM check against the M1 exit criteria (idle at most 100 MB, 64 MB response within the preview cap).

## Prompt for the next session

```
Read CLAUDE.md, docs/tracking/HANDOFF.md, docs/planning/MILESTONES.md (M1),
docs/architecture/ARCHITECTURE.md, docs/research/ui-spike-egui.md and the public
API of bf-app (Backend, Command, Event, SendRequest) first.

Task: M1 step 6, the egui desktop shell (apps/desktop, view code only).
- Open a workspace folder; sidebar with collections tree and environments;
  environment selector; recent workspaces.
- Request tabs (method, URL, params, headers, body modes, auth) -> SendRequest;
  Send/Cancel. Response viewer: status, TTFB/total, size, headers, body
  pretty/raw from the preview, truncation note with the spill file.
- History list (LoadHistory). Vault unlock dialog -> Command::SetVault.
- The UI never blocks: all work goes through bf-app.
- Measure idle RAM and a 64 MB response against the M1 exit criteria.

Follow CLAUDE.md "Code Conventions". Before finishing: cargo fmt --all,
cargo clippy --workspace --all-targets -- -D warnings, cargo test --workspace.
Update MILESTONES.md, TODO.md, TECHNICAL_DEBT.md and HANDOFF.md.
Do not commit (I will say when).

Write all Markdown in English. Talk to me in Indonesian.
```

## Gotchas

- Chat with the user is in Indonesian; all LLM-facing Markdown is in English.
- Git repo exists (`main`). Commit or push only when the user asks.
- `research-scratch/` is git-ignored and for REA work only. `docs/research/` is the committed, distilled output.
- Navicat is the **Lite** edition: features missing from it cannot be studied here.
- MariaDB's general log records `IDENTIFIED BY` passwords in plain text: create or change users only while the log is off.
- Do not put Navicat performance or RAM numbers in committed docs (EULA 3(g)(D)).
- Do not open Navicat's config, registry keys, or binaries; only `eula.txt` was read.
- Postman's user data folder (`%APPDATA%\Postman`) may hold the user's tokens and collections. Do not read credentials from it.
- Keep dependencies lean; the user cares about RAM.
- `cargo` is not on Git Bash's PATH in this environment; prefix `$HOME/.cargo/bin` or use PowerShell.
- Never call `bytes()`/`text()` on HTTP responses or `collect` DB results; stream (ADR-003, ADR-005).
- `bf-http` tests build clients with `ClientConfig { system_proxy: false }` so a system proxy never intercepts the local test server.
- `bf-app` tests drive `Backend` through `events().recv_timeout`; the repaint callback runs right after an event is queued, so a test may see the event before the callback.
- `crates/bf-http/tests/stream_ram.rs` installs a counting global allocator; keep it a separate test binary with one test, or other tests' allocations skew the peak.
