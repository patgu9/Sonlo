---
name: verify
description: "Run the mandatory post-coding verification gate before declaring work done or entering ship: scope audit, code hygiene, TDD audit, real-execution and formal proof, single or swarm non-author verification, and blast-radius checks. Use /verify or route from pangu."
disable-model-invocation: true
---

# Verify

Run `verify` after every coding workflow (`feature`, `bug-fix`, `refactoring`, `perf-forensics`, and review fixes), with or without a PR. The implementation author never signs off alone. Compilation, type checks, lint, mocked tests, and green CI never replace real-execution proof.

Follow these six steps in order.

## Step 1. Audit scope, clean code, and map impact

1. **Audit scope first.** Check `git status` and `git diff --stat <merge-base>..<head>` against settled `architect` file scope (or agreed task scope and kickoff bounds when `architect` was skipped). Exclude unrelated edits by default. Revert only edits confirmed to belong to the current agent run, preserving unrelated user files, hunks, and staging. Split unapproved cross-module edits into a separate task or PR.
2. **Doc-only fast path.** When a change edits only unbundled documentation (Markdown not consumed by build or runtime, leaving code, tests, scripts, and lint config untouched), skip to Step 4. Run one read-only non-author review at the exact head.
3. **Run code hygiene.** Run [the code-hygiene skill](../code-hygiene/SKILL.md) and integrate accepted commits to `HEAD` **before** Step 4 pins `HEAD`. Step 1 owns active cleanup (Pass 1/2 deletions and root-cause fixes for `MUST KILL` suppressions or workarounds)—never skip or fold it into a read-only Step 4 review lane. Skip this only if `verify` was invoked directly from standalone `/code-hygiene` that already returned `CLEAN` at the exact same `HEAD`. Stop immediately on `code-hygiene: FAIL` (route to [tdd](../tdd/SKILL.md)) or `BLOCKED` (report the blocker). Never edit code in the main thread.
4. **Map cross-module impact.** Whenever the diff crosses module boundaries or touches shared helpers, public types, wire formats, schemas, or configs, run [the blast-radius skill](../blast-radius/SKILL.md) to prove the main safety fact at Level 4 or 5 before Steps 3 and 4—never reduce it to a one-line caller check inside Step 4. Feed every confirmed affected downstream module and `verify-<app>/features/` entry into Steps 3 and 4.

## Step 2. Audit TDD compliance

Inspect `git log -p` and test output against [the tdd skill](../tdd/SKILL.md):

