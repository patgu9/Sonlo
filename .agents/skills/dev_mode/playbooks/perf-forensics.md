# Performance and trace forensics

Use this playbook for one-off performance fixes, runtime or captured trace forensics, and iterative metric hillclimbing. The main thread owns measurement design, hypothesis order, diff review, and integration. Worktree workers write all code edits.

## Diagnose live processes or captured traces

Gather context and runtime evidence before anyone edits code.

- When you need subsystem context or past rationale, run [the how skill](../../how/SKILL.md) or [the why skill](../../why/SKILL.md).
- For live leaks, idle spins, or visual glitches, capture a live CPU profile, heap snapshot, or trace. Confirm the mechanism with live instrumentation before anyone edits code. Do not theorize from source alone.
- For existing trace captures, parse large artifacts into a queryable format such as SQLite inside a worker so raw dumps stay out of the main thread.
- Resolve hot frames, retainer chains, or blocked threads to `file:line` through source symbols. A frame with no source mapping is not a diagnosis. Resolve the symbols, or state plainly that the artifact lacks them.
- When you have paired before and after captures, diff both captures to confirm the cause. Without a paired capture, label the finding as the strongest hypothesis the artifact supports instead of a confirmed cause.
- If the user asks only for read-only forensics, return the cited diagnosis, source locations, artifact paths, and paired confirmation status, then stop.

## Establish the baseline and target

Freeze measurement and lock correctness before anyone optimizes code.

1. Capture a realistic baseline trace, or dispatch a `test` or `implementation` worktree worker under [the agent-dispatch skill](../../agent-dispatch/SKILL.md) to author a repeatable benchmark script that reproduces the reported workload.
2. Prove benchmark sensitivity across contrasting workloads before you freeze the script. Confirm that the target workload triggers the symptom while lighter workloads separate cleanly. If the script cannot separate them, revise the workload or metric first.
3. Vet the trace or benchmark script with [the benchmark-checklist skill](../../benchmark-checklist/SKILL.md), then freeze it.
4. Keep all correctness tests green under [the tdd skill](../../tdd/SKILL.md).
5. Have a worker add a Red target or threshold check that fails on the baseline. Review and integrate the frozen benchmark script and Red check to `HEAD` before parallel experiment worktrees start.
6. For sustained hillclimbing, fix one metric, one direction, and a stop predicate that pairs a numeric target with a minimum iteration floor so a lucky early win does not end the run.

## Rank hypotheses and iterate

Rank candidate hypotheses from lowest cost to highest cost before you run experiments:

1. Skip unneeded work.
2. Avoid repeated work.
3. Do less work on each call.
4. Defer work until a caller needs the result.
5. Move work off the critical path.
6. Parallelize independent work.
7. Optimize the computation last.

For a one-off performance fix, stop as soon as an earlier category meets the target.

For sustained metric hillclimbing, open `decisions.tsv` under [the decision-log skill](../../decision-log/SKILL.md). Loop with one hypothesis per iteration until you satisfy both the target and the minimum iteration floor. Test independent hypotheses in parallel worktrees based on that committed baseline `HEAD`. Keep only wins that beat measurement noise while correctness tests stay green, and revert every non-win before the next attempt. After several consecutive rejects, pivot to another hypothesis category. Do not repeat minor tweaks. Correctness and simplicity outrank the metric.

## Implement, measure, and verify

Follow these steps to implement and verify a performance change:

1. If a change crosses module boundaries, complete [the architect skill](../../architect/SKILL.md) first.
2. Delegate every code edit to an `implementation` worktree worker under [the agent-dispatch skill](../../agent-dispatch/SKILL.md).
3. Verify the final benchmark delta with [the benchmark-checklist skill](../../benchmark-checklist/SKILL.md). Treat an inconclusive result or wrong-channel measurement as a failure, not a pass.
4. Integrate the reviewed commits onto the target branch.
5. Run [the verify skill](../../verify/SKILL.md) on the integrated code.
6. When the user requests delivery, run [the ship skill](../../ship/SKILL.md) only after `verify` returns `PASS` or `PASS+NOTES`.

## Report the outcome

End the final reply with the baseline number, the post-fix number, the delta, and the artifact paths. For hillclimbing runs, also include the stop predicate, kept and reverted iteration counts, the `decisions.tsv` path, and the strongest untried next idea.
