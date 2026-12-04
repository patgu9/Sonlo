# QA Report: $TITLE$

- Date: $YYYY-MM-DD$
- Stage: Verify (Black-box quality assurance (QA))
- Round: $1 / 2 / 3 (or Pre-Round BLOCKED / SKIPPED)$
- Baseline Commit: `$<Baseline commit SHA matching code_review_commit>$`
- Gate Verdict: $PASS / FAIL / AWAITING_MANUAL / SKIPPED / BLOCKED / ESCALATED$
- Spec Baseline: $[product-design.md](product-design.md) (v<n>) or Product Design: None$, [tech-design.md](tech-design.md) ($v<n>$), [features.json](features.json)

<!-- Save under <docs_root>/active/<slug>/qa-report.md. Keep stable BUG<n> IDs and previous round entries. -->

## Lead Summary

- **Case Counts:** $Passed, failed, manual, and blocked/inconclusive counts (of N)$
- **Defect Counts:** $Blocker, Major, and Minor counts (verified, user-deferred)$
- **Environment & QA harness:** $Repo-local verification skill or QA harness, startup, surface$
- **Doctor & Cleanup:** $Baseline build, cleanup, and post-teardown proof status$
- **Next Action:** $Ship, route BUG<n>, fix QA harness, or escalate$

## Spec Acceptance (`C<k>`)

| Case | Traces To | Result | Proof Commit | Raw Evidence (Redacted) |
| --- | --- | --- | --- | --- |
| C1 | `F1-AC1`, `F1-E1` | PASS / FAIL / MANUAL / BLOCKED / INCONCLUSIVE | `$<Baseline or carried-forward SHA>$` | $Output, side-effect readback, log, screenshot, or block reason$ |

## Rounds

### Round 1

- **Baseline & Scope:** $Baseline SHA, cases run, and disjoint carry-forward comparison (Rounds 2–3).$
- **Outcome:** $Verdict, new/verified/deferred BUG<n> IDs, before/after re-test notes, and next action or stop reason.$

## Exploratory and Regression Smoke

- **Exploratory Probes:** $Edge-case probes and console or server error findings$
- **Regression Smoke:** $Adjacent core flows verified intact, or linked BUG<n>$

## Defects (`BUG<n>`)

<!-- Write None if zero defects exist. Keep closed or verified bugs across rounds for traceability. -->

### BUG1

- **Severity and State:** $Blocker / Major / Minor$ — $OPEN / VERIFIED / DEFERRED$
- **Route:** $implement-slice -> change-review / product-design -> feature-tech-design -> implement-slice -> change-review / e2e-suite -> implement-slice -> change-review / feature-tech-design -> implement-slice -> change-review$
- **Traces To:** $Affected C<k>, F<n>-AC<m>, F<n>-E<m>, or Exploratory$
- **Reproduction Steps:** $Minimal exact steps from seeded state$
- **Expected vs. Observed:** $Spec requirement versus live output and side effects$
- **Raw Evidence (Redacted):** $Output, error log, screenshot path, or before/after diff$
- **Resolution & Deferral History:** $Round, fix commit, regression test, or user deferral$

## Blind Spots and Manual Cases

- **Local QA Blind Spots (1–2 risks):** $Production risks outside local QA scope$
- **Manual Cases for Human Observation:** $C<k> observation steps and pass criteria, or None$
