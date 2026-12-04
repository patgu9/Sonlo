---
name: compound
description: Use after a task, phase, or release ships, or after repeated bug fixes. Record durable architecture and code-gate handoffs, retain release evidence, archive contracts, and promote confirmed phases. Delegate code and test changes to the owning development skill. Skip for active-task implementation, code edits, or unshipped work.
---

# Compound

## Goal

Close out shipped work: distill durable truths, hand off code gates, prune process logs, and archive finished contracts.

## Core Constraints & Decision Gates

1. **Verify config, Git isolation, and closeout preconditions ([Compound contract](references/compound-contract.md#configuration-and-preconditions)):**
   - Read `<project-root>/AGENTS.md` (`## Workflow Conventions`) for `docs_root` and language settings. Apply [Technical Writing](../technical-writing/SKILL.md) with ASCII identifiers (`ARCHIVED`, `SUPERSEDED`).
   - Verify a clean working tree, shipped Git status, and dual-gate commit parity. Create a `chore/closeout-<slug>` branch before editing; stop for an explicit user override on any gate mismatch.
2. **Enforce documentation-only ownership ([Compound contract](references/compound-contract.md#strict-code-edit-ownership)):**
   - Edit only documentation, archival moves, log deletions, `AGENTS.md`, `REVIEW.md`, and Skill `## Gotchas`.
   - Persist mechanical fixes in `pending-gates.md` for `implement-slice` or `bugfix`. Delete redundant prose atomically in the same code-gate branch or pull request.
3. **Distill rules and promote durable architecture truths ([Closeout checklist](references/closeout-checklist.md#rule-distillation-and-architecture-promotion)):**
   - Apply three-way distillation to patterns with `≥ 2` repeats or quality assurance escapes. Keep `AGENTS.md` at `≤ 50` lines and `architecture.md` at `≤ 250` lines.
   - Apply factual living-architecture maintenance (and user-approved `PLANNED` `pending-gates` `INV-<n>` entries) in `<docs_root>/architecture/`; route boundary redesigns and new ADRs to `architecture-design`.
4. **Archive contracts in exact three-step order ([Closeout checklist](references/closeout-checklist.md#pruning-and-contract-archival)):**
   - Run the three closeout steps in order: mark `Status: ARCHIVED` and clean `Supporting Records`, verify Git tracking and delete ephemeral logs, and move contracts (updating `Delivery Phases` if present). Confirm `AGENTS.md` tells routine coding agents to skip `<docs_root>/archive/` and `<docs_root>/planned/`.
5. **Confirm next phase, feedback route, and report ([Closeout checklist](references/closeout-checklist.md#next-phase-promotion-and-feedback-loop)):**
   - Get user confirmation before moving a queued phase to active, and route the promoted `DRAFT` doc through `product-design` before planning. Route invalidated product assumptions to `product-design`.
   - Output the closeout summary from [closeout-summary-template.md](assets/closeout-summary-template.md) in conversation. Save a file only if the user asks.

## Working References

| Reference | When to read |
| --- | --- |
| [Compound contract](references/compound-contract.md) | Config defaults, branch and gate-parity preconditions, documentation-only ownership, and code-gate handoff format |
| [Closeout checklist](references/closeout-checklist.md) | Three-way distillation, living-doc budgets, 3-step archive/prune sequence, and phase promotion |
| Templates | [Closeout summary](assets/closeout-summary-template.md), [Pending code gates](assets/pending-gates-template.md) |

## Gotchas

1. **Editing code inside `compound`:** Patching tests, linters, or configs directly instead of persisting a `pending-gates.md` handoff for `implement-slice` or `bugfix`.
2. **Deleting prose without its code gate:** Removing a rule from `AGENTS.md` or `REVIEW.md` in a separate branch or without committing the replacement code gate in the same branch or pull request.
3. **Archiving ephemeral process logs:** Moving process logs (`progress.md`, `verification.md`, review or QA logs) into `archive/` and poisoning future contexts.
4. **Bloating `AGENTS.md` past 50 lines:** Adding recaps or code mirrors instead of compiling rules into code or pruning old lines.
5. **Archiving unverified or uncommitted work:** Deleting logs without Git retention, or archiving when `features.json` gates miss the shipped commit.
6. **Auto-promoting queued phases without approval:** Moving a folder from `<docs_root>/planned/` to `<docs_root>/active/` without explicit user confirmation.
