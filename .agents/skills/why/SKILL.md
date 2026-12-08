---
name: why
description: "Answer design rationale, tradeoffs, regressions, postmortems, and data-backed thresholds from the written record. Return cited decisions from commits, PRs, issues, and other records. Do not guess intent from current code. Use this skill for /why or on demand from dev_mode. For runtime behavior, use the how skill."
disable-model-invocation: true
---

# Why

Answer design rationale, tradeoffs, regressions, postmortems, and data-backed thresholds from the written record. Never guess author intent from current code alone.

## Stay read-only and in scope

This skill is read-only. Never edit repository files.

If the user asks about runtime behavior, use [the how skill](../how/SKILL.md) instead.

## Gather the written record

If a question spans wide history or requires git, forge, or MCP lookups, delegate the search through `delegate_task` with `role: "research"` and `isolation: "shared"`. Follow the dispatch rules in [the agent-dispatch skill](../agent-dispatch/SKILL.md).

Start with the git and PR record for the target:

- Run `git blame` and `git log` to find the commits that introduced the target.
- Check follow-up commits and reverts that changed the target.
- Read PR discussions and issues for the original change and each later change.

When commits, PR discussions, and issues do not give the full rationale, check other written sources:

- Search repository ADRs, RFCs, design docs, and release notes for recorded decisions and tradeoffs.
- Read postmortems and incident reports for the failures that caused regressions or safeguards.
- Check benchmarks, experiment logs, and measurements for data-backed thresholds and limits.
- If a record links to a T3 thread, call `t3_thread_read` to read that thread.
- When a record cites an external ticket, spec, or doc, read that source.

## Separate facts from inferences

Keep author statements separate from your inferences:

- Present recorded facts before any inference.
- Quote or cite what authors wrote.
- Report recorded tradeoffs, rejected alternatives, and the measurements that set data-backed thresholds.
- Attach the exact commit SHA, PR number, issue ID, file path, URL, or T3 thread link to each factual claim.
- Put `Inference:` at the start of every inference.
- State what the written record does not answer.
- When no written record exists, do not invent author intent.

## Clean the final reply

Before you respond, edit the final reply with [the unslop skill](../unslop/SKILL.md).
