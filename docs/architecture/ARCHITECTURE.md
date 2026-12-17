# Architecture

> Status: draft v1 (2026-12-16). Based on ADR-001 (Rust), ADR-002 (egui + glow), ADR-003 (`mysql_async`), ADR-004 (storage and secrets), ADR-005 (`reqwest`). Folder layout: [DIRECTORY_STRUCTURE.md](DIRECTORY_STRUCTURE.md). Storage formats: [DATABASE_SCHEMA.md](DATABASE_SCHEMA.md).

## Overview

One native desktop process. An egui window on the main thread; all network, database, and disk work on a tokio runtime in background threads. The UI never awaits anything: it sends commands and draws whatever state it has.

```
+-------------------- apps/desktop (egui, main thread) --------------------+
|  tabs, request editor, response viewer, SQL editor, data grid, dialogs   |
+---------------+------------------------------------------^---------------+
                | Command (mpsc)                           | Event (mpsc) + repaint callback
+---------------v------------------------------------------+---------------+
|                    bf-app (service layer, tokio runtime)                 |
|  job registry (JobId -> abort handle), open-tab state, routing           |
+------+-----------+-----------+-------------+-------------+---------------+
       |           |           |             |             |
   bf-http      bf-db      bf-bridge     bf-store     bf-secrets      bf-import
  (reqwest)  (mysql_async) (Phase 3)  (JSON files,   (keychain +     (Phase 4,
                                        SQLite)        vault actor)    cURL paste P1)
       \           |           /             |             |
        +----------+----------+--------------+-------------+
                              bf-core (domain types, variables, no I/O)
```

## Crates and responsibilities

| Crate | Owns | Depends on | Phase |
|---|---|---|---|
| `bf-core` | Domain types (Workspace, Collection, Request, Environment, Connection, Check, Assertion), variable resolution, JSONPath subset, value comparison rules, ids. **No I/O, no async.** | serde | 1 |
| `bf-http` | Turn a resolved request into a `reqwest` call; stream response events; capped body preview with temp-file spill; timing (total, TTFB); cookie jar per workspace | bf-core, reqwest, tokio | 1 |
| `bf-secrets` | Vault actor: reads the vault key once (keychain or Argon2id), serves get/put/delete by secret id, writes the vault atomically. The only crate that touches the keychain | bf-core, keyring-core, chacha20poly1305, argon2, zeroize | 1 |
| `bf-store` | Workspace folder read/write (JSON, stable order), file watching later; local SQLite (history, query history, UI state) with redaction | bf-core, serde_json, rusqlite | 1 |
| `bf-app` | Tokio runtime, command dispatch, job registry and cancellation, app-level state that outlives a frame. UI-independent and testable without a window | all of the above | 1 |
| `apps/desktop` | egui shell only: widgets, layout, keyboard shortcuts. Holds view state, not business logic | bf-app, bf-core, eframe (glow) | 1 |
| `bf-db` | Connection profiles, `mysql_async` pools, streaming queries into page caches, cancel via `KILL QUERY`, schema introspection, destructive-statement detection (`sqlparser`) | bf-core, mysql_async, sqlparser | 2 |
| `bf-bridge` | DB checks, assertions, run order (see [bridge-design.md](../research/bridge-design.md)) | bf-core, bf-http, bf-db | 3 |
| `bf-import` | Postman v2.0/v2.1, OpenAPI, HAR import/export. No I/O; `bf-app` reads files, vaults credentials, and writes through `bf-store` | bf-core, serde_json | Postman import: done 2026-12-17; rest: 4. (cURL paste lives in `bf-core::curl`) |

Dependency rule: arrows point down only. `bf-core` depends on nothing internal. No core crate depends on egui. `bf-http` and `bf-db` never depend on each other.

## Threading and messaging

