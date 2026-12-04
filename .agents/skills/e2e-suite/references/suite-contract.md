# E2E Suite Contract

## Configuration and Edit Scope

Read `<project-root>/AGENTS.md` under `## Workflow Conventions` for project overrides:

| Setting | Default | Rule |
| --- | --- | --- |
| `docs_root` | `doc` | Root folder under `<project-root>` for Git-tracked workflow docs |
| `engineering_docs_lang` | `en` | Prose language for feature maps, harness docs, and run reports; user overrides win |

Write prose in the resolved language using [Technical Writing](../../technical-writing/SKILL.md). Keep directory slugs, filenames, metadata keys, template headings, state literals (`clean`, `changed`, `blocked`, `verified-unreachable`), and IDs (`SC<n>`, `F<n>`, `F<n>-AC<m>`, `F<n>-E<m>`, `C<k>`) in ASCII.

### Strict Edit Scope and Ownership Boundaries

Restrict every edit to verification assets:

| Boundary | Owned Targets |
| --- | --- |
| Allowed edits | Project end-to-end (E2E) test files (`e2e/`, `tests/e2e/`, `playwright/`), harness lifecycle helpers (`launch`, `doctor`, `seed`, `cleanup`), fixture or seed scripts, feature maps (`features/`), project-local verification skills (`.agents/skills/verify-<app>/`), and user-confirmed E2E devDependencies during bootstrap |
| Forbidden edits | Production application source code, database schema migrations, unit tests owned by active slices, `product-design.md`, `tech-design.md`, `architecture.md`, `progress.md`, `verification.md`, `code-review.md`, `qa-report.md`, and `features.json` |

Follow these workflow timing and handoff boundaries:

- **Upstream inputs:** Read approved `F<n>-AC<m>`, `F<n>-E<m>`, `C<k>`, `non_evidence` rules, `tech-design.md` `QA Harness` notes, `change-review` `CR<n>` harness findings, and `qa-report.md` harness blocks.
- **Active-task timing:** Run `e2e-suite` as the post-integration handoff declared in `tech-design.md` (never as an `S<k>` build slice), after `implement-slice` integrates all slices and before `change-review` and `qa-verify`. This ordering lets `change-review` audit code and tests together and lets `qa-verify` run live checks cold.
- **Branch, commit, and sensor handoff:** Verify a clean working tree on the `progress.md` task branch (or create a dedicated `test/e2e-<slug>` branch on standalone audits without `progress.md`). Never edit or commit on protected branches (`main`, `master`, `develop`, `release/*`) or detached `HEAD`. For `changed` runs, commit scoped E2E paths only and run affected repo sensors plus the live prove-before-handoff pass on that commit. On active tasks (`changed` or `clean`, including `CR<n>` or `qa-verify` harness fixes), return the verified commit SHA, harness runbook path (`.agents/skills/verify-<app>/SKILL.md` or `<e2e_root>/README.md`), concrete E2E commands per `C<k>`, and raw live proof so `implement-slice` refreshes `verification.md` before `change-review`. On standalone audits, hand committed changes directly to human review.
- **Regression and hook routing:** If an E2E run confirms a production defect, route it to `implement-slice` or `bugfix`. If production code lacks testability hooks (readiness signals, seed flags, or selectors), route those hooks to `implement-slice` or `feature-tech-design`. Never patch production code.

## Deliverable Layout (Project Conventions First)

Follow the repo's existing E2E directory and test runner first. When no convention exists, store durable assets in these committed locations:

| Asset | Purpose | Template |
| --- | --- | --- |
| E2E test specs | Runnable behavioral tests covering user journeys, boundaries, and `F<n>-E<m>` rejections | Repo-native runner (Playwright, terminal, or HTTP runner) |
| Harness helpers | Runnable `launch`, `doctor`, `seed`/`reset`, and `cleanup` commands with invocation docs | Repo scripts or `<verify-skill>/scripts/` |
| Feature map | `features/README.md` index plus one 4-H2 user-view recipe per feature | [Index](../assets/feature-map-index-template.md), [Feature entry](../assets/feature-entry-template.md) |
| Project-local verify skill (optional) | Cold-start agent runbook (`.agents/skills/verify-<app>/SKILL.md` or `<e2e_root>/README.md`) | [Verify skill](../assets/verify-skill-template.md) |

Commit durable scripts, harness helpers, and feature maps to Git so agents and continuous integration run identically. Keep transient maintenance run notes in a local scratch path outside Git (for example, `/tmp/e2e-suite-<slug>/`).

## Behavioral E2E Test Standards

Every E2E test script written or updated by `e2e-suite` must obey three hard rules:

1. **Two-edit behavioral check:** Every test must fail if observable user behavior breaks (wrong output, skipped or doubled side effect). It must keep passing if internal code changes without changing observable behavior.
2. **Real user paths and `non_evidence` compliance:** Drive public user interfaces, command-line boundaries, or HTTP endpoints. Never call internal setters, test-only backdoors, or mocks banned by `features.json` `non_evidence`.
3. **Isolation, scoped cleanup, and proof hygiene:** Isolate ports, disposable data directories, browser contexts, and terminal sessions per run. Stop only process IDs or sessions started by this run; never kill by process name (`pkill`/`killall`). Preserve proof artifacts across cleanup, and redact secrets before committing logs.
