# Feature implementation

Build a new capability through five gates. The main thread owns design, diff review, and integration. Workers follow [the agent-dispatch skill](../../agent-dispatch/SKILL.md) to write all production and test code in isolated worktrees.

## Optional context checks

Load extra skills before Gate 1 only when gaps block design.

- If codebase context is unclear, run [the how skill](../../how/SKILL.md), [the why skill](../../why/SKILL.md), or [the recall skill](../../recall/SKILL.md).
- When acceptance bounds stay vague, run [the reframe skill](../../reframe/SKILL.md) or [the sharpen skill](../../sharpen/SKILL.md).

## Gate 1. Check the product contract

If user-visible interactions, core flows, or external contracts change without a settled contract, run [the product-design skill](../../product-design/SKILL.md) first. Skip `product-design` for small non-interactive features with clear scope, or features with a settled contract.

## Gate 2. Complete the architecture

Complete [the architect skill](../../architect/SKILL.md) before anyone writes code, even for small features. When a design is large, contested, or open to several architectures, escalate to [the arena skill](../../arena/SKILL.md) first.

## Gate 3. Record the throughput checkpoint and prerequisite commit

Before you start worktree workers, complete these three steps:

1. Record the 4-item Throughput Checkpoint from [the agent-dispatch skill](../../agent-dispatch/SKILL.md). Update the checkpoint at phase boundaries.
2. Assign code-coupled edits for one feature or migration to a single `implementation` owner. Do not split coupled files across parallel workers. Reserve parallel fan-out for disjoint files or independent workstreams.
3. Have a prerequisite `implementation` or `test` worktree worker author any shared types, starter stub files, or helpers, then review and integrate those commits to `HEAD` so every parallel worktree starts from the same base.

## Gate 4. Implement with test-driven development

Dispatch one or more `implementation` worktree workers with `Worker Rules` to follow [the tdd skill](../../tdd/SKILL.md). Start a fresh worker for each fix round. Do not chain follow-up interrupts onto one thread. For high-risk features, you may dispatch an independent `test` worker first to commit Red tests. Instruct workers to follow this order:

1. Derive Red tests from `F<n>-AC<m>`, `F<n>-E<m>`, and the `architect` signatures.
2. Commit those Red tests while they fail.
3. Add a separate commit with minimal Green code that makes those tests pass.
4. Refactor the code while every test stays green.
5. When a change improves a shared component or helper, port that improvement to every consumer and verify each consumer.

## Gate 5. Integrate and verify

Review and verify every commit before delivery.

1. Inspect `git log -p` in the main thread to verify Red-before-Green commit order, small verifiable commits, and diff quality.
2. Integrate the reviewed commits onto the target branch.
3. Run [the verify skill](../../verify/SKILL.md) on the real runtime channel for every integrated change. Treat an inconclusive check or wrong-channel check as a failure, not a pass.
4. For contested designs, escalate to [the interrogate skill](../../interrogate/SKILL.md) before delivery.
5. When the user requests delivery, run [the ship skill](../../ship/SKILL.md) only after `verify` returns `PASS` or `PASS+NOTES`.

## Report the outcome

End the final reply with these four items:

- Summarize what you built and each design choice with its reason.
- Include a tradeoffs table when you weighed multiple design alternatives.
- Include the recorded Throughput Checkpoint.
- List any open decisions or follow-up items that remain.
