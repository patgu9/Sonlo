---
name: interrogate
description: "Run cross-vendor adversaries in isolated worktrees to break a diff or design, and keep only failures that real commands prove. Use for /interrogate or on escalation from verify or dev_mode."
disable-model-invocation: true
---

# Interrogate

Run cross-vendor adversaries in isolated worktrees to break a diff or design. Report only verified findings. Do not apply fixes inside `interrogate`. Send code fixes for verified findings back through [the tdd skill](../tdd/SKILL.md) and [the verify skill](../verify/SKILL.md).

## Frame the scope and intent

Define the scope and intent before you dispatch any adversary:

1. Inspect the branch diff from the merge base with the base branch, plus any working tree changes. When the user names a scope, inspect only that scope.
2. Read user messages, commits, and PR descriptions, and read `doc/<slug>/product-design.md` when that file exists. Restate the intent with [the in-your-own-words skill](../in-your-own-words/SKILL.md).
3. Ask the user only when the intent stays unclear after you read those sources.

## Fan out adversaries

`delegate_task` worktrees start from `HEAD` and omit uncommitted changes. Before you fan out, commit every scoped working tree change to `HEAD` as [the agent-dispatch skill](../agent-dispatch/SKILL.md) specifies. When those changes are not ready to keep, make a temporary commit on `HEAD`, and reset or drop that temporary commit before handback or [the ship skill](../ship/SKILL.md). Leave no scoped change uncommitted.

Follow [the agent-dispatch skill](../agent-dispatch/SKILL.md) for `orchestrator_capabilities` discovery, cross-vendor model selection, and `Worker Rules`. Dispatch 2 or 3 adversaries from distinct enabled vendor families. Call `delegate_task` with `role: "review"`, `isolation: "worktree"`, and `mode: "async"`. Put `Worker Rules` on line 1 and `Read <abs-path>/dev_mode/worker.md before anything else.` on line 2 of every prompt.

When an adversary drops out or a vendor family is unavailable, continue with the remaining adversaries.

Give every adversary the scope, the restated intent, and these rules:

- Break the change with a real run against the code. Use a test that fails, a reproduction script, or a command whose output shows the wrong behavior.
- For a design or plan, run a prototype or run a code probe against the current tree.
- Keep every reproduction script, test, and prototype inside your own worktree.
- For each finding, return a title, the exact command, the printed output, and the output that the intent requires.
- Omit anything you did not run. That rule excludes style, naming, structure, and risks that need a future change to matter.
- When no command proves a failure, return no findings. An empty report is valid.

## Verify every finding

Keep every verified finding across all adversaries. Do not run a cross-vendor judge or pick one adversary's list, because different adversaries catch different failures.

After the adversaries reply, verify every reported finding:

1. Rerun every reported command yourself. When a command uses a file that the adversary created, run the command in that adversary's worktree.
2. Keep a finding only when the output reproduces a failure in scope and that failure breaks the intent.
3. Drop every other finding.
4. Merge verified findings that share one root cause. List every adversary that found the root cause.

## Report the results

Include these three sections in your final report:

- **Intent.** Write the restated intent.
- **Findings.** List each verified finding with its title, the exact command, and the reproduced output. State how the failure breaks the intent, and list the adversaries that found the failure. When no finding survives verification, write "no verified findings".
- **Dropped.** For each adversary, report the count of dropped findings and why you dropped each finding.

When an adversary drops out or a vendor family is unavailable, report that gap after these three sections.
