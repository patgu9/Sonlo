---
name: sharpen
description: "Deepen an underspecified task or bug prompt without expanding the scope, and return the rewritten prompt without executing the task. Use /sharpen or invoke this skill on demand from pangu or product-design."
disable-model-invocation: true
---

# Sharpen

Rewrite an underspecified prompt to make the task deeper, not wider. Do not execute the task or edit repository files inside `sharpen`.

Run `/sharpen` on demand before any playbook or from `pangu`. Common inputs include vague feature prompts and bug reports.

## Answer four points first

Before you rewrite the prompt, answer four concrete points:

1. Identify what a strong specialist would do on this task that the prompt omits.
2. Name the primary sources to inspect instead of summaries or secondhand reports. Examples are source files, git history, logs, traces, and inputs that fail.
3. List the concrete methods and tools to use.
4. Define an objective outside check that proves the result is right. Do not accept the agent's self-report or the user's judgment as proof.

## Rewrite the prompt

Apply these rules to the rewritten prompt:

- Ask for the omitted specialist work, the primary sources, the methods and tools, and the outside check.
- Keep the original scope fixed. Add depth to the task, not extra goals or unrelated work.
- When an experiment can settle a choice, tell the agent to run an experiment or build a throwaway prototype. Require the agent to recommend an option based on the observed results.
- For product or preference choices that no experiment can settle, tell the agent to leave them to the user.

## Present the result and stop or continue

Output the four short answers first, then the rewritten prompt. Omit any extra commentary.

When the user runs `/sharpen` outside another skill, stop without executing the task so the user can confirm or edit the rewritten prompt.

If you run this skill as an on-demand pre-step inside `pangu` or `product-design`, continue into the active stage or playbook with the rewritten prompt. Pause only if unresolved user or product forks remain.
