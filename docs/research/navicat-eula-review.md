# Navicat EULA Review (REA gate)

> Status: done 2026-12-16. Gate result feeds [navicat-investigation-plan.md](navicat-investigation-plan.md). Plain reading by Claude, **not legal advice**.

## Question

What does the EULA of the installed Navicat Premium Lite 18.0.8 allow or forbid regarding reverse engineering, decompiling, interoperability, and using the app as a reference while building Backforge?

## Method

Read `C:\Program Files\Navicat\Navicat Premium Lite 18\eula.txt` (19,015 bytes, dated 2024-12-09) in full. Clauses below are paraphrased with section numbers; read the file for the exact wording.

## Answer

| Section | Paraphrase | Effect on our work |
|---|---|---|
| 1(d) | "Software" covers the program, bundled third-party programs, **and** the documentation and media. | Bundled DLLs and the shipped manual are part of the licensed Software. |
| 3(b) | No altering, adapting, or translating the Software; no decompiling, reverse engineering, disassembling, or otherwise reducing it to a human-perceivable form. | **Forbids REA on the Navicat binaries** (static analysis, strings, imports, decompilation, runtime instrumentation). No exception is given. |
| 3(e) | No modification or derivative works unless the EULA says otherwise. | Do not reuse any part of Navicat. Matches our "no code, no assets" rule. |
| 3(g)(D) | Benchmark results of the Trial or **Lite** version may not be disclosed to third parties without prior written consent. | Do not record or publish Navicat RAM/speed measurements in committed docs. |
| 3(h) | Lite is licensed, not sold; one copy on one device. | Our install is within this. |
| **3(l)** | The Software may not be used to develop an application with the same primary function as the Software. | **Main risk.** Backforge's DB client module overlaps Navicat's primary function. Using Navicat as a working reference while designing it can arguably fall under this clause, for hands-on study and general-log capture too, not only REA. |
| 3(n)(3) | Bundled Oracle Instant Client (if present) may not be reverse engineered. | Not relevant (no Oracle work). |
| 5 | All rights not granted are reserved. | No implied permission for anything outside normal use. |
| 8 | Bundled third-party software may carry its own terms. | Libraries like the MariaDB client library have their own public sources and docs. Use those, not the copies inside Navicat. |
| Trademark notice | No use of PremiumSoft names or trademarks. | Matches our "no branding" rule. Do not name Backforge features after Navicat ones. |
| 13 | Hong Kong law governs. | |

**Interoperability:** the EULA has **no interoperability clause** and no carve-out of any kind from 3(b).

**Statutory exceptions:** some jurisdictions grant a decompilation-for-interoperability right that a contract cannot remove (for example the EU software directive). Whether any such right applies to the user is a question for a lawyer. In any case those rights usually require that the needed information is not otherwise available. Everything we need (MySQL/MariaDB protocol and SQL behavior) is publicly documented or observable on our own server, so such a right would not justify REA here anyway.

## Confidence

High on what the text says. Medium on how 3(l) applies to hands-on observation; that is a legal interpretation, not settled here.

## Implications for Backforge

1. **REA on Navicat binaries: recommended no-go.** 3(b) is explicit, and passive methods answer almost all R5-R8 questions. **User decision 2026-12-16: scoped go** (only what Backforge needs, metadata first); scope in the plan.
2. **Clause 3(l) is a user decision** (gate G2 in the plan): either accept the risk and do hands-on plus general-log capture with Navicat, or switch the observation target to open-source clients and keep Navicat to public documentation only.
3. No Navicat benchmarks in committed docs (3(g)(D)).
4. Reading the user's own exported data files (for example a `.ncx` with passwords excluded) is not decompiling the program, but it is still use of Navicat under 3(l). Deferred until Backforge decides whether to offer a Navicat connection import.

## Sources

- `eula.txt` in the Navicat install folder, sections 1, 3, 5, 8, 13 and the trademark notice.
