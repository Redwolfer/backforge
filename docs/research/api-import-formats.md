# Other API Import Formats

> Status: done (2026-12-16). Research matrix row R4 in [README.md](README.md).

## Question

How OpenAPI 3.x, cURL, and HAR map onto the Backforge request model.

## Method

Public specs: OpenAPI Specification page at spec.openapis.org (latest), the HAR 1.2 draft at w3c.github.io (copy in `research-scratch/evidence/r1-r4/`), and curl's documented command-line options.

## Answer

### OpenAPI

- Latest published version: **3.2.1 (10 September 2026)**. Real-world files are mostly 3.0.x and 3.1.x; Swagger 2.0 still exists.
- Top-level fields: `openapi`, `$self`, `info`, `jsonSchemaDialect`, `servers`, `paths`, `webhooks`, `components`, `security`, `tags`, `externalDocs`. At least one of `paths`, `components`, `webhooks` is required.
- Mapping:

| OpenAPI | Backforge |
|---|---|
| `info.title` | collection name |
| `servers[].url` (with `{variables}`) | environment variable `baseUrl` (first server); server variables become environment variables |
| `paths` + operation (`get`, `post`, ...) | one request per operation; folders by first `tag` (else by first path segment) |
| `{param}` in the path template | path variable |
| parameter `in: query / header / cookie` | query row / header row / cookie header |
| parameter `in: querystring` (3.2) | raw query string (rare; import as one query row) |
| `requestBody.content[mediaType]` | body mode chosen by media type: JSON becomes `raw` JSON, form media types become `urlencoded` / `form-data`; example from `example`/`examples` or a stub generated from the schema |
| `components.securitySchemes` + `security` | auth on the collection or request: `http` basic/bearer, `apiKey` (header/query/cookie), `oauth2`, `openIdConnect`, `mutualTLS` (the last three map to "not supported yet" notes until implemented) |
| `$ref` | resolved locally inside the file; external refs not followed in v1 |

### cURL

The import handles a single command line pasted by the user. It is parsed as shell words; it is never executed.

| curl option | Backforge |
|---|---|
| URL argument, `--url` | URL (query split into rows) |
| `-X/--request` | method (default GET, or POST when data is present) |
| `-H/--header` | header row |
| `-d/--data`, `--data-raw`, `--data-binary`, `--data-urlencode` | body (`raw`, or `urlencoded` when it looks like key=value) |
| `-F/--form` | `form-data` part (`@file` becomes a file part) |
| `-u/--user` | basic auth (the password goes to the vault, never the workspace) |
| `-b/--cookie` | cookie header |
| `-k/--insecure`, `-L/--location`, `--compressed`, `-m/--max-time` | request settings |

Export: generate one curl command per request with resolved variables. Secrets stay as placeholders unless the user chooses to resolve them, with a warning.

### HAR 1.2

- Structure: `log` holds `version`, `creator`, `pages`, and `entries[]`. Each entry has `startedDateTime`, `time`, `request`, `response`, `cache`, `timings`, `serverIPAddress`, `connection`.
- `request`: `method`, `url`, `httpVersion`, `cookies`, `headers`, `queryString`, `postData` (`mimeType` with either `params` or `text`, never both), `headersSize`, `bodySize`.
- `response`: `status`, `statusText`, `httpVersion`, `cookies`, `headers`, `content`, `redirectURL`, `headersSize`, `bodySize`. Missing values are `-1`.
- `timings`: `blocked`, `dns`, `connect`, `send`, `wait`, `receive`, `ssl`.
- Import: each entry becomes a request (filtering by host and type is offered). Drop browser-only headers (`sec-*`, `:authority` pseudo headers). Cookies and `Authorization` values from HAR files are sensitive: ask before importing them, and store them in the vault.

## Confidence

High for structures (specs). Medium for mapping choices (these are design decisions; check them against real files during Phase 4).

## Implications for Backforge

1. Import/export lives in `bf-import`. It is Phase 4, except "paste cURL", which is cheap and useful in Phase 1.
2. The Backforge request model must cover path variables, cookie rows, and per-request settings (redirects, TLS verify, timeout), so these formats map without loss.
3. A parsing crate for OpenAPI is chosen in Phase 4. Prefer plain `serde_json` (plus a YAML reader for OpenAPI YAML files) over a heavy dependency tree.
4. Imported secrets (basic auth passwords, bearer tokens, cookies) always go to the vault (ADR-004).

## Sources

- OpenAPI Specification, latest (3.2.1), spec.openapis.org, read 2026-12-16.
- HAR 1.2 draft, w3c.github.io/web-performance/specs/HAR/Overview.html, fetched 2026-12-16.
- curl command-line options (curl manual).
