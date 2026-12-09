---
name: verify-formal
description: "Create or maintain a repository-local verify-formal-<area> formal verification skill for high-stakes invariants such as concurrency races, retries, state machines, parsers, and data-structure safety. Run /verify-formal or route from verify or pangu."
disable-model-invocation: true
---

# Verify formal

Create or maintain a repository-local formal verification skill for high-harm invariants that ordinary tests rarely reach. Run `/verify-formal` or route here from [verify](../verify/SKILL.md) or [pangu](../pangu/SKILL.md).

Run Mode 1 when no formal skill exists for the target area. Run Mode 2 when covered code changed since an existing skill's sync commit.

Keep the main checkout clean in both modes. Delegate verification script or property-test authoring and temporary mutations to an isolated `test` or `implementation` worktree worker under [agent-dispatch](../agent-dispatch/SKILL.md). Integrate only verified formal-check files to `HEAD`, never temporary product-code mutations.

## Sensitivity check

Run this sensitivity check before trusting any passing check in Mode 1 or Mode 2:

- **Code-level verifier or property-based test.** Mutate the guarded code in an isolated worktree (remove a guard or reorder two steps), confirm the check fails, then revert the mutation before committing verification files.
- **Standalone model checker (such as TLA+).** Run a temporary mutation inside the model to prove the check fails, revert it, and audit every model action line by line against its real `file:line`.

## Mode 1. Create `verify-formal-<area>`

Write the skill for an agent reading cold so any engineer can read the property and counterexample without knowing the verification tool's language.

1. **Choose the target.** Inspect the repo before asking the user anything. Pick the highest-harm invariant (concurrency, lock ordering, retries, idempotency, state transitions, parsers, persistence, or unsafe memory).
2. **Choose the lowest-cost reproducible tool** and state why:

| Target property | Preferred tool |
| --- | --- |
| Event ordering and concurrency | Model checker over a faithful small model (default to TLA+ if none exists). |
| All inputs on real code (memory, overflow, bounds, data structures) | Code-level verifier or SMT-backed checker. |
| Unbounded properties | Proof assistant. |
| No direct verifier for the language | State the limit plainly and use property-based tests over real code instead of an ungrounded hand model. |

3. **Enforce quality rules:**
   - Map every model action, state variable, or obligation to exact `file:line` paths, preserving indivisible code steps and repository symbol names.
   - Pass the *Sensitivity check* above.
   - Never weaken a property or model to hide a real code violation, and never edit product code unless asked.
   - Record exact bounds, assumptions, and uncovered scope.
   - State each property and user harm in one plain sentence, and translate counterexamples into code-symbol step sequences.
   - Provide one reproducible command with a pinned tool version and record the sync commit SHA.
4. **Write `verify-formal-<area>/SKILL.md`** inside the repository's skill directory (or `.agents/skills/` if none exists) with YAML frontmatter (`name: verify-formal-<area>`, `description` naming area, covered paths, and trigger) and zero placeholders. Include these five sections:
   - Property and user harm
   - Coverage and sync commit SHA (advance sync commit only after confirming match)
   - One-line run command and pinned tool version
   - Triage guide separating product bugs from model drift
   - Readable output translation, plus a state transition summary for state machines
5. **Prove live:** run the command and record raw output, run the *Sensitivity check*, confirm `git status` has no product-code leftovers, and re-run cold from the new skill instructions.

## Mode 2. Maintain `verify-formal-<area>`

Mode 2 resyncs formal checks whose covered code moved past the sync commit. Edit only verification files (models, scripts, property files, and the skill). Never edit product code or weaken a property to hide a defect.

When multiple formal skills exist, trace covered diffs in parallel with read-only research workers under [agent-dispatch](../agent-dispatch/SKILL.md).

1. **Locate checks.** Find each `verify-formal-<area>/SKILL.md` (and any legacy formal skill) and read its property, covered code, bounds, command, and sync commit SHA. If none exists, run Mode 1. If sync commit is missing, fall back to the last commit touching its verification files and note that fallback.
2. **Run as-is first.** Record the baseline result without classifying drift versus bug yet.
3. **Audit changes since sync commit.** Diff covered files from sync commit to `HEAD`, tracking renames, splits, moves, and new mutators of guarded state. Classify each change: **No effect**, **Model drift**, **Intentional promise change** (cite contract, test, or commit evidence), or **Potential bug**.
4. **Update from code.** Align the model or script to real code lines before rerunning. Update a property only for a proven intentional promise change (recording old wording, new wording, and evidence). Keep existing bounds unless code invalidates them, and report any bound reduction.
5. **Rerun and judge.**
   - **On pass.** Run the *Sensitivity check*.
   - **On fail.** Replay every counterexample step against real source. Fix impossible trace steps as modeling errors. If every step is reachable, record `property: bug` with the introducing commit SHA, code-symbol steps, user harm, and a cheap reproduction (do not commit product fixes).
6. **Update coverage and re-verify cold.** Update paths, commands, bounds, assumptions, and advance the sync commit SHA to `HEAD` (never for `blocked`). Follow the updated skill end to end.

## Outcomes, report, and hand off

Record two orthogonal outcomes for every Mode 1 or Mode 2 check:

- **`sync`:** `in sync` (Mode 2, no modeled behavior changed), `updated` (Mode 1 created, or Mode 2 synced to current code), or `blocked` (name exact blocker).
- **`property`:** `pass` (passes current code and *Sensitivity check*), `bug` (real violation proven, classified as active-diff introduced, copied, or newly reached versus pre-existing base bug), or `blocked` (could not execute, naming the exact blocker).

`sync: updated` plus `property: bug` is valid when syncing or creating a check exposes a real violation.

Report these items per check:

- Skill path, `sync` and `property`, commits inspected, and sync commit SHA
- Updates and reasons (new coverage, drift, or intentional change with evidence)
- Bounds, assumptions, remaining uncovered code, and whether an initial Mode 2 pass came from a stale model
- Raw rerun plus sensitivity output, and confirmed bugs with counterexample steps and introducing commit

Route handoff by caller:

- **Invoked from [verify](../verify/SKILL.md).** Return `sync`, `property`, receipts, and counterexamples directly to `verify` Step 6 without starting a nested `verify` or `ship` loop. Land formal-skill updates before `verify` Step 4 (in scope), keep them on a separate branch or follow-up PR, or re-run affected Step 4 checks on the new `HEAD` before [ship](../ship/SKILL.md).
- **Invoked standalone (`/verify-formal` or `pangu`).** Keep verification commits separate from product bug fixes, and route changed verification code through [verify](../verify/SKILL.md) before [ship](../ship/SKILL.md).
