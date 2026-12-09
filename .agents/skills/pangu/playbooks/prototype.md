# Prototype

Run throwaway experiments under `.tmp/` to settle an empirical fork before writing production code. Keep this playbook separate from [product-design](../../product-design/SKILL.md).

`.tmp/` prototype code is the sole full exemption from [tdd](../../tdd/SKILL.md) and must never enter tracked production paths.

## Define the decision

Name the empirical fork (layout, interaction feel, timing, or behavior), the caller (`product-design`, `multi-phase-plan`, `feature`, or standalone), and the session mode (`interactive` or `unattended`). If no executable fork exists, return `no executable fork` using the caller-exit table below.

## Gather references when visual direction is open

Skip this step if direction is set or the fork is purely behavioral. Otherwise search prior art and summarize a short moodboard. Let the user pick directions in `interactive` mode, or pick the 2 or 3 strongest directions in `unattended` mode (logging the choice in `decisions.tsv` when active).

## Build isolated variants

Forbid edits to tracked files. Build 2 or 3 competing variants in disjoint `.tmp/` directories using the lightest stack possible (include one variation the user did not request when space allows):

1. Dispatch parallel workers via `delegate_task` (`role: "implementation"` or `"design"`, `isolation: "shared"`) under [agent-dispatch](../../agent-dispatch/SKILL.md). Assign disjoint `.tmp/<variant>` paths, forbid tracked edits, and state the `.tmp/` throwaway TDD exemption override per [the worker rules](../worker.md).
2. Put variants behind one labeled switcher or runnable comparison script.
3. Skip production frameworks, tests, and reusable abstractions.

## Observe real outputs

Observe every variant on the real channel and collect raw evidence:

- Use T3 `preview_*` tools for screenshots when browser work is requested.
- Use `html_preview` then `html_render` for visual layout comparisons.
- Record raw timings and logs for runtime or script checks.

## Report and route by caller

Present every variant's `.tmp/` path, observed evidence and tradeoffs, one recommended direction, and explicit outcome (`settled`, `inconclusive`, or `no executable fork`). State plainly that `.tmp/` code is throwaway and never copy it into production.

| Caller | When `settled` | When `inconclusive` or `no executable fork` |
| --- | --- | --- |
| `product-design` (or `Draft` `product-design.md` exists) | Return evidence and direction to [product-design](../../product-design/SKILL.md) to settle the contract. | Return outcome to [product-design](../../product-design/SKILL.md) to keep `Draft` and stop or rescope (never loop back here). |
| `multi-phase-plan` | Return evidence and direction to [multi-phase-plan](multi-phase-plan.md) to write `doc/<slug>/plan.md` without coding. | Return outcome to [multi-phase-plan](multi-phase-plan.md) to hold and rescope without freezing an unsettled fork. |
| Standalone prototype | Present comparison and stop for user direction. | Report finding and stop. |
| Implementation caller (`feature` or `pangu` with settled bounds) | Hand chosen direction to [architect](../../architect/SKILL.md) and [feature](feature.md) for TDD implementation. | Report blocker or route to [architect](../../architect/SKILL.md) if no fork blocks design. |
