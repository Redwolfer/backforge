# Backforge Docs

Index of all documentation. Read in this order when starting a session: `tracking/HANDOFF.md`, then `planning/VISION.md`, then the folder relevant to the task.

| Folder | Contents |
|---|---|
| [planning/](planning/) | Vision, requirements, roadmap, milestones, backlog |
| [research/](research/) | Distilled feature-investigation findings (R1-R13) and REA workflow |
| [architecture/](architecture/) | Architecture, directory structure, internal DB schema, tech stack |
| [decisions/](decisions/) | Architecture decision records (ADR-NNN) |
| [modules/](modules/) | One doc per product module: Project, Database, API, Environment, Documentation |
| [standards/](standards/) | Coding standards, security, testing, definition of done |
| [tracking/](tracking/) | TODO, progress, completed, blockers, known issues, tech debt, handoff |

## Conventions

- Everything here is written in English (LLM-facing).
- Stub files say `Status: stub`. Replace the status line when you fill a file in.
- Update `tracking/HANDOFF.md` at the end of every session.
- Raw research material goes in the git-ignored `research-scratch/` at the repo root, never in `docs/`.
