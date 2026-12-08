---
name: arena
description: "Run parallel cross-vendor candidates in isolated worktrees on the same design or implementation brief. Score the candidates with a cross-vendor judge, pick one base, and graft winning ideas by hand. Use this skill for /arena or on escalation from architect or dev_mode."
disable-model-invocation: true
---

# Arena

Run `/arena` when [the architect skill](../architect/SKILL.md) encounters a large, contested, or hard-to-reverse design. When multiple valid implementation shapes merit side-by-side comparison, run `/arena` on demand or from `dev_mode`. If a prior step already settled the design, do not run a second arena unless you reopen that design.

Follow [the agent-dispatch skill](../agent-dispatch/SKILL.md) for `orchestrator_capabilities` discovery, cross-vendor model selection, and `Worker Rules`. Before you launch any runner, track all six phases in a checklist: Frame, Compete, Judge, Pick, Graft, and Verify.

## Phase 1. Frame

Write one brief with four parts:

- Explain the problem context and point to shared grounding files so runners can propose better shapes.
- State the exact artifact that each candidate must produce.
- Name the exact file scope that runners can inspect or edit.
- List the constraints that every candidate must meet.

Give every runner the exact same brief.

Write a separate rubric with 3 to 6 concrete, gradeable criteria for success on this task. Keep the rubric out of the runner brief. Only the judge in Phase 3 and you in Phase 4 see the rubric.

## Phase 2. Compete in parallel

Worktrees start from `HEAD` and omit uncommitted edits. Before an implementation run, check `git status` and commit every prerequisite type, contract, and grounding file to `HEAD`. Do not rely on uncommitted edits.

Launch 2 or 3 runners from distinct enabled vendor families with `mode: "async"`. Choose the dispatch setup that matches the task:

- For an implementation run, call `delegate_task` with `role: "implementation"` and `isolation: "worktree"`. Require every runner to follow [the tdd skill](../tdd/SKILL.md).
- For a read-only design run, call `delegate_task` with `role: "design"` and `isolation: "shared"`. Forbid repository edits in the brief. If runners write draft files, assign each runner a separate scratch path and never a shared path.

Apply four rules to every runner launch:

- Put `Worker Rules` on line 1 and `Read <abs-path>/dev_mode/worker.md before anything else.` on line 2 of every runner prompt.
- Launch every runner in one parallel wave before you read any candidate output.
- Require each runner to return the artifact and a short rationale. The rationale must list the alternatives it considered and rejected.
- Never share one candidate's draft, worktree, branch, or output with another runner.

Wait for completion notifications. Do not poll `task_status`.

An arena needs at least 2 candidates. When fewer than 2 distinct vendor families are enabled, report the gap. Ask the user before you repeat a vendor. Do not substitute another runner for an unavailable vendor family. If a runner produces no output, continue with the remaining candidates and report the dropout. When fewer than 2 candidates finish, report that no cross-candidate comparison occurred.

## Phase 3. Run a cross-vendor judge

After all runners finish, launch one read-only judge from a vendor family distinct from the parent thread. Call `delegate_task` with `role: "review"`, `isolation: "shared"`, and `mode: "async"`.

Give the judge the brief, the rubric, and every candidate under neutral labels such as `Candidate A` and `Candidate B`. Include each candidate's rationale plus its path, commit range, or design draft. Never include model names, vendor names, or your own scores in the judge prompt.

Require the judge to score every candidate on each rubric criterion, state its rationale, and recommend one base.

Handle judge gaps without silent fallback:

- When you cannot determine the parent thread's vendor family, pick an enabled flagship model from `orchestrator_capabilities`. Report that the parent vendor check did not run.
- If the judge call fails or the provider rejects it, retry once with another distinct enabled vendor family.
- When no distinct enabled vendor family exists or every judge attempt fails, skip the judge. Report the reason in the final output. Never treat a same-vendor judge as cross-vendor.

## Phase 4. Pick one base

Read every candidate end to end yourself while the judge runs. For implementation runs, inspect the full diffs instead of runner summaries. Score each candidate criterion by criterion against the rubric, not by overall impression.

When Phase 3 ran a judge, compare your scores with the judge's scores. Agreement confirms the base. Disagreement means bias or a vague rubric. When the scores disagree, read your rationale, the judge's rationale, and the candidate rationales before you decide.

Pick the base that a future maintainer can extend with the least risk to invariants. On a tie, pick the cleaner boundary or smaller API.

## Phase 5. Hand-graft

Inspect each rejected candidate for 1 or 2 concrete ideas that improve the base, not most of that candidate. Fold each chosen idea into the base by hand so the result keeps one coherent design. Never paste sections verbatim from a rejected candidate.

For an implementation run, integrate the chosen base first. Apply code grafts through a worker under [the agent-dispatch skill](../agent-dispatch/SKILL.md) and [the tdd skill](../tdd/SKILL.md).

If the candidates converge on one shape, note that agreement and keep the consensus shape with no graft. When the candidates diverge across incompatible architectures or goals, Phase 1 left the brief underspecified. Reframe the brief and rerun from Phase 1. Never average incompatible architectures into a hybrid.

## Phase 6. Verify

Before you reply, verify the synthesized result:

- For an implementation run, route the synthesized code through [the verify skill](../verify/SKILL.md). When delivery is requested and `verify` returns `PASS` or `PASS+NOTES`, hand off to [the ship skill](../ship/SKILL.md).
- For a design run, check the synthesized design against every constraint and failure mode. Escalate high-risk designs to [the interrogate skill](../interrogate/SKILL.md). Then hand the settled design back to [the architect skill](../architect/SKILL.md) to sequence foundation commits and continue into the calling playbook, such as [the feature playbook](../dev_mode/playbooks/feature.md).

When verification finds a defect that the arena missed, do not apply a quick fix on top of the base. Check whether a rejected candidate already caught that defect. If a rejected candidate caught it, return to Phase 5 and graft that fix into the base. Otherwise, treat the defect as a Phase 1 gap. Reframe the brief and rerun from Phase 1.

## Output

Deliver one synthesized artifact and end every arena run with a short synthesis note that covers six items:

- **Chosen base.** Name the candidate you picked and state why it won.
- **Judge verdict.** Summarize the cross-vendor judge's scores and note any disagreement with your scores. If Phase 3 skipped the judge, state why. If the parent vendor check did not run, state that fact.
- **Grafted ideas.** List each grafted idea and its neutral source label, or state that you made no graft.
- **Rejected approaches.** Name each other candidate and state why it lost.
- **Convergence and dropouts.** Note whether candidates converged on one shape. Report any runner that failed and any unavailable vendor family, or state that every runner finished.
- **Verification status.** Report the outcome from [the verify skill](../verify/SKILL.md) and delivery readiness for implementation runs, or the constraint check and handoff target for design runs.
