---
name: ship
description: "Create standalone PRs and land verified stacks after verify passes, with atomic commits, brief PR descriptions, patch-integrity checks, and bottom-up merge confirmation. Use /ship or route from pangu."
disable-model-invocation: true
---

# Ship

Deliver verified changes as ready PRs and land authorized stacks bottom-up. Run `/ship` directly or from `pangu` after [the verify skill](../verify/SKILL.md) passes.

## Entry and merge gates

- Require a non-author `PASS` or `PASS+NOTES` verdict from [the verify skill](../verify/SKILL.md) for every PR. Never accept green CI or bot approval in its place.
- Never merge any PR without explicit user authorization.
- Only the main thread calls `watch_pull_request` and `unwatch_pull_request`. Workers never do. Call `unwatch_pull_request` for every watched PR before handing back on any stop, pause, mismatch, stall, or ceiling.

## Shape atomic commits

Prepare a clean commit history on the PR's target base branch (trunk, or the parent PR's branch in a stack), excluding unrelated work:

- Order Red failing tests before Green fixes for behavior additions and bug fixes.
- Commit code subtraction before reshape commits.
- Commit the benchmark baseline before optimization commits.

## Verify patch integrity

After shaping commits and right before `pull_request_create` or push, verify locally that the head matches the audited receipt from [the verify skill](../verify/SKILL.md#re-verification-depth). Check `--verbatim` `git patch-id`, tested base SHA, symbol and hunk context, and commit order:

- Route back to [verify](../verify/SKILL.md) if production code, tests, scripts, or lint config changed, or if a rebase altered hunk meaning or affected base callers.
- Carry a verdict forward only under the matching row of [verify](../verify/SKILL.md#re-verification-depth). For build-equality carry-forward on wording edits in built files, report each noise kind (differences between two builds of the verdict SHA, or embedded SHAs) and affected files.
- Run local patch-integrity checks before pushing, then require fresh green CI on the pushed SHA before declaring merge readiness or merging.

## Open or promote a PR

Use T3 Code PR tools to publish and describe the PR:

- Create and link a new PR with `pull_request_create`. After pushing to an existing PR, call `link_pull_request` (or `link_pull_requests` for a stack). Set a stacked PR's base branch to its parent PR's branch.
- Open ready (`draft: false`) by default. Open a draft when the user or kickoff requests one, or when an unattended run has unresolved `Assumed default (TBD)` decisions (list them at the top of the PR body).
- To promote an existing draft PR after gates clear, read it first and call `pull_request_update` with `ready: true`. Never rely on `pull_request_create` to clear draft status on an existing PR.
- Format the PR title as `type(scope): subject`, naming a real carrying symbol when one exists.
- Keep the PR body under 40 lines, cleaned with [technical-writing](../technical-writing/SKILL.md) and [unslop](../unslop/SKILL.md). Use only non-empty `##` headings in exact order: `Why`, `What changed`, `Scope`, `Tradeoffs`, `Blast radius`, `Verification`. Include only rejected alternatives a reviewer would ask about under `Tradeoffs`. Link long logs, traces, or tables instead of pasting them.

PR creation does not start babysitting. Route monitoring requests to [the PR babysit playbook](../pangu/playbooks/pr-babysit.md).

## Transplant a stacked branch

Use this procedure whenever a lower PR merges or updates and an upper branch must restack:

1. Confirm `autoMergeEnabled` is false and the upper PR is not queued (check merge-queue state via forge CLI or API when merge queues are active).
2. Retarget the upper PR to trunk when its parent merged. Because `pull_request_update` has no base-branch field, use the forge CLI (such as `gh pr edit <number> --base <trunk>`) when no native retarget tool exists.
3. Transplant only the upper PR's commits locally onto updated trunk with `git rebase --onto <trunk> <old-parent-tip> <upper-branch>`.
4. Run local patch-integrity checks per [verify](../verify/SKILL.md#re-verification-depth) **before** pushing. If the verdict does not survive locally, stop, unwatch watched PRs, and route back to [verify](../verify/SKILL.md).
5. Check whether `<upper-branch>` is shared. Pause for explicit user approval before force-pushing any shared branch per [pangu](../pangu/SKILL.md). Push non-shared or approved branches with `--force-with-lease=<upper-branch>:<expected-remote-sha>` and wait for fresh green CI.

## Land verified PR stacks bottom-up

Land PRs only with explicit merge authorization. Never arm open-ended auto-merge that can land unverified later pushes. Arm auto-merge only when the forge enforces a commit-bound verification check on every pushed head. Leave every branch and base untouched while a merge runs, and treat an automatic base move to trunk after a parent merges as expected.

1. Walk up from the lowest unmerged PR. Stop at the first PR lacking a valid `PASS` or `PASS+NOTES` verdict, or marked for human review in `doc/<slug>/plan.md` without human approval. That prefix is the landing run, and its top PR is the ceiling. Record each PR's `headSha` before merging as the old parent boundary.
2. Call `pull_request_read` immediately before merging to verify `headSha == expectedHeadSha`, `baseBranch == trunk`, `autoMergeEnabled`, required approvals, and checks. When merge queues are enabled, also check merge-queue state via forge CLI or API and stop if required queue evidence is unavailable. If anything mismatches, unwatch and stop.
3. Merge the lowest unmerged PR with `pull_request_merge`, `expectedHeadSha`, and squash merge or the repository default, using host protection for both head and target base wherever supported.
4. If the merge waits on checks or a queue, monitor with `watch_pull_request` (if unavailable, report a blocked monitoring status and stop rather than polling). Confirm `headSha` and `baseBranch` still match before completing any merge.
5. Call `pull_request_read` to confirm `state` is merged with trunk as `baseBranch` (fetch a merge timestamp via host API only if requested). A queued, auto-merge-armed, or parent-merged PR is not landed.
6. If that PR was the ceiling, unwatch watched PRs and stop. Otherwise transplant and recheck the next PR using *Transplant a stacked branch*, then repeat from step 2.

If a verified PR sits above an unverified PR and neither holds nor needs the lower PR's code, you may transplant it onto trunk and get a fresh [verify](../verify/SKILL.md) verdict before landing.

## Report the outcome

Include:

- **PR links.** Full URL for every PR opened, updated, or checked.
- **Commit summary.** Atomic commits in the PR or stack.
- **Verdicts and patch-id checks.** Verdict, verifier, `--verbatim` `git patch-id`, base SHA, fresh versus carried-forward status, and any build-equality noise kinds and files.
- **Landed PRs.** Verified run, ceiling, and each landed PR's remote `state` and `baseBranch` confirmation against trunk.
- **Open work.** Remaining open PRs, PRs above the ceiling, and what the next gap needs.
