# Bug fix

Isolate the root cause of a defect. Prove the fix on the same channel where the defect occurred. The main thread owns root-cause analysis, diff review, and integration. Workers run isolated probes and write regression tests and fixes.

## Optional context checks

Load extra skills before you reproduce the defect only when the report or history is unclear.

- If a bug report is vague or contradictory, run [the reframe skill](../../reframe/SKILL.md), [the sharpen skill](../../sharpen/SKILL.md), or [the in-your-own-words skill](../../in-your-own-words/SKILL.md).
- When you need regression history or code paths, run [the why skill](../../why/SKILL.md) and [the how skill](../../how/SKILL.md).

## Reproduce and isolate the cause

Confirm the defect and locate its exact source before anyone edits code.

1. Reproduce the defect yourself on the real app, CLI, or endpoint where the defect occurs. If the defect does not fire directly, synthesize the trigger, tighten conditions, or run code-modifying instrumentation inside an isolated worker probe until it fires. If you cannot reach that channel, ask the user and state the concrete blocker.
2. Isolate the root cause by binary search with runtime logs, instrumentation, or `git bisect` in isolated worktrees. Never guess the cause, and never ship speculative defensive guards. Every shipped line must trace to runtime evidence.
3. When evidence refutes a hypothesis, revert every change that hypothesis motivated before you test the next idea.
4. After two or more failed fix attempts that share one premise, write down that premise in one sentence and test it directly before you write another fix. Run an observation that comes out differently if the premise is false.

## Design boundary fixes

If the fix crosses a module boundary or needs a clean test seam, complete [the architect skill](../../architect/SKILL.md) first. Skip `architect` when the fix stays inside one module with clear test seams.

## Implement the regression test and fix

Dispatch an `implementation` worktree worker under [the agent-dispatch skill](../../agent-dispatch/SKILL.md) to follow [the tdd skill](../../tdd/SKILL.md). Instruct the worker to follow this order:

1. Commit a minimal Red regression test that fails for the exact root cause.
2. Add a separate commit with the minimal Green root-cause fix on top of that Red commit.

## Review, integrate, and verify

Review and verify the fix in the main thread before delivery.

1. Inspect `git log -p` to verify Red-before-Green commit order and diff quality.
2. Confirm fail-then-pass proof on the same channel where you reproduced the defect. Treat an inconclusive check or wrong-channel check as a failure, not a pass.
3. Integrate the reviewed commits onto the target branch.
4. Run [the verify skill](../../verify/SKILL.md) on the integrated code.
5. When the user requests delivery, run [the ship skill](../../ship/SKILL.md) only after `verify` returns `PASS` or `PASS+NOTES`.

## Report the outcome

End the final reply with what broke, the verified root cause, the minimal fix, and how you verified it. Paste the failing-then-passing reproduction output verbatim.
