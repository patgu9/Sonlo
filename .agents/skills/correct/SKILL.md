---
name: correct
description: "Find the mistakes agents keep repeating in this repo and make each one impossible. Try architecture first, then types, then a lint or CI check whose error names the fix, then a behavior test, and write docs last. Prove each check fails on a real past mistake. Use /correct or route from pangu."
disable-model-invocation: true
---

# Correct

The operator keeps correcting agents in this repo for the same mistakes. Change the repo so the next agent cannot make them.

Assume every contributor is an agent that sees only the files it opened, copies the nearest example, and takes the shortest path that compiles. Design the repo so a change that looks right from one file is right for the whole repo.

## Find the mistake classes

Inspect recent commits, reverts, PR review comments, agent instruction files (`AGENTS.md`, `CLAUDE.md`, skill files), and comments explaining workarounds. When prior T3 Code thread corrections matter, gather them with [recall](../recall/SKILL.md).

Group recurring failures into mistake classes and rank them by frequency and blast radius. A class counts once it has happened **twice**, or **once** when the operator corrects a mistake already covered by an unenforced rule in the agent instruction file.

## Fix each class at the highest level that works

Climb from the strongest structural guarantee down to prose; stop at the highest level that makes the mistake impossible:

1. **Eliminate it with architecture.** Give each piece of state one owner and each task one supported way. Hide internals so the wrong import fails. Replace hand-synced lists with one source of truth. Delete old ways and dead code an agent would copy. Run [architect](../architect/SKILL.md) first when a reshape crosses module boundaries.
2. **Enforce it with types, then a lint or CI check.** Make the bad state unrepresentable in types. If bad code still compiles, add a lint or CI check whose error message **names the exact file, type, or function to use instead**. If the pattern is already common, ratchet the check so it fails only when a change adds new occurrences.
3. **Test the behavior.** Fix or delete any test that still passes when the behavior it checks breaks, or that fails when only internals change. Follow [tdd](../tdd/SKILL.md).
4. **Write docs or agent rules last, only for judgment calls.** Nothing fails when an agent skips prose; never use a rule where levels 1–3 can enforce it.

## Fix and prove

Fix the most frequent classes now, one atomic commit per class. Keep discovery, ranking, diff review, integration, and verification in the main thread; delegate tracked code, check, and test edits to isolated `implementation` worktree workers under [agent-dispatch](../agent-dispatch/SKILL.md) and [tdd](../tdd/SKILL.md). When explicitly invoked as a read-only audit or dry-run, keep tracked files untouched, run proof checks under `/tmp` (cleaning up afterward), and stop before editing or `verify`.

- **Prove each new check fails on a real past mistake.** Run the new type, lint, CI, or test check against the real historical bad commit (preferring `<fix_sha>~1` via `git archive` into `/tmp`, or a temporary mutation inside the worker's isolated worktree). Scope multi-rule checks to the tested rule across major rewrites so failure receipts stay crisp, capture the raw failing output naming the fix, revert any temporary mutation, and confirm the full command passes at fixed `HEAD`.
- **Run one command everywhere.** Execute the exact same check command locally and wire it into existing CI (if the repo has no CI pipeline yet, record CI parity as pending rather than inventing unrequested infrastructure).
- **Bound exceptions.** Inline exceptions go on the offending line with a reason, an expiry date, and explicit human approval.
- **Verify before handoff.** Finish tracked changes through [verify](../verify/SKILL.md) before declaring done, and enter [ship](../ship/SKILL.md) only when delivery is requested.

## Keep the rule table

Maintain a table in the repo's agent instruction file (e.g., `AGENTS.md` or `CLAUDE.md`; bootstrap a minimal `AGENTS.md` rule table when none exists) pairing each rule with what enforces it (lint/CI command, behavior test, or `judgment call`).

- When the operator corrects you, fix the mistake and update the table.
- If the rule was already in the table and nothing enforced it, that counts as a repeat—promote it to the highest working level in the same change.
- Drop a rule from the table once Level 1 architecture or types make the mistake impossible to write; keep Level 2/3 rules listed so agents see the exact enforcing check or test.

## Report the outcome

Include:

- **Mistake classes.** Each class with concrete evidence (commits, PRs, threads, `file:line`), the level picked (1–4), and why higher levels could not eliminate it.
- **Proof of enforcement.** Raw failing output on a real past mistake (naming the fix) and passing output at fixed `HEAD` for each new check, plus local/CI command parity.
- **Rule table delta.** Rules added, promoted to automated enforcement, or dropped.
- **Verification.** `verify` verdict and receipts (or dry-run boundary if run read-only).
