# Compound Contract

## Configuration and Preconditions

Read `<project-root>/AGENTS.md` under `## Workflow Conventions` before closeout:

| Key | Default | Rule |
| --- | --- | --- |
| `docs_root` | `doc` | Root folder under `<project-root>` for Git-tracked workflow docs |
| `product_design_lang` | `zh` | Prose language for product docs; user overrides win |
| `engineering_docs_lang` | `en` | Prose language for architecture, tech docs, and closeout reports |

Write prose in the resolved language using [Technical Writing](../../technical-writing/SKILL.md). Keep slugs, filenames, metadata keys (`Status`, `Version`, `Approval`, `Supporting Records`, `Shipped Date`, `Shipped Commit`), template headings, field labels, and state literals (`DRAFT`, `IN_REVIEW`, `APPROVED`, `ARCHIVED`, `SUPERSEDED`, `ENFORCED`, `PLANNED`) in ASCII.

Verify these preconditions before closing out an active task under `<docs_root>/active/<slug>/`:

1. **Clean tree & closeout branch:** Verify an empty `git status --short`. Create and switch to `chore/closeout-<slug>` before editing or deleting files (never edit or commit directly on protected branches: `main`, `master`, `develop`, `release/*`, or detached `HEAD`).
2. **Shipped code and gate fields:** Confirm the task is merged or shipped in Git. In `features.json`, verify `gates.code_review_status === "passed"`, `code_review_commit === qa_commit`, and `gates.qa_status === "passed"` (or `"skipped"` with `qa_skip_reason: "no runtime behavior change"`).
3. **Shipped-code parity:** Confirm zero unverified non-sign-off changes exist between the baseline commit and shipped code:
   - **Reachable pre-merge history (merge commit, fast-forward, or retained branch):** Verify zero non-sign-off diff in `<baseline>..<pre-merge-HEAD>`. For fast-forward merges, confirm the shipped commit is `<pre-merge-HEAD>` directly; for merge commits, confirm the shipped commit matches `Pre-Merge-Tree` or a clean merge onto a moved target branch with zero manual conflict edits.
   - **Squash merge or deleted branch:** Verify merge or squash commit message trailers (`Reviewed-Baseline` matches `code_review_commit === qa_commit`, plus `Pre-Merge-Head` and `Pre-Merge-Tree`). Confirm the shipped diff matches the reviewed task scope with zero manual conflict edits.
   - **Rebase onto moved base or unprovable parity:** If rebasing changed commits or resolved conflicts, or if parity cannot be proved, stop for re-verification or explicit user override.

If a gate is missing or mismatched, request an explicit user override before archiving. Record the override in the closeout summary. For repeated-bugfix distillation without an active task folder, confirm every referenced fix commit is merged in Git.

## Strict Code-Edit Ownership

`compound` is strictly documentation-only. Keep all edits inside the boundary below:

| Boundary | Owned Targets |
| --- | --- |
| Allowed edits | `<docs_root>/architecture/` (excluding `adr/ADR-NNN-*.md`), `<docs_root>/active/<slug>/` (status headers, log deletion, archival moves), `<docs_root>/archive/<slug>/`, `<docs_root>/planned/` (moves only with explicit approval), `<project-root>/AGENTS.md`, `<project-root>/REVIEW.md`, and Skill `## Gotchas` |
| Forbidden edits | Production code, test files, linter rules, structural scripts, database migrations, build or continuous-integration configs, and `<docs_root>/architecture/adr/ADR-NNN-*.md` |

If a mistake requires a linter, type boundary, structural script, or regression test, persist a handoff in `<docs_root>/architecture/pending-gates.md` from [pending-gates-template.md](../assets/pending-gates-template.md). Persisted entries preserve queued prose deletions across sessions. `implement-slice` and `bugfix` accept these `pending-gates.md` specs without `product-design.md`. Include these fields in every entry:

1. **Target skill:** `implement-slice` (structural rule, linter, or type boundary) or `bugfix` (focused regression test).
2. **Failure pattern:** Exact recurring mistake or quality assurance escape with commit hashes or log references (`≥ 2` occurrences).
3. **Mechanical gate:** Exact rule, invariant, or test behavior that blocks recurrence automatically.
4. **Related invariant (optional):** Linked `PLANNED` `INV-<n>` in `architecture.md` to flip to `ENFORCED` on close, or `None`.
5. **Prose queued for deletion:** Exact file and line to delete atomically in the same branch or pull request after committing the replacement code gate.

Keep the existing prose rule intact on the target branch until the code-gate branch or pull request merges.

## Scope Boundaries and Deliverable

- **Upstream (`change-review`, `qa-verify`, `bugfix`):** Consumes merged contracts, `features.json` gates, process logs, and recent `<docs_root>/fixes/` postmortems.
- **Downstream (`implement-slice`, `bugfix`, `product-design`, `architecture-design`):** Hands code gates to `implement-slice` or `bugfix`, routes invalidated assumptions to `product-design` (multi-version delta or baseline update), and escalates boundary redesigns to `architecture-design`.
- **Deliverable:** Output the closeout summary in conversation from [closeout-summary-template.md](../assets/closeout-summary-template.md). Save the summary to a file only if the user explicitly asks.
