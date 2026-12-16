# Storage Schema

> Status: draft v1 (2026-12-16), per [ADR-004](../decisions/ADR-004.md). Covers Backforge's own storage: workspace files, local SQLite, and the vault. Field names are camelCase in JSON, snake_case in SQLite. Every format carries a version so it can migrate.

## 1. Workspace folder (committable, no secrets)

```
my-api/                                   # any folder the user picks; may be a git repo
├── backforge.workspace.json              # {formatVersion, id, name, defaultEnvironment}
├── collections/
│   └── orders-api/
│       ├── _collection.json              # {id, name, description, auth, variables, order}
│       ├── create-order.request.json
│       └── admin/                        # folder
│           ├── _folder.json              # {id, name, auth, variables, order}
│           └── delete-order.request.json
├── environments/
│   ├── local.environment.json
│   └── staging.environment.json
├── globals.json                          # global variables
└── connections/
    └── staging-mysql.connection.json
```

- File names are slugs of the item name (lowercase ASCII letters/digits and `-`, at most 60 characters, Windows device names such as `con` get `-item`); identity is the `id` (UUID v7) inside the file, so renames are safe. Saving under a new name renames the file or directory; a taken name gets `-2`, `-3`, ...
- Writes are atomic (temp file, fsync, rename). Loading is forgiving: a broken, too-new, or stray file is reported as a load problem and the rest of the workspace still opens.
- Children appear in the parent's `order` first, then the rest by name. Collections and environments are sorted by name. Implemented in `bf-store` (`workspace.rs`, `files.rs`) since 2026-12-16.
- `order` arrays in `_collection.json` / `_folder.json` list child ids to keep a stable display order.
- JSON is pretty-printed, keys in a fixed order, trailing newline, LF line endings.
- Secret fields are `{"secret": "<secret-id>"}`. Plain values are strings.
- Empty optional fields (`pathVariables`, `query`, `headers`, `checks`, `assertions`, `description`, `extensions`) are omitted when written; missing fields get defaults when read. Files with a `formatVersion` newer than the app's are rejected.
- Implemented in `bf-core` (`request.rs`, `workspace.rs`, `vars.rs`) since 2026-12-16.

### Variable resolution rules (`bf-core::vars`)

- Syntax `{{name}}`; whitespace inside the braces is trimmed.
- Scope order, narrowest first, first enabled match wins: local (runtime), environment, folders (nearest first), collection, global.
- Plain values are resolved recursively (depth limit 16); a variable that refers to itself, directly or through others, is an error. `{{token}}` inside `token` is not an override of a broader scope.
- Secret values are inserted verbatim and never expanded further. A missing secret is an error.
- Unknown names stay as `{{name}}` and are reported to the UI. Names starting with `$` are reserved (dynamic values, bridge `$res.*`) and left untouched.
- Path variables replace whole `:name` path segments after the host; query rows are kept separate and encoded by `bf-http`.

### Request file

```json
{
  "formatVersion": 1,
  "id": "0193f0c2-...",
  "name": "Create order",
  "method": "POST",
  "url": "{{baseUrl}}/orders/:shopId",
  "pathVariables": [{ "key": "shopId", "value": "42", "enabled": true }],
  "query": [{ "key": "dryRun", "value": "false", "enabled": false }],
  "headers": [{ "key": "Content-Type", "value": "application/json", "enabled": true }],
  "body": { "mode": "raw", "language": "json", "raw": "{\n  \"sku\": \"A-1\"\n}" },
  "auth": { "type": "inherit" },
  "settings": { "followRedirects": true, "verifyTls": true, "timeoutMs": 30000, "autoHeaders": true },
  "checks": [],
  "assertions": [],
  "description": "",
  "extensions": {}
}
```

- `body.mode`: `none`, `raw` (`language`: `json`, `xml`, `text`, `html`, `javascript`), `urlencoded` (rows), `formData` (rows with `kind`: `text` or `file`, optional `contentType`), `binary` (`file` path relative to the workspace or absolute), later `graphql`.
- `auth.type`: `inherit`, `none`, `basic` (`username`, `password` as secret ref), `bearer` (`token` as secret ref), `apiKey` (`key`, `value` as secret ref, `in`: `header` or `query`), later `oauth2`.
- `checks` / `assertions`: shape in [bridge-design.md](../research/bridge-design.md). Reserved in Phase 1, used in Phase 3.
- `extensions`: unknown fields kept from imports (Postman round-trip).

### Environment file

```json
{
  "formatVersion": 1,
  "id": "...",
  "name": "staging",
  "production": false,
  "variables": [
    { "key": "baseUrl", "value": "https://staging.example.test", "enabled": true },
    { "key": "token", "secret": "0193f0c5-...", "enabled": true }
  ],
  "connections": { "main": "<connection id>" }
}
```

