# Prototype

Run throwaway experiments to settle an empirical question before you build production code. Keep this playbook separate from [the product-design skill](../../product-design/SKILL.md).

This playbook is the only code workflow exempt from [the tdd skill](../../tdd/SKILL.md). That exemption applies only because prototype code stays in an isolated `.tmp/` directory and never enters tracked production paths.

## Define the decision

Name the concrete empirical decision to settle, such as layout, interaction feel, timing, or a behavior fork. If no fork exists, exit this playbook. Route the task to [the architect skill](../../architect/SKILL.md) and [the feature playbook](feature.md).

## Gather references when the design space is open

When visual or interaction direction is open, search for prior art before anyone builds variants. Summarize a short moodboard of themes, palettes, and layouts, and let the user pick directions to explore. Skip this step when the direction is already set or when the fork is purely behavioral.

## Build isolated variants

Forbid all edits to tracked repository files. Optimize for speed over polish with the lightest stack or smallest script that tests the fork. Build 2 or 3 competing variants in disjoint `.tmp/` directories, and include at least one variation the user did not ask for when the design space allows it:

1. Dispatch parallel workers through `delegate_task` with `isolation: "shared"` under [the agent-dispatch skill](../../agent-dispatch/SKILL.md). Assign each worker a disjoint `.tmp/<variant>` directory and forbid all edits to tracked files.
2. Place the variants behind one switcher or one runnable comparison script with every variant labeled.
3. Skip production frameworks, tests, and reusable abstractions so you can discard weak variants cheaply.

## Observe real outputs

Observe every variant on the real channel. Live observation is the test here, not a unit assertion. Collect raw evidence that matches the question:

- If the request includes browser work, capture screenshots with T3 `preview_*` tools.
- When the user asks for a visual comparison, inspect the layout with `html_preview` first, then display the variants with `html_render`.
- For runtime or script checks, record raw timing numbers and output logs.

## Report and hand off

Present the comparison to the user with these items:

- List every variant and its `.tmp/` path.
- Show the observed evidence and concrete tradeoffs.
- Recommend one direction.
- State plainly that all prototype code in `.tmp/` is throwaway.

Never copy `.tmp/` code into production. Hand the chosen direction to [the architect skill](../../architect/SKILL.md) and [the feature playbook](feature.md) for real TDD implementation.
