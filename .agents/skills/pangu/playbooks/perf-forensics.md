# Performance and trace forensics

Use this playbook for performance fixes, trace forensics, and metric hillclimbing. The main thread owns measurement design, hypothesis order, diff review, and integration. Worktree workers write all code edits.

## Diagnose live processes or captured traces

- Capture a live CPU profile, heap snapshot, or trace to confirm the mechanism before editing code. Never theorize from source alone.
- Parse large trace captures into a queryable format (such as SQLite) inside a worker so raw dumps stay out of the main thread.
- Map hot frames, retainer chains, or blocked threads to `file:line` via source symbols, or state plainly that symbols are missing.
- Diff paired before-and-after captures to confirm root cause. Without a pair, label findings as strongest hypothesis.
- For read-only forensics requests, return cited diagnosis, source paths, artifact paths, and paired status, then stop.

## Establish baseline and target

1. Capture a baseline trace or dispatch a `test` or `implementation` worktree worker under [agent-dispatch](../../agent-dispatch/SKILL.md) to write a repeatable benchmark script.
2. Prove benchmark sensitivity across contrasting workloads before freezing the script.
3. Vet baseline script readiness under [benchmark-checklist](../../benchmark-checklist/SKILL.md) (checks 2, 4, and 7: production tuning, error counts, work counts), then freeze it. Save the full paired 7-question audit for candidate comparisons.
4. Keep correctness tests green under [tdd](../../tdd/SKILL.md). Have a worker commit a failing Red baseline threshold check, and integrate both the frozen script and Red check to `HEAD` before parallel experiment worktrees start.
5. For sustained hillclimbing, fix one metric, one direction, and a stop predicate pairing a numeric target with a minimum iteration floor.

## Rank hypotheses and iterate

Rank hypotheses cheapest first: skip work, avoid repeated work, do less per call, defer work, move work off the critical path, parallelize independent work, then optimize computation last.

Before dispatching any code edit or iteration:

- Complete [architect](../../architect/SKILL.md) first for any cross-boundary hypothesis or fix.
- Delegate every code edit to an `implementation` worktree worker with `Worker Rules` under [agent-dispatch](../../agent-dispatch/SKILL.md).

For a one-off fix, stop once an earlier category meets the target.

For sustained hillclimbing, open the decision log under [decision-log](../../decision-log/SKILL.md) (`decisions.tsv`, or `.audit/<slug>.tsv` for parallel efforts) and pass that resolved path downstream. Test independent hypotheses in parallel worktrees off committed baseline `HEAD` until both the target and minimum iteration floor pass. Keep only wins beating noise while correctness stays green, revert non-wins before the next attempt, and pivot categories after consecutive rejects. Correctness and simplicity outrank the metric.

## Verify and deliver

1. Audit the final paired delta with [benchmark-checklist](../../benchmark-checklist/SKILL.md).
2. Finish via [pangu](../SKILL.md)'s shared delivery sequence: integrate reviewed commits onto the task's working branch (create one from trunk when a PR is planned) and run [verify](../../verify/SKILL.md). Enter [ship](../../ship/SKILL.md) only when delivery is requested after `PASS` or `PASS+NOTES`.

## Report the outcome

Include baseline number, post-fix number, delta, and artifact paths. For hillclimbing, add stop predicate, kept and reverted counts, resolved decision-log path, and strongest untried next idea.