### Connection file

```json
{
  "formatVersion": 1,
  "id": "...",
  "name": "staging-mysql",
  "kind": "mysql",
  "host": "127.0.0.1",
  "port": 3306,
  "user": "app_ro",
  "password": { "secret": "..." },
  "database": "shop",
  "tls": { "mode": "preferred" },
  "ssh": null,
  "production": false,
  "group": "staging",
  "readOnly": false
}
```

Host, user, and database names may themselves be `{{variables}}`.

## 2. App data directory (per machine, never committed)

Windows: `%LOCALAPPDATA%\Backforge\data\` (`directories::ProjectDirs`, `bf_store::AppPaths`). Contents:

| File | Purpose |
|---|---|
| `vault.bfv` | encrypted secrets (section 3) |
| `local.sqlite` | history, query history, UI state (section 4) |
| `settings.json` | app preferences (theme, font size, limits) |
| `tmp/` | response bodies spilled past the preview cap; cleaned on start and on tab close |
| `logs/` | `tracing` output, redacted, rotated |

## 3. Vault file `vault.bfv`

| Offset | Field |
|---|---|
| 0 | magic `BFV1` |
| 4 | `u8` format version (1) |
| 5 | `u8` key source: 0 = OS keychain, 1 = Argon2id master password |
| 6 | Argon2id salt (16 bytes) and params (m, t, p as `u32` LE); zero when key source = 0 |
| 34 | XChaCha20-Poly1305 nonce (24 bytes), new on every write |
| 58 | ciphertext + 16-byte tag |

The header (bytes 0-57) is passed as associated data, so it cannot be altered without detection. Plaintext is JSON: `{"secrets": {"<id>": {"kind": "password|token|apiKey|certificate|sshKey|other", "label": "...", "value": "...", "updatedAtMs": 1765000000000}}}` (unix milliseconds). Writes go to `vault.bfv.tmp`, then fsync, then an atomic rename. Keychain entry: service `backforge`, account `vault-key`, 32 random bytes.

When reading a password vault, Argon2id parameters above m = 1 GiB, t = 64, or p = 16 are rejected, so a damaged file cannot force a huge allocation. Implemented in `bf-secrets` (`format.rs`, `vault.rs`) since 2026-12-16.

## 4. Local SQLite `local.sqlite`

```sql
CREATE TABLE meta (key TEXT PRIMARY KEY, value TEXT NOT NULL);       -- schema_version
CREATE TABLE recent_workspace (path TEXT PRIMARY KEY, name TEXT, opened_at INTEGER NOT NULL);

CREATE TABLE http_history (
  id INTEGER PRIMARY KEY,
  workspace_id TEXT, request_id TEXT,              -- NULL for unsaved requests
  started_at INTEGER NOT NULL,                     -- unix ms
  method TEXT NOT NULL, url TEXT NOT NULL,         -- URL after variable resolution, secrets masked
  request_json TEXT NOT NULL,                      -- redacted request snapshot
  status INTEGER, duration_ms INTEGER, ttfb_ms INTEGER, response_bytes INTEGER,
  response_head_json TEXT,                         -- headers, redacted (Set-Cookie values masked)
  response_preview BLOB,                           -- first 64 KB of the body, optional (setting)
  error TEXT
);
CREATE INDEX http_history_started ON http_history(started_at DESC);

CREATE TABLE query_history (
  id INTEGER PRIMARY KEY,
  workspace_id TEXT, connection_id TEXT NOT NULL,
  started_at INTEGER NOT NULL, duration_ms INTEGER,
  sql TEXT NOT NULL, rows_affected INTEGER, rows_returned INTEGER,
  status TEXT NOT NULL,                            -- ok | error | cancelled
  error TEXT
);
CREATE INDEX query_history_started ON query_history(started_at DESC);

CREATE TABLE ui_state (key TEXT PRIMARY KEY, value TEXT NOT NULL);   -- open tabs, layout
```

Redaction before insert (`bf_store::Redactor`, used by `LocalDb::insert_http`):
- `Authorization`, `Proxy-Authorization`, `Cookie`, and `Set-Cookie` values always become `***`.
- Every resolved secret value (4 characters or longer) is replaced with `***` wherever it appears: URL, other headers, request body, error text, and UTF-8 response previews. A binary preview that contains a secret is dropped.
- Request bodies (text only) and response previews are cut to 64 KB.
- `request_json` is `{"method", "url", "headers": [[name, value], ...], "body"?}`, after redaction.

Migrations: `meta.schema_version` records the applied version; each migration runs in a transaction; a database from a newer app is refused. History is pruned by count and age (settings; default 5,000 entries / 30 days). Implemented in `bf-store` (`local_db.rs`, `redact.rs`) since 2026-12-16.
