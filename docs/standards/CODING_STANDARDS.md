# Coding Standards

> Status: v1 (2026-12-16). Summary also in `CLAUDE.md` (Code Conventions).

**Purpose:** Rust style, naming, error handling, async rules, comment policy.

## Style

- `cargo fmt` defaults; `cargo clippy -- -D warnings` clean.
- Names: crates `bf-*`; types `UpperCamelCase`; functions and modules `snake_case`. JSON field names camelCase via `#[serde(rename_all = "camelCase")]`.
- Comments explain why, not what. Every crate has a top-level `//!` doc stating its responsibility.

## Errors

- One `thiserror` enum per crate (`bf_http::Error`, ...). No `unwrap()`/`expect()` outside tests and startup code that cannot recover.
- `anyhow` only in `apps/desktop`.
- Error messages and `Debug` output never include secret values. Secret types wrap `Zeroizing` and implement `Debug` as `***`.

## Async and threading

- The UI thread never awaits or blocks. All I/O runs on the `bf-app` tokio runtime.
- Every long operation is a job with an id and a cancel path (abort handle; `KILL QUERY` for DB).
- Access the keychain only through the `bf-secrets` actor.

## Memory

- Stream HTTP bodies with `chunk()` and DB rows with the streaming API. Cap in-memory buffers; free them when a tab closes.
- Grids render only visible rows (`TableBuilder::body().rows()`).

## Dependencies

- Add to `[workspace.dependencies]` first, with `default-features = false` where the crate allows it. Check binary size and crate count for anything non-trivial and note it in the PR or HANDOFF.
