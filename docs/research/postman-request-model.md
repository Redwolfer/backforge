# Postman Request Model

> Status: done (2026-12-16). Research matrix row R1 in [README.md](README.md).

## Question

Request/response object shape, auth types, variable scoping order (global/collection/env/local), body modes.

## Method

Public docs only, no REA:
- Postman Collection Format v2.1.0 JSON schema (`schema.getpostman.com/json/collection/v2.1.0/collection.json`), saved to `research-scratch/evidence/r1-r4/`.
- Postman Learning Center pages on variables, authorization types, and exporting.

## Answer

### Request (Collection v2.1 `request` object)

- `url`: a string, or an object with `raw`, `protocol`, `host` (string or segments), `path` (string or segments), `port`, `query` (list of key/value/disabled), `hash`, `variable` (path variables like `:id`).
- `method`: one of 15 standard names (GET, PUT, POST, PATCH, DELETE, COPY, HEAD, OPTIONS, LINK, UNLINK, PURGE, LOCK, UNLOCK, PROPFIND, VIEW) **or any custom string**.
- `header`: list of `{key, value, disabled, description}`. Each row can be switched off without being deleted.
- `body`: `mode` is one of `raw`, `urlencoded`, `formdata`, `file`, `graphql`. Details:
  - `raw` is a string; the raw language (JSON, XML, text) sits in `options`.
  - `urlencoded` is a list of key/value/disabled.
  - `formdata` rows are `text` (with an optional per-part `contentType`) or `file` (`src`).
  - `file` is a single upload.
  - The body has its own `disabled` flag.
- `auth`, `proxy`, `certificate`, `description`.
- Per-item `protocolProfileBehavior`: free-form switches that change how a request is sent (redirects, TLS checks, and similar).

### Items and folders

- `item` = one request plus saved example `response`s, `event`s (scripts), and `variable`s.
- `item-group` = folder, holding child items, `auth`, `event`, and `variable`.
- Collection root: `info` (name, `_postman_id`, `schema` URL), `item`, `event`, `variable`, `auth`.

### Auth

- Schema enum (v2.1): `noauth`, `apikey`, `basic`, `bearer`, `digest`, `oauth1`, `oauth2`, `awsv4`, `hawk`, `ntlm`, `edgegrid`. Each type's settings are a list of `{key, value, type}` attributes.
- The current docs also list JWT Bearer (HS/RS/ES/PS algorithms), which is newer than the v2.1 enum.
- Auth can be set on a request, folder, or collection. A missing `auth` on a request means it inherits from the nearest parent; an explicit `noauth` stops inheritance. This comes from the schema's structure; the docs page did not describe inheritance.

### Saved responses

`response`: `originalRequest`, `status`, `code`, `header`, `cookie`, `body` (string), `responseTime`, `timings`.

### Variables

- Scopes, broadest to narrowest: **global, collection, environment, data (runner file), local**. **The narrowest scope wins.**
- Syntax: `{{name}}`. Values are stored as strings.
- Variable rows have `key`, `value`, `type` (`string`, `boolean`, `any`, `number`), `disabled`.
- Sensitive values: Postman offers a separate vault feature. The fetched docs pages did not mention dynamic variables like `{{$guid}}`; their syntax is treated as unverified here.

## Confidence

High for the schema-derived shape. Medium for auth inheritance details and dynamic variables (not on the pages read).

## Implications for Backforge

1. Backforge's own request model (see [DATABASE_SCHEMA.md](../architecture/DATABASE_SCHEMA.md)) covers the same concepts, but stays our own format:
   - method (standard or custom), URL with query rows and path variables, header rows with an `enabled` flag;
   - body modes `none`, `raw` (with language), `urlencoded`, `form-data` (text/file parts), `binary` (file), with `graphql` later;
   - auth with inheritance: request, then folder, then collection, with `inherit` and `none` as explicit values;
   - per-request settings (follow redirects, verify TLS, timeout).
2. Phase 1 auth types: none, inherit, basic, bearer, API key (header or query). OAuth2 next; digest/AWS/NTLM/hawk/edgegrid only on real demand.
3. Variable resolution order (narrowest wins): request-local, then environment, then collection, then global. Data (runner) variables join when a runner exists. Backforge adds DB connection variables in the shared environment (Phase 3).
4. Every row (header, query, form field, variable) has an `enabled` flag so users can switch it off without deleting it.
5. Saved examples are optional for v1. Import keeps them if present.

## Sources

- Postman Collection Format v2.1.0 schema, fetched 2026-12-16.
- learning.postman.com: "Variables", "Variables intro", "Authorization types", "Exporting data" (read 2026-12-16).
