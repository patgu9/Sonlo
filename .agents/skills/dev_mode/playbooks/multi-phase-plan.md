# Multi-phase plan

Write a plan-only document for cross-module or multi-PR work. Never write production code during this playbook.

If the change modifies only 1 or 2 files and has an obvious shape, skip this playbook. Route the task to [the architect skill](../../architect/SKILL.md) instead.

## Gather required context

Collect missing context before you write the plan:

- When the goal, domain terms, or acceptance bounds are unclear, load [the reframe skill](../../reframe/SKILL.md), [the sharpen skill](../../sharpen/SKILL.md), or [the in-your-own-words skill](../../in-your-own-words/SKILL.md) on demand.
- For unfamiliar modules, load [the how skill](../../how/SKILL.md), [the why skill](../../why/SKILL.md), or [the recall skill](../../recall/SKILL.md) on demand.
- If user-visible work lacks product bounds, run [the product-design skill](../../product-design/SKILL.md) first.
- Settle open empirical forks through [the prototype playbook](prototype.md) before you freeze the plan. Ask the user only about product or preference calls that no experiment can settle.

## Write the plan file

Write one concise plan file at `doc/<slug>/plan.md` by default, with a top summary and one section per PR. Keep each PR to one verifiable change with its own evidence.

Include these items in the top summary:

- State the goal.
- List all PR IDs in merge order.
- Show the dependency graph with PRs that branch independently from trunk and PRs that wait on earlier PRs.
- Name the exact files that each PR modifies.

Add one section per PR with checkboxes for these items:

- Record dependencies and the exact files that the PR modifies.
- Outline the core architecture shape and the observable result the PR delivers. Note that each PR still completes [the architect skill](../../architect/SKILL.md) before implementation starts.
- Define the mandatory TDD tests under [the tdd skill](../../tdd/SKILL.md).
- Specify a live verification scenario on the real runtime channel with an explicit pass predicate.
- When performance is relevant, name the metric, the performance probe, the trunk baseline measured first, and the failing threshold.

Unit tests alone do not verify a PR. Require every applicable TDD, live verification, and performance box to pass before a PR counts as verified. Mark every user-interaction PR for human review before merge.

## Return the plan and stop

Reply with the plan file path, the dependency summary, the PRs marked for human review, and what stays unproven.

Stop after that reply. Do not start execution until the user gives explicit approval. After approval, route authorized multi-PR runs to [the autopilot playbook](autopilot.md), or execute each PR in order through [the architect skill](../../architect/SKILL.md), its implementation playbook, [the verify skill](../../verify/SKILL.md), and [the ship skill](../../ship/SKILL.md).
