---
name: verify
description: "Run the standalone mandatory post-coding verification gate before you declare work done or enter ship. This gate requires cleanup, TDD audit, real-execution proof, non-author sign-off, and optional adversarial review. Use /verify or follow mandatory routing from dev_mode."
disable-model-invocation: true
---

# Verify

Use `verify` as the standalone mandatory quality gate after every coding workflow. The required workflows are `feature`, `bug-fix`, `refactoring`, `perf-forensics`, and review fixes.

`verify` has no dependency on [the ship skill](../ship/SKILL.md). Local work with no PR still requires `verify`.

The implementation author never signs off alone. Compilation, type checks, lint, mocked tests, and green CI never replace real-execution proof. Follow the six steps below in order before you report a verdict.

## Clean code and comments

Clean the full diff before you audit tests. Route every code cleanup, workaround root-cause fix, suppression fix, constraint guard, and surprise refactor through an `implementation` worktree worker under [the agent-dispatch skill](../agent-dispatch/SKILL.md) and [the tdd skill](../tdd/SKILL.md). Integrate those reviewed commits to `HEAD` before you run independent verification:

- Remove AI slop, unused compatibility paths, speculative defensive branches, dead code, and unrelated edits.
- Delete narration, banners, commented-out code, and excuse comments.

Run the comment cleanup pass after you commit `HEAD` with a fresh non-author reviewer. Dispatch that reviewer with `delegate_task` through [the agent-dispatch skill](../agent-dispatch/SKILL.md), with `role: "review"` and `isolation: "worktree"`. Let the reviewer delete invalid comments and flag workaround symbols, and forbid edits to application logic. Inspect the reviewer diff in the main thread, integrate accepted comment deletions to `HEAD`, reject out-of-scope edits, and route each flagged workaround to an `implementation` worktree worker to fix at its root cause without symptom guards.

Keep only these five comment types in the diff:

- Legal or license headers.
- Public API doc contracts.
- Verified constraints forced by an external dependency, platform, vendor, or protocol that you cannot change.
- `prettier-ignore` and lint suppressions for faulty, pedantic, or style-only rules.
- Issue or RFC links for a constraint that code cannot express.

Inspect every `eslint-disable`, `@ts-ignore`, `@ts-expect-error`, and similar suppression in the diff. Look up the suppressed rule. When that rule catches bugs or protects correctness or safety, route the change to an `implementation` worktree worker to delete the suppression and fix the root cause under [the tdd skill](../tdd/SKILL.md).

Treat comments with `IMPORTANT`, `do not remove`, `too risky`, or long justifications as suspect claims. Read nearby code, trace the symbol, and run [the why skill](../why/SKILL.md) to check whether the constraint holds today. Handle each claimed constraint or code surprise with these rules:

- Keep the comment only when you prove it documents an external behavior that you cannot change.
- Encode a verified constraint in code you own through an `implementation` worktree worker with the cheapest in-scope type, runtime check, lint rule, or test, and delete the comment once that guard exists. If the guard is out of scope or unapproved, delete the comment and report the constraint open.
- Refactor code you own through an `implementation` worktree worker when a comment explains a surprise, then delete the comment.
- Delete any comment that stays doubtful after your check. Never polish a bad comment into a shorter excuse.

## Audit TDD compliance

Inspect `git log -p` and the test output against [the tdd skill](../tdd/SKILL.md). Confirm that the commit history and tests meet these requirements:

- A Red test failed before the Green implementation existed.
- Test assertions check observable behavior without brittle mocks or weakened checks.
- Every applicable `SC<n>`, `F<n>-AC<m>`, and `F<n>-E<m>` case has test coverage.
- The diff never disables or soft-fails a check. Any loosened repo-level gate, such as a raised budget or an allowlist entry, has verifier proof plus explicit user approval, or stays within pre-authorized run bounds and is flagged in the report and PR as `Assumed default (TBD)`.

