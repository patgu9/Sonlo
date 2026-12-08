---
name: ship
description: "Create standalone PRs and land verified stacks after verify passes, with atomic commits, brief PR descriptions, git patch-id checks, and bottom-up merge confirmation. Use for /ship or when dev_mode routes here."
disable-model-invocation: true
---

# Ship

Deliver verified changes as ready PRs. When the user authorizes a merge, land verified PR stacks bottom-up.

This standalone delivery skill stays separate from [the verify skill](../verify/SKILL.md). Run `/ship` directly or when `dev_mode` routes here after verification passes.

## Enforce entry and merge gates

Check these gates before you run any delivery command.

- Before you enter `ship`, require a non-author `PASS` or `PASS+NOTES` verdict from [the verify skill](../verify/SKILL.md) for each PR.
- Do not accept green CI or bot approval in place of a verdict from [the verify skill](../verify/SKILL.md).
- Never merge any PR without explicit user authorization.

## Verify patch integrity

Compute `git diff <merge-base>..<head> | git patch-id --stable` for the current head and compare it with the verified `git patch-id` recorded by [the verify skill](../verify/SKILL.md). Then follow the matching rule below.

- If production code changed since verification, including a non-clean rebase or conflict resolution that changed `git patch-id`, stop and route back to [the verify skill](../verify/SKILL.md) for a single-verifier re-check or full verification.
- When a clean rebase changed only the commit SHA and `git patch-id` matches, carry the prior verdict forward.
- When `git patch-id` differs only in tests, docs, wording, or lint config, compare the build output at both SHAs. If the build output matches apart from noise, carry that lane's verdict forward.
- When you carry a verdict forward through build equality, report each noise kind and its files. Noise is a difference that also appears between two builds of the verdict SHA, or an embedded commit SHA.
- If a verification lane has no deterministic build output, such as a dev server, do not carry its verdict forward. Rerun that lane and re-verify any other lane that drifted.

Even when a prior verdict carries forward, wait for fresh green CI on the new head. When tests, docs, wording, or lint config changed since verification, run a single review check on those edited lines too.

## Shape atomic commits

Prepare a clean commit history before you push or open a PR.

- Work from a clean branch or worktree based on trunk, and exclude unrelated work.
- Rebase into small, landable commits that each end in a verifiable state, and check each unit before the next.
- Put a red failing test commit before its green fix commit.
- Commit code subtraction before any reshape commit.
- Commit the baseline before the treatment.

## Open a ready PR

Use T3 Code native PR tools to publish the branch and write a brief description.

- Create and link a new PR with `pull_request_create`. When you push to an existing PR, call `link_pull_request`, or call `link_pull_requests` for a multi-PR stack.
- For a follow-up PR in a stack, set its base branch to the parent PR's branch.
- Open the PR ready with `draft: false` by default. Open a draft PR only when an unattended run still has unresolved `Assumed default (TBD)` decisions. List those decisions at the top of the PR body.
- Format the PR title as `type(scope): subject`, and name a real symbol when one carries the change.
- Keep the PR body under 40 lines. Clean the text with [the technical-writing skill](../technical-writing/SKILL.md) and [the unslop skill](../unslop/SKILL.md).
- Use only non-empty `##` headings in this exact order: `Why`, `What changed`, `Scope`, `Tradeoffs`, `Blast radius`, and `Verification`. In `Tradeoffs`, include only rejected alternatives that a reviewer would otherwise ask about.
- Put long logs, traces, or tables in a file or PR comment, and link them from the PR body.

PR creation does not start PR babysitting. When the user asks you to monitor or drive PR checks, route to [the PR babysit playbook](../dev_mode/playbooks/pr-babysit.md).

## Land verified PR stacks bottom-up

Land PRs only when the user explicitly authorizes a merge. Follow these rules throughout a landing run.

- Arm auto-merge only on a PR whose verdict covers its exact current head. Auto-merge lands whatever head becomes ready.
- Leave every branch and base untouched while a merge runs. Make no branch or base edit except when you retarget and rebase the next PR after its parent lands.
- Treat an automatic base move to trunk after a parent merges as expected, not as damage to repair.
- If a merge stalls, diagnose why before you edit any branch or base.
- If a verified PR sits above an unverified PR, do not land it yet. When that PR's branch neither holds nor needs the lower PR's code, you may rebase that branch onto trunk instead. Get a fresh verdict from [the verify skill](../verify/SKILL.md) first, because trunk lacks the lower PR's code.

Land one PR at a time from the bottom with these steps.

1. Walk up from the lowest unmerged PR. Stop at the first PR without a valid `PASS` or `PASS+NOTES` verdict under the patch-integrity rules. That contiguous verified prefix is the landing run, and its top PR is the ceiling.
2. Merge the lowest unmerged PR in the landing run with `pull_request_merge`, `expectedHeadSha`, and squash merge or the repository default.
3. If the merge waits on checks or a merge queue, monitor the active PR with `watch_pull_request` and `until: "merged"`.
4. Call `pull_request_read` to read back `state`, `mergedAt`, and `baseRefName` from the remote PR. Confirm that the PR is merged with trunk as `baseRefName`. A PR that is queued, armed for auto-merge, or merged into its parent branch is not landed.
5. If that PR was the ceiling, call `unwatch_pull_request` for any watched PR and stop. To extend the run above the ceiling, get fresh verdicts from [the verify skill](../verify/SKILL.md).
6. If the next PR still targets the merged branch, retarget that PR to trunk. Rebase the PR's patch onto updated trunk and push with `--force-with-lease`.
7. Check the rebased head under the patch-integrity rules, and wait for fresh green CI. If the verdict survives, repeat from step 2. Otherwise call `unwatch_pull_request` for any watched PR, stop, and route back to [the verify skill](../verify/SKILL.md).

## Report the outcome

End with a summary that includes these five items.

- **PR links.** Include the full URL for every PR you opened, updated, or checked.
- **Commit summary.** List the atomic commits in the PR or stack.
- **Verdicts and patch-id checks.** List each PR's verdict, its verifier, and its `git patch-id` result. State whether each verdict is fresh or carried forward. When you carry a verdict forward through build equality, list each noise kind and its files.
- **Landed PRs.** When the user authorized a merge, state the verified run and its ceiling. List each landed PR with its remote `state`, `mergedAt`, and `baseRefName` confirmation against trunk.
- **Open work.** List every PR that remains open, note any PR above the ceiling, and state what the next gap needs.
