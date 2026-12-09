---
name: architect
description: "Settle core data structures, types, function signatures, testable boundaries, and module layout before you write code. Stay involved during implementation and redesign when workarounds repeat. Run this mandatory gate after product-design, before every feature, and for cross-boundary bug fixes or refactors. Use /architect or route here from pangu."
disable-model-invocation: true
---

# Architect

Settle data structures, types, signatures, testable boundaries, and module layout before workers edit code. The main thread owns every architecture decision, prerequisite review, and design-fit check.

## When this gate applies

- After [the product-design skill](../product-design/SKILL.md), before implementation starts.
- Before every [feature](../pangu/playbooks/feature.md), including directed engineering features that skip `product-design`.
- Before any `bug-fix`, `refactoring`, or `perf-forensics` change that crosses a module boundary.
- Whenever a change alters shared state or needs a testable seam for [the tdd skill](../tdd/SKILL.md).

## Rebuild unclear context first

- Run [the how skill](../how/SKILL.md) when current module behavior is unclear.
- Run [the why skill](../why/SKILL.md) to verify past design rationale.
- Run [the recall skill](../recall/SKILL.md) when prior project decisions are missing from context.

## Design types and boundaries

Delegate broad read-only tracing under [the agent-dispatch skill](../agent-dispatch/SKILL.md). Short, zero-mutation throwaway API/SDK/hardware probes (e.g., inline `swift -`, `python -c`, or `/tmp` checks that never touch tracked files or git state) are allowed here to verify platform constraints before locking signatures, without invoking the full multi-variant [prototype](../pangu/playbooks/prototype.md) playbook. Complete these steps in the main thread:

1. Trace every affected module, caller, external boundary, and dominant access pattern. When `doc/<slug>/product-design.md` exists, read its `- Status:`, `SC<n>`, `F<n>-AC<m>`, `F<n>-E<m>`, and **Assumptions and limits** first. Require a committed contract at `HEAD` with an accepted status and zero blocking functional `TBD` per [the product-design skill](../product-design/SKILL.md). Treat legacy `SC<n>` rows without a `Check window` column as `Pre-ship` until classified.
2. Define core domain types and data structures before logic. Use state machines, discriminated unions, lookup tables, typed models, reducers, or indexes where access patterns require them.
3. Isolate pure domain logic from input and output adapters so [tdd](../tdd/SKILL.md) tests avoid brittle mocks.
4. For shared libraries or reusable modules, sketch real call sites before fixing public signatures. Keep transport and framework types out of public signatures.
5. Sketch two distinct candidate shapes with concrete types, signatures, and module boundaries. Pick the shape with one owner per state value, one path per operation, and the fewest details exposed to callers.

## Type, boundary, and concurrency checks

Check every candidate shape against these rules:

- Encode invariants in types rather than conditionals, and share core types across modules.
- Keep boring local code plain. Reject any abstraction that adds indirection without removing branches or invalid states.
- Wrap distinct domain concepts that share a base type, and validate once at creation.
- Handle every union variant exhaustively.
- Derive code types from authoritative schemas rather than hand-writing parallel copies.
- Parse and narrow untrusted external data once at the boundary adapter.
- Trust internal domain types without redundant re-validation or nil checks.
- Keep domain logic pure and adapters thin.
- Isolate any state that concurrent actors can modify.

## Escalate contested designs

Run [the arena skill](../arena/SKILL.md) when a design is large, contested, hard to reverse, or has multiple strong candidate shapes.

## Present the settled architecture

End the upfront gate with a short handoff containing:

- Settled data structures, concrete types, and function signatures.
- Comparison of both candidate shapes and why you picked the final shape.
- Chosen module boundary and test seam for [the tdd skill](../tdd/SKILL.md).
- Every file in scope.
- Active `Assumed default (TBD):` entries from `doc/<slug>/product-design.md` and `decisions.tsv` (when active) to carry through `tdd`, `verify`, and [ship](../ship/SKILL.md), or `None`.
- When `product-design` was skipped on a feature with user-facing surface (CLI flags, env vars, JSON keys, or default/fallback policies): list that settled surface inline, tag any unconfirmed edge default `Assumed default (TBD): <value>, <reason>`, and name **1 to 3 falsifiable Pre-ship outcome checks** proving the user's core goal on the real channel (not merely initialization smoke tests) for [verify](../verify/SKILL.md) Step 3.

## Sequence foundations and hand off

For a behavior-preserving refactor, hand off the **design-only** decision first so [the refactoring playbook](../pangu/playbooks/refactoring.md) commits its behavior pin on the unchanged tree before any code edit runs.

For features and non-refactor changes:

1. **Prerequisite scaffolding.** When **multiple parallel workers** will share new types, stubs, or helpers, delegate `architect`-scoped dead-code removal, shared types, interface contracts, compile-only starter stubs, test helpers, and CI checks to a prerequisite `implementation` or `test` worktree worker under [the agent-dispatch skill](../agent-dispatch/SKILL.md). Include zero behavior logic, avoid lint-banned placeholders (such as `todo!()` under `-D warnings`), and state the scaffolding override per [the worker rules](../pangu/worker.md) so existing suites stay green. Review and integrate those single-purpose commits to `HEAD` before parallel workers start.
2. **Single-owner sequential slices.** When one `implementation` worker owns a sequential slice, skip the separate prerequisite worker round-trip and let that worker commit compile-only zero-logic scaffolding as its first commit (`scaffold -> red -> green`) inside its worktree when needed for strongly-typed compilation.
3. Hand off signatures, test seam, file scope, and Pre-ship outcome checks (when `product-design` was skipped) to the calling playbook (`feature`, `bug-fix`, `refactoring`, or `perf-forensics`). Require [tdd](../tdd/SKILL.md) and [verify](../verify/SKILL.md) before [ship](../ship/SKILL.md).

## Stay involved during implementation

Pause and redesign types or boundaries instead of patching symptoms when any of these signs appears:

- A feature adds another branch to an existing conditional chain.
- A second boolean flag must stay synchronized with a first flag.
- Implementation requires repeated workarounds across a module boundary.

When architecture or implementation exposes a contradiction, infeasible bound, or missing external contract case in `doc/<slug>/product-design.md`, do not invent behavior. Route back to [the product-design skill](../product-design/SKILL.md) to update and commit the contract first, then update types and Red tests under [the tdd skill](../tdd/SKILL.md).
