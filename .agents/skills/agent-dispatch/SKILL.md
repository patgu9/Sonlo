---
name: agent-dispatch
description: "Use this file as the single source of truth for T3 Code subagent and delegate_task dispatch. It covers strict main-and-worker separation, dynamic multi-vendor model routing, worker rules, parallel fan-out aggregation, worktree handoff, and recovery. Run /agent-dispatch or load it by file path from dev_mode."
disable-model-invocation: true
---

# Agent dispatch

Route all T3 Code subagent and `delegate_task` work through these rules. Keep decisions in the main thread and code edits in worker worktrees.

## Separate main thread and worker duties

The main thread owns planning, dispatch, review, and irreversible boundaries. Keep these duties in the main thread:

- Restate the goal, pick the playbook, and run on-demand cognitive skills.
- Shape plans with `product-design` and `architect`, and judge or hand-graft `arena` drafts.
- Run the 4-item Throughput Checkpoint before multi-step or parallel dispatch.
- Integrate prerequisite commits to `HEAD` before you launch parallel worktree workers. Delegate prerequisite code or test edits to an `implementation` or `test` worktree worker first.
- Inspect every worker edit with line-by-line `git diff` and Red-before-Green commit checks.
- Control all irreversible boundaries, such as force-pushes to shared branches, data deletion, deploys, unasked merges, and external messages.

The main thread may edit pure planning or contract documents, such as `product-design.md` and `multi-phase-plan`, during interactive alignment.

Workers own all code edits and heavy isolated work. Assign these duties to workers:

- Make 100% of production and test code edits, including prerequisite types, stubs, helpers, and failing tests, through `delegate_task` with `role: "implementation"` or `role: "test"` and `isolation: "worktree"`.
- Handle heavy read-only exploration through native `research` for local file inspection, or through `delegate_task` with `role: "research"` and `isolation: "shared"` when the lookup needs MCP tools, network access, or shell commands.
- Run multi-model `arena` runners and judges.
- Complete non-author verification through `verify` and adversarial review through `interrogate`.

## Route tasks across tools and vendors

Choose the dispatch tool for the task:

- Use native read-only `research` for lightweight local file inspection on the parent provider. Native `research` has no MCP access and no network access.
- Use `delegate_task` with `role: "research"` and `isolation: "shared"` for any read-only lookup that needs MCP tools such as `t3_thread_read` or `pull_request_*`, network or forge access, or git and shell commands.
- Dispatch code edits with `isolation: "worktree"`, cross-vendor model routing, custom `target.options`, and async parallel waves through `delegate_task`.

Select models from enabled providers and keep vendor choices explicit:

- Call `orchestrator_capabilities` once per thread before the first `delegate_task` call. After an error or a provider change, call it again.
- Pick enabled providers with `canRunChildTask: true` and pass exact valid keys in `target.options`.
- Match the reasoning level in `target.options` to job difficulty. Use higher reasoning for architecture, debugging, or subtle edits, and use lower reasoning for routine tasks.
- If `delegate_task` rejects a model slug, never pass that slug again. Refresh `orchestrator_capabilities`, pick another valid slug in the same vendor family or omit `target.model`, and report the fallback.
- Report every missing model or vendor family to the user. Never substitute another vendor without notice.
- Pick distinct enabled vendor families for cross-vendor panels in `arena`, `interrogate`, and `verify` sign-off. Prefer one flagship model per available family, such as Google, Anthropic, OpenAI, or DeepSeek.
- For independent judges and verifiers, pick a vendor family distinct from the author when one is available.

Keep concurrent runs bounded and reactive:

- Limit async waves with `mode: "async"` to 4 to 6 concurrent workers.
- Wait reactively for completion notifications. Do not poll `task_status`.
- Cancel unneeded runs with `task_cancel`.

Use a fresh `delegate_task` for every new review, re-check, fix round, retry, follow-up, or next queue item. Never use `t3_thread_send` for a delegate review or re-check. Pass the original brief, every later directive, prior findings or objections, and the prior worker's report and branch.

## Apply the worker rules and kickoff contract

