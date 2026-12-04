---
name: e2e-suite
description: Generate and maintain durable end-to-end (E2E) test scripts, harness helpers (`launch`, `doctor`, `seed`, `cleanup`), and a user-facing feature map. Use after `implement-slice` integrates slices and before `change-review` and `qa-verify` when user-facing journeys change or a live harness is missing. Also use for `change-review` `CR<n>` E2E/harness/map fixes, `qa-verify` harness blocks, or standalone audits. Edits only E2E tests, harness helpers, and verification maps; never edits production code, build records, or `features.json`. Skip for active slice work (`implement-slice`), bug fixes (`bugfix`), code review (`change-review`), or black-box sign-off (`qa-verify`).
---

# E2E Suite

## Goal

Generate and maintain live-proven end-to-end (E2E) scripts, harness helpers, and a user-facing feature map that `qa-verify` and future agents can run cold.

## Core Constraints & Decision Gates

1. **Enforce config, edit scope, and timing ([Suite contract](references/suite-contract.md#configuration-and-edit-scope)):**
   - Read `<project-root>/AGENTS.md` under `## Workflow Conventions` for `docs_root` and `engineering_docs_lang`.
   - Write prose using [Technical Writing](../technical-writing/SKILL.md) with ASCII slugs, filenames, state literals, and IDs.
   - Edit only E2E test files, harness helpers, fixtures or seeds, feature maps, and project-local verification skills.
   - Never edit production code, migrations, slice unit tests, design docs, build records, or `features.json`.
   - During an active task, run `e2e-suite` after `implement-slice` integrates slices and before `change-review` and `qa-verify`.
   - Use a clean task branch from `progress.md` (or `test/e2e-<slug>` for standalone audits). Commit scoped E2E paths only.
   - On active tasks (`changed` or `clean`), return the verified commit SHA, harness runbook path, concrete E2E commands, and raw live proof so `implement-slice` refreshes `verification.md` before `change-review`. Route confirmed product regressions to `implement-slice` or `bugfix`.
2. **Bootstrap Mode — inspect, generate, and prove live ([Bootstrap protocol](references/bootstrap-protocol.md#repo-interview-and-asset-generation)):**
   - Inspect the repo first and require a working base before generating assets.
   - Reuse repo-native harnesses first; confirm with the user before adding new project dependencies.
   - Generate lifecycle helpers (`launch`, read-only `doctor`, `seed`/`reset`, process-ID `cleanup`), behavioral E2E scripts, and a 4-H2 user-view feature map.
   - If the repo uses project-local skills, generate `verify-<app>/SKILL.md` from [verify-skill-template.md](assets/verify-skill-template.md); otherwise save the runbook (without YAML frontmatter) at `<e2e_root>/README.md`. Colocate `features/` beside the chosen runbook.
   - **Prove before handoff:** Run `launch` → `doctor` → all newly generated active-task E2E scripts (or `≥ 1` mapped script on brownfield bootstraps without active `features.json`) → capture proof → `cleanup` → verify proof survived.
3. **Maintain Mode — source wave, live pass, and triage ([Maintenance protocol](references/maintenance-protocol.md#six-step-maintenance-pass)):**
   - Reconcile the index, inspect source in parallel (`≤ 6` concurrent read-only readers per wave; active tasks scope to affected features plus core smoke), merge recipes, and sweep Git churn.
   - Run a live pass holding three invariants: Doctor before trust, proof survival across cleanup, and zero orphan residue.
   - Apply three-way triage: fix map drift, fix and re-drive test or harness gaps, and route product regressions out.
   - End with one outcome: `clean`, `changed` (edited files re-read), or `blocked` (exact prerequisite and command tried).
   - Mark skipped paths `verified-unreachable` with the unmet prerequisite; never substitute another entry point.

## Working References

Read these references for full contracts and templates:

| Reference | When to read |
| --- | --- |
| [Suite contract](references/suite-contract.md) | Config defaults, strict edit scope, workflow timing, deliverable layout, and E2E test standards |
| [Bootstrap protocol](references/bootstrap-protocol.md) | Repo inspection, working-base gate, lifecycle helpers, feature-map seeding, and prove-before-handoff gate |
| [Maintenance protocol](references/maintenance-protocol.md) | Outcomes, parallel source wave, three-invariant live pass, unreachable and quarantine rules, and three-way triage |
| Templates | [Verify skill](assets/verify-skill-template.md), [Feature map index](assets/feature-map-index-template.md), [Feature entry](assets/feature-entry-template.md) |

## Gotchas

1. **Shipping unproven E2E scripts:** Creating scripts without running `launch` → `doctor` → mapped E2E script → `cleanup` → proof-survival check live.
2. **Hiding product bugs in test edits:** Weakening assertions or rewriting the feature map to match broken app behavior instead of reporting a regression.
3. **Crossing code or gate boundaries:** Patching production code or setting `qa_verified` or `gates.*` reserved for `qa-verify`.
4. **Substituting entry points or running out of order:** Marking a skipped entry point passed through another route instead of `verified-unreachable`, or running after `change-review`.
5. **Unsafe teardown or shared-instance collisions:** Killing processes by name (`pkill`), driving a user's running instance instead of halting `blocked`, or deleting proof during cleanup.
