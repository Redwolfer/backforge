# Requirements

> Status: draft from initial scope. Refine after research (see [../research/README.md](../research/README.md)). Priority: P0 = MVP, P1 = later phase.

## API client (REQ-API)

| ID | Requirement | Priority |
|---|---|---|
| REQ-API-01 | Request builder: method, URL, query params, headers | P0 |
| REQ-API-02 | Body modes: JSON, form-data, urlencoded, raw, binary | P0 |
| REQ-API-03 | Auth: Bearer, Basic, API key | P0 |
| REQ-API-04 | Auth: OAuth2 | P1 |
| REQ-API-05 | Collections and folders | P0 |
| REQ-API-06 | Environments and `{{var}}` variables | P0 |
| REQ-API-07 | Response viewer: body (pretty/raw/preview), headers, status, time, size | P0 |
| REQ-API-08 | Request history | P0 |
| REQ-API-09 | Import/export: Postman collection, OpenAPI, cURL | P1 |
| REQ-API-10 | Pre-request / test scripts | P1 |
| REQ-API-11 | WebSocket and GraphQL | P1 |

## Database client (REQ-DB)

| ID | Requirement | Priority |
|---|---|---|
| REQ-DB-01 | Connection management: save, group, test connection | P0 |
| REQ-DB-02 | SSH tunnel and TLS options | P1 |
| REQ-DB-03 | Object browser: databases, schemas, tables, views, indexes | P0 |
| REQ-DB-04 | SQL editor: highlighting, autocomplete, multiple tabs | P0 |
| REQ-DB-05 | Query results as a table, cancellable, paginated/streamed | P0 |
| REQ-DB-06 | Data grid: filter, sort, inline edit | P0 |
| REQ-DB-07 | Table structure view and alter (columns, indexes, constraints) | P1 |
| REQ-DB-08 | Import/export data: CSV, JSON, SQL | P1 |
| REQ-DB-09 | ER diagram, query history | P1 |

## Bridge (REQ-BR)

| ID | Requirement | Priority |
|---|---|---|
| REQ-BR-01 | Shared environment: DB connection variables and API base URLs | P0 for Phase 3 |
| REQ-BR-02 | Link an API response to a DB query | P0 for Phase 3 |
| REQ-BR-03 | Assertions combining API response and query result | P1 |

## Non-functional (REQ-NF)

| ID | Requirement |
|---|---|
| REQ-NF-01 | Credentials stored encrypted; never in plaintext on disk, logs, or exports |
| REQ-NF-02 | Destructive queries (`DROP`, `DELETE`/`UPDATE` without `WHERE`) require confirmation |
| REQ-NF-03 | UI never blocks on network or database work |
| REQ-NF-04 | Workspace storage is diffable and contains no secrets |
| REQ-NF-05 | Runs locally; no data leaves the machine without explicit consent |
| REQ-NF-06 | Low memory use: stream/paginate results, render only visible grid rows, cap in-memory result size, free buffers when a tab closes. Proposed targets (glow, reference PC): idle at most 100 MB working set; at most 150 MB with one 100k-row table open. See [ui-spike-egui.md](../research/ui-spike-egui.md) |
| REQ-NF-07 | Plain, standard UI. No heavy visual effects |
