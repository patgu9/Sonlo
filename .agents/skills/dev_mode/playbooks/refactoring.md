# Refactoring

Change code structure while external observable behavior stays identical. If you discover a bug or a feature gap, split that work into a separate task. If the work is a redesign that changes behavior or architecture contracts, name it and route it to [the architect skill](../../architect/SKILL.md) and [the feature playbook](feature.md). Do not hide a redesign inside a refactor. The main thread owns scope, diff review, and integration. Workers edit code in isolated worktrees under [the agent-dispatch skill](../../agent-dispatch/SKILL.md).

## Optional context checks

Load extra skills before you pin behavior only when gaps block scope or design:

- If refactor scope or acceptance bounds are vague, run [the reframe skill](../../reframe/SKILL.md), [the sharpen skill](../../sharpen/SKILL.md), or [the in-your-own-words skill](../../in-your-own-words/SKILL.md).
- When module history or invariants are unclear, run [the how skill](../../how/SKILL.md), [the why skill](../../why/SKILL.md), or [the recall skill](../../recall/SKILL.md).

## Pin behavior and design boundaries

Pin observable behavior and settle cross-boundary design before any structural edit.

1. Dispatch a `test` or `implementation` worktree worker under [the agent-dispatch skill](../../agent-dispatch/SKILL.md) and [the tdd skill](../../tdd/SKILL.md) to pin current observable behavior with characterization tests, snapshots, or equivalence checks.
2. Require the worker to run a deliberate mutation check to confirm that the behavior pin fails when behavior breaks, then revert the mutation and commit the green behavior pin. Review and integrate that commit to `HEAD` before subtraction or reshape starts. Type checks and lint never count as a behavior pin.
3. Confirm that the reshape deletes branches or invalid states. Do not add indirection. Keep boring local code unchanged when its shape is already clear.
4. If the refactor crosses module boundaries or changes internal APIs, complete [the architect skill](../../architect/SKILL.md) before you edit code.

## Subtract first and reshape in green commits

Subtract unused code before you add new structure. Dispatch an `implementation` worktree worker under [the agent-dispatch skill](../../agent-dispatch/SKILL.md). Instruct the worker to follow this order:

1. Remove dead code, single-caller wrappers, and unused validators first.
2. Commit Red tests before implementation code for any new internal contract.
3. Reshape the code in small green commits, and revert any speculative cleanup that fails to simplify the code.
4. Migrate every caller and delete legacy APIs in the same change. Leave no compatibility shims.
5. Spot-check every rename against actual files so usages in strings, prose, and back-references do not break silently.

## Review, integrate, and verify

Review and verify the final change in the main thread before delivery.

1. Inspect the diff and the equivalence proof to confirm that external behavior stays identical.
2. Confirm that the change lowers reader load. If the code is not simpler, revert the refactor.
3. Integrate the reviewed commits onto the target branch.
4. Run [the verify skill](../../verify/SKILL.md) on the integrated code.
5. When the user requests delivery, run [the ship skill](../../ship/SKILL.md) only after `verify` returns `PASS` or `PASS+NOTES`.

## Report the outcome

End the final reply with the structure that changed, the behavior pin you held it against, the equivalence proof, the reader-load delta, and what shipped or got reverted. Confirm that no external behavior changed.
