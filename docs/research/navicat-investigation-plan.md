# Navicat Investigation Plan (R5-R8)

> Status: planned 2026-12-16. G1 decided (scoped go); **G2 decided 2026-12-17: hands-on Navicat sessions with general-log observation**. Target: Navicat Premium Lite 18.0.8 against local MariaDB 10.11.19 (XAMPP, `C:\xampp\mysql`, port 3306). MySQL/MariaDB behavior only; findings describe the Lite edition only.

Purpose: learn behavior and SQL patterns to design Backforge's own DB client. Not a goal: cloning the UI, copying code, assets, wording, or branding.

## Gates

| Gate | Question | Recommendation | Status |
|---|---|---|---|
| G1 | REA on Navicat binaries (`navicat.exe`, bundled DLLs)? | Claude recommended no-go (EULA 3(b), see [navicat-eula-review.md](navicat-eula-review.md)). | **User decided 2026-12-16: go, limited to features Backforge needs**, after being told the 3(b) risk. Scope: see "REA scope" below. |
| G2 | Hands-on and general-log observation of Navicat, given EULA 3(l)? | User decision. If no: run the same scenarios against the fallback clients (column F). | **User decided 2026-12-17: go (hands-on Navicat + general log)**, knowing the 3(l) risk in [navicat-eula-review.md](navicat-eula-review.md). Same never-list as G1; findings stay behavior summaries, no Navicat UI copies, wording, or performance numbers. |
| G3 | Study the structure of an exported `.ncx` connection file? | Only if Backforge decides to offer "import connections from Navicat". Passwords excluded at export; never decode a password field. | deferred |

## Methods

| Code | Method | Notes |
|---|---|---|
| H | Hands-on | The user operates Navicat, or Claude does via computer-use screenshots if the user grants access to Navicat. Throwaway lab user only, so no real credential is ever on screen. |
| L | MariaDB general log | Log to a file inside `research-scratch/`, so Claude can read it without any DB credentials. Captures every statement Navicat sends, with thread ids (= connections). |
| D | Public docs | MariaDB Knowledge Base; Navicat's public online manual for UI terminology only. |
| P | Packet capture (optional) | Only if L cannot answer (for example keep-alive pings). Needs Npcap/Wireshark, which the user installs. Analyzed with REA `inspect_pcap_capture` and `inspect_packet_fields`: this reads network traffic, not the Navicat binary. Never store the auth handshake packets. |
| F | Fallback reference | Same scenarios with open-source clients: phpMyAdmin (already in XAMPP), HeidiSQL, DBeaver Community. Behavior only; do not copy their code either. |
| REA (binary) | Not planned | Tools that would apply (`inspect_desktop_application`, `identify_native_toolchain`, `inspect_pe_imports`, `binary_overview`, `list_strings`, decompilation, Frida) are all blocked by G1. |

## REA scope (G1)

Allowed, one narrow question per session, only where hands-on and the general log cannot answer:

- Metadata-level tools first: `inspect_pe_imports`, `inspect_native_exports`, `inspect_pe_resources` (version info only). Decompilation (`analyze_function`, pseudocode) only for a named question that metadata cannot answer, and only after telling the user.
- Optional `inspect_pcap_capture` / `inspect_packet_fields` on loopback traffic (R5.5).

Never, regardless of G1: anything about credential storage or encryption (password fields, key derivation, registry or config secrets), license or activation checks, updater, telemetry, copying code or assets, broad "analyze everything" runs, runtime instrumentation (Frida, debugger) without separate user approval.

| ID | Question | Why REA (passive cannot answer) | REA tools | Evidence | Output |
|---|---|---|---|---|---|
| X1 | Which MariaDB Connector/C API functions does Navicat call: buffered (`mysql_store_result`) vs streaming (`mysql_use_result`), non-blocking `*_start/*_cont` API, prepared statements (`mysql_stmt_*`), `mysql_kill`/`mysql_cancel`, `mysql_ping`, `mysql_options` usage? | The server log shows SQL, not how the client fetches and buffers rows or keeps the UI responsive. Directly relevant to Backforge's low-RAM and "never block the UI" rules. | `inspect_pe_imports` on `navicat.exe` and on DLLs that link `libmariadb.dll` | `rea/X1-*` | [navicat-connections.md](navicat-connections.md#x1-how-navicat-uses-the-mariadb-client-library-rea-2026-12-16), feeds R9. **Done 2026-12-16** (imports + targeted `mysql_*` name search; the library is loaded dynamically, so imports alone could not answer). Inferences to confirm in R5.5, R6.10, R6.11. |

## Lab setup (one time, done by the user)

Fixture: `research-scratch/fixtures/navicat_lab.sql` creates database `bf_lab` with: customers, orders (FK, ENUM, SET, JSON, BIT), `big_events` (100,000 rows for paging), `no_pk_log` (no primary key, duplicate rows), `composite_pk`, `type_zoo` (BLOB, BINARY, YEAR, TIME(3), DATETIME(6), unsigned BIGINT, ...), a view, a procedure, a function, a trigger, and a disabled event. Sample text includes quotes, backslashes, and emoji to test escaping. CSV files for import tests sit next to it.

