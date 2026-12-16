# Testing

> Status: v1 (2026-12-16).

**Purpose:** Test layers, fixtures, how DB integration tests run, coverage expectations.

## Layers

| Layer | Where | Notes |
|---|---|---|
| Unit | `#[cfg(test)]` in each crate | `bf-core` logic (variables, JSONPath, comparisons) is fully unit-tested |
| HTTP | `bf-http` tests | in-process local TCP server; no external network in tests |
| Storage | `bf-store`, `bf-secrets` tests | temp directories; `keyring-core` mock store, never the real keychain |
| DB integration | `bf-db` (Phase 2) | local MariaDB `bf_lab`; run only when `BF_TEST_MYSQL_URL` is set; the URL is never committed |
| UI | manual + scripted RAM runs | pattern from `research-scratch/spikes/ui-egui` (`--auto` report) |

## Rules

- `cargo test --workspace` passes before any change is finished.
- Fixtures live in `tests/fixtures/` and contain no real secrets or personal data.
- Tests must not write to the real app data directory or the OS keychain.
