# Security

> Status: draft v2. Secret storage proposed in [ADR-004](../decisions/ADR-004.md) (R10: [storage-and-secrets](../research/storage-and-secrets.md)).

## Credentials

- DB passwords and API tokens are stored in an encrypted vault file; its key lives in the OS keychain, or comes from an Argon2id master password (ADR-004). Only `bf-secrets` touches either.
- History is redacted before it is written: auth headers, cookies, and values equal to resolved secrets become `***`.
- Never write secrets in plaintext to disk, logs, error messages, or export files.
- Workspace files (collections, connections) must be safe to commit: they reference secrets by key, never contain them.

## Database safety

- Destructive statements (`DROP`, `TRUNCATE`, `DELETE`/`UPDATE` without `WHERE`) require explicit confirmation.
- Connections can be flagged as production; show a persistent warning and require confirmation for writes.

## Privacy

- Runs locally. No telemetry or data upload without explicit consent.

## Dependencies

- Prefer well-maintained crates. Review new dependencies before adding them; run `cargo audit` once the workspace exists.

## Reference-app research

- Never extract saved credentials from Postman, Navicat, or any other app. See [research/README.md](../research/README.md) for guardrails.
