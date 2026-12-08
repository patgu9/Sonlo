---
name: how
description: "Explain subsystem architecture, runtime flow, and mental models in read-only mode. Answer questions about how a subsystem works, and about placement, ownership, and layers. Cover where code belongs, which package owns a behavior, and whether a change fits the right layer. Run /how or load this skill on demand from dev_mode before you edit code. Use why for historical motivation."
disable-model-invocation: true
---

# How

Explore the codebase in read-only mode to explain how a subsystem works before you edit code. Answer where code belongs, which package owns a behavior, and whether a change fits the right layer. Never edit repository files during `/how`.

## Set the scope

Check the request before you read any file.

- If the user asks about historical motivation, direct the user to [the why skill](../why/SKILL.md).
- When the scope is ambiguous, state your interpretation and explore. The user can redirect.
- For a broad codebase trace, follow [the agent-dispatch skill](../agent-dispatch/SKILL.md) so raw file dumps stay outside the main thread.
- When you need to inspect only one small file, read that file in the main thread.

## Dispatch and brief the subagent

Delegate a broad codebase trace to one read-only `research` subagent that explores and writes the walkthrough in one pass. For cross-model or asynchronous work, call `delegate_task` with `role: "research"` instead.

Include the user's question and your stated scope in the brief. State that the subagent has read-only access and must not edit repository files. Instruct the subagent to write a walkthrough for a senior engineer who does not know the subsystem. The reader should gain a clear mental model and understand the architecture well enough to work in the subsystem with confidence.

Ask the subagent to cover these four areas:

- Map the subsystem boundaries, layer rules, and package ownership with exact `file:line` citations.
- Trace the runtime data flow and control flow across modules.
- Document the key state transitions, invariants, and integration points.
- List the failure modes and non-obvious edge cases.

For placement, ownership, or layer questions, tell the subagent to name the target package and cite the layer boundary.

## Present the walkthrough

Review the subagent's walkthrough before you reply. Preserve its structure and prose. Do not rewrite the walkthrough as a whole.

1. Confirm that every claim has an exact `file:line` citation.
2. Make only light edits for clarity, conversation context, and [the unslop skill](../unslop/SKILL.md) rules.
3. Present the cited walkthrough without raw file dumps.
