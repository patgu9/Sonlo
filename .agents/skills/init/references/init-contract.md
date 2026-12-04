# Init Contract

## Workspace Inspection and Configuration

Before writing `<project-root>/AGENTS.md`, inspect the target repository root for five signals:

1. **Existing policy files:** Inspect `<project-root>/AGENTS.md`, `<project-root>/CLAUDE.md`, and `<project-root>/REVIEW.md`.
2. **Git state:** Run `git status --short`. If `AGENTS.md` (or `CLAUDE.md` when requested) has uncommitted edits, stop and ask the user before changing it.
3. **Documentation folder:** Inspect existing folders (`doc/`, `docs/`) and `.gitignore` to detect an existing documentation root or ignore rule.
4. **Installed skill subset:** If the user names a restricted skill subset, omit unavailable skills from the table. Otherwise include the full workflow suite from [Workflow reference](workflow-reference.md).
5. **Repository branch conventions:** Inspect `git log -n 5` or existing `AGENTS.md` only if custom branch prefixes exist (default: `plan/<slug>`, `feat/<slug>`, `fix/<bug-slug>`, and `chore/closeout-<slug>`).

Resolve these three configuration keys under `## Workflow Conventions`:

| Key | Default | Rule |
| --- | --- | --- |
| `docs_root` | `doc` | Root folder under `<project-root>` for Git-tracked workflow docs (`architecture/`, `active/`, `planned/`, `archive/`, `fixes/`) |
| `product_design_lang` | `zh` | Prose language for product designs (`zh` or `en`); explicit user choices win |
| `engineering_docs_lang` | `en` | Prose language for architecture, technical designs, build records, reviews, quality assurance reports, and postmortems |

Ask **1–3 focused questions** only when a concrete ambiguity affects the generated file:

- `docs/` already exists with project docs and may conflict with default `doc`.
- Existing `AGENTS.md` rules exceed the 50-line budget after merging.
- The user wants non-default languages or a `CLAUDE.md` pointer.

If no ambiguity exists, apply the defaults and report the resolved settings clearly.

## File Ownership and Merge Rules

`init` owns only workflow initialization in `<project-root>/AGENTS.md` (plus an optional `CLAUDE.md` pointer when requested).

| Boundary | Targets |
| --- | --- |
| Allowed edits | `<project-root>/AGENTS.md`, optional `<project-root>/CLAUDE.md` pointer or symlink (only on request or when already present) |
| Forbidden edits | Production code, test suites, build configs, `<project-root>/REVIEW.md` content, `<docs_root>/` design specs, `features.json`, and empty `.gitkeep` scaffolding |

Follow these formatting rules when rendering [agents-md-template.md](../assets/agents-md-template.md):

- **Canonical path:** Always target `<project-root>/AGENTS.md` so every downstream skill locates `## Workflow Conventions`.
- **Concrete paths:** Replace `$DOCS_ROOT$`, `$PRODUCT_DESIGN_LANG$`, and `$ENGINEERING_DOCS_LANG$` with resolved literal values (for example, `doc/archive/` and `doc/planned/`). Remove all HTML comments and `$...$` placeholders.
- **Writing style:** Write concise prose using [Technical Writing](../../technical-writing/SKILL.md). Keep section headings (`## Workflow Conventions`, `## Track Routing`, `## When to Use Each Skill`, `## Core Guardrails`, `## Project Rules`), config keys, skill names, paths, and status literals in ASCII.
- **Line budget:** Keep total `<project-root>/AGENTS.md` length at **`≤ 50` lines**. Target **`≤ 45` lines** on greenfield initialization so `compound` has room for future irreducible rules.

## Preserving Existing Rules and Companion Files

When `<project-root>/AGENTS.md` already exists, update it idempotently without losing valid repo guidance:

1. **Preserve existing settings:** Keep existing `docs_root`, `product_design_lang`, and `engineering_docs_lang` values unless the user requests a change.
2. **Replace workflow blocks cleanly:** Update `## Workflow Conventions`, `## Track Routing`, `## When to Use Each Skill`, and `## Core Guardrails` in place without duplicating headings.
3. **Audit existing rules (three-way pruning):**
   - **Code mirrors, file trees, volatile counts, or release recaps:** Propose deleting them.
   - **Mechanically enforceable rules (lint, type, format):** Recommend moving them to code or `<docs_root>/architecture/pending-gates.md`.
   - **Irreducible project rules:** Keep them concise under `## Project Rules`.
4. **Never delete user rules silently:** If preserving existing project rules pushes `AGENTS.md` over 50 lines, stop and ask the user which lines to trim or relocate (for example, review-only rules to `REVIEW.md` or boundaries to `<docs_root>/architecture/architecture.md`).
5. **Companion `CLAUDE.md` rule:** Never copy the full workflow guide into `CLAUDE.md`. If `CLAUDE.md` does not exist and the user requests Claude Code support, suggest a symlink (`ln -s AGENTS.md CLAUDE.md`) or a one-line reference file. If `CLAUDE.md` already exists with unique rules, add one top-level pointer to `AGENTS.md` without deleting existing instructions.

## Verification and Handoff

Run four checks before finishing:

1. **Line count:** Run `wc -l AGENTS.md` and confirm `≤ 50` lines.
2. **Required keys and skip rules:** Confirm `## Workflow Conventions` declares `docs_root`, `product_design_lang`, and `engineering_docs_lang`, and `## Core Guardrails` instructs routine agents to skip `<docs_root>/archive/` and `<docs_root>/planned/`.
3. **Clean rendering:** Confirm zero `$...$` placeholders, HTML comments, or broken paths remain.
4. **Git tracking:** Run `git check-ignore -q <docs_root>` (when inside a Git repo). If `<docs_root>` is ignored, report the exact `.gitignore` rule to the user before creating workflow docs.

Report the final `AGENTS.md` path, line count, resolved settings, and suggested next skill (for example, `product-design` for a new feature, `architecture-design` for a 0-to-1 system map, or `bugfix` for a Track 0 fix). Never commit, push, or merge without explicit user approval.
