# UI Spike: egui

> Status: done (2026-12-16). Research matrix row R12 in [README.md](README.md). Feeds [ADR-002](../decisions/ADR-002.md).

## Question

Does egui meet the low-RAM requirement with the two hardest widgets, a 100k-row data grid and a highlighted SQL editor? Which renderer should eframe use? What limits must the real implementation respect?

## Method

Spike (no app code): `research-scratch/spikes/ui-egui/` (git-ignored), egui/eframe/egui_extras **0.38.1**, Rust 1.100.1, release build, `eframe` with `default-features = false` plus `default_fonts`, `accesskit`, `clipboard`, and one renderer feature.

- Grid: `egui_extras::TableBuilder`, 8 columns, `body.rows()` (draws only visible rows), scrolled end to end with `scroll_to_row` over 300 frames.
- Editor: `TextEdit::multiline().code_editor()` with a custom layouter (simple SQL tokenizer, galley cached by text hash).
- `--auto <report>` runs fixed phases and writes a report. RAM from `memory-stats` (working set = WS, private bytes = pagefile usage). CPU = eframe frame CPU time (UI + tessellation, not GPU time).
- Machine: Windows 11, hybrid GPU (Intel UHD 770 + NVIDIA RTX 4060), 1200x800 window. Each configuration ran at least twice. Raw reports: `research-scratch/evidence/ui-spike/`.

## Answer

### Renderer comparison (idle, empty editor, run 2+)

| Renderer | Adapter picked | Idle WS | Idle private | Release exe |
|---|---|---|---|---|
| **glow (OpenGL)** | NVIDIA RTX 4060 | **~71 MB** | ~76 MB | **7.2 MB** |
| wgpu (default backend) | Vulkan, NVIDIA RTX 4060 | 180-234 MB | 410-437 MB | 14.0 MB |
| wgpu, DX12, low-power adapter | Intel UHD 770 | 365-381 MB | ~411 MB | 14.0 MB |

The very first glow run measured 133 MB idle (likely the NVIDIA driver building its shader cache); later runs were stable at ~71 MB.

### glow, per workload (WS at end of phase, run 2 and 3 agree within 1 MB)

| Phase | WS | Delta vs idle | Frame CPU avg | Notes |
|---|---|---|---|---|
| Idle, empty editor | 71 MB | - | ~1 ms | baseline incl. GPU driver |
| Grid, 100k rows, cells formatted on the fly | 83 MB | +12 MB | 2.3-2.6 ms | flat while scrolling all 100k rows |
| Grid, 100k x 8 held as `String`s | 129 MB | +58 MB | 2.3-2.6 ms | buffer is 33.7 MB; allocator overhead adds the rest |
| After dropping that buffer | 83 MB | +12 MB | - | memory returns |
| Editor, 500 lines | 89 MB | +18 MB | 1.5 ms while typing | |
| Editor, 2,000 lines | 106 MB | +35 MB | 3.9 ms while typing | |
| Editor, 10,000 lines (0.46 MB text) | 195 MB | +124 MB | 17 ms while typing | first layout ~150 ms |
| Idle again, small editor | 84-86 MB | +13-15 MB | <1 ms | font atlas and allocator keep some memory |

Observations:

- The **virtualized grid is cheap**: rendering cost does not depend on the row count. Memory is dominated by whatever data we keep in RAM.
- Holding rows as one `String` per cell costs about 1.7x the raw text size. A page cache with compact row storage is needed; do not materialize whole tables.
- `TextEdit` lays out the **whole text** every time it changes. Fine up to ~2k lines, too slow and heavy at 10k lines.
- Idle CPU is near zero: egui only repaints on input or when asked.

## Confidence

High for relative numbers (renderer choice, grid vs editor costs, scaling). Medium for absolute numbers: idle WS includes the NVIDIA OpenGL driver, which differs per machine and GPU. OpenGL picked the discrete GPU on this hybrid laptop; not tested on an integrated-only or VM machine.

## Implications for Backforge

1. **Confirm egui with the glow renderer.** wgpu costs 2.5-5x more RAM here. eframe features: `default-features = false`, `glow`, `default_fonts`, `accesskit`, `clipboard`. Revisit wgpu only if a target machine lacks OpenGL 3.x (some VMs or remote desktops).
2. **Data grid:** use `TableBuilder::body().rows()` virtualization. Keep a bounded page cache (for example 1,000-5,000 rows per open grid) fed by the streaming driver; store rows compactly (one buffer per row plus offsets, not one `String` per cell). Drop the cache when the tab closes.
3. **SQL editor:** `TextEdit` with a cached highlighting layouter is enough for normal queries. For large scripts (over ~2,000 lines) build a line-virtualized editor that lays out only visible lines, or open them read-only and execute them streaming. Track this in the DB module design, not Phase 1.
4. **Idle RAM target (REQ-NF-06):** proposed **at most 100 MB working set idle** and **at most 150 MB with one open 100k-row table**, measured with glow on this reference PC.
5. Optional later check: whether OpenGL on hybrid laptops can stay on the integrated GPU (battery). Not a blocker.

## Sources

- egui 0.38.1, egui_extras 0.38.1, eframe 0.38.1 source (crates.io, `TableBuilder`, `TextEdit::layouter`, `eframe::Renderer`).
- Spike code: `research-scratch/spikes/ui-egui/src/main.rs`. Reports: `research-scratch/evidence/ui-spike/egui-*.md`.
