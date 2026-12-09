# Run large and autonomous workstreams

Use this playbook for large cross-cutting tasks matching no narrower playbook, and for authorized unattended or multi-PR runs.

## Frame the run

Lock five parameters before inspecting or editing code:

- **Done predicate.** One falsifiable check proving completion.
- **Scope size.** Subsystems, files, and PR queue included.
- **Rigor level.** Required verification bar per unit.
- **Publication authority.** Default `local-only`. Use `publish-pr` only when the user explicitly requested remote PRs.
- **Merge authority.** Default `no-merge`. Enable `auto-merge` only for named queue items with explicit user merge authority (never auto-merge a PR marked for human review in `doc/<slug>/plan.md` without human approval).

A request to state a plan is not a go to run or merge. PRs outside the approved queue stop at merge-ready.

## Plan and log decisions

Split work into atomic, verifiable units ordered riskiest unknown first:

1. Open the decision log with [decision-log](../../decision-log/SKILL.md) (`decisions.tsv`, or `.audit/<slug>.tsv` for parallel efforts) and pass that resolved path to downstream handoffs.
2. Run [product-design](../../product-design/SKILL.md#when-to-run-and-status-values) in `unattended` mode only when its narrow triggers apply, tagging reversible choices `Assumed default (TBD)`. Otherwise settle reversible surfaces and Pre-ship outcome checks in `architect`.
3. Run [architect](../../architect/SKILL.md) before every `feature` unit and cross-boundary change. Escalate contested designs to [arena](../../arena/SKILL.md).
4. Assign disjoint file sets to parallel workstreams.
5. Branch independent PRs off trunk. Stack only when a PR depends on a lower PR. Restack upper agent-owned non-shared branches locally using [ship](../../ship/SKILL.md#transplant-a-stacked-branch), pushing only under `publish-pr` (never push under `local-only`).

## Execute and verify in parallel

Dispatch disjoint workstreams to parallel worktree workers under [agent-dispatch](../../agent-dispatch/SKILL.md):

- Enforce [tdd](../../tdd/SKILL.md) on every production edit, reverting changes that do not advance the Done predicate.
- Verify every unit with non-author verification through [verify](../../verify/SKILL.md).
- Never disable a check or bypass forge approval. Relax a repo-level gate only with verifier proof plus user approval (or pre-authorized run bounds countersigned in the decision log and flagged `Assumed default (TBD)` in the PR and report).
- Fix mid-run supporting blockers (broken checks, flaky verifiers, tooling failures) via `implementation` worktree workers under `tdd` and `verify`. Publish out-of-band PRs only under approved queue or explicit publication authority.
- Change approaches after repeated failures instead of repeating failed tweaks. Report a dead end if no viable path remains, and never relax the Done predicate.

## Monitor liveness with native events

Wait reactively using T3 tools (never shell `sleep` loops):

- Call `watch_pull_request` for PR wakes and route them to [pr-babysit](pr-babysit.md). If `watch_pull_request` is unavailable, report a blocked monitoring status and stop.
- On multi-hour runs, schedule periodic liveness audits with `schedule_task` (`freshSession` or `bindToCurrentThread`) and record every schedule ID for teardown.
- Answer workers paused on the main thread or approval gates. Cancel stalled workers with `task_cancel` and replace at most once.

## Land or hand back

Green CI alone never authorizes a merge.

| Publication and merge authority | Terminal action |
| --- | --- |
| `local-only` | Verify every unit locally via [verify](../../verify/SKILL.md) and stop with a verified local handoff. Never push or open PRs. |
| `publish-pr` + `no-merge` | Publish verified PRs via [ship](../../ship/SKILL.md). Leave PRs with unresolved `Assumed default (TBD)` as draft (`"draft awaiting confirmation"`). Stop when every PR is merge-ready or `"draft awaiting confirmation"`. |
| `publish-pr` + `auto-merge` | Fetch trunk, apply trunk rules below, and land cleared PRs via [ship](../../ship/SKILL.md). Hold `"draft awaiting confirmation"` PRs and PRs marked for human review in `doc/<slug>/plan.md`. |

Trunk rules during `auto-merge` prep:

- **Routine trunk moves.** Do not rebase blindly.
- **Untested intersections.** When conflicts, dual-side file edits, or changed CI rules apply, rebase and re-verify locally before pushing per [ship](../../ship/SKILL.md#transplant-a-stacked-branch).
- **Shared lockfile edits.** Run a frozen install on the merge result and verify changed packages resolve identically. Skip rebase if it passes. Otherwise rebase locally to repair, re-verify via [verify](../../verify/SKILL.md), push with `--force-with-lease=<branch>:<expected-remote-sha>`, and wait for fresh green CI.
- **Trunk caller drift.** Run patch checks on the merge result when trunk changed a caller or dependency.
- **Repeated collisions.** Hold and serialize colliding PRs if trunk forces a third rebase past merge prep.

## Terminal teardown and audit

On every terminal exit (completion, handback, or user stop): cancel active workers with `task_cancel`, call `unwatch_pull_request` for every watched PR, and disable or delete every recurring `schedule_task` created for this run. Run the cross-vendor audit in [decision-log](../../decision-log/SKILL.md) on the resolved log path, write a catch-up summary, and hand back control.
