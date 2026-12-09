# Investigation

Write read-only explanations, impact analyses, and option comparisons. Never edit production code during an investigation.

## Run on-demand pre-steps

Before you inspect raw files yourself, route each part of the question to the relevant on-demand skill:

- When the problem statement is unclear, run [the reframe skill](../../reframe/SKILL.md), [the sharpen skill](../../sharpen/SKILL.md), or [the in-your-own-words skill](../../in-your-own-words/SKILL.md).
- To trace runtime flow and module boundaries, run [the how skill](../../how/SKILL.md).
- If the user asks for historical rationale, run [the why skill](../../why/SKILL.md).
- When the user needs a progressive walkthrough, run [the teach skill](../../teach/SKILL.md).
- To reconstruct recent threads, branches, and project state, run [the recall skill](../../recall/SKILL.md).
- If you must assess cross-layer breakage risk, run [the blast-radius skill](../../blast-radius/SKILL.md).

## Deliver the findings

Match the response structure to the question:

- For explanations and impact analyses, write a cited overview, key mechanics, file locations, and non-obvious edge cases.
- If the user compares options, write a tradeoffs table and one candid recommendation.
- For confirmation checks, state your candid judgment with concrete reasons, and say "no" when the evidence does not support the proposal.

Cite exact `file:line` paths, commits, or logs for every factual claim, and label any unverified inference as `inferred` or `guess`. If the user's premise is false, challenge the premise and cite the evidence.

## Clean and hand off

Before you respond, edit the final reply with [the unslop skill](../../unslop/SKILL.md).

Do not run `architect`, `verify`, or `ship` during a read-only investigation. If the user asks for follow-up code changes, exit this playbook and return the request to [pangu](../SKILL.md) to route the edit workflow.
