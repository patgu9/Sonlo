---
name: arena
description: "Run parallel cross-vendor candidates in isolated worktrees on the same design or implementation brief, score with a cross-vendor judge, pick one base, and hand-graft winning ideas. Use /arena or escalate from architect or pangu."
disable-model-invocation: true
---

# Arena

Run `/arena` when [architect](../architect/SKILL.md) hits a large, contested, or hard-to-reverse design, or when competing implementation shapes merit side-by-side comparison. Do not run a second arena once a design is settled unless you reopen it.

Follow [agent-dispatch](../agent-dispatch/SKILL.md) for capability discovery, cross-vendor routing, and `Worker Rules`. Track six phases: Frame, Compete, Judge, Pick, Graft, Verify.

## Phase 1. Frame

Write one identical brief for every runner covering: problem context and grounding files, exact target artifact, exact file scope, and required constraints.

Write a separate 3-to-6-criterion gradeable rubric kept hidden from runners (visible only to the judge and you).

## Phase 2. Compete in parallel

Before an implementation run, confirm architecture framing via [architect](../architect/SKILL.md) (or frame shared contracts in Phase 1) and commit all prerequisite types, contracts, and grounding files to `HEAD`.

Launch 2 or 3 runners from distinct enabled vendor families (`mode: "async"`) with `Worker Rules`:

- **Implementation run.** `delegate_task` with `role: "implementation"`, `isolation: "worktree"`, and mandatory [tdd](../tdd/SKILL.md).
- **Read-only design run.** `delegate_task` with `role: "design"`, `isolation: "shared"`, forbidding repo edits and assigning disjoint scratch paths if drafts are written.

Launch every runner in one wave before reading any output. Require each runner to return its artifact plus a short rationale listing rejected alternatives. Never share one candidate's output with another runner.

Handle vendor and runner gaps:

- **Fewer than 2 distinct vendor families enabled.** Report the gap. Ask the user before repeating a vendor in `interactive` mode. In `unattended` mode, repeat an enabled vendor, log it in `decisions.tsv` when active, and never mislabel repeated arms as distinct vendors. Never silently substitute a user-pinned model.
- **Runner dropout.** Continue with remaining candidates and report the dropout.
- **Fewer than 2 candidates finish.** Skip Phases 3 through 5 and report `no comparison` plus the dropout. Ask whether to retry Phase 2 or evaluate the lone artifact outside `/arena`, or stop with the gap in `unattended` mode.

## Phase 3. Run a cross-vendor judge

When at least 2 candidates finish, dispatch one read-only judge from a vendor family distinct from the parent thread (`delegate_task`, `role: "review"`, `isolation: "shared"`, `mode: "async"`). Pass the brief, rubric, and neutrally labeled candidates (`Candidate A`, `Candidate B`) with rationales and paths or commit ranges. Omit model names, vendor names, and your own scores.

Require per-criterion scores, rationale, and one recommended base. If parent vendor is unknown, pick an enabled flagship and note the check skipped. Retry once on a different vendor if the judge call fails. If no distinct vendor succeeds, skip the judge and state why (never treat a same-vendor judge as cross-vendor).

## Phase 4. Pick one base

Read every candidate (full diffs for code) and score against the rubric while the judge runs. When your scores disagree with the judge, inspect both rationales and candidate rationales before deciding. Break ties by cleaner boundary or smaller API.

## Phase 5. Hand-graft

Pull 1 or 2 concrete winning ideas from rejected candidates into the base by hand without pasting sections verbatim. For code runs, integrate the base first and apply grafts via a worker under [agent-dispatch](../agent-dispatch/SKILL.md) and [tdd](../tdd/SKILL.md).

If candidates converge, keep the consensus shape without grafting. If viable candidates diverge across incompatible architectures, let the Phase 1 rubric decide without averaging them. Reframe and rerun from Phase 1 only when an identified gap in the brief or rubric prevents deciding.

## Phase 6. Verify

- **Implementation run.** Route synthesized code through [verify](../verify/SKILL.md), then [ship](../ship/SKILL.md) when delivery is requested after `PASS` or `PASS+NOTES`.
- **Design run.** Check all constraints and failure modes, escalate high-risk designs to [interrogate](../interrogate/SKILL.md), and hand back to [architect](../architect/SKILL.md).

If verification uncovers a missed defect that a rejected candidate caught, return to Phase 5 and graft its fix. Otherwise treat it as a Phase 1 gap and rerun.

## Output

Deliver one synthesized artifact (or `no comparison` when fewer than 2 candidates finished) with a 6-item synthesis note:

- **Chosen base** (or `no comparison`)
- **Judge verdict**
- **Grafted ideas** (by neutral label, or none)
- **Rejected approaches**
- **Convergence and dropouts**
- **Verification status**
