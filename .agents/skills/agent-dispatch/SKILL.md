---
name: agent-dispatch
description: "Single source of truth for T3 Code subagent and delegate_task dispatch: main-and-worker separation, multi-vendor routing, worker rules, parallel fan-out, uncommitted snapshots, and worktree handoff. Run /agent-dispatch or load from pangu."
disable-model-invocation: true
---

# Agent dispatch

Route every T3 Code subagent and `delegate_task` call through these rules. Keep decisions in the main thread and code edits in workers.

## Main thread versus worker duties

Keep these duties in the main thread:

- Restate the goal, select the playbook, and run on-demand cognitive skills.
- Shape `product-design`, `architect`, and `doc/<slug>/plan.md` contracts (main thread may edit these pure contract docs during interactive alignment or unattended `product-design`).
- Judge or hand-graft `arena` drafts.
- Record the Throughput Checkpoint before multi-step or parallel dispatch.
- Integrate reviewed worker commits to `HEAD`, checking line-by-line diffs and TDD commit order.
- Control irreversible boundaries: force-pushes to shared branches, data deletion, deploys, unasked merges, and external messages.

Route worker work by task type:

| Task | Tool and mode | Notes |
| --- | --- | --- |
| Production and test code edits (including prerequisite types, stubs, helpers, failing tests) | `delegate_task`, `role: "implementation"` or `"test"`, `isolation: "worktree"` | Covers 100% of tracked code edits, except the three narrow cases below. |
| `code-hygiene` Pass 2 comment and style-suppression deletion | `delegate_task`, `role: "review"`, `isolation: "worktree"` | Zero application-logic edits. |
| `interrogate` throwaway reproduction probes | `delegate_task`, `role: "review"`, `isolation: "worktree"` | Throwaway probes stay in the adversary worktree and are never integrated. |
| `prototype` throwaway `.tmp/` variants | `delegate_task`, `role: "implementation"` or `"design"`, `isolation: "shared"` | Disjoint `.tmp/<variant>` directories only. Tracked edits are forbidden. |
| Short zero-mutation API/SDK/hardware constraint probes | Main thread during `architect`, or `isolation: "worktree"` / self-cleaned `/tmp` probe during `verify` | Inline (`swift -`, `python -c`) or `/tmp` check only. Zero repo or git state mutations; no multi-variant `prototype` ceremony required. |
| Local read-only file inspection (no MCP, network, shell, or cross-vendor need) | Runtime's native read-only exploration subagent, when available on parent provider | Some harnesses block MCP and network in this sandbox. |
| Read-only lookup needing MCP (`t3_thread_read`, `pull_request_*`), network, shell, git, cross-vendor routing, or no native role | `delegate_task`, `role: "research"`, `isolation: "shared"` | Use for thread, PR, and forge lookups. |
| `arena` runners, `arena` judges, `verify` single or swarm lanes | `delegate_task`, `mode: "async"` | Pick distinct vendor families when available. |

## Model routing and concurrency

- Call `orchestrator_capabilities` once per thread before the first `delegate_task`, and again only after an error or provider change.
- **Load configured role models first.** Before choosing models, read `~/.agents/pangu-models.md` and (when present in the active repo) `.agents/pangu-models.md`, with repo-local entries overriding global entries per role (configured via [setup](../setup/SKILL.md)). Missing roles fall back to dynamic selection below. If a config file lacks `# schema: 1`, keep honoring valid entries and remind the user once per session to re-run `/setup`.
  - Parse `<providerInstanceId>:<model> @ <effort>` on the first `:` and `@`: set `target.providerInstanceId`, `target.model`, and map `<effort>` to the exact reasoning option key reported by `orchestrator_capabilities` for that model (`reasoningEffort`, `thought_level`, `thinking`, `effort`, etc.). Omit `target.options` when `@ <effort>` is omitted or the model exposes no reasoning option.
  - For `inherit-parent` or `auto`, omit `target.providerInstanceId`, `target.model`, and `target.options` so the worker runs on the parent thread's model and settings.
  - Map workflows to config roles: `feature` / `refactoring` → `feature, refactoring`; `bug-fix` → `bug-fix`; `perf-forensics` → `perf-forensics`; `research` / `prototype` → `research, prototype`; `code-hygiene` → `code-hygiene`; `verify` → `verify` (single verifier picks the first entry whose vendor family differs from the implementation author; swarm lanes spread across distinct entries in list order); `arena` → `arena runners` and `arena cross-judge pool` (first entry whose vendor family differs from the parent; `inherit-parent`/`auto` never judges); `interrogate` → `interrogate`; `decision-log` → `decision-log` (first entry whose vendor family differs from the parent; `inherit-parent`/`auto` never audits).
