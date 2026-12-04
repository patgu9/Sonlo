# Product Review

Evaluate `product-design.md` and existing supporting files against this checklist before setting `Status: IN_REVIEW`. Prefer an independent reviewer when available; otherwise run a self-review and record why independent review did not run. Review verifies quality; only a human grants `APPROVED`.

## Review Boundary

Evaluate user goals, value over alternatives, workflow coherence, scope discipline, subtraction, and observable acceptance criteria. Keep internal details (schemas, storage engines, internal APIs, UI styling) out of scope. Raise technical limits only when concrete evidence contradicts a product promise.

## Defect-Trap Checklist

Inspect the draft and supporting files for these defect classes:

- **Unverified claims or vague framing:** Problem lacks a concrete event or workaround; value over the status quo is generic; facts, intent, and hypotheses blur.
- **Additive bloat or fake alternatives:** Fewer than two realistic approaches appear (outside Track 1-Lite). Features lack `SC<n>` traceability, or removals, mergers, and deferrals lack reasons. Assumptions lack validation plans or a concrete **Next Action**.
- **Broken journey or untestable rules:** **How It Works** mismatches Feature blocks or omits failure and recovery paths. `Startup` `SC<n>` lacks units, population, window, or guardrails. `F<n>-AC<m>` lacks `F<n>-E<m>` examples across normal, both-sides boundary, and rejection cases. Invented thresholds lack `TBD (Q<n>)`, or AI features lack unacceptable outputs and fallback paths.
- **Contract, delta, or language drift:** Section order, metadata keys, or remaining placeholders violate [document-contract.md](document-contract.md). IDs duplicate, orphan, or renumber across phase splits, or unchanged archived prose is copied. Code restatements or dynamic counts leak in. Prose violates `product_design_lang` or [Technical Writing](../../technical-writing/SKILL.md), or non-ASCII metadata or IDs appear.
- **Broken links or baseline mismatch:** Relative links fail. `Version`, `Status`, `Approval`, or Git commit SHA violates [version and approval rules](document-contract.md#versions-approval-and-mid-build-sync).

## Review Loop

One attempt equals one complete review pass. Allow at most **3** attempts per `Version` (reset the counter to `0 of 3` when a substantive revision increments `Version`). In Track 1-Lite, if one self-review pass finds zero blockers, skip creating `product-design-review.md` and report the review result in the combined approval request.

1. **Run review pass:** Evaluate the draft against [Defect-Trap Checklist](#defect-trap-checklist). Log defects as stable `R<n>` findings in `product-design-review.md` using [review-template.md](../assets/review-template.md), grouping recurring defects by class.
2. **Evaluate stop conditions:** Stop the loop immediately if any condition below applies:
   - **Ready for user approval:** Zero approval-blocking `R<n>` and zero unresolved blocking `Q<n>` remain; set `Status: IN_REVIEW`.
   - **Attempt 3 complete:** Open approval blockers remain; keep `Status: DRAFT`, report remaining findings, and rethink the approach (never auto-pass).
   - **User clarification needed:** A finding needs a user decision or missing fact. Link `Q<n>` in `product-design-questions.md`, pause the loop, and ask under [Discovery and Specification](document-contract.md#discovery-and-specification). Resume at step 3 if attempts remain.
   - **No progress:** The same defect persists after a remedy pass; keep `Status: DRAFT` and escalate to the user.
3. **Apply remedies:** Fix defects within agreed product decisions. If a remedy changes a delivered version, follow [version rules](document-contract.md#versions-approval-and-mid-build-sync).
4. **Verify fixes:** On later attempts, re-review changed sections and open `R<n>` findings without repeating closed items. Mark `R<n>` as `RESOLVED` only when verification confirms the edit in `product-design.md`. Answering a linked `Q<n>` alone does not close `R<n>`.

## Record Rules

- Assign each finding a stable `R<n>` ID and never reuse deleted IDs. Record location, problem, basis, consequence, remedy, `Blocks approval: Yes / No`, and verification history.
- Record each attempt's version, Git commit SHA (or `uncommitted working tree`), method (`Independent reviewer` or `Self-review`), coverage, and outcome.
- Apply [status rules](document-contract.md#versions-approval-and-mid-build-sync) when the loop stops.
