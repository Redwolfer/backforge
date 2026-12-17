# Directory Structure

> Status: accepted v2 (2026-12-16). A crate is created only when its phase starts. Crate roles: [ARCHITECTURE.md](ARCHITECTURE.md).

```
backforge/
├── CLAUDE.md                  # LLM entry point (English)
├── Cargo.toml                 # workspace root (Phase 1), shared versions in [workspace.dependencies]
├── Cargo.lock                 # committed (application)
├── rust-toolchain.toml        # channel = "1.100" (pinned), components clippy + rustfmt
├── .gitignore                 # must ignore target/, research-scratch/, *.env
├── crates/
│   ├── bf-core/               # domain types, variable resolution, JSONPath subset, comparisons (no I/O)
│   ├── bf-http/               # request execution, auth, response model, history
│   ├── bf-db/                 # connections, drivers, query execution, schema introspection
│   ├── bf-store/              # workspace persistence (collections, connections, history)
│   ├── bf-secrets/            # keychain access, encryption of secrets
│   ├── bf-import/             # Postman / OpenAPI / cURL / HAR importers and exporters
│   ├── bf-bridge/             # API <-> DB checks and assertions (Phase 3)
│   └── bf-app/                # service layer: tokio runtime, commands/events, jobs, cancel
├── apps/
│   └── desktop/               # egui/eframe shell (glow renderer), binary `backforge`
├── tests/
│   ├── fixtures/              # sample Postman collections, OpenAPI files, SQL dumps
│   └── integration/           # cross-crate tests; DB tests use local MariaDB when BF_TEST_MYSQL_URL is set
├── docs/                      # committed documentation, see docs/README.md
└── research-scratch/          # git-ignored scratch area for REA work
    ├── targets/               # notes/paths on installed reference apps (no binaries copied in)
    ├── evidence/              # REA evidence bundles and snapshots (large)
    └── notes/                 # working notes before they become docs/research/*.md
```

## Rules

- `docs/` is committed. `research-scratch/` is **not** committed (large, may contain proprietary material). Do not confuse it with `docs/research/`, which holds distilled, committed findings.
- Core crates must not depend on `apps/desktop` or egui. Dependency direction: `apps/desktop` -> `bf-app` -> `bf-bridge` -> `bf-http` / `bf-db` -> `bf-core`. `bf-store`, `bf-secrets`, `bf-import` sit beside them and are used by `bf-app`.
- Phase 1 creates: `bf-core`, `bf-http`, `bf-secrets`, `bf-store`, `bf-app`, `apps/desktop`. Phase 2 adds `bf-db`; Phase 3 `bf-bridge`; Phase 4 `bf-import` (started 2026-12-17 with Postman import; the cURL parser lives in `bf-core::curl`).
- Phase 0 creates only `docs/` and `research-scratch/`.
