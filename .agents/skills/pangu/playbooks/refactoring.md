# Refactoring

Change code structure while keeping external observable behavior identical. Split any discovered bug or feature gap into a separate task, and route behavior-changing redesigns to [architect](../../architect/SKILL.md) and [feature](feature.md). The main thread owns scope, diff review, and integration. Workers edit code in isolated worktrees under [agent-dispatch](../../agent-dispatch/SKILL.md).

## Pin behavior and design boundaries

1. For cross-boundary refactors or internal API changes, complete the **design-only** gate in [architect](../../architect/SKILL.md) first (defer dead-code removal and foundation edits until step 3 pins unchanged behavior).
2. Dispatch a `test` or `implementation` worktree worker under [agent-dispatch](../../agent-dispatch/SKILL.md) and [tdd](../../tdd/SKILL.md) to pin current observable behavior on the unchanged tree with characterization tests, snapshots, or equivalence checks.
3. Require a deliberate temporary mutation confirming the pin fails when behavior breaks, then revert the mutation and integrate the green pin commit to `HEAD`. Type checks and lint never count as behavior pins.
4. Confirm the reshape deletes branches or invalid states without adding indirection. Leave clear boring local code unchanged.

## Subtract first and reshape in green commits

Dispatch an `implementation` worktree worker under [agent-dispatch](../../agent-dispatch/SKILL.md):

1. Remove dead code, single-caller wrappers, and unused validators first.
2. Commit Red tests before implementation code for any new internal contract.
3. Reshape in small green commits, reverting any speculative cleanup that fails to simplify.
4. Migrate every caller and delete legacy APIs in the same change without compatibility shims.
5. Spot-check every rename against actual files so strings, prose, and back-references do not break silently.

## Integrate and verify

1. Inspect the diff and equivalence proof to confirm identical external behavior and lower reader load (revert if not simpler).
2. Finish via [pangu](../SKILL.md)'s shared delivery sequence: integrate onto the task's working branch (create one from trunk when a PR is planned) and run [verify](../../verify/SKILL.md). Enter [ship](../../ship/SKILL.md) only when delivery is requested after `PASS` or `PASS+NOTES`.

## Report the outcome

Include what structure changed, the behavior pin, equivalence proof, reader-load delta, what shipped or reverted, and confirmation that external behavior did not change.
