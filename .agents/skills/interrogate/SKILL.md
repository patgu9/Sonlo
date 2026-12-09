---
name: interrogate
description: "Run cross-vendor adversaries in isolated worktrees to break a diff or design, keeping only failures proven by real commands. Use /interrogate or escalate from verify or pangu."
disable-model-invocation: true
---

# Interrogate

Run cross-vendor adversaries in isolated worktrees to break a diff or design. Report only verified findings. Never apply fixes inside `interrogate`. Route fixes through [tdd](../tdd/SKILL.md) and [verify](../verify/SKILL.md).

## Frame scope and intent

1. Inspect the branch diff from the merge base plus working-tree changes (or only the user's named scope).
2. Read user messages, commits, PR descriptions, and `doc/<slug>/product-design.md` when present. Restate the intent with [in-your-own-words](../in-your-own-words/SKILL.md).
3. Ask the user only if intent stays unclear.

## Fan out adversaries

- **Committed `HEAD`.** Dispatch adversaries directly (safe during read-only [investigations](../pangu/playbooks/investigation.md), since isolated worktrees leave the caller's branch and tree untouched).
- **Uncommitted scoped edits.** Never mutate git state during a read-only [investigation](../pangu/playbooks/investigation.md) (inspect committed `HEAD` or run read-only diff review instead). Outside read-only investigations, snapshot in-scope edits on an isolated temporary branch or separate checkout or index per [agent-dispatch](../agent-dispatch/SKILL.md#snapshot-uncommitted-changes), leaving the caller's branch, index, and working tree completely untouched.

Dispatch 2 or 3 adversaries from distinct enabled vendor families (`delegate_task`, `role: "review"`, `isolation: "worktree"`, `mode: "async"`) with `Worker Rules` under [agent-dispatch](../agent-dispatch/SKILL.md).

Continue with remaining adversaries if one drops out. If zero adversaries complete, or completing adversaries return zero audited in-scope probe receipts, report `BLOCKED` with the gap.

Brief every adversary with scope, restated intent, and these rules:

- Break the change with a real command, failing test, reproduction script, prototype, or code probe.
- Keep every probe inside your own worktree (throwaway only, never integrated).
- Return at least one executed in-scope probe receipt (command and printed output), even when no failure occurs.
- For each finding, return title, exact command, printed output, and required output.
- Report only executed probes. Omit style, naming, structure, and speculative future risks.
- When probes find no failure, return the probe receipts with `"no verified findings"`.

## Verify every finding

Keep every verified finding across all adversaries rather than running a judge.

1. Screen every reported command and script for destructive or external side effects first. Once confirmed safe and local, rerun it inside that adversary's isolated worktree (never on the caller's tree).
2. Keep a finding only when output reproduces an in-scope failure that breaks intent. Classify whether the diff introduced, copied, or newly reached the failure versus a pre-existing base bug for [verify](../verify/SKILL.md) Step 6.
3. Drop unverified findings and merge verified findings sharing one root cause, listing all adversaries that caught it.

## Report the results

Include:

- **Intent.** Restated intent.
- **Findings.** Each verified finding with title, exact command, reproduced output, base-attribution classification, intent break, and discovering adversaries. When none survive, write `"no verified findings"` plus the audited probe receipts.
- **Dropped.** Dropped count per adversary and reason for each drop.
- **Gaps (if any).** Any adversary dropout or unavailable vendor family.
