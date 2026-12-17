# TODO

Ordered by priority. Milestone context: [M0](../planning/MILESTONES.md). Updated 2026-12-17.

- [x] Navicat EULA gate: [navicat-eula-review.md](../research/navicat-eula-review.md) (2026-12-16)
- [x] Navicat investigation plan R5-R8: [navicat-investigation-plan.md](../research/navicat-investigation-plan.md) (2026-12-16)
- [x] Gate G1: user chose scoped REA (2026-12-16)
- [x] REA X1: Connector/C API usage, see [navicat-connections.md](../research/navicat-connections.md) (2026-12-16)
- [ ] **User decision:** gate G2 (Navicat hands-on vs open-source clients, EULA 3(l))
- [ ] **User:** load `research-scratch/fixtures/navicat_lab.sql`, create `bf_lab` user, turn on general log to file (plan, "Lab setup")
- [ ] Navicat Session A: R5.1-R5.4, R6.1-R6.2, plus confirm X1 inferences in the general log
- [ ] Navicat Session B: R6.3-R6.12
- [ ] Navicat Session C: R7.1-R7.6
- [ ] Navicat Session D: R8.1-R8.6, R5.5-R5.6
- [x] Research R9 (docs): `mysql_async` decided ([ADR-003](../decisions/ADR-003.md)), see [rust-db-drivers.md](../research/rust-db-drivers.md) (2026-12-16)
- [x] Dev tools installed and verified: Build Tools 2022 + Rust 1.100.1 (2026-12-16)
- [x] Lab database `bf_lab` loaded (2026-12-16); user `bf_lab` login still to be confirmed by the user
- [x] Driver spike: checks 1-4 passed, 5 (ed25519) and 6 (TLS) not testable on XAMPP (2026-12-16)
- [x] `mysql_async` decided as MySQL/MariaDB driver: [ADR-003](../decisions/ADR-003.md) (2026-12-16)
- [ ] Later: test ed25519 login and TLS against a MariaDB build that has `auth_ed25519` and a certificate
- [x] UI spike with egui (R12): glow ~71 MB idle, grid +12 MB; [ui-spike-egui.md](../research/ui-spike-egui.md) (2026-12-16)
- [x] Research R10 + [ADR-004](../decisions/ADR-004.md) proposed (2026-12-16)
- [x] HTTP client research R13 + [ADR-005](../decisions/ADR-005.md) proposed (2026-12-16)
- [x] Research R1, R3, R4 (public docs) (2026-12-16)
- [x] Design R11 bridge (2026-12-16)
- [x] [ARCHITECTURE.md](../architecture/ARCHITECTURE.md), [DATABASE_SCHEMA.md](../architecture/DATABASE_SCHEMA.md), [DIRECTORY_STRUCTURE.md](../architecture/DIRECTORY_STRUCTURE.md) v2 (2026-12-16)
- [x] User confirmed ADR-002, ADR-004, ADR-005 and the directory layout (2026-12-16)
- [x] `git init` (branch `main`) with `.gitignore` (2026-12-16)
- [x] Cargo workspace skeleton, empty egui window, CLAUDE.md build/test/run commands, M1 detail (2026-12-16)
- [x] M1 step 1: `bf-core` domain types, variable + request resolution, 18 tests (2026-12-16)
- [x] M1 step 2: `bf-secrets` vault, 11 tests (2026-12-16)
- [x] M1 step 3: `bf-store` workspace files + local SQLite, 18 tests (2026-12-16)
- [x] M1 step 4: `bf-http` reqwest execution, event stream, preview + spill, cancel, 26 tests (2026-12-16)
- [x] M1 step 5: `bf-app` command loop, job registry, send flow with vault + history, 8 tests (2026-12-16)
- [x] M1 step 6: egui desktop shell, workspace/vault commands in `bf-app`, manual check incl. RAM (2026-12-16)
- [x] M1 step 7: paste cURL; body modes and auth clicked through in the app; `tracing` log file; history pruning at startup (2026-12-17)
- [x] Commit M1 steps 6-7 (2026-12-17)
- [ ] Before Phase 2: gate G2 and Navicat sessions A-D (R5-R8), then detail M2
- [ ] Before the Postman importer (Phase 4): get one throwaway environment + small collection exported by the user as fixtures