## Produce real-execution proof

Verify the actual written state, output, or diff directly. Reject proxies such as file timestamps, cached output, and self-reports. When a check passes too easily or fails unexpectedly, inspect the check itself before you trust its result. If you can script a repeatable check, prefer that script over a one-time manual look. Treat any inconclusive run or mismatched channel as `FAIL`.

Produce real-execution proof for each applicable change type:

- For a feature or UI change, run the real app, CLI, or API end to end. Check persisted side effects. Verify every applicable `SC<n>` and `F<n>-E<m>` case. When a repo-local `verify-<app>` skill from [the verify-infra skill](../verify-infra/SKILL.md) exists, use that skill. When the user requests browser verification, use T3 `preview_*` tools.
- For a bug fix, paste raw fail-then-pass output from the same real channel where the bug occurred.
- For refactoring, run an old-versus-new output equivalence check and confirm lower reader load.
- For a performance change, complete the 7-question audit in [the benchmark-checklist skill](../benchmark-checklist/SKILL.md).

## Run independent verification

Run full independent verification once at the code-ready head after cleanup and local checks pass. Compute the diff identity as `git diff <merge-base>..<head> | git patch-id --stable`, and match later re-verification depth to the update:

- Rerun full verification for new behavior, a redesign, or a large diff.
- Carry the prior verdict forward after a clean rebase whose `git patch-id` matches, and still require fresh green CI on the new head before shipping.
- Run a single verifier at the new head after a rebase whose `git patch-id` changed, a merge-conflict resolution, or a minor code fix.
- For a doc-only or wording-only edit that leaves production code unchanged, skip full live re-verification and run a single review check on the edited lines.

Dispatch a fresh non-author worker with `delegate_task` through [the agent-dispatch skill](../agent-dispatch/SKILL.md). Pass `role: "test"` and `isolation: "worktree"` when the verifier runs live builds, tests, or reproduction scripts, and pass `role: "review"` and `isolation: "shared"` for a read-only diff review. When available, pick a model from a vendor family distinct from the implementation author.

Require the verifier to complete four tasks:

1. Rerun all required checks at the current head.
2. Audit TDD test quality against the diff and acceptance criteria.
3. Run live behavior proof against the diff and acceptance criteria.
4. Return `PASS`, `PASS+NOTES`, or `FAIL` with exact command receipts and the `git diff <merge-base>..<head> | git patch-id --stable` value.

Audit the verifier receipts before you accept `PASS` or `PASS+NOTES`. Never trust a bare summary or self-report. Confirm that the receipts show the head SHA, passing checks, and live behavior proof. A verdict is not clean without live proof and audited receipts.

Block only on a defect that you can prove at this head. Valid blockers are a real user bug, a failed check, missing TDD proof, or a doc line that this change made wrong. A pre-existing bug in the base branch or a lower stacked PR does not block unless this change copies that bug or newly reaches it. Record any non-blocking finding or unrelated base bug in one line as follow-up work.

## Escalate high-risk changes

When a change has design or integration risk, run extra review before you accept the verdict:

- For contested designs, high-risk changes, or cross-layer edits, run [the interrogate skill](../interrogate/SKILL.md).
- When downstream breakage risk exists, also run [the blast-radius skill](../blast-radius/SKILL.md).

## Record the verdict and hand off

Handle the verifier verdict with these rules:

- On `FAIL`, report the exact receipts that failed. Route the work back to implementation through [the tdd skill](../tdd/SKILL.md), and run `verify` again after the fix.
- On `PASS` or `PASS+NOTES`, record the verified commit SHA, the `git diff <merge-base>..<head> | git patch-id --stable` value, verifier model, and audited proof receipts.

After `PASS` or `PASS+NOTES`, choose the next step:

- When the user requests delivery, hand off to [the ship skill](../ship/SKILL.md).
- For local work with no PR, finish after you record the receipts.
