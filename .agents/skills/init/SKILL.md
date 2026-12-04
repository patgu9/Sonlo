---
name: init
description: Use to initialize or refresh a project's `AGENTS.md` with workflow conventions, three-track routing, skill triggers, and core guardrails so future agent sessions select the right skill and follow project rules. Skip for product discovery (`product-design`), system architecture (`architecture-design`), technical planning (`feature-tech-design`), code edits (`implement-slice`, `bugfix`), or post-ship archival (`compound`).
---

# Init

## Goal

Initialize or refresh `<project-root>/AGENTS.md` (`≤ 50` lines) with concrete workflow settings, skill triggers, and guardrails for all future agent sessions.

## Core Constraints & Decision Gates

1. **Inspect the workspace before editing ([Init contract](references/init-contract.md#workspace-inspection-and-configuration)):**
   - Examine `<project-root>` for existing `AGENTS.md`, `CLAUDE.md`, `REVIEW.md`, documentation folders (`doc/`, `docs/`), `.gitignore`, and `git status --short`.
   - If `AGENTS.md` has uncommitted changes, halt and confirm with the user before editing.
   - Resolve `docs_root` (default: `doc`), `product_design_lang` (default: `zh`), and `engineering_docs_lang` (default: `en`). If existing settings or folders conflict with defaults, ask the user before overwriting.
2. **Write canonical `AGENTS.md` within the 50-line budget ([Init contract](references/init-contract.md#file-ownership-and-merge-rules)):**
   - Standardize the target file to `<project-root>/AGENTS.md`, even if the user refers to `agent.md`.
   - Render [agents-md-template.md](assets/agents-md-template.md) with concrete resolved values (no unresolved placeholders or HTML comments), using [Technical Writing](../technical-writing/SKILL.md) and ASCII keys, headings, and literals.
   - Include `## Workflow Conventions`, three-track routing, the skill trigger map, cold-folder skip rules (`<docs_root>/archive/` and `<docs_root>/planned/`), edit ownership, and approval gates from [Workflow reference](references/workflow-reference.md).
   - Keep `<project-root>/AGENTS.md` at **`≤ 50` lines** total (target `≤ 45` lines on initial setup to leave room for future rules).
3. **Preserve existing project rules and avoid duplication ([Init contract](references/init-contract.md#preserving-existing-rules-and-companion-files)):**
   - If `AGENTS.md` already exists, merge workflow sections idempotently and preserve non-conflicting project rules under `## Project Rules`.
   - Flag code mirrors, file trees, volatile counts, or release recaps for removal. Never delete user-authored project rules silently; ask before trimming to meet the 50-line cap.
   - If the project uses `CLAUDE.md`, avoid copying the guide into two files. Propose a symlink or a one-line pointer to `AGENTS.md`.
4. **Stay strictly scoped and verify output ([Init contract](references/init-contract.md#verification-and-handoff)):**
   - Edit only `<project-root>/AGENTS.md` (and an optional `CLAUDE.md` pointer if requested). Never write design specs, production code, or empty `.gitkeep` folders.
   - Verify `.gitignore` does not ignore `<docs_root>/`. Confirm line count (`≤ 50`), required config keys, and zero leftover placeholders.
   - Never commit, push, or merge without explicit user approval.

## Working References

Read each reference when you reach the matching step:

| Reference | When to read |
| --- | --- |
| [Init contract](references/init-contract.md) | Repo inspection, config resolution, merge rules, 50-line cap, `CLAUDE.md` handling, and verification |
| [Workflow reference](references/workflow-reference.md) | Three-track routing, skill trigger map, hot/cold doc topology, deliverables, and state transitions |
| [AGENTS.md template](assets/agents-md-template.md) | Generating or refreshing `<project-root>/AGENTS.md` |

## Gotchas

1. **Writing `agent.md` instead of `AGENTS.md`:** Every downstream workflow skill reads `<project-root>/AGENTS.md` under `## Workflow Conventions`. Writing lowercase `agent.md` breaks automatic config loading.
2. **Bloating `AGENTS.md` past 50 lines:** Adding directory trees, tech-stack summaries, or full skill tutorials violates the 50-line cap and triggers `compound` pruning immediately.
3. **Clobbering existing project rules:** Overwriting an existing `AGENTS.md` drops repo-specific commands or irreducible judgment calls. Always inspect and merge first.
4. **Duplicating prose into `CLAUDE.md`:** Copying the guide into both `AGENTS.md` and `CLAUDE.md` creates silent policy drift across sessions.
5. **Ignoring `.gitignore` rules for `<docs_root>/`:** Leaving `doc/` ignored in `.gitignore` breaks Git-tracked specs, commit-bound gates, and `compound` archival checks.
