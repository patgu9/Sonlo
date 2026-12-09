---
name: verify-infra
description: "Create or maintain a repository-local verify-<app> verification skill and feature map for any application stack. Agents use this skill to drive the live application and collect proof. Run /verify-infra or route from pangu."
disable-model-invocation: true
---

# Verify infra

Create or maintain a repository-local `verify-<app>` live verification skill and feature map. Run Mode 1 when none exists, or Mode 2 when application code drifts from an existing `verify-<app>`.

## Mode 1. Create `verify-<app>`

Write the skill for an agent reading cold.

### Inspect the repository first

Read source and docs before asking the user anything. Gather five facts:

- **Primary channel.** Web UI, desktop app, mobile app, CLI, TUI, API, or library (note secondary channels).
- **Local startup.** Documented start command, ports, migrations, seed data, env vars, and auth steps.
- **Programmatic driver.** Pick an existing repo driver first (Playwright, PTY, HTTP). Otherwise match the channel:

| Channel | Default driver |
| --- | --- |
| Web or web-view desktop app | Browser automation or CDP (or T3 `preview_*` when browser work is requested) |
| Native desktop app | Accessibility, UI automation, IPC, or CLI harness |
| CLI or TUI | `tmux` or PTY |
| Service or API | HTTP client |

- **Observable proof.** Screenshots, transcripts, response bodies, logs, exit codes, DB state, or file side effects.
- **Multi-instance isolation.** Confirm whether two instances run side by side on separate ports, data dirs, and profiles. If they conflict, document that limit and refuse to drive the user's live shared instance.

Test base build and startup before generating skill files. If startup fails, stop and report the error or fix it through [bug-fix](../pangu/playbooks/bug-fix.md), [tdd](../tdd/SKILL.md), and [verify](../verify/SKILL.md). If an unrelated missing asset blocks startup, the generated skill may create a temporary copy and delete it during cleanup.

### Write `verify-<app>/SKILL.md`

Create `verify-<app>/SKILL.md` inside the repository's skill directory (or `.agents/skills/` if none exists) with YAML frontmatter (`name: verify-<app>`, `description` naming app, channel, and trigger) and six placeholder-free sections:

- **Launch.** Exact commands from an empty data directory, migrations, seed data, teardown, and a readiness signal confirming the app accepts user work (not just a DB health check). For short-lived CLI or TUI tools, build once and drive each run in a fresh PTY or `tmux` session.
- **Doctor.** One channel-matched read-only health check verifying process or binary, expected build, port ownership (when applicable), and auth. Run before driving and whenever behavior looks wrong.
- **Drive.** Real stable handles (ARIA labels, data attributes, prompt strings, routes) rather than screen coordinates or tab order.
- **Evidence.** Named evidence directory. Exercise real user paths, not internal setters or test-only endpoints, recording actions, state, and persisted side effects. Require a sandbox account, local sink, or blocked outbound network before driving routes that send external messages or mutate live services. Allow mocks only where production already isolates an external boundary. Observe actual files, network calls, and git refs when using any dry-run mode.
- **Cleanup.** Stop only processes and sessions started by the current run (never kill by name). Remove temporary instances and scratch state while leaving the named evidence directory intact.
- **Helpers.** Delegate authoring executable helper or driver scripts to an `implementation` or `test` worktree worker under [agent-dispatch](../agent-dispatch/SKILL.md) with an explicit kickoff override per [the worker rules](../pangu/worker.md) (live `Doctor` plus feature-drive proof). Integrate commits to `HEAD`, make helpers executable, and document exact commands in `SKILL.md`.

### Create the feature map

Create `verify-<app>/features/README.md` indexing major features, plus one file per feature (start with the top 3 to 5). Use four `##` headings per feature file: `Sub-features`, `How to reach it`, `Driving it with <driver>`, and `Gotchas`. Include observable end states and cover every entry point. If seed data lacks a precondition, fail the journey and note it under `Gotchas`.

### Prove the new skill live

1. Run `Launch` and confirm readiness.
2. Run `Doctor` and confirm pass.
3. Drive at least one mapped feature end to end and save evidence.
4. Run `Cleanup` and confirm saved evidence remains intact and no orphan process or bound port remains.

Clean up after every failed attempt. If running in a stand-in environment (such as a container instead of a VM), list setup steps the stand-in did that the real target will not and mark them unverified. Route all new `verify-<app>` files through [verify](../verify/SKILL.md) before completion, and enter [ship](../ship/SKILL.md) only when delivery is requested.

## Mode 2. Maintain `verify-<app>`

Never edit application code or rewrite docs to hide regressions. Edit only files inside `verify-<app>`.

### Audit and trace in parallel

1. Locate `verify-<app>`. Ask the user if multiple candidates exist, or run Mode 1 if none exists.
2. Reconcile `features/README.md` with sibling files in `features/`.
3. Dispatch parallel read-only workers (`delegate_task`, `role: "research"`, `isolation: "shared"`, `mode: "async"`) under [agent-dispatch](../agent-dispatch/SKILL.md), one per feature file. Each returns: source summary, source entry points, doc drift with `file:line` (or none), and one concise live recipe.
4. Merge overlapping recipes, spot-check cited drift, and scan recent git churn for unmapped features (requiring concrete source paths).

### Run one live verification pass

Run the live pass even when source review finds no drift. The coordinator drives servers and UIs serially on one long-lived isolated instance, or fresh isolated sessions for CLI or TUI tools:

1. Run `Doctor` before the first drive, on each fresh CLI session, and after any failed drive. Fix skill drift inside `verify-<app>`, restart invalidated parts, and retry `Doctor` once before returning `blocked`.
2. Reset or relaunch if a healthy process enters a stuck UI state.
3. Drive every feature recipe and save evidence. Mark unreachable features `verified-unreachable` only with attempted route and concrete prerequisite (auth, entitlement, OS, external state), treating undocumented prerequisites as drift.
4. Clean residue after failed drives (leaving a reused long-lived isolated instance running) and verify the named evidence directory stays intact.
5. Re-drive every fixed recipe live, run final teardown, and confirm saved evidence remains.

### Triage findings

- **Documentation drift.** Fix `SKILL.md` or `features/` directly.
- **Driver gap.** Delegate helper or driver fixes to an `implementation` or `test` worktree worker under [agent-dispatch](../agent-dispatch/SKILL.md) with failing-then-passing drive or unit test proof per [tdd](../tdd/SKILL.md#proof-by-change-type). Integrate to `HEAD`, keep helpers executable, and re-drive live.
- **Product regression.** Report separately to the user and omit from maintenance changes.

### Return one outcome

Keep scratch run notes out of git. Return one outcome (`blocked` outranks `changed`). Report `verified-unreachable` features with real prerequisites separately so maintenance fixes never imply full live coverage:

- `clean`. Every reachable feature received source review and live execution, any `verified-unreachable` feature has a documented prerequisite, and no drift remains. Create no branch or PR.
- `changed`. Re-read all changed files and route all proven fixes inside `verify-<app>` through [verify](../verify/SKILL.md) (use `verify`'s doc-only path only when strictly unbundled Markdown not consumed by build or runtime changed). Publish one PR through [ship](../ship/SKILL.md) only when delivery is requested.
- `blocked`. Coverage could not finish or a fix could not ship safely. Stop, name the blocker, report product regressions separately, and open no PR.
