# QA Verification Protocol

Apply this protocol with the [QA contract](qa-contract.md) during every independent quality assurance (QA) round.

## Four QA Scopes

Run all four scopes against the live built application from a clean, Doctor-verified fixture state:

1. **Spec acceptance (`C<k>`):** Verify every `C<k>` in `features.json` using its `verification_type` proof rule in [QA contract](qa-contract.md#featuresjson-ownership-and-ship-gate):
   - For `e2e` and `integration` cases, reset fixtures, run Doctor, and boot the live application.
   - For pure `unit` cases, confirm Gate 3/4 audit and re-run the unmocked baseline command (or live caller).
   - For `static` cases mixed into runtime tasks, confirm deterministic sensor output at baseline.
   - Cover normal paths, both sides of stated boundaries, and rejection plus recovery paths for each `F<n>-E<m>`. Capture raw proof (output, payload, side-effect readback, log line, or screenshot path) for every case.
2. **Exploratory probes:** Test unstated live edge cases, including extreme inputs, duplicate triggers, mid-flow interrupts, permission boundaries, and console or server errors.
3. **Regression smoke:** Run adjacent existing core flows on the live application to verify unchanged journeys stay intact.
4. **Blind spots and manual cases:** Note 1–2 runtime risks local QA cannot cover (such as production concurrency or third-party webhooks). List every `manual` case from `features.json` with exact observation steps and pass criteria.

### Observation and Re-Test Discipline

- **Suspect observation first:** If a case fails, verify the port, build freshness against baseline, fixture state, and selector before filing `BUG<n>`.
- **Baseline vs. treatment re-tests:** On Round 2–3 `BUG<n>` re-tests, run the exact prior reproduction under identical fixture state and compare raw output.
- **Quantitative comparisons:** For latency, memory, or throughput criteria, compare same-machine baseline and treatment runs under identical warmup and configuration.
- **Flaky-fix re-run:** Re-run passing fixes on previously failing async, interface, or timing-sensitive cases to rule out flaky false positives.

## Verdicts, Defect Triage, and Convergence

### Case Verdicts (`BLOCKED` and `INCONCLUSIVE`)

Never fabricate a pass or downgrade a blocked run into a thin test:

- **`PASS`:** Live raw proof satisfies the case and persistent side effects with no confounding environment drift.
- **`FAIL`:** Reproducible live defect confirmed after ruling out observation or QA harness errors (file `BUG<n>`).
- **`MANUAL`:** Requires explicit user observation against the baseline commit. If only manual cases remain, set `Gate Verdict: AWAITING_MANUAL` (see [Ship Gate](qa-contract.md#featuresjson-ownership-and-ship-gate)).
- **`BLOCKED`:** Environment or QA harness failure (port conflict, missing local credentials, broken harness, stopped service) blocked live testing. State the exact prerequisite and command tried.
- **`INCONCLUSIVE`:** Missing baseline, noisy signal, or inconsistent environment invalidated comparison (common on quantitative claims).

Non-defect stops and human confirmations follow three budget rules:

- **No round burn:** `BLOCKED`, `INCONCLUSIVE`, and human `manual` or `Minor` `DEFERRED` confirmations do not consume the 3-round product-defect budget.
- **Environment or harness blocks:** Set `gates.qa_status: "blocked"` and `Gate Verdict: BLOCKED`, resolve the block first, and restart the QA round cleanly.
- **Human confirmation outcomes:** If the user confirms `manual` passes (even after Round 3) or approves deferring a `Minor` defect, record that evidence in `qa-report.md` and `features.json` without re-running unaffected cases. If `manual` observation fails or the user rejects deferring a `Minor` defect, file or keep `BUG<n>`, set `failed` before Round 3 (or `escalated` at Round 3), and route by root cause.

### `BUG<n>` IDs and Gate Impact

Assign sequential ASCII IDs (`BUG1`, `BUG2`, ...) and never reuse deleted or closed IDs. Use only three `BUG<n>` states (`OPEN`, `VERIFIED`, `DEFERRED`); trace fix commits in `verification.md` and record them in `BUG<n>` history when QA re-tests. Record full defect details using [qa-report-template.md](../assets/qa-report-template.md).

- **`Blocker` and `Major`:** Defects that break a required `C<k>` (`F<n>-AC<m>` or `F<n>-E<m>`), corrupt data, or block core journeys; always block `gates.qa_status: "passed"`. Never downgrade a required `C<k>` failure to `Minor` (fix it or trigger Level 4 sync to `product-design`).
- **`Minor`:** Non-contract cosmetic or exploratory polish that leaves every required `C<k>` passing; allows `gates.qa_status: "passed"` only after you record explicit user deferral in `qa-report.md`. Never self-defer.

### Defect Routing Rules

Route every open `BUG<n>` or QA harness failure by root cause without editing code:

- **Implementation defect:** If live behavior violates `product-design.md` (or `tech-design.md` when `spec_refs.product_design === "none"`), route to `implement-slice`. Require a permanent regression test and a `QA Round <r> Re-Verify Pass` in `change-review` before QA retries.
- **Spec gap or user-experience flaw:** If spec behavior is undefined, contradictory, or harmful, trigger Level 4 sync (`product-design` → `feature-tech-design` → `implement-slice` for code/tests and `verification.md` refresh → optional `e2e-suite` → `change-review` `QA Round <r> Re-Verify Pass`) before QA retries. Never invent or guess product behavior.
- **Broken or missing QA harness:** If end-to-end or QA harness assets are broken or missing, set `gates.qa_status: "blocked"` and route to `e2e-suite`. Require `implement-slice` to refresh `verification.md` on the committed harness fix and a `QA Round <r> Re-Verify Pass` in `change-review` before QA retries.
- **Missing testability hooks:** If application or spec testability hooks are missing, set `gates.qa_status: "blocked"` and route to `implement-slice` (or `feature-tech-design` → `implement-slice`) → optional `e2e-suite` → `implement-slice` `verification.md` refresh → `change-review` `QA Round <r> Re-Verify Pass` before QA retries.

### Round Limit and Hard Stop

Run at most **3 product-defect QA rounds** (`Round 1` to `Round 3`) for the active task:

- **Return-round entry:** Before starting Round 2 or Round 3, satisfy all [Entry Gates](qa-contract.md#entry-gates-and-primary-inputs) and inspect `git diff --name-only <prior_baseline>..<new_baseline>`.
- **Mandatory re-run scope:** Always re-run these items on `<new_baseline>` and bind their `qa_verified_at_commit` to `<new_baseline>`:
  - Every previously failed, `BLOCKED`, or `INCONCLUSIVE` case.
  - Every fixed `BUG<n>` (with before/after proof and a stability re-run).
  - Every case whose slice, shared dependency, schema, config, or fixture changed in `<prior_baseline>..<new_baseline>`.
  - Every `High`-risk case and affected regression flows.
- **Disjoint carry-forward:** Start from each case's recorded proof commit. Verify ancestry and zero relevant code, config, or fixture changes from that commit:
  - Diff `<proof_commit>..<new_baseline>` for `product-design.md`, `tech-design.md`, and immutable `features.json` case fields (including referenced rules and examples).
  - Clear stale case evidence and re-run if any referenced contract changed.
  - If evidence carries forward, retain its original proof commit and record the comparison in `qa-report.md`.
- **Gate commit update:** Bind `gates.qa_commit` to `<new_baseline>` when all cases pass or carry forward cleanly.
- **Round 3 hard stop:** If any `FAIL` case, open `Blocker` or `Major` defect, or user-rejected `Minor` deferral persists after Round 3, stop QA immediately and set `ESCALATED` (`gates.qa_status: "escalated"`, `gates.qa_commit: null`). If only `manual` confirmations or an unapproved `Minor` deferral decision remain on Round 3, pause in `awaiting_manual` until the user decides.
- **Escalation rule:** Escalate to the user to rethink the design or QA harness. Never auto-pass or downgrade defects.
