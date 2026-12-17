# Milestones

## M0: Planning complete (closed 2026-12-16, except R5-R8)

Exit criteria:

- [x] First supported database: MySQL / MariaDB
- [x] UI spike (egui: 100k-row virtualized grid + basic SQL editor) with RAM measured (2026-12-16); [ADR-002](../decisions/ADR-002.md) awaiting user confirmation
- [x] User confirms Rust workspace layout (2026-12-16)
- [x] Research R1, R3, R4, R9, R10 done, plus R12 (UI spike) and R13 (HTTP client) (2026-12-16)
- [x] User confirms ADR-002, ADR-004, ADR-005 (2026-12-16)
- [ ] Research R5-R8 done hands-on; REA used only for specific gaps after the EULA check. **Not a blocker for Phase 1** (they inform Phase 2, the DB module); must finish before Phase 2 starts
- [x] Bridge design R11 written from scratch (2026-12-16)
- [x] [ARCHITECTURE.md](../architecture/ARCHITECTURE.md) written (draft v1, 2026-12-16)
- [x] `CLAUDE.md` updated with build/test/run commands and final structure (2026-12-16)

## M1: API client MVP (Phase 1, done 2026-12-17)

Started 2026-12-16. Skeleton done: Cargo workspace, empty egui window (glow), `bf-app` runtime. Order follows dependencies.

1. [x] `bf-core`: request, collection, folder, environment, workspace types (serde, matching [DATABASE_SCHEMA.md](../architecture/DATABASE_SCHEMA.md)); variable resolution and request resolution with auth inheritance; 18 unit tests (2026-12-16)
2. [x] `bf-secrets`: vault file format, keychain key, Argon2id fallback, single-thread actor with async handle, 11 mock-store tests (2026-12-16)
3. [x] `bf-store`: open/create workspace folder, read/write item files with stable JSON, local SQLite with migrations; redacted HTTP history; 18 tests (2026-12-16)
4. [x] `bf-http`: send resolved request (all body modes in REQ-API-02; auth none/inherit/basic/bearer/apiKey), stream response, capped preview + temp spill, TTFB/total timing, cancel; 26 tests against an in-process server, incl. a 64 MiB flat-heap test (2026-12-16)
5. [x] `bf-app`: commands/events, job registry, cancel; secrets + resolution + send + redacted history per request, spill files owned per tab; 8 windowless tests (2026-12-16)
6. [x] `apps/desktop`: sidebar (collections tree, environments), request tabs (method, URL, params, headers, body, auth), response viewer (status, time, size, headers, body pretty/raw), environment selector, history list; plus workspace open/create, environment and collection editors, vault setup/unlock and "Store in vault"; checked by hand against a local server (2026-12-16)
7. [x] Paste cURL into a new request: parser in `bf-core::curl` (bash, Windows cmd, PowerShell continuations; 10 tests), "Paste cURL" dialog and auto-import when a URL field starts with `curl `; imported credentials go to the vault (2026-12-17)

Exit criteria:

- [x] REQ-API-01, -02, -03, -05, -06, -07, -08 work end to end against a local test server: by hand in the release build against a local echo server, raw JSON, urlencoded, multipart with a workspace-relative file, binary file, basic (from `-u`), bearer, API key in query; the echo confirmed method, headers, and bodies (2026-12-17)
- [x] Secrets never appear in workspace files, history, or logs (test): `bf-app` history and `Debug` tests; by hand, a bearer token stored from the UI is only a `{"secret": id}` reference on disk and absent from history (2026-12-16). `tracing` log file checked: request metadata only, no URLs or values (2026-12-17)
- [x] Idle RAM at most 100 MB working set; a 64 MB response does not raise RAM by more than the preview cap: release build idle 71-73 MB; with a workspace and the vault open ~90 MB; a 64 MB response +10 MB, back after closing the tab (2026-12-16)
- [x] Every request can be cancelled; UI never freezes: Cancel button and tab close go through `bf-app` (tests); all I/O runs on the backend
- [x] `cargo fmt`, clippy `-D warnings`, `cargo test --workspace` clean (88 tests, 2026-12-16)

## M2: DB client MVP (Phase 2)

_To be detailed when M1 closes._

## M3: Integration (Phase 3)

_To be detailed when M2 closes._

## M4: Advanced (Phase 4)

_To be detailed when M3 closes._
