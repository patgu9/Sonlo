---
name: implement-slice
description: Use when approved `tech-design.md` and `features.json` are ready for Build work, when `change-review` (`CR<n>`) or `qa-verify` (`BUG<n>`) returns code fixes, or when implementing `compound` `pending-gates.md` code-gate handoffs. Isolate work on a task branch, build one slice `S<k>` with test-driven development, enforce four-level doc-code sync, and record build proof. Owns production, slice-unit-test, and build-config code edits for active tasks (not `e2e-suite` durable end-to-end test or harness assets). Skip for technical planning (`feature-tech-design`), standalone low-risk bug fixes (`bugfix`), white-box review sign-off (`change-review`), or black-box verification sign-off (`qa-verify`).
---

# Implement Slice

## Goal

Implement one approved vertical slice `S<k>` from active `tech-design.md` and `features.json` on an isolated branch with proof and zero drift.

## Core Constraints & Decision Gates

1. **Load config, context, and prerequisites ([Build contract](references/build-contract.md#workflow-interface-and-configuration)):**
   - Read `<project-root>/AGENTS.md` under `## Workflow Conventions` for `docs_root` and `engineering_docs_lang`.
   - Require `Status: APPROVED` on active `tech-design.md` and `product-design.md` (exempt `product-design.md` for `spec_refs.product_design: "none"` high-risk fixes/tech changes, and exempt all specs for `compound` code-gates). Read `<docs_root>/architecture/architecture.md` (if present), `features.json`, `progress.md` (if present), and recent `git log`.
   - Write prose using [Technical Writing](../technical-writing/SKILL.md). Keep slugs, keys, state literals, and IDs in ASCII.
2. **Enforce Git and worktree hygiene ([Execution rules](references/execution-rules.md#git-workflow-and-worktree-rules)):**
   - Verify a clean working tree before starting. If unrelated uncommitted changes exist, halt and ask the user.
   - Never edit on protected branches (`main`, `master`, `develop`, `release/*`) or detached `HEAD`. For Track 2, branch `feat/<release-or-task-slug>` after `plan/<slug>` merges non-squash; for Track 1-Lite, reuse the clean `feat/<release-or-task-slug>` branch holding the committed approved specs.
   - Stage only slice-owned paths (`git add <paths>`). Never run `git add -A`, `git add .`, or `--no-verify`.
   - Record `CR<n>` and `BUG<n>` fixes as new forward commits. Never amend, rebase, or squash reviewed commits. Isolate `Parallel worktree: Yes` slices on `feat/<slug>-s<k>`. Integrate them serially into `feat/<slug>`.
3. **Build one slice with test-driven development ([Execution rules](references/execution-rules.md#tdd-hard-rules-and-high-risk-slices)):**
   - Build one vertical slice `S<k>` inside its file boundary, honoring `Depends On` order. Add a permanent Red → Green regression test for every `BUG<n>` fix.
   - Start from `F<n>-E<m>` and `C<k>`. Confirm Red fails on missing behavior before writing production code.
   - Skip test-driven development only when `tech-design.md` marks `S<k>` as `Exempt` with an alternative sensor. If `S<k>` is `High` risk, validate rollback. Highlight boundary diffs in `verification.md`.
4. **Honor `features.json` ownership and 4-level doc sync ([Build contract](references/build-contract.md#four-level-build-phase-doc-code-sync)):**
   - Edit only `cases[*].builder_status` and `cases[*].notes` during routine builds (update `cases[*].command_or_method` only during non-risk-raising `L2` sync; route risk-raising `L2`, `L3`, and `L4` contract updates to `feature-tech-design`). Never touch `qa_verified` or `gates.*`.
   - Resolve `L1`–`L4` drift before handoff. Log `L1` as `IDEC-<n>`, sync non-risk-raising `L2`, and stop to invoke `architecture-design` (`L3`) or `product-design` (`L4`) for user approval.
5. **Enforce 2-round reset and handoff order ([Execution rules](references/execution-rules.md#two-round-reset-and-clean-handoff)):**
   - If two passes on one slice fail to converge, log dead ends in `progress.md`. Reset in a clean session without destructive Git commands.
   - Commit code, tests, and specs first. Capture raw sensor output on that SHA before updating build docs.
   - After slice integration, run `e2e-suite` if user-facing journeys changed or a live harness is missing. Then hand off to `change-review` and `qa-verify`.
   - After both gates pass, present `code-review.md` `## Blind Spots & Human Attention` (and render any child-session `High`-risk walkthrough with `html_render` in the user's thread), then ask explicit user approval before merging. Record `Reviewed-Baseline`, `Pre-Merge-Head`, and `Pre-Merge-Tree` in merge or squash commit trailers (never edit `progress.md` after review).

## Working References

| Reference | When to read |
| --- | --- |
| [Build contract](references/build-contract.md) | Config defaults, prerequisites, edit ownership, deliverables, `features.json` ownership, and `L1`–`L4` sync |
| [Execution rules](references/execution-rules.md) | Git/worktree hygiene, test-driven rules, 2-round reset, commit order, and post-integration handoff |
| Templates | [progress.md](assets/progress-template.md), [verification.md](assets/verification-template.md) |

## Gotchas

1. **False Red on setup errors:** Treating an import, compile, or missing-fixture failure as Red instead of confirming missing behavior.
2. **Editing shared records inside parallel worktrees:** Updating `progress.md`, `verification.md`, or `features.json` inside `feat/<slug>-s<k>` causes conflicts; update them once on `feat/<slug>` after integration.
3. **Committing build records before capturing final sensor SHA:** Writing `verification.md` before committing slice code, tests, and specs invalidates the baseline SHA or leaves dirty diffs.
4. **Skipping `e2e-suite` before `change-review`:** Handing integrated user-facing changes straight to `change-review` and `qa-verify` without updating durable end-to-end tests or harness helpers causes rework.
5. **Weakening assertions or mocking `non_evidence` boundaries:** Dropping `F<n>-E<m>` rejection cases or using mocks listed in `non_evidence` creates false Green passes that fail verification.
