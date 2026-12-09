---
name: recall
description: "Reconstruct recent context from T3 Code threads, live git state, and shared records into a short read-only brief. Use /recall or load from pangu."
disable-model-invocation: true
---

# Recall

Reconstruct recent working context into a short read-only brief from two sources: T3 Code thread history (what you did and decided) and the shared record (git, PRs, issues, chat, docs, error tracking). Never edit code.

## Route and lock scope

- Use [handoff](../pangu/playbooks/handoff.md) instead to resume one known thread or branch.
- Treat standalone work summaries as a different task. Skip recall if the user supplied a full state capsule.
- Lock scope and state it back: explicit date range (default last 7 days), current project unless all projects requested, and named topic. Scan every match when asked for all records.

## Scan T3 Code threads

Call `t3_thread_list` (pass `allProjects: true` only if requested), following pagination cursors through the full locked window. Order by recent update time. Skip the current thread plus subagent, eval, and test threads. Filter by topic first, then call `t3_thread_read` on relevant threads.

Inspect 1 or 2 threads directly. For 3 or more, fan out via `delegate_task` (`role: "research"`, `isolation: "shared"`) under [agent-dispatch](../agent-dispatch/SKILL.md). Return per thread: topic and goal, decisions, unresolved items, struggles and corrections, artifacts (PRs, issues, branches), and exact T3 thread link verbatim.

## Sweep the shared record

Run in parallel with the thread scan whenever a topic names a feature, file, subsystem, or bug (skip only for pure activity recall like "what did I do this week"). Fan out one `delegate_task` (`role: "research"`) per source:

- Source control: `git log`, local branches, worktrees.
- PRs: `pull_request_list`, `pull_request_read`, `list_thread_pull_requests` (fall back to `gh` only if native tools are absent or requested).
- Issue tracker, team chat, docs, and error tracking.

Check current state, failed or reverted attempts, and ongoing user symptoms. Report null results and unavailable MCP or CLI gaps.

## Verify against live state

Verify every discovered branch, commit, PR, and issue against live `git` and PR or tracker tools, reporting live state whenever it differs from thread summaries.

When questions depend on tool runs, files read, or errors hit, call `t3_thread_read` with `view: "activity"`, following both pagination cursors and `nextTextOffset` for truncated items so no receipt is clipped.

## Write the brief

State the locked scope at the top, then write four sections in order (cut detail before cutting threads if Capsule plus Threads exceed one screen):

1. **Capsule.** At most 5 bullets summarizing work and overall standing.
2. **Threads.** One line per thread, prefixed with one status tag and exact T3 thread link verbatim.
3. **Problems.** At most 5 recurring failures, user symptoms, or reverted fixes showing where prior attempts failed.
4. **Next move.** One concrete next action.

Status tags (if a PR exists alongside a blocked or cancelled state, lead with the PR tag and note blocked or cancelled in the summary):

- `[merged #N]`, `[open PR #N]`, `[closed, unmerged #N]`, `[reverted #N]`
- `[in flight <branch>]`, `[completed, local <branch>]`, `[verified, uncommitted]`
- `[blocked <reason>]`, `[cancelled]`, `[planned, not started]`

Cite verbatim T3 links and shared-record IDs, strip private context before public output, and clean with [unslop](../unslop/SKILL.md).
