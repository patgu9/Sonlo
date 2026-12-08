---
name: verify-infra
description: "Create or maintain a repository-local verify-<app> verification skill and feature map for any application stack. Agents use this skill to drive the live application and collect proof. Run /verify-infra or route here from dev_mode."
disable-model-invocation: true
---

# Verify infra

Create or maintain a repository-local `verify-<app>` verification skill and feature map for any application stack. Run `/verify-infra` or route here from `dev_mode`.

If no scripted live verification skill exists in the repository, run Mode 1. When a `verify-<app>` skill exists and application code drifts from that skill, run Mode 2.

## Mode 1. Create `verify-<app>`

Write the generated skill for an agent that reads it cold without prior knowledge of the repository.

### Inspect the repository first

Read the repository before you ask the user any question. Ask the user only for facts that source files and documentation cannot answer. Gather these five facts from the repository:

- **Primary channel.** Identify whether users work through a web UI, a desktop application, a mobile application, a CLI, a TUI, an API, or a library. If the repository exposes more than one channel, pick the primary channel and note the rest.
- **Local startup.** Prefer the repository's documented start command. Record ports, migrations, seed data, environment variables, and authentication steps.
- **Programmatic driver.** Choose an existing repository driver first, such as Playwright, PTY, or HTTP. If the repository has no driver, pick browser automation or CDP for web and desktop applications. Use tmux or PTY for a CLI or TUI, and use HTTP for services. When the user requests browser work, you may also use T3 `preview_*` tools.
- **Observable proof.** List what confirms a live run, such as screenshots, terminal transcripts, response bodies, logs, exit codes, database state, or file side effects.
- **Multi-instance isolation.** Check whether two instances can run side by side with separate ports, data directories, and profiles. If two instances conflict, state that limit in the generated skill. Refuse to drive a shared instance to protect the user's session.

Before you generate skill files, test the base build and startup. If the build or startup fails, report the exact error and stop, or route the repository fix through [the bug-fix playbook](../dev_mode/playbooks/bug-fix.md), [the tdd skill](../tdd/SKILL.md), and [the verify skill](../verify/SKILL.md) before you continue. If an unrelated missing asset blocks startup, such as an unused static directory or a sample config, the generated skill may create a temporary copy. Mark that copy as temporary verification setup and delete it during cleanup.

### Write `verify-<app>/SKILL.md`

Create `verify-<app>/SKILL.md` inside the repository's skill directory with YAML frontmatter and six concrete sections. Include `name: verify-<app>` and a `description` that names the application, its channel, and when to run the skill. Without YAML frontmatter, the skill does not register. Use real repository commands and zero placeholders in every section:

- **Launch.** Document the exact commands that start the application from an empty data directory, run migrations, load seed data, and run teardown. Name the readiness signal, such as a log line or prompt. Confirm that the application accepts user work before you declare readiness. A database health check can pass while initialization scripts still run. For a short-lived CLI or TUI with no background server, build the binary or install dependencies once. Then start each drive in a fresh isolated PTY or tmux session.
- **Doctor.** Provide one read-only health check that verifies the running process, expected build, port ownership, and valid authentication. Run `Doctor` before you drive the application and whenever behavior looks wrong.
- **Drive.** List real selectors or commands from the repository. Prefer stable handles such as ARIA labels, data attributes, prompt strings, or route paths over screen coordinates and tab order.
- **Evidence.** Name the directory where saved evidence stays. Exercise the real user path instead of internal setters or test-only endpoints. Record the user action, the resulting state, and persisted side effects such as files written, rows inserted, or messages sent. Allow mocks only at a boundary where production code already isolates an external system. When you use a dry-run or test mode, observe files, network calls, and git refs to verify what that mode skips. Some dry-run modes still send network requests or open a browser.
- **Cleanup.** Define teardown to stop only the processes and sessions that the current run started. Never kill processes by name. Remove temporary instances and scratch state, and never delete saved evidence from the named evidence directory.
- **Helpers.** Make every helper script executable and document its exact command in `SKILL.md`.

### Create the feature map

Create `features/README.md` inside `verify-<app>` as an index of major user features. Add one Markdown file per feature in `features/`. Start with the top 3 to 5 features from routes, commands, menus, or documentation.

Write each feature file from the user's point of view with four second-level headings: `Sub-features`, `How to reach it`, `Driving it with <driver>`, and `Gotchas`. Include the observable end state that proves the feature works. If seed data lacks a required precondition, fail the journey and record the reason under `Gotchas`. Never weaken a journey to make it pass. When the feature map lists several entry points, cover all of them instead of only one convenient path.

### Prove the new skill live

Run a complete live check of the new skill before you hand it over:

