# Bugfix Contract

## Workflow Configuration and Ownership

Before editing, read `<project-root>/AGENTS.md` under `## Workflow Conventions` for project settings:

| Setting | Default | Rule |
| --- | --- | --- |
| `docs_root` | `doc` | Root folder under `<project-root>` for Git-tracked fix records and architecture docs |
| `engineering_docs_lang` | `en` | Prose language for fix records; explicit user overrides take precedence |

Write prose in the resolved language using [Technical Writing](../../technical-writing/SKILL.md). Keep slugs, filenames, metadata keys, template headings, field labels, and identifiers in ASCII.

- **Scope and ownership:** `bugfix` owns production and test code edits for standalone low-risk fixes, copy or config edits, and localized regressions without `product-design.md` or `tech-design.md`.
- **Code-gate handoffs:** Accept focused code-gate specs from `<docs_root>/architecture/pending-gates.md` created by `compound` on `fix/gate-<slug>` (or `fix/<bug-slug>`). Prove each new regression test with `Red → Green` and commit it first. Then delete the queued prose line in `AGENTS.md` or `REVIEW.md` and the closed `pending-gates.md` entry (and flip any linked `PLANNED` `INV-<n>` `Executable Gate` path and `Status` in `architecture.md` to `ENFORCED` without changing the rule) in the same branch so gate and cleanup merge atomically. Skip `fixes/YYYY-MM-DD-*.md` and paste raw proof in the handoff summary.
- **Required context:** If `<docs_root>/architecture/architecture.md` exists, read it first for `INV-<n>` invariants and High-Blast-Radius Paths. Skip `<docs_root>/archive/` and `<docs_root>/planned/`.
- **Git hygiene:** Before editing, verify an empty `git status --short`. If unrelated uncommitted changes exist, halt and ask the user. Never edit or commit on `main`, `master`, `develop`, `release/*`, or detached `HEAD`; use `fix/<bug-slug>`. Stage fix-scoped paths only (`git add <paths>`). Never run `git add -A`, `--no-verify`, destructive Git commands (`git reset --hard`, `git checkout -- .`, `git clean -fd`), push, or merge without explicit user approval.
- **Non-goals:** Route feature or product-rule work to `product-design`, active-task `CR<n>`/`BUG<n>` defects to `implement-slice`, and architecture changes to `architecture-design`.

## Auto-Escalation Gates

If any gate triggers, stop Track 0 immediately. Before switching to `plan/<slug>` on Gate 1–3 escalation, ask the user how to dispose of uncommitted edits or `fix/<bug-slug>` (stash, commit WIP, or discard); never run destructive Git commands without explicit user approval:

| Gate | Trigger | Mandatory Route |
| --- | --- | --- |
| 1. Product boundary | Fix changes user-visible product rules, policy boundaries, or scope | Escalate to `product-design` (`Track 1-Lite` or `Track 2`) |
| 2. High-blast-radius path | Fix touches database migrations/schemas, auth/secrets/permissions, core state machines, public wire contracts, CI/release scripts, large deletions, `INV-<n>` rules (excluding flipping a linked `PLANNED` `INV-<n>` `Executable Gate` path and `Status` to `ENFORCED` during a `pending-gates.md` handoff), or High-Blast-Radius Paths in `architecture.md` | Escalate to `feature-tech-design` (`product_design: "none"` when product rules stay unchanged) or `architecture-design` |
| 3. Two-pass ceiling | Two root-cause or fix passes fail to resolve the defect | Stop patching, record disproven hypotheses, and escalate to deeper design or investigation |
| 4. Active-task ownership | Defect belongs to an active task under `<docs_root>/active/<slug>/` (`CR<n>` or `BUG<n>`) | Route to `implement-slice` |

## Proof, Doc Sync, and Postmortem

- **Hypotheses and two-pass log:** Before editing code, state one root-cause hypothesis or 2–3 competing hypotheses. Record every disproven hypothesis so two failed passes trigger Gate 3 cleanly.
- **Defect-specific Verified Red:** For behavioral fixes, write a failing regression test before changing production code. Confirm Red fails on the actual defect, not a setup or syntax error.
- **Test and sensor integrity:** Run all deterministic sensors (`lint`, `typecheck`, `build`, `tests`). Never weaken existing assertions, delete failing cases, silence sensors, or use forbidden mocks.
- **Static copy or config exemption:** Skip a regression test only for non-testable static copy or config edits. When exempt, name an explicit non-test sensor and record its raw output.
- **Live build verification:** For user-interface or interactive defects, verify the fix against the real running build, not mocked tests alone.
- **Same-change doc sync:** If a fix exposes false or stale docs (`AGENTS.md`, `README`, or factual typos/file pointers in `architecture.md`), update them in the same change. Never edit active-task contracts under `<docs_root>/active/<slug>/` or architecture boundaries/`INV-<n>` rules on Track 0 (only flipping a linked `PLANNED` `INV-<n>` `Executable Gate` path and `Status` to `ENFORCED` during a `pending-gates.md` handoff is allowed; escalate all other changes per Gate 2 or Gate 4).
- **Commit order and postmortem:** First commit the verified fix, regression test, and same-change doc sync to get the `Commit` hash. For defect fixes (not `pending-gates.md` handoffs), write `<project-root>/<docs_root>/fixes/YYYY-MM-DD-<bug-slug>.md` from [fix-postmortem-template.md](../assets/fix-postmortem-template.md) (target 20–35 lines) with that `Commit` hash, and commit the postmortem separately.
