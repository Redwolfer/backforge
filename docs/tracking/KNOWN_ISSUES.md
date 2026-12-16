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