1. Run `Launch` and confirm the readiness signal.
2. Run `Doctor` and confirm that it passes.
3. Drive at least one mapped feature end to end and save the evidence.
4. Run `Cleanup` and confirm that saved evidence stays intact at the named evidence directory.
5. Confirm that no orphan process or bound port from the current run remains.

Fix each failure and run `Cleanup` after every failed attempt to prevent orphan processes and bound ports. A stand-in environment, such as a container instead of a VM or a local stack instead of a remote one, can hide setup work. List every setup step the stand-in performed that the real target will not. Mark those steps as unverified until a run on the real target covers them.

## Mode 2. Maintain `verify-<app>`

Cover every feature file in source and in a live run. Never edit application code during maintenance. Change only files inside the `verify-<app>` directory. Do not rewrite documentation to hide a real application regression. Report any real regression separately.

### Audit the skill and feature map

Start with a directory audit:

1. Locate the repository's `verify-<app>` skill that holds launch instructions, drive instructions, and a feature map. If several candidate verification skills exist, ask the user which one to maintain. If no verification skill exists, stop and run Mode 1. Do not invent a target.
2. Read `features/README.md` and list every sibling file in `features/`. Fix any missing, extra, duplicate, or dead entry in `features/README.md`.

### Trace features in parallel

Use [the agent-dispatch skill](../agent-dispatch/SKILL.md) to launch parallel read-only workers with `delegate_task`, `role: "research"`, `isolation: "shared"`, and `mode: "async"`, one per feature file. Workers never drive the live application and never edit files. Each worker must return four items:

- A summary of how the user feature works in source code.
- The source entry points for that feature.
- Any documentation drift with an exact `file:line` reference, or confirmation that no drift exists.
- One concise live verification recipe for that feature.

Merge overlapping recipes into as few application states as practical. Spot-check cited drift in source, and skip re-checks on clean claims. Inspect recent git churn for user features absent from the map. Require a concrete source path before you mark a feature as missing.

### Run one live verification pass

Run the live pass even when source review finds no drift. The coordinator owns all live execution and follows the skill's `Launch` model. Drive servers and UIs serially against one long-lived instance. Start a fresh isolated session per drive for a short-lived CLI or TUI.

1. Run `Doctor` before the first drive, on each fresh session for short-lived tools, and after any failed drive. If `Doctor` fails because of skill drift, fix the drift inside `verify-<app>` and restart only what the fix invalidated. Retry `Doctor` once before you return `blocked`.
2. If a healthy process enters a stuck UI state that `Doctor` cannot detect, reset the application to a known state or relaunch it.
3. Drive every feature recipe at least once and save the evidence. If you cannot reach a feature, mark it `verified-unreachable` only after you record the attempted route and the concrete prerequisite. Valid prerequisites include authentication, an entitlement, an OS requirement, or external state. If the feature map omits that prerequisite, treat the omission as documentation drift and add the prerequisite to the map.
4. Clean any residue from a failed drive whether the session is stuck, exited, or shared. On a shared instance, remove only the failed drive's residue and leave the shared instance running.
5. Check the named evidence directory after every cleanup to confirm that saved evidence still exists.
6. After you fix any broken recipe or driver during triage, re-drive the affected feature live to prove the fix. Run final teardown after the last drive and re-proof finish, and confirm that saved evidence remains.

### Triage findings

Classify every failure into one of three categories before you edit any file:

- **Documentation drift.** When a user-facing description, route, or prerequisite in `SKILL.md` or `features/` is wrong or missing, fix the file inside `verify-<app>`.
- **Driver gap.** When the application works but the driver cannot exercise the feature, fix the driver or helper inside `verify-<app>`. Keep every helper script executable with its command documented in `SKILL.md`, and re-drive the feature live.
- **Product regression.** When the application itself fails, record the defect for the user and leave it out of the maintenance PR. Never edit documentation to match broken application behavior.

### Return one outcome

Keep concise run notes in a scratch location, and never commit those notes. Record the features covered, any `verified-unreachable` prerequisites, confirmed drift, and the final outcome.

Return exactly one of these three outcomes and report coverage honestly:

- `clean`. Every feature received source review and live execution, and no drift remains. Create no branch and open no PR.
- `changed`. After you re-drive every fixed recipe, re-read every changed file. Route any code or helper edits inside `verify-<app>` through [the verify skill](../verify/SKILL.md) and publish one PR through [the ship skill](../ship/SKILL.md) with only proven fixes inside `verify-<app>`.
- `blocked`. Coverage could not finish or a proven fix could not ship safely. Stop, name the exact blocker, and report any real application regression separately. Open no PR.
