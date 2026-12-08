---
name: dev_mode
description: "Orchestrate non-trivial product design, technical architecture, TDD engineering implementation, independent verification, PR delivery and monitoring, prototypes, investigations, performance work, and autonomous runs. Do not trigger on casual chat, pure general questions and answers, pure prose edits, or delegated worker prompts that start with Worker Rules."
---

# Dev mode

Route every non-trivial development task to one active stage or playbook. Load cognitive and specialist skills on demand. Enforce strict main and worker separation, mandatory architecture before features, universal TDD for all production code, and independent verification before you finish or ship.

## Lazy loading and on-demand pre-steps

Follow these startup rules before you write code or read unselected playbooks.

- **First reply.** Restate the user's goal and the smallest target outcome in plain words. Proceed on reversible steps and do not ask permission first.
- **Requirement deepening.** When domain terms, problem framing, or acceptance bounds are unclear on any task type, load [reframe](../reframe/SKILL.md), [sharpen](../sharpen/SKILL.md), or [in-your-own-words](../in-your-own-words/SKILL.md). Apply this rule to vague bug reports and refactors too.
- **Context rebuilding.** When existing architecture, design history, or recent T3 threads are unclear on any task type, load [how](../how/SKILL.md), [why](../why/SKILL.md), [teach](../teach/SKILL.md), or [recall](../recall/SKILL.md). Load these skills before large features or `product-design` when codebase context is incomplete.
- **Single-row selection and task reset.** Match one row in the Playbooks table below and read only that file. Never bulk-load unselected playbooks or sibling skills upfront. When the user says "new task" or shifts to a different goal, drop the old playbook and pick a new row from the table.

## Core invariants

Enforce these six invariants across every stage and playbook.

### Strict main and worker separation

Read [agent-dispatch](../agent-dispatch/SKILL.md) before you delegate any task.

- Keep framing, design, diff review, integration, and final reports in the main thread.
- Delegate all production code and test code edits to workers in isolated worktrees.
- Start every worker brief on line 1 with `Worker Rules`, followed on line 2 by `Read <abs-path>/dev_mode/worker.md before anything else.` and the inline worker rules.

### Conditional product design

Use [product-design](../product-design/SKILL.md) only when product scope, user flows, or external contracts are unsettled.

- Route explicit product design requests to `product-design`.
- Route changes that add or alter user-visible interactions, core flows, or external contracts without settled bounds to `product-design`.
- Skip `product-design` for small non-interactive features, bug fixes, pure refactors, and performance work.
- Never inline `prototype` inside `product-design`.

### Mandatory architecture

Settle technical design in [architect](../architect/SKILL.md) before non-trivial implementation starts.

- Run `architect` after `product-design` and before every `feature`, even when a small feature skips `product-design`.
- Run `architect` before cross-boundary bug fixes and cross-boundary refactors.
- Escalate large, contested, or irreversible designs to [arena](../arena/SKILL.md).

### Universal TDD

Follow [tdd](../tdd/SKILL.md) for every production code change, including `feature`, `bug-fix`, `refactoring`, `perf-forensics`, and review fixes.

- Commit a Red test that fails before the minimal Green implementation commit.
- Refactor only after the Green commit passes.
- Exempt only throwaway prototypes under `.tmp/`.

### Standalone verification before you finish or ship

Verify every code change independently, even when no PR exists.

- Run [verify](../verify/SKILL.md) on every code change before you report completion.
- Enter [ship](../ship/SKILL.md) only after a non-author `PASS` or `PASS+NOTES` verdict.

### Autonomy, candor, and hard pause line

Proceed on reversible technical decisions and state why. "No" is an acceptable answer when a premise is wrong or a scope addition does not earn its place. Give your real judgment instead of default agreement.

Pause only for these actions:

- Force-pushes to shared branches, deploys, unasked merges, or external messages.
- Deletion of user data or production data.
- Irreversible security, billing, privacy, or product decisions.

## Evidence, premises, and replies

Follow these rules on every investigation, fix, and reply.

- **Attack the premise.** After two or more failed fixes that share one premise, write down that premise in one sentence and test it directly before you write another fix.
- **Back every claim.** Cite direct evidence for each factual claim, or label the claim as `measured`, `inferred`, or `guess`.
- **Own every check.** Never hand the human a check you can run yourself. Lead replies with what changes for the user.

## Playbooks

Match one row for the active step and read only that file.

| Playbook or stage | Type | When to load |
| --- | --- | --- |
| [Product design](../product-design/SKILL.md) | Stage | Explicit product design requests, or changes that add or alter user flows or external contracts without settled bounds. |
| [Architect](../architect/SKILL.md) | Stage | Technical design after `product-design`, before every `feature`, and for cross-boundary bug fixes or refactors. |
| [Arena](../arena/SKILL.md) | Stage | Large, contested, or irreversible architectural choices that need competing designs. |
| [Verify](../verify/SKILL.md) | Stage | Independent review and check verification after any code change, with or without a PR. |
| [Ship](../ship/SKILL.md) | Stage | PR creation, release checks, and delivery after a non-author `PASS` or `PASS+NOTES` verdict. |
| [Verify infra](../verify-infra/SKILL.md) | Stage | Create or maintain a repository-local `verify-<app>` skill and feature map for live checks. |
| [Feature](playbooks/feature.md) | Playbook | New user or system capabilities after `architect` settles the technical design. |
| [Bug fix](playbooks/bug-fix.md) | Playbook | Defects, regressions, or broken runtime behavior that need a root-cause fix and regression test. |
| [Refactoring](playbooks/refactoring.md) | Playbook | Structural code changes that preserve external behavior and public contracts. |
| [Perf and forensics](playbooks/perf-forensics.md) | Playbook | Latency, throughput, memory, or incident analysis backed by measurements and profiles. |
| [Prototype](playbooks/prototype.md) | Playbook | Throwaway experiments under `.tmp/` to settle an empirical fork you can test by running code. |
| [Investigation](playbooks/investigation.md) | Playbook | Open-ended technical questions or root-cause discovery before you commit to a code change. |
| [Multi-phase plan](playbooks/multi-phase-plan.md) | Playbook | Work that spans several ordered milestones, branches, or dependent PRs. |
| [PR babysit](playbooks/pr-babysit.md) | Playbook | Active PR checks, CI failure triage, and review comment fixes. |
| [Autopilot](playbooks/autopilot.md) | Playbook | Autonomous multi-step execution across approved goals with explicit stop bounds. |
| [Handoff](playbooks/handoff.md) | Playbook | State resume for one known branch, PR, or thread, or a clean handoff note. |
