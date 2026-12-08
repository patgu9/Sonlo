---
name: recall
description: "Reconstruct recent working context from T3 Code threads, live git state, and the shared record into a short current-state brief before you start or resume work. Use this skill for /recall or on demand from dev_mode."
disable-model-invocation: true
---

# Recall

Reconstruct recent working context into a short read-only brief before you start or resume work. Never edit code.

Read only what you need from in-scope threads, then stop. Working context comes from two records. Your T3 Code thread history holds what you did and decided. The shared record holds user-reported symptoms, reverted fixes, and active production errors across source control, PRs, issues, team chat channels, docs, and error tracking. Do not reconstruct a feature with recurring bugs from thread history alone.

## Route and lock the scope

Classify the request before you read any records:

- If you need to resume one known thread or branch, use [the handoff playbook](../dev_mode/playbooks/handoff.md) instead.
- If the user wants a standalone work summary, treat that request as a different task, not recall.
- If the user gave a full state capsule with the paths, branch, and change, skip recall and start work.

When recall applies, lock the scope before you search:

- Pin an explicit date range. When the user omits a window or says "recent", default to the last 7 days.
- Limit the search to the current project and the named topic. Unless the user asks for all projects, never read threads from another project.
- When the user asks for all records, scan every match. Never shrink the full set silently to a small sample.
- State the locked time window, topic, and project back to the user.

## Scan T3 Code thread history

Call `t3_thread_list` for the current project. When the user asks for all projects, pass `allProjects: true`. Order candidate threads by recent update time, never by thread ID. Skip the current thread along with subagent, eval, and test threads. Filter candidate threads by topic first. Then call `t3_thread_read` on only the relevant threads and sections.

If only one or two threads match, inspect them directly. For three or more threads, split the list across parallel subagents through [the agent-dispatch skill](../agent-dispatch/SKILL.md). Use `delegate_task` with `role: "research"` so each subagent has MCP access. Keep raw thread logs inside the subagents so the main thread receives only structured findings. Require each subagent to return one block per thread with these fields:

- Topic and user goal.
- Decisions made.
- Unresolved items.
- Struggles and user corrections.
- Artifacts, such as PRs, issues, and branches.
- Exact T3 thread link verbatim.

## Sweep the shared record

Sweep the shared record whenever the topic names a feature, file, subsystem, area, or bug. Run the shared-record sweep by default even when the user asks only about their own work on that topic. Skip the sweep only for pure activity recall with no named target, such as "what did I do this week". In that case, T3 thread history and live git state are the complete answer.

Run shared-record checks in parallel with the thread scan. When multiple sources apply, assign one subagent per source. If a subagent needs MCP tools or network access, use `delegate_task` with `role: "research"`. Do not send MCP or network lookups to a read-only sandbox that blocks MCP or network access. Check every available source for the named target:

- Source control with `git log`, local branches, and worktrees.
- Open and recent PRs with `pull_request_list`, `pull_request_read`, and `list_thread_pull_requests`. Fall back to `gh` only when native PR tools are absent or requested.
- Issue tracker records, team chat channels, project docs, and error tracking.

Answer these questions for each source:

- What is the current state?
- What attempts failed or got reverted?
- What symptoms or errors do users still report?

Treat null results as findings and report them in the brief. If an MCP server or CLI tool is unavailable, skip that source and state the gap in the brief.

## Verify against live state

After both scans finish, verify every discovered branch, commit, PR, and issue against live `git`, `pull_request_read`, `pull_request_list`, and tracker state. When live state differs from a thread summary, report the live state.

Some questions depend on what an agent did, such as the tools it ran, the files it read, or the errors it hit. For those questions, call `t3_thread_read` with `view: "activity"` to read the full thread. Do not rely on a summary or a trimmed excerpt.

## Write the brief

Combine the thread findings and shared-record findings into one brief. Group findings by thread and stay on the named topic. Omit adjacent features or issues unless they block this work. State the locked scope at the top. Write these four sections in order:

1. **Capsule.** Write at most 5 bullets that state what this work is and where it stands overall.
2. **Threads.** Put each relevant thread on one line. Prefix each line with one status tag and include the exact T3 thread link verbatim. Leave no thread untagged.
3. **Problems.** List at most 5 recurring failures, user-reported symptoms, or reverted fixes. Record where prior fixes failed so the next attempt starts there.
4. **Next move.** State one concrete next action.

Use one of these status tags on every line in the Threads section:

- `[merged #N]` applies when PR `N` is merged.
- `[open PR #N]` applies when PR `N` is open.
- `[in flight <branch>]` applies when work is active on `<branch>`.
- `[verified, uncommitted]` applies when verified local edits have no commit yet.
- `[reverted #N]` applies when work was reverted in PR `N`.
- `[planned, not started]` applies when a plan exists with no code yet.

Apply these rules before you reply:

- Place deeper detail below the four sections, or cut it.
- When the Capsule and Threads sections exceed one screen, cut detail before you cut threads.
- Cite every thread finding with its exact T3 thread link verbatim.
- Attach the PR number, issue ID, chat permalink, doc path, or error-tracker issue to every shared-record finding.
- Remove private context before any public output.
- Clean the brief with [the unslop skill](../unslop/SKILL.md).
