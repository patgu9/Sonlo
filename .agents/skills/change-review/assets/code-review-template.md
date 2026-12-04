# Code Review: $TITLE$

- Date: $YYYY-MM-DD$
- Stage: Verify (White-box change review)
- Task Slug: $task_slug$
- Spec Baseline: $[product-design.md](product-design.md) (v<n>) or Product Design: None$, [tech-design.md](tech-design.md) ($v<n>$), [features.json](features.json), [verification.md](verification.md)
- Diff Base: `$<resolved base ref or SHA>$`
- Baseline Commit: `$<Clean HEAD SHA at review start (Verified Commit or pure build-record commit on top)>$`
- Risk Tier: $Low / Medium / High (re-classified from diff)$
- Verdict: $PASS / CHANGES_REQUESTED / ESCALATED$
- Blocking Findings: $Exact count (e.g., 0)$
- Reviewer: $Exact model ID(s), independence confirmation, and parallel lenses used (if Medium/High)$
- `qa-verify` Recommendation: $Required / skipped (no runtime behavior change — attach `git diff --name-only` proof)$

<!-- Create when white-box review begins. Follow [review-contract.md](../references/review-contract.md) and [review-gates.md](../references/review-gates.md). Remove placeholders and comments. Keep stable `CR<n>` IDs, `EXCLUDED` rationales, and previous round records. -->

## Summary

$Start with the exact blocking finding count, overall verdict across Gates 1–6, and required human review actions.$

## Gate Audit

| Gate | Status | Evidence & Notes |
| --- | --- | --- |
| 1. Doc-Code Drift | $Pass / Fail$ | $Specs, `features.json`, and `INV-<n>` comparison$ |
| 2. Correctness, Security & Structure | $Pass / Fail$ | $Cross-module blast radius, security, DevEx, feature gates, structural/code-judo audit$ |
| 3. Test Integrity | $Pass / Fail$ | $Two-edit behavioral test audit vs. `non_evidence` and `F<n>-E<m>`$ |
| 4. Evidence, `IDEC-<n>` & Safety Facts | $Pass / Fail$ | $Raw `verification.md` outputs, `IDEC-<n>` defaults, blind spots, safety-fact proof depth$ |
| 5. Risk-Tiered Scrutiny | $Pass / Fail$ | $Re-classified risk basis, agent-verifiable rollback/`html_preview`+`html_render` gates, and human pre-merge checklist$ |
| 6. Subtraction Sweep | $Pass / Fail / Not applicable$ | $Dead config, orphaned entries, dead docs or types$ |

## Blind Spots & Human Attention

- **Automated check blind spots:** $Concrete failure modes automated tests could miss; escalate to human diff read if none can be named.$
- **`IDEC-<n>` defaults to inspect:** $Implicit decisions needing human confirmation, or None.$
- **`High` risk safety facts & human checklist:** $Safety facts + proof level (1–5), rollback proof, rendered `html_preview`+`html_render` walkthrough (plus disposable local HTML path outside Git if generated in a child session), and human core-diff checklist before merge, or Not applicable.$

## Rounds

### Round 1

- **Commit & Scope:** $Baseline SHA, diff base, files inspected, and parallel or sequential lenses run.$
- **Result:** $Blocking count, new/resolved/excluded `CR<n>` IDs, and next action or stop reason.$

<!-- Add `### Round 2` / `### Round 3` for review-remediation re-reviews. For incremental re-reviews after `qa-verify` `BUG<n>` or `BLOCKED` harness fixes, add `### QA Round <r> Re-Verify Pass <1..2>` (separate from the 3-round review budget). -->

## Findings

### CR1

- **State:** $OPEN / RESOLVED / EXCLUDED$
- **Priority:** $Important / Pre-existing$
- **Blocks approval:** $Yes / No$
- **Gate:** $Drift / Correctness-Security-Structure / Test Integrity / Evidence / Risk / Subtraction$
- **Location:** $`file:line` (grouped by defect class if recurring)$
- **Problem & Basis:** $Verified diff behavior vs. `F<n>-AC<m>`, `F<n>-E<m>`, `INV-<n>`, `non_evidence`, or end-to-end traced defect.$
- **Remedy:** $Smallest code fix, structural simplification, spec sync, or escalation target.$
- **History:** $Round raised, `EXCLUDED` rationale (if waived), fix commit SHA, and verification evidence.$
