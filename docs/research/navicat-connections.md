# Navicat Connection Model

> Status: planned (waiting on gates G1/G2 in [navicat-investigation-plan.md](navicat-investigation-plan.md)). Research matrix row R5 in [README.md](README.md).

## Question

Fields per connection type, SSH/SSL options, grouping, session-start SQL, connection count, keep-alive, bundled client library, exported file structure (gated). Sub-questions R5.1-R5.8 are listed in [navicat-investigation-plan.md](navicat-investigation-plan.md#questions).

## Method

Planned: hands-on plus MariaDB general-log capture against the local `bf_lab` database; public docs for terminology. No REA on the Navicat binaries (EULA 3(b), see [navicat-eula-review.md](navicat-eula-review.md)). Fallback if Navicat use is dropped: the same scenarios with open-source clients.

## Answer

Partial. Only X1 (client library usage) is answered; R5.1-R5.8 wait for hands-on and the general log.

### X1: how Navicat uses the MariaDB client library (REA, 2026-12-16)

**Observed** (shipped-artifact metadata, no decompilation):

- `navicat.exe`, `libcc.dll`, and `libobci.dll` do **not** list `libmariadb.dll` in their PE import tables. `libcc.dll` contains the names `libmariadb.dll` and `libmariadb-10.1.dll` as strings, so the client library is loaded at runtime by name. Bundled versions: `libmariadb.dll` = MariaDB Connector/C 3.4.8, `libmariadb-10.1.dll` = 10.1.48.
- The Connector/C function names referenced in `libcc.dll` (35 in total) include `mysql_real_query`, `mysql_use_result`, `mysql_fetch_row`, `mysql_fetch_lengths`, `mysql_next_result`, `mysql_thread_id`, `mysql_ping`, `mysql_options`, `mysql_ssl_set`, `mysql_set_character_set`, `mysql_escape_string`, `mysql_thread_init`/`mysql_thread_end`.
- Not referenced in `libcc.dll`: `mysql_store_result`, any `mysql_stmt_*`, the non-blocking `*_start`/`*_cont` API, `mysql_kill`, `mysql_cancel`, `mysql_real_escape_string`, `mysql_reset_connection`.
- `libobci.dll` references a different set (including `mysql_stmt_*` and `mysql_store_result`). It appears to be a separate client for another database type (inferred from its name; not verified) and is out of scope.

**Inferred** (to confirm with the general log):

1. **Unbuffered row fetch.** Results are read with `mysql_use_result` + `mysql_fetch_row`, so rows stream from the socket instead of the client library holding the whole result set. Whether Navicat then keeps all rows in its own memory is not known from this.
2. **Text protocol only.** No prepared statements: every statement goes through `mysql_real_query`. The general log should show only `Query` commands, no `Prepare`/`Execute`.
3. **Blocking calls on worker threads.** No non-blocking API, but thread init/end calls are present, so queries likely run on background threads to keep the UI responsive.
4. **Cancel via a second connection.** With `mysql_thread_id` present and no `mysql_kill`/`mysql_cancel`, cancellation is most likely `KILL QUERY <id>` sent over another connection. Check in R6.10.
5. **`mysql_ping`** suggests a liveness check or keep-alive. Check in R5.5.
6. **Multi-result support** (`mysql_next_result`): multi-statement batches or procedure results. Check in R6.11.

**Limitations:** the name list comes from an ASCII search of `libcc.dll` limited to `mysql_*`/`mariadb_*`. A referenced name does not prove it is called at runtime, and a missing name does not prove the feature is absent (it could be resolved another way). Evidence IDs: `ev_e0e2ca1a…` (navicat.exe imports), `ev_d1ed0b73…` (libcc.dll imports), `ev_b740c728…` (libobci.dll imports).

## Confidence

X1: high for the observed list; medium for the inferences until the general log confirms them. R5.1-R5.8: not started.

## Implications for Backforge

- X1 supports our own direction: stream rows (unbuffered fetch) and page them, run queries off the UI thread, and implement cancel as `KILL QUERY <connection id>` on a separate connection. For R9, check that the chosen Rust driver can stream rows without buffering the whole result, exposes the server connection id, and allows a second connection for cancel.
- Text protocol is enough for a DB browser. Prepared statements are optional for v1.
- Use charset-aware escaping, or better, parameter binding: Navicat references only `mysql_escape_string` (not charset-aware) in this module. We do not copy that choice.

## Sources

- REA `inspect_pe_imports` on `navicat.exe`, `libcc.dll`, `libobci.dll`; bundle at `research-scratch/evidence/navicat/rea/X1-evidence-bundle.json`.
- Name list `research-scratch/evidence/navicat/rea/X1-libcc-api-names.txt`; DLL versions and SHA-256 in `X1-mariadb-dll-versions.txt`.
- MariaDB Connector/C API documentation (public) for function semantics.