1. Load the fixture as root:
   `& C:\xampp\mysql\bin\mysql.exe -u root -p --default-character-set=utf8mb4 -e "source D:/Code Lab/backforge/research-scratch/fixtures/navicat_lab.sql"`
2. Create the lab user **before** turning on the log (the log would record the password in plain text):
   `CREATE USER 'bf_lab'@'localhost' IDENTIFIED BY '<throwaway password>'; GRANT ALL PRIVILEGES ON bf_lab.* TO 'bf_lab'@'localhost';`
   If Navicat gets "access denied" from 127.0.0.1, add the same user for `'bf_lab'@'127.0.0.1'`.
3. Turn on the general log, written to the evidence folder:
   `SET GLOBAL general_log_file = 'D:/Code Lab/backforge/research-scratch/evidence/navicat/raw/general.log'; SET GLOBAL log_output = 'FILE'; SET GLOBAL general_log = 'ON';`
4. In Navicat, add a MySQL connection to `localhost:3306` as `bf_lab`. Do not tick "save password" if you prefer to type it each time.
5. Close other apps that use this MariaDB server during captures, so the log holds only Navicat traffic.
6. When done for the day: `SET GLOBAL general_log = 'OFF';`

## Capture procedure (per scenario)

1. Claude records the current line count of `raw/general.log`.
2. Perform exactly one scenario action (for example "open table customers").
3. Claude slices the new lines into `research-scratch/evidence/navicat/<rN>/<id>-<slug>.log` and writes short observations next to it in `<id>-<slug>.md`.
4. Before saving any slice: search it for `IDENTIFIED`, `PASSWORD`, and `authentication_string`. Redact any hit and note the redaction.
5. Fallback if Claude is not in the loop: run `SELECT 'BF-MARK <id> start'` and `SELECT 'BF-MARK <id> end'` in a Navicat query tab around the action; the markers split the log.

## Questions

Paths: evidence under `research-scratch/evidence/navicat/`, output under `docs/research/`. "REA" lists the REA tools expected; "none" means none.

### R5 Connections -> [navicat-connections.md](navicat-connections.md)

| ID | Question | Method | REA | Evidence | F |
|---|---|---|---|---|---|
| R5.1 | Which fields and tabs does the MySQL connection dialog have (general, advanced, database, SSL, SSH, HTTP tunnel)? Which are required, which have defaults? | H | none | `r5/R5.1-dialog.md` + screenshots with password fields empty | HeidiSQL, DBeaver dialogs |
| R5.2 | What SQL runs at session start (charset, `sql_mode`, `autocommit`, time zone, version and variable queries)? | L | none | `r5/R5.2-connect.log` | yes |
| R5.3 | What does "Test Connection" do (connect, queries, disconnect)? | L | none | `r5/R5.3-test-connection.log` | yes |
| R5.4 | How many server connections does Navicat open: per connection, per query tab, per opened table, for metadata? When are they closed? | L (thread ids) | none | `r5/R5.4-connection-count.md` | yes |
| R5.5 | Is there a keep-alive or reconnect behavior after idle or after a server restart? | H + L; P only if L shows nothing | `inspect_pcap_capture`, `inspect_packet_fields` (only if P is approved) | `r5/R5.5-keepalive.md` | yes |
| R5.6 | How are connections organized in the UI (groups, colors, ordering, any "production" marking)? | H | none | `r5/R5.6-organization.md` | yes |
| R5.7 | Which MySQL client library and auth plugins ship with the app? | Already answered from the install folder listing (no file opened): MariaDB Connector/C (`libmariadb.dll`) plus plugins `caching_sha2_password`, `sha256_password`, `client_ed25519`, `auth_gssapi_client`, `dialog`, `mysql_clear_password`, `pvio_npipe`. Feeds R9. | none | `r5/R5.7-libraries.md` | n/a |
| R5.8 | Structure of an exported `.ncx` file (gate G3). | H export with passwords excluded, then read as text | none | `r5/R5.8-ncx-structure.md` (field names only, values replaced) | n/a |

### R6 Object browser and data grid -> [navicat-data-grid.md](navicat-data-grid.md)

