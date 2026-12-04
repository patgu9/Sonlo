# Closeout Checklist

## Rule Distillation and Architecture Promotion

Inspect `code-review.md`, `qa-report.md`, `progress.md`, `verification.md`, and recent `<docs_root>/fixes/` postmortems before deleting any process log.

Apply three-way rule distillation to every pattern with `≥ 2` repeated mistakes or quality assurance escapes:

| Pattern Class | Required Action | Target |
| --- | --- | --- |
| Restates code, file trees, or dynamic counts | Delete the redundant prose | Active docs, `architecture.md`, `AGENTS.md`, or `REVIEW.md` |
| Mechanically enforceable (linter, type boundary, structural script, regression test) | Persist a code-gate handoff in `<docs_root>/architecture/pending-gates.md`; never edit code | Hand off to `implement-slice` or `bugfix`; delete prose atomically in the same gate branch or pull request |
| Irreducible judgment call | Add one concise rule line | Target-repo `AGENTS.md` (`≤ 50` lines), `REVIEW.md`, or Skill `## Gotchas` |

Enforce these living-document budgets during distillation:

- **Target-repo `AGENTS.md` (`≤ 50` lines total):** If a new rule exceeds 50 lines, prune obsolete or code-enforced lines first. Never store release recaps or code mirrors in `AGENTS.md`.
- **Living architecture (`<docs_root>/architecture/architecture.md`, `≤ 250` lines):**
  - Apply factual maintenance without incrementing `Version` (flip implemented `PLANNED` invariants to `ENFORCED`, update `Delivery Phases`, fix file pointers, and prune code restatements).
  - Under the narrow closeout exemption in `architecture-design`, you may append a distilled `PLANNED (target: pending-gates)` `INV-<n>` on `chore/closeout-<slug>`. Increment `Version`, log `Compound closeout` in `architecture-questions.md` `Baseline History` (updating `Supporting Records:` if created), and set `Status: IN_REVIEW` and `Approval: Pending`. Stamp `Status: APPROVED` and `Approval: v<n+1> | ...` only after explicit user approval before merging.
  - Route all boundary, data-ownership, shared-contract, and ADR-bearing updates to `architecture-design`.
  - Prune closed `AR<n>` attempts (or delete tracked `architecture-review.md` and update `Supporting Records:` in `architecture.md`) and condense closed `AQ<n>` details. Omit code restatements, file trees, and volatile counts.
- **Architecture Decision Records (`<docs_root>/architecture/adr/ADR-NNN-*.md`):** Never edit an approved record in place, and never draft or self-approve a new ADR inside `compound`. Route new architectural tradeoffs, boundary redesigns, or superseding decisions to `architecture-design` and list them in the closeout summary.

## Pruning and Contract Archival

Run these three steps in order on `chore/closeout-<slug>`:

1. **Mark finalized contracts `ARCHIVED`:** In `product-design.md` (if present; omit when `spec_refs.product_design === "none"`) and `tech-design.md`, replace `- Status: APPROVED` with `- Status: ARCHIVED`. Add `- Shipped Date: <YYYY-MM-DD>` and `- Shipped Commit: <full-sha>`, and set `Supporting Records:` to `Pruned on archival (retained in Git history)`.
2. **Verify tracking and delete ephemeral process logs:** Confirm every file in `<docs_root>/active/<slug>/` is tracked in Git (`git ls-files`) before deleting these ephemeral files:
   - `progress.md` and `verification.md`
   - `*-questions.md` and `*-review.md`
   - `code-review.md` and `qa-report.md`
3. **Move clean contracts, sync phase table, and commit:** Move `product-design.md` (if present), `tech-design.md`, and `features.json` to `<docs_root>/archive/<slug>/` and delete the empty active folder. If `architecture.md` has `## Delivery Phases`, update the archived phase path (or remove the section when the final phase ships). Confirm `AGENTS.md` excludes `<docs_root>/archive/` and `<docs_root>/planned/` from routine searches, then commit closeout changes on `chore/closeout-<slug>` for user merge approval.

## Next-Phase Promotion and Feedback Loop

- **Next queued phase:** Get explicit user confirmation before moving the next phase from `planned/` to `active/`. When promoted, update its path in `architecture.md` `## Delivery Phases` if present, and route the promoted `Status: DRAFT` doc through `product-design` to reconcile prior-phase changes and get fresh human `APPROVED` before `feature-tech-design` starts.
- **Product feedback loop:** If post-ship defects or adoption outcomes invalidate product assumptions, route evidence to `product-design` (multi-version delta or baseline update). Never rewrite product scope or acceptance rules silently during closeout.
