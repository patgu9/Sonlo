---
name: blast-radius
description: "Find downstream breakage that a diff may cause beyond grep hits. Run real code to prove the main safety fact. Use for /blast-radius or on demand from verify, investigation, or dev_mode."
disable-model-invocation: true
---

# Blast radius

Find non-obvious cross-layer breakage that a diff may cause. Do not stop at a list of direct callers from grep.

Run `/blast-radius` on demand or from `verify`, `investigation`, or `dev_mode`. Use `/blast-radius` as a companion to [the how skill](../how/SKILL.md) and [the why skill](../why/SKILL.md).

## Apply the five proof levels

Do not trust your own writeup. Prove each safety fact that the diff depends on at the highest level that is cheap to reach. State the level where proof stopped. These five levels rank proof from weakest to strongest:

1. An assertion alone proves nothing. Treat level 1 as unproven.
2. A citation gives a real `file:line` in the repository or in the source of a pinned dependency.
3. A step-by-step walkthrough shows that callers cannot reach the failure path.
4. An executable test or script calls the real code and fails with an explicit error when the safety fact is false.
5. A live check confirms the safety fact in the running app.

## Trace breakage and prove safety

Run these steps in order:

1. Inspect the diff, the changed symbols, the commits, and any implicit behavior changes.

2. Identify the single main safety fact that the diff depends on. Spend your effort to prove or disprove that fact. Do not list vague guesses.

3. Trace beyond grep hits. For a broad trace, follow [the agent-dispatch skill](../agent-dispatch/SKILL.md) to delegate work to a read-only `research` subagent. Cover five areas that grep misses:
   - Read the source of each pinned dependency and any local patch to it.
   - Trace callers several hops downstream from the changed symbols.
   - Check microtasks, lifecycle timing, and teardown timing.
   - Verify JSON formats, wire formats, database columns, and code in another language that reads the same bytes.
   - Inspect feature flags and config schemas.

4. Rate each confirmed risk by real likelihood and real impact. Attach an exact `file:line` citation to each risk. Keep cleared items separate. Treat a search that finds nothing as a valid answer. Never invent callers or APIs.

5. Prove the safety fact at level 4 or level 5. Run a focused read-only probe script in `.tmp/` or inside an isolated worktree against the real function or shipped dependency, and leave tracked files clean. Record the raw output.

6. When the diff is wide or high-stakes, escalate to [the arena skill](../arena/SKILL.md) or [the interrogate skill](../interrogate/SKILL.md). Use multiple models to look for different failures.

## Write the report

Include five parts in the report:

- **What changed.** Summarize the diff, the changed symbols, and any implicit behavior changes.
- **Safety proof.** State the main safety fact, the proof level you reached, and the proof. Include raw output from level 4 or level 5. If proof stopped at level 1 or failed, mark the safety fact `unproven`.
- **Confirmed risks.** Record each risk with what breaks, its exact `file:line`, real likelihood, real impact, and how to check it. Paste the proof for important risks.
- **Cleared items.** List each path or caller that you checked. State why each one is safe.
- **Before you merge.** Name the cheapest test or reproduction that catches the bug. Include the script you wrote. Route any new regression test to an `implementation` worktree worker under [the agent-dispatch skill](../agent-dispatch/SKILL.md) and [the tdd skill](../tdd/SKILL.md).

Before you reply, edit the report with [the unslop skill](../unslop/SKILL.md). If the report goes anywhere public, strip all private context.
