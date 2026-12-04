# Closeout Summary: $RELEASE_OR_TASK_SLUG$

- Date: $YYYY-MM-DD$
- Shipped Commit / Tag: `$<commit-hash-or-tag>$`
- Gate Verification: $Passed (baseline commit / tree hash) or Explicit user override$
- Archived Path: `<docs_root>/archive/<slug>/` (or `None — repeated-bugfix distillation`)

## Three-Way Rule Distillation

| Pattern (`≥ 2` repeats or escapes) | Class | Action and Target | Prose Cleanup |
| --- | --- | --- | --- |
| $Recurring mistake or drift$ | Code restatement / Mechanically enforceable / Judgment call | $Action and target$ | $Deleted now / Pending merge$ |

## Living Docs and Handoffs

- **Code-Gate Handoffs (`pending-gates.md`):** $Target skill, mechanical gate, and queued prose deletion, or None$
- **Living Architecture (`architecture.md` / `adr/`):** $Durable updates, or None$
- **Policy Files (`AGENTS.md` / `REVIEW.md` / Skill `Gotchas`):** $Updates and final `AGENTS.md` line count (`≤ 50`)$

## Archival and Next Action

- **Retention and Pruned Logs:** $Git retention status and pruned logs$
- **Archived Contracts:** $Archived files and cold-folder exclusion status$
- **Next-Phase Promotion:** $Queued phase awaiting user confirmation, or None$
- **Product Feedback Route:** $Route to `product-design`, or None$
