---
name: bugfix
description: Use for standalone low-risk bug fixes, copy or config tweaks, localized regressions, and `compound` code-gate handoffs on Track 0. Owns production and test code edits, enforces four auto-escalation gates, requires Red-to-Green proof, and records a minimalist postmortem. Skip for new features (`product-design`), active-task `CR<n>` or `BUG<n>` fixes (`implement-slice`), or architecture changes (`architecture-design`).
---

# Bugfix

## Goal

Fix standalone low-risk defects on Track 0 with regression proof, hard escalation gates, and a minimalist postmortem.

## Core Workflow & Gates

1. **Load config and isolate Git ([Bugfix contract](references/bugfix-contract.md#workflow-configuration-and-ownership)):**
   - Before editing, read `<project-root>/AGENTS.md` (`## Workflow Conventions`) and `<docs_root>/architecture/architecture.md`. Skip `<docs_root>/archive/` and `<docs_root>/planned/`.
   - Verify an empty `git status --short`. Branch on `fix/<bug-slug>`. Never edit or commit on protected branches or detached `HEAD`, or run `git add -A`, `--no-verify`, push, or merge without approval.
2. **Enforce four auto-escalation gates ([Bugfix contract](references/bugfix-contract.md#auto-escalation-gates)):**
   - If the fix changes product rules, `INV-<n>` rules, High-Blast-Radius Paths, migrations, authentication, secrets, public contracts, or release scripts, escalate immediately.
   - If two passes fail, stop patching, record disproven hypotheses, and escalate. For active-task `CR<n>`/`BUG<n>` defects, route to `implement-slice`.
3. **Prove the fix ([Bugfix contract](references/bugfix-contract.md#proof-doc-sync-and-postmortem)):**
   - Before editing code, state one concrete hypothesis (or 2–3 competing ones). Record every disproven hypothesis.
   - Prove behavioral fixes and `compound` code-gate handoffs with defect-specific `Red → Green` tests. Never weaken tests, silence sensors, or use forbidden mocks.
   - Skip tests only for non-testable static copy or config with a non-test sensor. For user-interface or interactive bugs, verify the real running build.
4. **Sync docs, commit in order, and record postmortem ([Fix postmortem template](assets/fix-postmortem-template.md)):**
   - First commit the verified fix, regression test, and same-change doc sync to get the `Commit` hash.
   - Next write `<docs_root>/fixes/YYYY-MM-DD-<bug-slug>.md` in `engineering_docs_lang` using [Technical Writing](../technical-writing/SKILL.md) with that `Commit` hash and commit it separately (skip the postmortem for `pending-gates.md` handoffs).
   - For a `pending-gates.md` handoff, commit the code gate first. Then delete the queued `AGENTS.md` or `REVIEW.md` line and the closed `pending-gates.md` entry (and flip any linked `PLANNED` `INV-<n>` `Executable Gate` path and `Status` in `architecture.md` to `ENFORCED` without changing the rule) in the same branch so both merge atomically.

## Working References

Use these files for detailed Track 0 rules and postmortem formatting:

| Reference | When to read |
| --- | --- |
| [Bugfix contract](references/bugfix-contract.md) | Config defaults, Track 0 ownership, Git guardrails, escalation gates, proof rules, and commit order |
| [Fix postmortem template](assets/fix-postmortem-template.md) | Creating `<docs_root>/fixes/YYYY-MM-DD-<bug-slug>.md` (target 20–35 lines) |

## Gotchas

1. **Wrong commit order:** Committing the postmortem before or inside the fix commit leaves the `Commit` hash missing or stale.
2. **Premature prose deletion:** Deleting a queued `AGENTS.md` or `REVIEW.md` rule in a separate branch or before committing the replacement code gate removes protection too early.
3. **False Verified Red:** Treating a setup, import, or syntax error as Red hides whether the test catches the real defect.
4. **Patching past two passes:** Attempting a third fix pass without logging disproven hypotheses repeats dead ends and violates Gate 3.
5. **Stretching Track 0 boundaries:** Editing high-blast-radius paths or active-task `CR<n>`/`BUG<n>` defects on Track 0 bypasses mandatory design or slice gates.
