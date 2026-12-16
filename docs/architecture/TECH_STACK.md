# Tech Stack

> Status: draft v2 (2026-12-16). See [ADR-001](../decisions/ADR-001.md) to [ADR-005](../decisions/ADR-005.md) and [ARCHITECTURE.md](ARCHITECTURE.md).

## Language

**Rust** (decided). The whole core is written in Rust.

## Architecture rule

Keep all logic in UI-independent crates inside a Cargo workspace. The UI is a thin shell that calls core crates. This keeps the UI choice reversible and makes the core testable without a window.

## Candidate crates

Verify current versions and fit when implementing. Do not pin from memory.

| Concern | Candidate |
|---|---|
| Async runtime | `tokio` |
| HTTP client | `reqwest` 0.13, `native-tls` (decided, ADR-005); `hyper` directly only if wire fidelity is needed |
| WebSocket | `tokio-tungstenite` |
| DB drivers | MySQL/MariaDB: `mysql_async` (decided, ADR-003). PostgreSQL/SQLite: native drivers per DB, decided later |
| SSH tunnel | `russh` |
| SQL parsing (destructive-query detection, autocomplete) | `sqlparser` |
| Serialization | `serde`, `serde_json` (`serde_yaml` is deprecated; YAML only if OpenAPI import needs a reader) |
| Secret storage | `keyring-core` + `windows-native-keyring-store` (no default features) for the vault key; `chacha20poly1305`, `argon2`, `zeroize` for the vault (decided, ADR-004) |
| Local app storage | `rusqlite` (`bundled`) for history/UI state; workspace as JSON files via `serde_json` (decided, ADR-004) |
| App directories | `directories` |
| Errors / logging | `thiserror`, `tracing` |
| Scripting engine (later phase) | `rquickjs` or `boa_engine` |

## UI shell (decided, ADR-002)

**egui / eframe 0.38 with the glow renderer**, `default-features = false` + `glow`, `default_fonts`, `accesskit`, `clipboard`. Spike passed 2026-12-16: ~71 MB idle, 100k-row grid +12 MB, wgpu 2.5-5x heavier. Details in [ui-spike-egui.md](../research/ui-spike-egui.md) and [ADR-002](../decisions/ADR-002.md).

## Constraints

- **Low RAM is a hard requirement.** Prefer lean dependencies; check each new crate's weight. Stream and paginate all large data.

## Databases

- **First supported database: MySQL / MariaDB** (decided). PostgreSQL and SQLite follow later.
- MySQL/MariaDB driver: **`mysql_async` (decided, [ADR-003](../decisions/ADR-003.md))**, from research R9 ([rust-db-drivers.md](../research/rust-db-drivers.md)): text protocol with raw values, streaming, `KILL QUERY` cancel via connection id, MariaDB ed25519 auth. Fallback: blocking `mysql` (same core). `sqlx` not chosen for the DB browser. **Spike passed 2026-12-16** (streaming flat at ~11 MB process RAM for 1M rows, cancel via `KILL QUERY`, exact text-protocol values, multi-result; 4.0 MB release binary). Confirmed by the user 2026-12-16.

## Development environment (Windows, this PC)

Checked 2026-12-16. Installed and verified (hello-world `cargo run --release` builds and links): Build Tools 2022 17.14 (VC x64 tools), Windows SDK 10.0.26100, rustup 1.29.3, rustc/cargo 1.100.1, toolchain `stable-x86_64-pc-windows-msvc` with clippy and rustfmt. Also present: Git 2.56, winget, VS Code, XAMPP MariaDB 10.11 with `mysql.exe`. Not installed: rust-analyzer (optional).

| Tool | Why | Install (user runs it; needs admin/UAC for Build Tools) |
|---|---|---|
| Visual Studio Build Tools 2022, workload "Desktop development with C++" (MSVC + Windows SDK) | Linker and SDK for Rust's default `x86_64-pc-windows-msvc` target | `winget install --id Microsoft.VisualStudio.2022.BuildTools -e --override "--passive --wait --add Microsoft.VisualStudio.Workload.VCTools --includeRecommended"` |
| rustup (stable toolchain, includes `cargo`, `clippy`, `rustfmt`) | Rust compiler and build tool | `winget install --id Rustlang.Rustup -e`, then in a new terminal `rustup default stable` if `rustc --version` fails |
| rust-analyzer (optional) | Editor support in VS Code | `code --install-extension rust-lang.rust-analyzer` |
| Wireshark + Npcap (optional, later) | Only if R5.5 needs a loopback packet capture | Not now |

Notes: Build Tools 2026 (`Microsoft.VisualStudio.BuildTools`) also exists; 2022 is chosen for the widest Rust tooling compatibility. Build Tools use the Visual Studio license terms; check eligibility if Backforge becomes commercial. Alternative without Build Tools: the `x86_64-pc-windows-gnu` toolchain. Verify with `rustc --version`, `cargo --version`, `link.exe` found by `cargo build` of a hello-world.

## Open items
- Internal storage and secret storage: proposed in [ADR-004](../decisions/ADR-004.md), formats in [DATABASE_SCHEMA.md](DATABASE_SCHEMA.md)
- License: _undecided_
