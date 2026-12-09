---
name: blast-radius
description: "Find non-obvious downstream breakage beyond grep hits and prove the main safety fact with real code. Use /blast-radius or route from verify, investigation, or pangu."
disable-model-invocation: true
---

# Blast radius

Find non-obvious cross-layer breakage beyond direct grep callers. Use `/blast-radius` as a companion to [how](../how/SKILL.md) and [why](../why/SKILL.md).

## Proof levels

Prove the main safety fact at the highest cheap level and record where proof stopped:

1. Bare assertion (`unproven`).
2. Real `file:line` citation in the repo or pinned dependency source.
3. Step-by-step walkthrough showing callers cannot reach the failure path.
4. Executable test or script calling real code that fails explicitly when the safety fact is false.
5. Live check in the running app.

## Trace breakage and prove safety

1. Inspect the diff, changed symbols, commits, and implicit behavior changes.
2. Identify the single main safety fact the diff depends on and focus effort on proving or disproving it.
3. Delegate broad read-only tracing under [agent-dispatch](../agent-dispatch/SKILL.md) covering five beyond-grep areas:
   - Source and local patches of pinned dependencies.
   - Multi-hop downstream callers.
   - Microtasks, lifecycle timing, and teardown timing.
   - JSON or wire formats, DB columns, and cross-language readers of the same bytes.
   - Feature flags and config schemas.
4. Rate confirmed risks by real likelihood and impact with exact `file:line` citations. Separate cleared items. Treat an empty search as a valid answer and never invent callers.
5. Prove the safety fact at level 4 or 5. Reuse existing executable tests or run a focused read-only probe in `.tmp/` (or an isolated worktree outside read-only `investigation`) leaving tracked files and git state clean. Record raw output.
6. For wide or high-stakes diffs needing failure hunting, escalate to [interrogate](../interrogate/SKILL.md) (reserve [arena](../arena/SKILL.md) for redesigns). Preserve read-only mode during [investigation](../pangu/playbooks/investigation.md) without mutating git state. Defer adversarial escalation to `verify` Step 5 when invoked from [verify](../verify/SKILL.md).

## Write the report

Include six parts, cleaned with [unslop](../unslop/SKILL.md) (strip private context if public):

- **What changed.** Diff summary, changed symbols, and implicit behavior changes.
- **Safety proof.** Main safety fact, proof level reached, and raw output from level 4 or 5. Mark `unproven` if proof stopped below level 4 or failed.
- **Confirmed risks.** What breaks, `file:line`, likelihood, impact, check method, and proof.
- **Cleared items.** Checked paths and why each is safe.
- **Affected modules to re-verify.** Downstream modules, test suites, and matching `verify-<app>/features/` entries. Feed them into [verify](../verify/SKILL.md) during implementation or verification workflows. Include them only in the report during read-only [investigation](../pangu/playbooks/investigation.md).
- **Before you merge.** Cheapest regression test or reproduction plus probe script. Route new regression tests to an `implementation` worktree worker under [agent-dispatch](../agent-dispatch/SKILL.md) and [tdd](../tdd/SKILL.md) during implementation or `verify`. Report them without writing code during read-only [investigation](../pangu/playbooks/investigation.md).
