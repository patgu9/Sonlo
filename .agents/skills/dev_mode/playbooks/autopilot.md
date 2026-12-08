# Run large and autonomous workstreams

Use this playbook for large cross-cutting tasks that match no narrower playbook, and for authorized unattended or multi-PR runs.

## Frame the run

Before you inspect or edit repository code, lock four parameters.

- **Done predicate.** Define one falsifiable check that proves the task is complete.
- **Scope size.** Bound the subsystems, files, and PR queue included in the run.
- **Rigor level.** State the verification bar required for each unit before the unit counts as done.
- **Merge authority.** Default to `no-merge` so every PR stops once the PR is verified and merge-ready. Enable `auto-merge` only when the user grants explicit merge authority for named queue items.

A request to state the plan is not a go to run or merge. PRs outside the approved queue stop at merge-ready.

## Plan and log decisions

Split the task into atomic, verifiable units ordered with the riskiest unknown first.

1. Open `decisions.tsv` with [the decision-log skill](../../decision-log/SKILL.md) to record major choices, unit results, and gate exceptions.
2. When user-visible flows or external contracts are unsettled, run [the product-design skill](../../product-design/SKILL.md) in `unattended` mode and tag reversible open items as `Assumed default (TBD)`.
3. Run [the architect skill](../../architect/SKILL.md) before every `feature` unit and every cross-boundary change. Escalate large, contested, or irreversible designs to [the arena skill](../../arena/SKILL.md).
4. Assign disjoint file sets to separate workstreams so parallel workers do not collide.
5. Run independent PRs off trunk so each PR lands on its own. Stack a PR on another PR only when the new PR builds on the lower PR. Restack upper PRs whenever the lower PR updates.

## Execute and verify in parallel

Dispatch disjoint workstreams to parallel `worktree` workers with [the agent-dispatch skill](../../agent-dispatch/SKILL.md).

- Enforce [the tdd skill](../../tdd/SKILL.md) on every production code edit. Revert any change that does not advance the Done predicate.
- Verify every unit and PR with an independent, non-author verifier through [the verify skill](../../verify/SKILL.md).
- Never disable a check or bypass a forge-enforced approval. Relax a repo-level verification gate only with verifier proof plus explicit user approval, or within pre-authorized bounds from the run frame. Countersign the exception in `decisions.tsv` and flag any unattended relaxation as `Assumed default (TBD)` in the PR and final report.
- Resolve mid-run supporting blockers instead of leaving reversible work for the user, including broken checks, flaky verifiers, and related tooling failures. Delegate each code fix to an `implementation` worktree worker under [the agent-dispatch skill](../../agent-dispatch/SKILL.md), [the tdd skill](../../tdd/SKILL.md), and [the verify skill](../../verify/SKILL.md), and publish each out-of-band fix in its own PR.
- A plateau is not a stop. Pivot your approach instead of repeating failed attempts. Report a genuine dead end when no viable path remains. Never relax the Done predicate to declare victory.

## Monitor liveness with native events

Never use shell `sleep` loops to wait on workers or checks. Track progress with native T3 Code tools.

- Call `watch_pull_request` to wake on PR check, conflict, and review events, and handle review and CI wakes through [the PR babysit playbook](pr-babysit.md).
- On multi-hour runs, schedule periodic liveness audits with `schedule_task` and set `freshSession` or `bindToCurrentThread`.
- Judge worker health by observable outputs such as commits, changed files, and log updates.
- A worker waiting on the main thread or paused on an explicit approval gate is not stuck. Answer that worker instead of replacing it.
- When a worker stalls with no new output, cancel it with `task_cancel` and replace it at most once.

## Land or hand back

Close the run under the active merge authority. Green CI alone never authorizes a merge.

- **Under `no-merge`.** Publish each verified PR through [the ship skill](../../ship/SKILL.md). Open draft PRs when unresolved `Assumed default (TBD)` decisions remain. Stop once every PR is verified and merge-ready. Call `unwatch_pull_request` before you hand back control, and push no further commits without user approval.
- **Under `auto-merge`.** Fetch trunk right before merge, apply the trunk rules below, and publish and land cleared PRs through [the ship skill](../../ship/SKILL.md).

Apply these trunk rules during `auto-merge` prep.

- **Routine trunk moves.** Do not rebase blindly on every trunk move.
- **Untested intersections.** Rebase and wait for CI when a conflict, a file changed on both sides, or changed CI check rules apply.
- **Shared lockfile edits.** When both sides edited a lockfile, run a frozen install on the merge result and verify that changed packages resolve as on the PR head. Skip the rebase when that check passes, and rebase to repair the lockfile when the check fails.
- **Trunk caller drift.** When trunk changed a caller or dependency of the patch, run the patch checks on the merge result before merge.
- **Repeated collisions.** When trunk forces a third rebase past merge prep, hold the PR and serialize the colliding PRs.

After the PRs land or stop, run a cross-vendor audit with [the decision-log skill](../../decision-log/SKILL.md). Write a concise catch-up summary for the user. When the user requests a stop, halt new work and cancel active workers with `task_cancel`. Report the current state and hand back control.