| ID | Question | Method | REA | Evidence | F |
|---|---|---|---|---|---|
| R6.1 | What SQL loads each tree level (databases, tables, views, functions, procedures, events)? Lazy or eager? | L | none | `r6/R6.1-tree.log` | yes |
| R6.2 | Opening a table: the SELECT shape, page size, row-count query, and metadata queries (`SHOW FULL COLUMNS`, `SHOW INDEX`, `SHOW CREATE TABLE`, `information_schema`). | L | none | `r6/R6.2-open-table.log` | yes |
| R6.3 | Paging on `big_events` (100k rows): next, last, jump; `LIMIT/OFFSET` vs keyset; is a count re-run? | L | none | `r6/R6.3-paging.log` | yes |
| R6.4 | Sort by column header: server-side `ORDER BY` or client-side? Effect on paging. | L | none | `r6/R6.4-sort.log` | yes |
| R6.5 | Filter builder: generated `WHERE`, quoting and escaping of values with `'`, `\`, `%`, emoji. | H + L | none | `r6/R6.5-filter.log` | yes |
| R6.6 | Inline edit: the `UPDATE` shape (WHERE by primary key or all columns, `LIMIT 1`?), when it is sent (leaving the row or explicit apply), transactions, multi-row edits. | H + L | none | `r6/R6.6-edit.log` | yes |
| R6.7 | Insert and delete row: `INSERT` shape, defaults, auto-increment value read-back, `DELETE` shape, confirmation dialog. | H + L | none | `r6/R6.7-insert-delete.log` | yes |
| R6.8 | Editing `no_pk_log` (no primary key, duplicate rows) and `composite_pk`: what WHERE is used, what warning is shown? | H + L | none | `r6/R6.8-no-pk.log` | yes |
| R6.9 | Display and write-back of NULL vs empty, BLOB, JSON, BIT, DATETIME(6), DECIMAL, unsigned BIGINT, zero dates. | H + L | none | `r6/R6.9-types.md` | yes |
| R6.10 | Query cancel: `SELECT SLEEP(30)` then Stop. Is `KILL QUERY` sent from a second connection? | L | none | `r6/R6.10-cancel.log` | yes |
| R6.11 | SQL editor: multiple statements in one run, multiple result sets, any automatic `LIMIT`, how errors and affected-row counts are shown. | H + L | none | `r6/R6.11-editor.log` | yes |
| R6.12 | Behavior when the server restarts mid-session (error shown, auto-reconnect?). | H + L | none | `r6/R6.12-reconnect.md` | yes |

### R7 Table designer -> [navicat-table-designer.md](navicat-table-designer.md)

| ID | Question | Method | REA | Evidence | F |
|---|---|---|---|---|---|
| R7.1 | Which objects and operations does the designer expose in Lite (columns, indexes, foreign keys, triggers, checks, options, comment)? | H | none | `r7/R7.1-operations.md` | yes |
| R7.2 | What metadata queries load the designer? | L | none | `r7/R7.2-load.log` | yes |
| R7.3 | Does the SQL preview match what is actually sent? Compare the preview text with the log. | H + L | none | `r7/R7.3-preview-vs-sent.md` | yes |
| R7.4 | Shape of the DDL for: add column, rename column, change type, reorder (`AFTER`), drop column, add/drop index, add foreign key. One combined `ALTER TABLE` or several? | L | none | `r7/R7.4-alter.log` | yes |
| R7.5 | New table: generated `CREATE TABLE` (engine, charset, collation defaults). | L | none | `r7/R7.5-create.log` | yes |
| R7.6 | Warnings or confirmations for destructive changes (drop column, type narrowing, truncate, drop table). | H | none | `r7/R7.6-destructive.md` | yes |

### R8 Import and export -> [navicat-import-export.md](navicat-import-export.md)

| ID | Question | Method | REA | Evidence | F |
|---|---|---|---|---|---|
| R8.1 | Which import and export formats does Lite offer? | H | none | `r8/R8.1-formats.md` | yes |
| R8.2 | Export (CSV, JSON, SQL) of `big_events`: one SELECT or paged? Structure of the produced files (our own test data). | H + L | none | `r8/R8.2-export.log` + sample output files | yes |
| R8.3 | CSV import with `import_good.csv`: mapping steps, `INSERT` shape (multi-row batch size, `LOAD DATA`?), transaction use. | H + L | none | `r8/R8.3-import.log` | yes |
| R8.4 | CSV import with `import_bad.csv` (bad date, too-long text, duplicate key): stop or skip, how errors are reported, partial commit? | H + L | none | `r8/R8.4-import-errors.md` | yes |
| R8.5 | "Dump SQL file": header, `SET` statements, `DROP`/`CREATE`, `INSERT` batching. | H (inspect the produced file) | none | `r8/R8.5-dump-structure.md` | `mysqldump` (public docs) |
| R8.6 | Encoding, NULL, and date handling in CSV export and import. | H + L | none | `r8/R8.6-encoding.md` | yes |

## Session order

1. **Session A:** lab setup, R5.1-R5.4, R6.1-R6.2. Highest value for the Phase 2 design.
2. **Session B:** R6.3-R6.12 (grid and SQL editor).
3. **Session C:** R7.
4. **Session D:** R8, then R5.5, R5.6.
5. After each session: distill into the R5-R8 files using the finding template; mark rows done here.

## Out of scope

- Saved credentials anywhere (registry, `.ncx` password attributes, Navicat config files).
- License, activation, updater, cloud, and telemetry behavior.
- Navicat performance or RAM numbers in committed docs (EULA 3(g)(D)).
- Premium-only features and non-MySQL database types.
- Any REA on the Navicat binaries unless G1 changes.
