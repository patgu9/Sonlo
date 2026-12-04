# E2E Suite Maintenance Protocol

Apply this protocol with [Suite contract](suite-contract.md) to maintain an existing end-to-end (E2E) suite, harness, and feature map. Run it after `implement-slice` integrates slices and before `change-review` and `qa-verify`, during `qa-verify` harness blocks, or on standalone audits.

## Outcomes

End every maintenance run with one outcome:

- **`clean`:** Every mapped feature passes source and live inspection with zero drift. Produce no code changes or pull request.
- **`changed`:** Focused, live-proven E2E script, harness, or feature-map fixes are ready for review. Re-read every edited file before handoff.
- **`blocked`:** Coverage did not finish, or a proven fix could not land safely. State the exact blocker, unmet prerequisite, and command tried.

## Six-Step Maintenance Pass

The unit of rigor is the feature. Scope coverage to the run mode:
- **Active-task incremental pass:** Source-inspect and live-drive every feature affected by the task diff plus adjacent core smoke.
- **Standalone full audit:** Source-inspect and live-drive every mapped feature in the suite.

### Step 0: Locate Target Assets

Locate the repo's E2E test directory, harness lifecycle scripts (`launch`/`doctor`/`cleanup`), and verification feature map (`features/README.md` or project-local `verify-*` skill). If several suites exist, ask the user which suite to audit. If `features/README.md` or core lifecycle helpers are missing (even when an E2E folder exists), run [Bootstrap protocol](bootstrap-protocol.md) to add the missing assets and reuse existing specs.

### Step 1: Index Hygiene

Read `features/README.md` and list all sibling feature files and E2E spec files. Fix missing, extra, duplicate, or dead links so the index matches real files.

### Step 2: Parallel Source Wave

Launch **one read-only subagent per in-scope feature file** in parallel, batching waves at **`≤ 6` concurrent readers**. Never let child readers drive the app or edit files. Each reader inspects current source code and returns four items:

1. **Feature summary:** Current user-facing behavior from source.
2. **Source entry points:** Exact routes, commands, handlers, or interface components (`file:line`).
3. **Likely drift:** Concrete differences between source and the feature file or E2E spec (or `None`).
4. **Concise live recipe:** Minimal steps to drive the feature end-to-end.

### Step 3: Reconcile and Sweep Recent Churn

1. Collect every reader summary and merge overlapping live recipes into the fewest practical app states.
2. Verify cited drift directly; skip re-verifying clean source claims.
3. Inspect recent Git history for new user-facing routes, commands, or flows missing from the suite or map. Require a concrete source path before flagging a missing surface.

### Step 4: Live Pass with Three Invariants

Run a live pass even when source reads look clean. The coordinator owns all live driving and follows the harness launch model. Use one serial instance for servers or user interfaces, or one isolated session per drive for short-lived command-line binaries. Never drive an existing user instance; if concurrent isolation is unsupported, halt as `blocked`.

Hold three invariants throughout the live pass (applying the isolation and cleanup rules in [Suite contract](suite-contract.md#behavioral-e2e-test-standards)):

1. **Doctor before trust:** Run Doctor before the first drive, on every fresh session, and after any failed drive. Reset wedged state; fix harness drift within edit scope and retry once before halting `blocked`.
2. **Proof survival:** Confirm proof artifacts still exist at their declared paths after every intermediate or final cleanup.
3. **Zero orphan residue:** Clean failed-iteration residue by PID/session only and run final teardown after the last drive, including harness-fix re-proofs.

Follow two special live-pass rules:

- **Unreachable paths (`verified-unreachable`):** Record `verified-unreachable` only with the exact route tried and unmet prerequisite (auth, entitlement, operating system, or external state). Never report a skipped entry point as verified through another entry point. If the feature map omitted that prerequisite, fix the map as drift.
- **Flaky quarantine:** Only when the user explicitly requests and documents a quarantine, quarantine a flaky test.

### Step 5: Three-Way Triage

Classify every source or live discrepancy by root cause without editing production code:

| Discrepancy | Classification | Required Action |
| --- | --- | --- |
| Outdated or incomplete user-view description, entry point, or prerequisite | **Doc / Map drift** | Update the feature map file and index |
| Working app behavior that an E2E script or harness fails to drive | **Test / Harness gap** | Fix the E2E script or harness helper and re-drive live to prove it; never weaken assertions |
| App behavior violates expected product behavior | **Product regression** | Capture reproducible proof and route to `implement-slice` or `bugfix`; never edit app code or weaken tests |

### Step 6: Re-Read and Report

- For **`changed`**: Re-read every edited file and confirm zero production-code edits and zero unproven test edits. On active tasks, commit scoped E2E paths and return the commit SHA, harness runbook path, concrete E2E commands per `C<k>`, and raw live proof so `implement-slice` refreshes `verification.md` before `change-review`; on standalone audits, hand off directly for review.
- For **`clean`**: Leave the repo untouched. On active tasks, still return the verified `HEAD` commit SHA, harness runbook path, concrete E2E commands per `C<k>`, and raw live proof so `implement-slice` records `Post-e2e-suite Live Proof` in `verification.md` before `change-review`.
- For **`blocked`**: Leave the repo untouched. Report exact feature coverage, `verified-unreachable` prerequisites, confirmed regressions, and blockers.
- Store detailed run notes in a local scratch path outside Git (see [Suite contract](suite-contract.md#deliverable-layout-project-conventions-first)).