- Commit ordering and proof match the change-type table in [tdd](../tdd/SKILL.md#proof-by-change-type).
- Assertions check observable behavior through public interfaces—never asserting private helpers, using brittle mocks, weakening existing checks, or adding lint suppressions on production code to match a Red test signature.
- Tests cover every applicable `F<n>-AC<m>`, `F<n>-E<m>`, and `Pre-ship` `SC<n>` (including legacy `SC<n>` rows without a `Check window`), or the `architect` Pre-ship outcome checks when `product-design` was skipped. For `Post-launch` `SC<n>` metrics, verify only in-scope telemetry hooks.
- No check is disabled or soft-failed. Any loosened repo gate (raised budget or allowlist entry) requires verifier proof plus user approval, or pre-authorized run bounds flagged `Assumed default (TBD)` in the report and PR.

## Step 3. Produce real-execution and formal proof

Verify actual written state, output, or diffs directly. Treat any inconclusive run, mismatched channel, or missing critical dependency on the primary path as `FAIL` or `BLOCKED`, never `PASS+NOTES`. Initialization or non-zero-output smoke tests never substitute for proving the change's core user-facing goal. Never hand an automatable core-goal check to the human as `PASS+NOTES`; if a check is genuinely physically or subjectively unautomatable (e.g., human room-acoustic perception), prove every automatable proxy and explicitly state the unverified subjective boundary.

- **Feature or UI.** Run the real app, CLI, or API end to end and check persisted side effects for every `Pre-ship` `SC<n>` (including legacy unclassified rows), `F<n>-E<m>`, and in-scope `Post-launch` telemetry hook—or the `architect` Pre-ship outcome checks when `product-design` was skipped. E2E driver priority: repo-local `verify-<app>` from [verify-infra](../verify-infra/SKILL.md), then the repo E2E suite, then a repeatable real-channel script. Use T3 `preview_*` tools when the user requests browser work.
- **Bug fix.** Paste raw fail-then-pass output from the same real channel where the bug occurred.
- **Refactoring.** Run an old-versus-new output equivalence check and confirm lower reader load.
- **Performance.** Complete the 7-question audit in [benchmark-checklist](../benchmark-checklist/SKILL.md).
- **Formal invariants.** For concurrency, retries, state machines, parsers, or unsafe invariants covered by a repo-local `verify-formal-<area>` skill, run it and confirm its sync commit matches current code. Complete any [verify-formal](../verify-formal/SKILL.md) Mode 1 or Mode 2 updates **before** Step 4 pins `HEAD` (either allow formal files in scope, or keep maintenance on a separate branch or PR).

## Step 4. Run independent verification

Compute the whitespace-sensitive diff identity with `git diff <merge-base>..<head> | git patch-id --verbatim` and bind receipts to `<head>`, `<merge-base>`, and changed symbols and hunk context.

### Re-verification depth

| Change since last verdict | Required verification |
| --- | --- |
| New behavior, redesign, or large diff | Full verification at the new head. |
| Clean rebase with matching `--verbatim` `git patch-id`, unchanged symbol and hunk meaning, and unchanged base callers, schemas, and dependencies | Carry prior verdict forward locally before push. Require fresh green CI on the pushed SHA before merging. |
| Clean rebase where base callers or hunk mapping are ambiguous | Recheck affected behavior on the rebased head. |
| Non-clean rebase, conflict resolution, test, script, or lint-config edit, or minor code fix | Single non-author verifier at the new head. |
| Unbundled doc-only edit (Markdown not consumed by build or runtime) | Single read-only review on the edited lines at the exact head. |
| Wording-only edit inside a file consumed by build or runtime | Deterministic build-output equality (reporting noise kinds and files) plus one read-only review. Rerun any live lane that lacks deterministic build output. |

### Verifier topology and tasks

Dispatch fresh non-author workers through `delegate_task` under [agent-dispatch](../agent-dispatch/SKILL.md), preferring a vendor family distinct from the implementation author:

- **Single verifier.** Localized change in one module and channel (`role: "test"`, `isolation: "worktree"` for live or compiled probe runs, or `role: "review"`, `isolation: "shared"` for strictly read-only reviews on a clean tree).
- **Parallel verification swarm.** Fan out 2 to 6 async workers when work spans multiple `verify-<app>/features/` entries, crosses module boundaries, touches shared contracts, exercises multiple channels, or needs broad regression or fuzzing coverage. Partition into disjoint lanes with explicit evidence contracts and **deduplicated execution**: assign full offline lint/unit/integration suites to **one** worktree execution lane rather than repeating identical offline runs across the main thread, read-only audit lanes, and live lanes. Keep `isolation: "shared"` review lanes strictly read-only (no repo builds or edits; any lane compiling or executing throwaway probes uses `isolation: "worktree"` or self-cleaned `/tmp` probes leaving the repo untouched).

Include `<base_sha>..<head_sha>`, `--verbatim` `git patch-id`, assigned slice, required evidence type, and pass predicates in every brief. Instruct workers to report every defect they can prove.

Across the verifier or swarm lanes, require:

1. Rerunning all required unit, integration, and E2E suites for affected downstream modules (assigned once to an execution lane in a swarm).
2. Auditing TDD commit ordering, public-interface test quality, and absence of test-induced lint suppressions.
3. Running live end-to-end proof on assigned live lanes (and formal checks when covered). Read-only audit and doc-only lanes return review receipts instead of live execution proof.
4. Independently auditing change scope, Step 1 `code-hygiene` and `blast-radius` outcomes, and structural elegance against settled [architect](../architect/SKILL.md) contracts (this audit verifies Step 1 rather than replacing it).
5. Returning one worker status (`PASS`, `ISSUES`, or `BLOCKED`) with exact command or review receipts, head SHA, base SHA, and `--verbatim` `git patch-id`.

Audit every receipt in the main thread. Drop any result missing commit SHAs, `--verbatim` `git patch-id`, or assigned evidence, and respawn once. After a second miss, record the gap and treat that slice as `BLOCKED`.

## Step 5. Escalate high-risk and specialist checks

Run specialist checks before computing the final verdict when triggered:

- **Contested, high-risk, or cross-layer designs.** Run [the interrogate skill](../interrogate/SKILL.md).
- **Late-discovered high-stakes invariants.** When Step 4 uncovers uncovered concurrency, retry, state-machine, parser, or unsafe risks, run [the verify-formal skill](../verify-formal/SKILL.md). Keep new formal files on a separate branch or follow-up PR, or re-run affected Step 4 checks and recompute `--verbatim` `git patch-id` if committed onto `HEAD`.

## Step 6. Record the verdict and hand off

Reduce all applicable results once, after Steps 1 through 5 finish. **Enforce gate applicability:** for every conditional gate below (`code-hygiene`, `blast-radius`, `interrogate`, `verify-formal`, `benchmark-checklist`), explicitly record either `RAN (<status & receipt>)` or `EXEMPT (<exact matched exemption>)`. If a gate's trigger condition matched and it was skipped without a valid exemption, treat that gate as `BLOCKED`, never clean.

Apply one base-attribution rule across every lane and specialist: block only on defects this change introduced, copied, or newly reached. Record pre-existing unreached base bugs in one line as follow-up work.

| Source | `FAIL` when | `BLOCKED` when | Clean when |
| --- | --- | --- | --- |
| Step 4 lane | `ISSUES` | `BLOCKED` or missing receipts | Audited `PASS` with lane evidence |
| `code-hygiene` (mandatory unless doc-only or standalone `CLEAN` at exact `HEAD`) | `FAIL`, or avoidable lint suppression / hygiene defect introduced by this diff | `BLOCKED`, or triggered and skipped | `CLEAN`, or valid `EXEMPT` |
| `blast-radius` (mandatory on cross-module / shared-contract diffs) | Downstream breakage proven | Main safety fact `unproven`, or triggered and skipped | Safety fact proven at Level 4/5, or valid `EXEMPT` |
| `verify-formal` (when covered or triggered) | `property: bug` attributed to this change | `property: blocked`, `sync: blocked`, or triggered and skipped | `sync` is `in sync` or `updated` and `property: pass` (or only pre-existing unreached base `bug`), or valid `EXEMPT` |
| `interrogate` (when escalated in Step 5) | Verified finding attributed to this change | Zero completing adversaries, zero audited probe receipts, or triggered and skipped | At least one audited probe receipt and zero findings attributed to this change, or valid `EXEMPT` |
| `benchmark-checklist` (when perf-scoped) | `slower`, missed speedup target, or `no measurable difference` when speedup required | `inconclusive`, or triggered and skipped | Target met (`faster` meeting target, or `no measurable difference` when preserving latency), or valid `EXEMPT` |

Precedence: any `FAIL` yields overall `FAIL` (report any `BLOCKED` slices too, and fix proven defects first). Otherwise any `BLOCKED` yields overall `BLOCKED`. Otherwise return `PASS`, or `PASS+NOTES` when non-blocking follow-ups, explicit unautomatable subjective boundaries, or pre-existing unreached base bugs remain. **Never use `PASS+NOTES`** to waive an avoidable lint suppression or `code-hygiene` defect introduced by this diff, or to defer an automatable core-goal check to the human.

Handle the final verdict:

- **`FAIL`.** Report failed receipts, route back to implementation via [tdd](../tdd/SKILL.md), and re-run `verify` after the fix.
- **`BLOCKED`.** Stop without entering `tdd` or `ship`. Report the exact missing dependency, environment failure, skipped mandatory gate, or slice gap.
- **`PASS` or `PASS+NOTES`.** Record verified commit SHA, base SHA, `--verbatim` `git patch-id`, gate applicability (`RAN` / `EXEMPT`), verifier models, and audited receipts. Prune this task's confirmed `safe` integrated worker worktrees and temporary branches via [worktree-cleanup](../pangu/playbooks/worktree-cleanup.md) before handback. Hand off to [ship](../ship/SKILL.md) when delivery is requested, or finish for local work.
