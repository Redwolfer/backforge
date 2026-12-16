# Bridge Design

> Status: done, design v1 (2026-12-16). Research matrix row R11 in [README.md](README.md). Requirements REQ-BR-01..03. Implementation: Phase 3.

## Question

Concrete UX for API response -> DB query and combined assertions. No prior art; design from scratch.

## Method

Design session, based on the request model (R1), the driver rules (ADR-003), and the storage decision (ADR-004). No reference app was studied for this; the design is our own.

## Answer

### 1. Shared environment (REQ-BR-01)

An environment holds HTTP variables **and DB connection bindings**:

```json
{
  "name": "staging",
  "production": false,
  "variables": [
    { "key": "baseUrl", "value": "https://staging.example.test", "enabled": true },
    { "key": "token", "secret": "7f3c...", "enabled": true }
  ],
  "connections": { "main": "conn-staging-mysql" }
}
```

- Requests and checks use a **connection alias** (`main`), not a concrete connection. Switching from `staging` to `local` switches the base URL and the database together, so a test never hits the staging API while checking the local DB.
- An environment marked `production` turns on the production warnings for both the API side and the DB side (see Safety).

### 2. DB checks: link a response to a query (REQ-BR-02)

A **check** is a saved, parameterized, read-only query attached to a request:

```json
"checks": [
  {
    "name": "order row",
    "connection": "main",
    "sql": "SELECT id, status, amount FROM orders WHERE id = :id",
    "params": { "id": "{{$res.body.data.id}}" },
    "run": "after-response",
    "retry": { "times": 3, "delayMs": 500 }
  }
]
```

- **Creating one:** in the response body viewer, right-click a JSON value and choose **"Check in database..."**. A check is created with a parameter bound to that path (`$res.body.data.id`) and a SQL template the user completes. Checks can also be added empty from the request's Checks tab.
- **Response references** (valid only in checks and assertions): `{{$res.status}}`, `{{$res.header.<name>}}`, `{{$res.body.<path>}}`. Paths use a small JSONPath subset: `a.b`, `a[0]`, `a["key with space"]`. Environment variables (`{{name}}`) work too.
- **Parameters are bound, never spliced into SQL.** Checks are Backforge-built queries, so they use prepared statements (ADR-003 rule 4). A value from an API response can never inject SQL.
- **Run modes:** `manual` (button) or `after-response` (runs automatically after every successful send). `retry` handles eventual consistency (queues, async workers): re-run until the assertions pass or the attempts run out.
- **Display:** a "DB checks" tab next to Body/Headers shows each check's result in a small grid, capped at 100 rows, and the time taken.

### 3. Assertions (REQ-BR-03)

Declarative rows, so they work before scripting exists (Phase 4):

| Left | Operator | Right |
|---|---|---|
| `$res.status` | equals | `201` |
| `$res.body.data.status` | equals | `$db.order row.rows[0].status` |
| `$db.order row.rowCount` | equals | `1` |
| `$res.body.data.amount` | equals (numeric) | `$db.order row.rows[0].amount` |

- Operands: response references, `$db.<check>.rowCount`, `$db.<check>.rows[i].<column>`, environment variables, literals.
- Operators: equals, not equals, contains, exists, not exists, greater/less than, matches regex, is null.
- **Comparison rules**:
  - DB values arrive as text-protocol bytes and API values as JSON.
  - `equals` compares a numeric-looking value on both sides as an exact decimal (`10.50` = `10.5`, no float rounding).
  - JSON `null` equals SQL `NULL`.
  - Booleans: `true` matches `1`/`true`.
  - Anything else compares as a string.
  - `equals (strict)` turns coercion off.
- Result: pass/fail per row, shown in an "Assertions" tab and stored in history.

### 4. Run order

Send request, then receive the response, then run the checks in order (with retries), then evaluate the assertions, then write the history entry (redacted, ADR-004). Cancelling cancels the running HTTP request or query (`KILL QUERY` path, ADR-003).

### 5. Capture into variables (P1)

"Set variable from response" stores a response value into an environment variable, for example a login token. If the target variable is a secret, the value goes to the vault. This covers the most common Postman test-script use without scripting.

### Safety

- Checks run **read-only**: `START TRANSACTION READ ONLY`, then the query, then `ROLLBACK`. Statements that are not SELECT/SHOW/EXPLAIN-like are refused before sending (detected with `sqlparser`).
- On a `production` environment or connection, `after-response` checks are off by default and each manual run shows the production banner.
- Check results are capped (100 rows, 1 MB) and freed when the tab closes.

## Confidence

Medium. This is a design, not a measured result; validate it with the user before Phase 3 and with real use after.

## Implications for Backforge

1. Request file format gains `checks` and `assertions` arrays (see [DATABASE_SCHEMA.md](../architecture/DATABASE_SCHEMA.md)). Phase 1 can reserve the fields without implementing them.
2. Environment format gains `production` and `connections` (aliases). Phase 1 environments should already use this shape, so no migration is needed later.
3. `bf-bridge` depends on `bf-http` (response model) and `bf-db` (query execution with bound parameters). Neither depends on `bf-bridge`.
4. A JSONPath-subset resolver and the comparison rules live in `bf-core` (shared by checks, assertions, and later scripting).
5. Open questions for the user before Phase 3:
   - Should checks ever be allowed to write (for test setup/cleanup)?
   - Is a collection runner (run many requests with checks) in scope for Phase 3 or later?

## Sources

- Backforge docs: [postman-request-model.md](postman-request-model.md), [ADR-003](../decisions/ADR-003.md), [ADR-004](../decisions/ADR-004.md).
- RFC 9535 (JSONPath) as the reference for the path subset.
