---
name: architect
description: "Settle core data structures, types, function signatures, testable boundaries, and module layout before you write code. Stay involved during implementation and redesign when workarounds repeat. Run this mandatory gate after product-design, before every feature, and for cross-boundary bug fixes or refactors. Small features also require this gate. Use /architect or route here from dev_mode."
disable-model-invocation: true
---

# Architect

Settle core data structures, types, function signatures, testable boundaries, and module layout before workers write code. The main thread owns every architecture decision in this gate, reviews prerequisite commits, and checks design fit while workers implement the code.

## Check when this gate applies

Check these four conditions before you write tests or production code:

- After you finish [the product-design skill](../product-design/SKILL.md), run `/architect` before you start implementation.
- Before [the feature playbook](../dev_mode/playbooks/feature.md), run `/architect` even for a small feature where you skip `product-design`.
- For `bug-fix`, `refactoring`, or `perf-forensics`, run `/architect` whenever a change crosses a module boundary.
- When any change alters shared state or needs a testable seam for [the tdd skill](../tdd/SKILL.md), run `/architect` first.

## Rebuild unclear context first

Resolve open questions about the codebase before you sketch any candidate shape:

- If current module behavior is unclear, run [the how skill](../how/SKILL.md) to trace the affected subsystem.
- To verify past design rationale, run [the why skill](../why/SKILL.md) against the written record.
- When prior project decisions are not in your context, run [the recall skill](../recall/SKILL.md) to recover those decisions.

## Design the types and boundaries

For a broad codebase trace, delegate read-only exploration to a `research` subagent under [the agent-dispatch skill](../agent-dispatch/SKILL.md). Complete these five steps in the main thread:

1. Trace every module, caller, external boundary, and dominant access pattern that the change affects. When `doc/<slug>/product-design.md` exists, read its `SC<n>`, `F<n>-AC<m>`, and `F<n>-E<m>` items first.
2. Define core domain types and data structures before you write logic. Replace scattered boolean flags with a state machine, and replace repeated branches with a discriminated union or lookup table. Group loose parameters into a typed model, and replace ad hoc state updates with a reducer. Pick an index, queue, or normalized collection when access patterns require one.
3. Separate pure domain logic from external boundaries. Isolate every input and output adapter. Tests under [the tdd skill](../tdd/SKILL.md) then call domain functions without brittle mocks.
4. For a shared library or reusable module, sketch real call sites before you set public signatures. Keep transport and framework types out of public signatures so callers import only the minimum types they need.
5. Sketch two distinct candidate shapes with concrete types, function signatures, and module boundaries. Compare both shapes. Pick the shape with one owner per state value, one path per operation, and the fewest details exposed to callers.

## Apply type, boundary, and concurrency checks

Check every candidate shape against these nine rules before you settle the design:

- **Make illegal states unrepresentable.** Encode invariants in types rather than conditionals. Share core data structures across modules. Do not copy shape assumptions across files.
- **Keep simple local code plain.** When a shape is clear, local, and unlikely to grow, do not force an abstraction. Reject any abstraction that adds indirection and does not remove branches or invalid states.
- **Separate values that share a base type.** If two arguments share `string` or `number` for different concepts, give each its own wrapper or branded type. Validate that value once at creation.
- **Handle every union variant exhaustively.** Write variant checks so the compiler rejects an unhandled case when a new variant appears.
- **Use authoritative schemas as the single type source.** When a schema file owns a data shape, derive the code type from that schema. Do not write a parallel type by hand.
- **Parse external data at the boundary.** Treat JSON, RPC payloads, CLI arguments, configuration files, environment variables, and database rows as untyped. Use a parse function at the boundary adapter to validate input, narrow types, handle errors, and return domain types.
- **Trust internal types.** Skip re-validation and redundant nil checks inside domain logic. If data does not cross a boundary at that call site, delete the validation check.
- **Keep domain logic pure and adapters thin.** Remove framework dependencies from domain functions. If code inside an adapter can run as a pure function that the adapter calls, extract that function.
- **Isolate shared mutable state.** Before two actors share state, ask what happens if another actor modifies that state concurrently. If the answer is not "nothing", isolate the state.

## Escalate large or contested designs

When the design is large, contested, hard to reverse, or has multiple strong candidate shapes, run [the arena skill](../arena/SKILL.md). Do not decide alone.

## Present the settled architecture

End the upfront gate with a short handoff that includes four parts:

- State the settled data structures, concrete types, and function signatures.
- Compare both candidate shapes and state why you picked the final shape.
- Define the chosen module boundary and test seam for [the tdd skill](../tdd/SKILL.md).
- List every file in scope.

## Sequence foundations and hand off

Prepare the repository before parallel feature workers start:

1. Delegate dead-code removal in the affected area, plus any shared types, interface contracts, test helpers, and CI checks, to a prerequisite `implementation` or `test` worktree worker under [the agent-dispatch skill](../agent-dispatch/SKILL.md). Keep each commit small and single-purpose.
2. Review those prerequisite commits in the main thread and integrate them to `HEAD` before parallel implementation worktrees start.
3. Hand off the settled signatures, test seam, and file scope back to the calling playbook, such as [the feature playbook](../dev_mode/playbooks/feature.md), [the bug-fix playbook](../dev_mode/playbooks/bug-fix.md), [the refactoring playbook](../dev_mode/playbooks/refactoring.md), or [the perf-forensics playbook](../dev_mode/playbooks/perf-forensics.md). Require [the tdd skill](../tdd/SKILL.md) and [the verify skill](../verify/SKILL.md) before [the ship skill](../ship/SKILL.md).

## Stay involved during implementation

Review design fit while workers implement the code. When one of these three signs appears, pause and redesign the types or boundary rather than patch the symptom:

- A feature adds another branch to an existing conditional chain.
- A second boolean flag must stay synchronized with a first flag.
- Implementation requires repeated workarounds across a module boundary.
