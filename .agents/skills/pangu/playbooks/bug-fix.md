# Bug fix

Isolate root cause and prove the fix on the same channel where the defect occurred. The main thread owns analysis, diff review, and integration. Workers run probes and write regression tests and fixes.

## Reproduce and isolate

1. Reproduce the defect on the real app, CLI, or endpoint. Before any reproduction that could affect live users, payments, notifications, or external services, require isolated state, a sandbox account, or a safe sink while keeping the real interaction path. If it does not fire directly, synthesize the trigger or run isolated instrumentation probes until it fires. If you cannot reach that channel safely, ask the user and state the blocker.
2. Isolate root cause via binary search with runtime logs, instrumentation, or `git bisect` in isolated worktrees. Ship no speculative defensive guards. Every shipped line must trace to runtime evidence.
3. Revert every hypothesis-driven edit as soon as evidence refutes that hypothesis.
4. Apply the *Attack the premise* rule in [pangu](../SKILL.md) after two failed fixes sharing one premise.

## Design boundary fixes

Complete [architect](../../architect/SKILL.md) first if the fix crosses a module boundary or needs a clean test seam. Skip it for single-module fixes with clear seams.

## Implement regression test and fix

Dispatch an `implementation` worktree worker under [agent-dispatch](../../agent-dispatch/SKILL.md) and [tdd](../../tdd/SKILL.md):

1. Commit a minimal Red regression test failing for the exact root cause.
2. Commit the minimal Green root-cause fix on top of that Red commit.

## Integrate and verify

1. Inspect `git log -p` for Red-before-Green commit order and diff quality, and confirm fail-then-pass proof on the original reproduction channel.
2. Finish via [pangu](../SKILL.md)'s shared delivery sequence: integrate onto the task's working branch (create one from trunk when a PR is planned) and run [verify](../../verify/SKILL.md). Enter [ship](../../ship/SKILL.md) only when delivery is requested after `PASS` or `PASS+NOTES`.

## Report the outcome

Include what broke, verified root cause, minimal fix, verification summary, and verbatim failing-then-passing reproduction output.
