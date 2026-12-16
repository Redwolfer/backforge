# HTTP Client Crate

> Status: done (2026-12-16). Research matrix row R13 in [README.md](README.md). Decision: [ADR-005](../decisions/ADR-005.md).

## Question

Which Rust HTTP client fits the API client module? Requirements: async and cancellable (REQ-NF-03), streams large bodies (REQ-NF-06), HTTP/1.1 + HTTP/2, TLS without heavy native build steps, proxies, cookies, multipart, decompression, and enough timing data for the response viewer. It should share the async runtime already used by `mysql_async` (tokio).

## Method

crates.io metadata and feature lists, then a spike: `research-scratch/spikes/http-reqwest/` (git-ignored), `reqwest` 0.13.5 with `default-features = false` and features `native-tls`, `http2`, `charset`, `system-proxy`, `stream`, `gzip`, `brotli`, `deflate`, `cookies`, `multipart`; tokio 1. Tests ran against an in-process local TCP server, plus one public HTTPS GET to `example.com`.

## Answer

### Candidates

| Crate | Version | Model | Notes |
|---|---|---|---|
| **`reqwest`** | 0.13.5 | async on tokio + hyper | Most used; streaming, cookies, multipart, proxies, HTTP/2. Default TLS is now rustls with `aws-lc-rs` (needs a C/CMake build); `native-tls` (SChannel on Windows) is an option |
| `ureq` | 3.6.0 | blocking | Small, simple. No async: each request needs a thread and cannot be cancelled except by timeouts. Does not share tokio |
| `hyper` (+ `hyper-util`) | 1.x | async, low level | Full control (header case, custom connector for DNS/connect/TLS timing), but we would rebuild redirects, cookies, proxies, decompression, multipart ourselves |

### Spike results (reqwest, native-tls)

| Check | Result |
|---|---|
| RAM after building a client | 7.9 MB process |
| Header case and order on the wire (HTTP/1.1) | **Names are lowercased**; repeated names are grouped together, so the order typed by the user is not kept |
| Default headers added | `accept: */*`, `accept-encoding: gzip,deflate,br` (because the decompression features are on), `host`, `content-length` |
| Timing | Time to headers (314 ms) and full body (938 ms) measurable; no DNS/connect/TLS breakdown |
| Cancel by dropping the future | Returned after 209 ms; the server saw the connection close (EOF) at 193 ms |
| 64 MiB body, streamed with `chunk()` | RAM 10.9 to 12.3 MB peak (flat) |
| 64 MiB body, `bytes()` | RAM 11.7 to 75.0 MB (whole body in memory) |
| HTTPS to example.com via SChannel | 200 OK, **HTTP/2** negotiated by ALPN, 66 ms |
| Release exe / crates | 3.4 MB / 165 crates (includes tokio, hyper, h2, native-tls, cookie store, decompressors) |

## Confidence

High for the measured behavior on Windows. Header handling is a hyper/reqwest design choice and is stable.

## Implications for Backforge

1. Use **reqwest with `native-tls`**, the same TLS stack as `mysql_async` (ADR-003). This avoids `aws-lc-rs` and its C build.
2. **Never call `bytes()` or `text()` on unknown responses.** Stream with `chunk()`; keep at most a capped preview in memory (for example the first 10 MB) and spill the rest to a temp file the user can save. Show the real size.
3. **Cancel** = drop or abort the request task. This closes the connection.
4. **Response timing v1:** total time and time to first byte (headers). A DNS/connect/TLS breakdown needs a custom hyper connector; tracked as a later item.
5. **Header fidelity:** the request viewer must show the final headers actually sent, including auto-added ones (`accept`, `accept-encoding`, `user-agent` if set), and let the user turn auto headers off. Header name case and duplicate order are not preserved. HTTP/2 lowercases them anyway. If exact HTTP/1.1 wire control is ever required, move `bf-http` to hyper directly behind the same interface.
6. Decompression on by default, with a toggle; show both the compressed and decompressed size where possible.

## Sources

- crates.io API: `reqwest` 0.13.5 and `ureq` 3.6.0 feature lists, accessed 2026-12-16.
- Spike output (Windows 11, 2026-12-16), reproduced above. Spike code: `research-scratch/spikes/http-reqwest/src/main.rs`.