- Pick enabled providers with `canRunChildTask: true` (and `canRunCrossProviderChildTask: true` for cross-provider calls). Pass exact valid keys in `target.options` and match reasoning level to task difficulty: when unconfigured, use the role baselines in [setup](../setup/SKILL.md#3-budget-map-and-confirm) clamped to each model's valid non-`off` options, never auto-selecting above `xhigh` (`max`/`ultra` require explicit user configuration or request). Panel seats keep their listed level; non-panel roles may step down for trivial work or up one step (capped at `xhigh`) only for unusually subtle work or after a failed attempt.
- Never reuse a rejected model slug. Refresh `orchestrator_capabilities`, pick another valid slug in the same vendor family or omit `target.model` (unless the user pinned a model, in which case report unavailability without switching), and report the fallback.
- Report every missing model or vendor family. Never substitute another vendor silently or mislabel a same-vendor review as cross-vendor.
- Pick distinct enabled vendor families for cross-vendor panels (`arena`, `interrogate`, `verify`, `decision-log`), preferring one flagship per family (Google, Anthropic, OpenAI, DeepSeek).
- Cap async waves at 4 to 6 concurrent workers (2 or 3 workers are valid when fewer independent lanes exist).
- Wait reactively for completion notifications. Never poll `task_status`. Cancel unneeded runs with `task_cancel`.
- Start a fresh `delegate_task` for every new review, re-check, fix round, retry, or next queue item. Never use `t3_thread_send` for delegate reviews. Forward the original brief, later directives, prior findings, and prior branch, redacting any secrets, tokens, or credentials from prior receipts first.

## Worker rules and kickoff contract

Put `Worker Rules` on line 1, `Read <abs-path>/pangu/worker.md before anything else.` on line 2, and the 7-rule block below at the top of every worker kickoff:

```text
Worker Rules
Read <abs-path>/pangu/worker.md before anything else.
1. Serve the human owner.
2. Never auto-trigger pangu or spawn nested subagents unless directed.
3. Follow Red-before-Green TDD for every production code edit.
4. Meet stated acceptance checks with no speculative refactors or weakened assertions.
5. Block on failing checks at this head, real user bugs, or missing required runtime dependencies or verification prerequisites (returning BLOCKED).
6. Return real command receipts, changed paths, and (for worktree writers) branch, worktree_path, and base_sha..head_sha.
7. Never call a tool that prompts the human, never call watch_pull_request, and pause only for deploys, data deletion, force-pushes to shared branches, unasked merges, or external messages.
```

Include in every kickoff:

- User goal and settled data shapes.
- File pointers to read (never paste full-file dumps).
- Exact in-scope and out-of-scope paths.
- Pass predicates and exact verification commands.
- Any explicit TDD override authorized by [the tdd skill](../tdd/SKILL.md#proof-by-change-type).
- For verification or benchmark briefs: exact commit SHAs, plus sample count, unit, and run order for measurements.

## Throughput checkpoint

Record these four items before multi-step or parallel dispatch, and rewrite them at phase boundaries (write `n/a` with reason when inapplicable):

- **Blocking first steps.** Prerequisites that must finish before workers start.
- **Independent workstreams.** Parallel tasks with disjoint file scopes.
- **Shared mutable state.** Shared files, keys, or branches. Give each worker its own write target and merge on read, or serialize with a single writer.
- **Smallest safe decomposition.** Smallest split keeping each edit focused and verifiable.

Assign code-coupled work to one owner. Reserve fan-out for slices with independent files, branches, or artifacts.

## Parallel fan-out and aggregation

- Declare wave shape before launch: disjoint partition, race on identical briefs, or mix. For races, declare `first pass`, `rank all`, or `best-of` and each arm's model up front.
- Require each worker to return `PASS`, `ISSUES`, or `BLOCKED` with evidence, listing every defect it can prove.
- Drop any verification or benchmark result missing required commit SHAs or measurement method. Respawn once. After a second miss, record the gap and treat a required slice as `BLOCKED`, never `PASS`.
- In a partition wave where every slice is required (such as `verify`), any dropped slice yields `BLOCKED`. In best-effort exploration or adversarial waves (such as `interrogate` with at least one completed audited adversary), proceed with `N-1` workers and report the gap.
- Consolidate results in the main thread into one summary table, issue one-liners, gaps or dropouts, and any race rule. Never paste raw worker dumps.

## Snapshot uncommitted changes

Worktrees start from `HEAD` and omit uncommitted edits.

- **Out-of-scope uncommitted user edits on the main checkout.** Never touch, revert, or stage unrelated user files. When the main checkout sits on trunk with unrelated dirty files, avoid dragging those edits onto a new feature branch or running `isolation: "shared"` reviewers over a dirty tree: integrate reviewed commits on a clean branch/worktree (or explicitly exclude the unrelated paths and use `isolation: "worktree"` for verification lanes).
- **Uncommitted in-scope edits (`code-hygiene` or `interrogate`).** When a workflow runs on uncommitted in-scope edits not ready to keep as a commit:

1. Audit scope across staged, unstaged, and untracked paths. Exclude unrelated edits.
2. If an in-scope file mixes user-staged unrelated hunks, isolate only in-scope hunks or ask the user to stash or commit unrelated hunks first.
3. Record `<pre-temp-sha>`.
4. Preserve out-of-scope staged state. Use a temporary branch or separate checkout or index whenever the index holds intent-to-add or unmerged entries (which `git write-tree` cannot represent).
5. Commit only in-scope hunks to the temporary snapshot commit and launch worktree workers from it.
6. Never drop or `git reset --hard` that snapshot commit. Restore per the caller's contract: `interrogate` leaves the caller's branch and index untouched, while `code-hygiene` keeps the snapshot through `verify` then runs `git reset --mixed <pre-temp-sha>`.

## Worktree handoff and stall recovery

1. Integrate prerequisite worker commits (types, contracts, failing tests, scripts) to `HEAD` before launching parallel `isolation: "worktree"` workers (for single-owner slices, see [architect](../architect/SKILL.md#sequence-foundations-and-hand-off)). Never create child checkouts with shell commands.
2. Require every worktree writer to commit verified edits directly on the T3-prepared worktree branch (do not create extra `git checkout -b` branches unless explicitly directed) and return `branch`, `worktree_path`, and `base_sha..head_sha`.
3. Review `git diff <base_sha>..<head_sha>` and `git log -p` in the main thread.
4. Integrate accepted commits and re-verify the integrated head.
5. Before final handback, audit and prune this task's confirmed `safe` integrated worker worktrees and temporary branches with [the worktree cleanup playbook](../pangu/playbooks/worktree-cleanup.md) so completed tasks do not leak stale worktrees.

Judge worker liveness by observable side effects (commits, file updates, log growth). Cancel a stalled worker with `task_cancel` and launch at most one replacement carrying prior state and failure reason.
