# Worktree cleanup

Reclaim disk space and remove stale git worktrees without destroying active runs, pinned threads, or uncommitted work. Every audit and pause gate below is mandatory.

## Snapshot and audit worktrees

1. **Enumerate real worktrees.** Read paths from `git worktree list --porcelain` (authoritative, since `t3_worktree_list` can omit detached worktrees) and save that verbatim pre-removal snapshot. Never guess paths.
2. **Record disk usage.** Run fixed-unit `df -m` (or `df -k`) on the workspace volume and every volume holding any secondary worktree from step 1.
3. **Inspect each non-main worktree.** Record these fields for every secondary checkout:
   - Path, branch or detached `HEAD`, disk size, and age.
   - Tracked uncommitted edits (`wip:N`) and untracked files (`untracked:N`).
   - Ignored entries via `git -C <path> ls-files --others --ignored --exclude-standard --directory`. Inspect ignored directories for user files (`.env*`, local DBs, saved test or verification evidence) rather than assuming `target/` or `.venv/` hold only caches. Never mark a worktree `safe` if ignored contents or ownership are uncertain.
   - Merge status against the target base branch (default trunk, or explicit `<base-ref>`). Because `git branch --merged` misses squash merges, verify squash-merged PRs via `pull_request_read` or patch-id and compare the PR's `headSha` against the worktree's `HEAD`. Keep the worktree whenever `headSha` is unavailable.
4. **Assign one bucket:**
   - `safe`: clean tracked state, zero `untracked:N`, zero ignored user or evidence files, merged or superseded, and not in use.
   - `verify-usage`: recent activity, unknown owner, uncertain ignored contents, or unavailable PR `headSha`.
   - `wip`: any `wip:N`, any `untracked:N`, any ignored user or evidence files, or any unmerged local branch or unique unpushed or post-merge commits.
   - `in-use`: bound to a live thread or worker.

## Cross-check active and pinned usage

Active or pinned usage always overrides `safe`:

- **Live subagents and tasks.** Check active subagents, background tasks, and T3 delegated tasks using runtime task-inspection tools and T3 thread state.
- **Active and pinned T3 threads.** When checking many threads, delegate read-only inspection via `delegate_task` (`role: "research"`, `isolation: "shared"`) under [agent-dispatch](../../agent-dispatch/SKILL.md) so workers have MCP access to `t3_thread_read`. A pinned parent thread may own sibling worktrees for parallel workers, `arena`, or probes.
- **Verification evidence.** Never treat a named evidence directory from [verify-infra](../../verify-infra/SKILL.md) as scratch space.

## Enforce the pause gate

Follow the hard pause line in [pangu](../SKILL.md):

- **Proceed autonomously** only for confirmed `safe` worktrees. Reserve each candidate against new dispatch during cleanup and recheck usage plus tracked, untracked, and ignored files immediately before deletion.
- **Pause and ask the user** before deleting any worktree in `wip`, `verify-usage`, or `in-use`. Show the diff for `wip:N`, list every file for `untracked:N` (never assume untracked files are throwaway), and name any ignored user or evidence files or unmerged commits.

## Prune confirmed worktrees

1. Under cleanup reservation, recheck usage plus tracked, untracked, and ignored files right before removing each path (`git worktree remove` deletes ignored files recursively even without `--force`). Run `git worktree remove <path>` without `--force` for `safe` worktrees. Pass `--force` only after explicit user approval for a `wip:N` or `untracked:N` worktree.
2. If a leftover directory remains, verify its path matches the pre-removal `git worktree list --porcelain` snapshot verbatim and is not the main checkout. Delete it automatically only if empty. Otherwise inventory remaining files and get approval first.
3. Preview metadata cleanup with `git worktree prune --dry-run --verbose`. Run `git worktree prune` only if every candidate is confirmed safe. Skip it if any candidate is unconfirmed, retained, or on an unmounted volume. Confirm branch refs survive.
4. Re-run `git worktree list` and the same fixed-unit `df -m` (or `df -k`) on every affected volume.

## Reclaim optional simulators and caches

Reclaim disposable caches only when the user explicitly requests broader cleanup, or after confirming with the user under disk pressure:

- **Temporary verification state.** Remove orphaned `.tmp/` scratch state from finished runs while confirming saved evidence directories stay intact.
- **Local simulators (macOS).** Never blindly run `xcrun simctl delete unavailable` or `--set testing delete all`. Resolve the device-set path, list specific disposable UDIDs, confirm no test run is active, and obtain user approval before deleting devices that may hold user data or fixtures.
- **Build and package caches.** Clear IDE derived data or package caches only with clear reporting and never if the user asked to keep them warm.

## Report the outcome

Include:

- **Disk reclaimed.** Before and after fixed-unit `df` output per affected volume plus delta.
- **Pruned worktrees.** Every removed path and branch.
- **Retained worktrees.** Every kept worktree with a one-line reason.
- **Optional caches cleared.** Reclaimed state, simulators, or caches, or `None`.