Start every worker kickoff with `Worker Rules` on line 1, `Read <abs-path>/dev_mode/worker.md before anything else.` on line 2, and the 7-rule block below. That header prevents workers from auto-triggering `dev_mode` and enforces [the worker contract](../dev_mode/worker.md) and Red-before-Green TDD from [the tdd skill](../tdd/SKILL.md).

Use this 7-rule block at the top of every worker kickoff:

```text
Worker Rules
Read <abs-path>/dev_mode/worker.md before anything else.
1. Serve the human owner.
2. Never auto-trigger dev_mode or spawn nested subagents unless directed.
3. Follow Red-before-Green TDD for every production code edit.
4. Meet stated acceptance checks with no speculative refactors or weakened assertions.
5. Block only on failing checks at this head or real user bugs.
6. Return real command receipts, changed paths, branch, worktree_path, and base_sha..head_sha.
7. Never call a tool that prompts the human, never call watch_pull_request, and pause only for deploys, data deletion, force-pushes to shared branches, unasked merges, or external messages.
```

Write every worker kickoff with these details:

- State the user goal and the settled data shapes.
- Pass file pointers for the worker to read, and never paste full-file dumps.
- List exact in-scope paths and out-of-scope paths.
- Define the pass predicates that mark the task done.
- Give the exact verification commands to run before handoff.
- For verification or benchmark briefs, name the exact commit SHAs to check. When a brief collects measurements, also state sample count, sample unit, and run order. Require the worker to report the exact SHAs and measurement method.

## Run the 4-item throughput checkpoint

Before any multi-step or parallel dispatch, record these 4 items:

- **Blocking first steps.** Name the prerequisites that must finish before any worker starts.
- **Independent workstreams.** List the tasks that can run in parallel with separate file scopes.
- **Shared mutable state.** Identify shared files, keys, or branches. Give each worker its own write target and merge on read before you add locks. When one shared target is an invariant, serialize writes with a single writer or sequential phases, not prompt rules.
- **Smallest safe decomposition.** Pick the smallest split that keeps each edit focused and verifiable.

When an item does not apply, write `n/a` and state the reason. Rewrite all 4 items at each phase boundary.

Assign code-coupled work to a single owner and include the checkpoint inline. Reserve parent-level fan-out for slices that produce independent files, branches, or artifacts.

## Frame and aggregate parallel fan-out

Set the wave shape and aggregation rules before you launch parallel workers:

- Choose a partition into independent slices, a race on identical briefs, or a mix of both.
- For a race or mixed wave, declare `first pass`, `rank all`, or `best-of` before you spawn. When you run a model race, name each arm's model up front.
- Require each fan-out worker to return `PASS`, `ISSUES`, or `BLOCKED` with evidence. Instruct each worker to list every defect it can prove, not only the first.

Apply these rules when worker results return:

- Drop any verification or benchmark result that omits the required commit SHAs or the measurement method. Respawn the worker once. After a second miss, record an explicit gap. Never treat a gap as a pass.
- Require a valid result for every slice in a partition wave. Apply the declared selection rule in a race wave.
- If a worker drops out, proceed with the remaining `N-1` workers and report the gap.
- Never paste raw worker dumps into the main thread. Write one consolidated summary with a result table, issue one-liners, any gaps or dropouts, and any declared race rule.

## Hand off worktrees and recover stalled runs

A worktree starts from `HEAD` and omits uncommitted edits. Follow this sequence for every code wave:

1. Before you launch parallel `isolation: "worktree"` workers, have a prerequisite `implementation` or `test` worktree worker author any required types, contracts, failing tests, or scripts, then review and integrate those commits to `HEAD`. Never create child checkouts with shell commands.
2. Require each worker to commit verified edits and return `branch`, `worktree_path`, and `base_sha..head_sha`.
3. Review `git diff <base_sha>..<head_sha>` and `git log -p` in the main thread.
4. Integrate accepted commits and re-verify the integrated head.

Judge long-running worker liveness by observable side effects, such as commits, file updates, or log growth. When a worker run stalls with no side effects, cancel it with `task_cancel`. Launch at most one replacement worker and include the prior state and failure reason.
