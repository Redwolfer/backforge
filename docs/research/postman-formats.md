# Postman Import/Export Formats

> Status: done (2026-12-16). Research matrix row R3 in [README.md](README.md).

## Question

Collection and environment file formats, and what must round-trip.

## Method

Public docs: the Collection v2.1.0 JSON schema and the Postman "Exporting data" page. No REA, no reading of the user's Postman data folder.

## Answer

- **Collections:** the docs say export uses **Collection Format v2.1**. The schema is JSON Schema draft-04. A file is identified by `info.schema` = `https://schema.getpostman.com/json/collection/v2.1.0/collection.json`. v2.0 differs mainly in URL and auth encoding; v1 is legacy. No newer documented file format was found on the pages read. Postman's Native Git syncs collections to a local folder, but the docs did not name that folder's file format.
- **Environments:** exported as standalone JSON from the environment menu. The field layout is **not documented** on the page read. The widely seen layout is `{id, name, values: [{key, value, type, enabled}], _postman_variable_scope, _postman_exported_at, _postman_exported_using}`, with `type` being `default` or `secret`. Treat this as unverified until checked against an export the user makes from their own Postman.
- **Globals:** exportable like environments.
- **What is in a collection file that matters for round-trip:**
  - folder tree and order;
  - requests (method, URL incl. query and path variables, headers, body modes, auth);
  - inherited auth on folders and the collection;
  - collection variables;
  - descriptions;
  - saved example responses;
  - scripts (`event` with `listen` = `prerequest` / `test`, `script.exec` lines);
  - `protocolProfileBehavior`.

## Confidence

High for the collection format (schema). Low to medium for the environment layout until a real export is checked.

## Implications for Backforge

1. **Import v2.1 and v2.0 collections.** Map them into Backforge's own model. Keep unknown fields in an `extensions` blob on the item, so a later export can write them back.
2. **Export v2.1.** Round-trip goal: folder tree, requests, auth inheritance, variables, descriptions, and examples come back equal. Scripts are carried as opaque text until scripting exists (Phase 4). The UI warns that they are not run.
3. **Secrets on export:** environment values that are Backforge secrets are exported empty, or with `type: secret` and an empty value, unless the user explicitly chooses to include them, with a warning (ADR-004).
4. **Environment import:** accept the layout above leniently (missing `type` means a plain value). Values marked secret go into the vault, not into workspace files.
5. **Verification task:** ask the user to export one throwaway environment and one small collection from Postman and use them as fixtures in `tests/fixtures/` after removing anything sensitive. **Status (2026-12-17):** the importer was built first from the schema with hand-written fixtures (`crates/bf-import/src/tests.rs`); the real-export check is still open (TODO.md).

## Sources

- Postman Collection Format v2.1.0 schema (fetched 2026-12-16; copy in `research-scratch/evidence/r1-r4/`).
- learning.postman.com, "Exporting data" (read 2026-12-16).
