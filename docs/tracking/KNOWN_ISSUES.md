# Known Issues

> Status: active (2026-12-16).

**Purpose:** Confirmed bugs and limitations, with workarounds if any.

## Content

### HTTP (`bf-http`, reqwest 0.13)

| Limitation | Effect | Workaround / plan |
|---|---|---|
| `accept: */*` is always sent when the request has no `Accept` header, even with auto headers off | reqwest adds it as a client default with no way to remove it | Set an explicit `Accept` header. It is shown in the sent headers, never hidden. Hyper fallback (ADR-005) if it matters |
| When a body is decompressed, reqwest removes `content-encoding` and `content-length` from the response headers | The viewer cannot show the compressed size or the original encoding header | Turn auto headers off to get the raw body and headers. Own decompression later if needed |
| Header names go out lowercase; repeated names are grouped | Wire order and case differ from what was typed | Documented in ADR-005; hyper fallback |
| Query rows are form-encoded (`a b` becomes `a+b`, `%` becomes `%25`) | Pre-encoded values are encoded twice; servers that treat `+` literally see a plus | Type values unencoded. Revisit with Postman-style minimal encoding if users hit it |
| Sent headers describe the first hop only; `cookie` is read from the jar before sending | Headers added or dropped on redirects (e.g. `authorization` removed on cross-host redirect) are not listed | Follow redirects off to inspect each hop |
| A form-data request always uses its own multipart `content-type`; a typed `Content-Type` header is dropped | The boundary must match the body | None needed |

### Desktop (`apps/desktop`, egui 0.38)

| Limitation | Effect | Workaround / plan |
|---|---|---|
| Unlocking a master-password vault briefly needs the Argon2id memory (64 MiB) | Working set peaks around 145 MB for a moment, then returns (~82 MB) | Keychain vaults (the Windows default) skip this. Lower KDF memory only with a security review |
| A variable left unresolved in the URL host (for example no environment selected) fails with "Parsed Url is not a valid Uri" | The message is technical, but the unresolved-variable warning is shown next to it | Fail early with a clearer message when the URL still contains `{{...}}` |
| Text fields inside grids need an explicit `min_size` | Without it egui 0.38 shrinks them to the previous column width | Done in `widgets.rs` / `tab.rs`; keep the pattern for new grids |
| The response view shows at most the 10 MB preview, lines cut at 2,000 characters; pretty JSON only up to 2 MB | Large or minified bodies are partly visible | "Copy file path" for the full spilled body |
| Release exe grew from 7.3 MB (empty shell) to 13.9 MB | reqwest/native-tls, SQLite, vault crypto | Expected (ADR-005 estimated ~3 MB for HTTP); check again with `cargo bloat` if it keeps growing |

### cURL import (`bf-core::curl`)

| Limitation | Effect | Workaround / plan |
|---|---|---|
| Ignored options are listed but not mapped (`--http2`, `--proxy`, `-o`, certificates, `--cookie-jar`) | Their effect is missing from the request | The status bar names them after import |
| `-b` with a file name (not `a=b`) is ignored | Cookies from a file are not loaded | Paste the cookie value with `-b 'name=value'` |
| A token in a custom header (for example `X-Api-Key`) stays a header, in plain text | Saving writes it to the request file | Move it to Auth (API key) and "Store in vault", or use a secret `{{variable}}`. Only auth fields are blocked from plain-text saves |

### Postman import (`bf-import`)

| Limitation | Effect | Workaround / plan |
|---|---|---|
| Built from the public v2.1 schema and hand-written fixtures; not yet checked against a real export | Fields Postman writes outside the schema may be missed; the environment layout is unverified | Check with a throwaway export from the user (TODO) |
| Auth types other than none/basic/bearer/API key (OAuth2, digest, AWS, NTLM, ...) | Those requests import with no auth; a note says so | Add types on demand (OAuth2 is P1) |
| Scripts, saved examples, `protocolProfileBehavior` | Kept in the request file (`extensions`) but not run | Phase 4 scripting |
| A form field with several files keeps the first | Other files are dropped (noted) | Rare; split the field |
| Query values are imported as Postman stores them | Values Postman kept percent-encoded are encoded again on send | Same as the general query-encoding issue above |
| Import needs an open workspace, and an unlocked vault when the file has literal credentials | Refused with a message instead of writing secrets to disk | Unlock or set up the vault, then import again |
