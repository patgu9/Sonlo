# Multi-phase plan

Write a plan-only document for cross-module or multi-PR work. Never write production code during this playbook.

Skip this playbook for obvious 1-to-2-file changes and route to [architect](../../architect/SKILL.md) instead.

## Gather required context

- Run [product-design](../../product-design/SKILL.md#when-to-run-and-status-values) first only when its narrow triggers apply.
- Settle open empirical forks through [prototype](prototype.md) before freezing the plan. If `prototype` returns `inconclusive` or `no executable fork`, hold the plan and ask or rescope.
- Ask the user only about product or preference calls no experiment can settle.

## Write `doc/<slug>/plan.md`

Keep each PR to one verifiable change with its own evidence.

Include in the top summary:

- Goal.
- PR IDs in merge order.
- Dependency graph (PRs branching independently off trunk versus stacked PRs).

Add one section per PR with checkboxes for:

- Dependencies and exact files modified.
- Core architecture shape and observable result (noting each PR still completes [architect](../../architect/SKILL.md) before coding).
- Mandatory TDD tests under [tdd](../../tdd/SKILL.md).
- Live verification scenario on the real channel with an explicit pass predicate.
- When performance matters: metric, probe, trunk baseline measured first, and failing threshold.

Require every applicable TDD, live verification, and performance box to pass before a PR counts as verified. Mark every user-interaction PR for human review before merge.

## Return the plan and stop

Reply with the plan file path, dependency summary, PRs marked for human review, and what stays unproven. Stop without executing until the user explicitly approves.

After approval, choose one route:

- For authorized multi-PR autonomous runs, route to [autopilot](autopilot.md) with explicit publication authority.
- For step-by-step execution, run each PR in order through [architect](../../architect/SKILL.md), its implementation playbook, [verify](../../verify/SKILL.md), and [ship](../../ship/SKILL.md) when publication or delivery is requested.
