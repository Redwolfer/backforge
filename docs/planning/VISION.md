# Vision

A single application combining an **API client** (like Postman) and a **database client** (like Navicat). Backend developers test endpoints and inspect the data behind them in one place, without switching tools.

## Goals

- One workspace for API + database: send a request, read the response, then inspect or modify the resulting data in the DB.
- Lightweight and fast, runs locally (desktop-first). User data never leaves the machine without explicit consent.
- Credentials (DB passwords, API tokens) are stored encrypted. Never plaintext on disk, in logs, or in export files.

## Key differentiator

The bridge between the two modules: shared environments, linking an API response to a DB query, and assertions that combine both.

## Principles

1. **Thin first, then thick.** Finish one module end-to-end (API client first) before the second.
2. **Safe by default.** Destructive queries require confirmation. Production connections can be flagged.
3. **Never block the UI.** Async, cancellable, streamed/paginated.
4. **Open formats.** Diffable, versionable storage with no secrets inside.
5. **Build from real needs**, not by copying every Postman/Navicat feature.
