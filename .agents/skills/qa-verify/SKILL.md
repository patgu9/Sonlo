---
name: qa-verify
description: Use in a fresh session after independent code review to verify a live build. Record reproducible defects, write qa-report.md, and sign QA gates in features.json against the verified commit and specifications. Skip for static code review, implementation, or test edits.
---

# QA Verify

## Goal

Run independent black-box quality assurance (QA) in a fresh session outside the builder context, write `<docs_root>/active/<slug>/qa-report.md`, and sign off `features.json` against the verified baseline commit.

## Core Constraints & Decision Gates

1. **Enforce isolation, config, and entry gates ([QA contract](references/qa-contract.md#workflow-interface-and-isolation)):**
   - Run outside the builder session. Read `<project-root>/AGENTS.md` config and follow [Technical Writing](../technical-writing/SKILL.md).
   - Verify clean tree, passed review, and zero post-review drift. Skip `qa-verify` only on valid zero-runtime `qa_status: "skipped"` proof.
2. **Drive the live app with strict harness hygiene ([QA contract](references/qa-contract.md#real-environment-harness-hygiene-and-non-evidence)):**
   - Reuse the reviewed `e2e-suite` verification skill first; otherwise use the `tech-design.md` QA harness.
   - Run Doctor to verify the live build matches current `HEAD` (proven equivalent to `code_review_commit` by zero non-sign-off diff). Verify real user paths, persistent side effects, and dry-run observations.
   - Isolate instances, stop only QA-started processes/sessions/tabs, confirm proof survival after teardown, and redact secrets.
   - Disqualify `non_evidence` signals and stay read-only on production code, migrations, tests, and build configs.
3. **Run all four QA scopes and triage cleanly ([QA protocol](references/qa-protocol.md#four-qa-scopes)):**
   - Run spec acceptance (`C<k>`), exploratory probes, regression smoke, and blind spots plus `manual` cases on the live build.
   - Audit port, build freshness, fixture state, and selectors before filing `BUG<n>`. On Round 2–3, compare baseline against treatment and re-run flaky-prone fixes.
   - Record environment or harness blocks as `BLOCKED` or `INCONCLUSIVE` without burning product-defect rounds; recording human `manual` or non-contract `Minor` `DEFERRED` confirmations also does not burn rounds. Halt at Round 3 (`ESCALATED`, or `awaiting_manual` if only human confirmations remain); never auto-pass, downgrade required `C<k>` failures to `Minor`, or self-defer `Minor` defects.
   - Route implementation bugs to `implement-slice`, spec gaps to `product-design`, and broken harness assets to `e2e-suite` → `implement-slice` (`verification.md` refresh) → `change-review`.
4. **Write deliverables and commit-bound sign-off ([QA contract](references/qa-contract.md#commit-bound-sign-off-and-deliverables)):**
   - Write `qa-report.md` from [qa-report-template.md](assets/qa-report-template.md) and edit only QA-owned fields in `features.json`.
   - Bind new proof and passed gates to the reviewed commit. Commit pure QA sign-off files.

## Working References

Read the reference for your current stage:

| Reference | When to read |
| --- | --- |
| [QA contract](references/qa-contract.md) | Config, entry gates, live surfaces, QA harness hygiene, `non_evidence`, and `features.json` ship gate |
| [QA protocol](references/qa-protocol.md) | Four QA scopes, observation discipline, `BLOCKED`/`INCONCLUSIVE`, `BUG<n>` routing, and Round 3 stop |
| [QA report template](assets/qa-report-template.md) | Creating or updating `<docs_root>/active/<slug>/qa-report.md` |

## Gotchas

1. **Testing a stale running server:** Hitting a pre-existing dev process instead of verifying the live build matches current `HEAD` (with zero non-sign-off diff from `code_review_commit`).
2. **Trusting a live port too early:** Driving an app before migrations, auth, or fixture seeds finish, causing false failures.
3. **Treating unit tests as runtime proof:** Marking `qa_verified: true` from mocked suites or passing builds when live testing is blocked.
4. **Destroying proof or external state:** Killing processes by name (`pkill`), leaving `preview_*` tabs open, or deleting screenshot evidence during teardown.
5. **Silently bypassing human gates:** Guessing unstated spec rules, self-deferring `Minor` bugs, or signing off after non-sign-off commits.