- `main` builds the tokio multi-thread runtime (small worker count, for example 2), creates `bf-app`, and runs `eframe` on the main thread.
- UI to core: `Command` enum over `tokio::sync::mpsc::UnboundedSender`. Examples: `Cancel(job)`, `CloseTab(tab)`, `SetVault(..)`, `LoadHistory { .. }`, later `RunQuery { tab, connection, sql }`, `SaveItem { .. }`. Sending a request is `Backend::send_request(SendRequest) -> JobId`, so the UI knows the job id at once (implemented in M1 step 5).
- Workspace files are read and written on one `bf-store` thread in command order (`OpenWorkspace`, `CreateWorkspace`, `Save(SaveItem)`); after each change the whole workspace is reloaded and sent as `WorkspaceLoaded`, so the UI never guesses file names after a rename. Vault unlock runs on the blocking pool and never creates a vault unless asked (`UnlockVault { create }`).
- One command loop task owns all app state. Jobs report to that loop, not to the UI; the loop forwards their events, so a cancelled job's late events are dropped and the UI sees exactly one of done, failed, or cancelled per job. A new send in a tab cancels the tab's running job. The tab owns the spilled body of its last response; the loop deletes it when replaced or when the tab closes, and deletes stale spill files at startup.
- Core to UI: `Event` enum over a `std::sync::mpsc` channel, plus a repaint callback (`Arc<dyn Fn() + Send + Sync>` wrapping `egui::Context::request_repaint`), so `bf-app` never depends on egui. The UI drains events at the start of each frame.
- Every long operation is a **job** with a `JobId`. The registry maps it to an abort handle (HTTP) or to an abort handle plus a `KILL QUERY` action (DB). `Cancel` is always available and always ends the job.
- Secrets flow only inside `bf-app` to `bf-secrets` to `bf-http`/`bf-db`. They are never sent to the UI as plain strings except where the user explicitly reveals a value.

## Request lifecycle (Phase 1)

1. The UI calls `Backend::send_request` with the request as edited (may contain `{{vars}}` and secret references) plus its folders, collection, environment, and globals.
2. `bf-app` collects the needed secret ids (`VariableSet::secret_ids` plus a secret in the effective auth), fetches them from `bf-secrets` (no vault and a secret needed: `RequestFailed(VaultLocked)`, nothing sent), then calls `bf_core::resolve_request` (narrowest scope wins: local, environment, folders, collection, global; auth inherited from the nearest parent) and emits `Started` with unresolved variable names.
3. `bf-http` sends it and emits `Sent` (request as sent), `Head` (status, headers, TTFB), `Progress` (bytes so far), then `Done` (capped preview, spill file path, sizes, total time) or `Failed`.
4. `bf-store` appends a **redacted** history entry (not for cancelled requests or ones that failed before sending); the UI gets `HistoryAdded`.

## Query lifecycle (Phase 2)

1. `RunQuery`: `bf-db` takes a connection from the profile's pool, records `Conn::id()`, and streams rows over the text protocol (ADR-003).
2. Rows go into a bounded **page cache** per grid (compact row storage, a few thousand rows). Fetching more is on demand when the user scrolls near the end.
3. Cancel: `KILL QUERY <id>` from a second connection, then drain the result and map error 1317 to "cancelled".
4. Destructive statements (REQ-NF-02) are detected before sending and need confirmation; production connections add a banner and write confirmation.

## Memory rules (REQ-NF-06)

| Area | Rule |
|---|---|
| UI | glow renderer; grids draw only visible rows; editor uses `TextEdit` up to ~2k lines, a line-virtualized editor for larger scripts later |
| HTTP | stream with `chunk()`; in-memory preview capped (default 10 MB); rest spilled to a temp file deleted when the tab closes |
| DB | never `collect` a whole result; page cache bounded per grid; freed when the tab closes |
| Targets | idle at most 100 MB working set; at most 150 MB with one 100k-row table open (reference PC, glow) |

## Security rules

- Secrets: ADR-004 (vault key in keychain, encrypted vault file, references in workspace files).
- Logging: `tracing`. Requests are logged without header values and bodies; a redaction layer masks known secret values.
- No telemetry. No network calls except the ones the user sends.
- Destructive SQL and production flags as above.

## Errors

Each crate defines its own error enum with `thiserror`. `bf-app` converts errors to user-facing messages that never contain secret values. `apps/desktop` may use `anyhow` at the top level only.

## Testing

- `bf-core`: unit tests (variable resolution, JSONPath subset, comparisons).
- `bf-http`: tests against an in-process local server (as in the R13 spike).
- `bf-db`: integration tests against the local MariaDB `bf_lab` database. They are skipped when the environment variable with the connection URL is unset; the password is never committed.
- `bf-store` / `bf-secrets`: temp directories and a mock keychain store (`keyring-core` ships a mock).
- UI: manual checks plus the scripted RAM run pattern from the egui spike.
