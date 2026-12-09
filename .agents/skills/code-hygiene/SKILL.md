---
name: code-hygiene
description: "Run language-agnostic code deslop, fresh non-author comment and suppression cleanup, and structural elegance review against settled architecture before verification sign-off. Use /code-hygiene or route here from verify."
disable-model-invocation: true
---

# Code hygiene

Remove code bloat, invalid comments, unsafe suppressions, and structural friction before independent verification. Apply these rules to any language.

Run `/code-hygiene` directly on a branch diff or working tree, or route here from Step 1 of [the verify skill](../verify/SKILL.md).

## Define the scope and snapshot

Use the caller's named files or diff range, or default to `git diff <merge-base>..<head>` plus scoped working-tree changes.

1. Audit scope across staged, unstaged, and untracked paths before creating any commit. Exclude unrelated edits.
2. Commit verified in-scope changes to `HEAD` before dispatching Pass 1 or Pass 2 worktree workers.
3. For direct `/code-hygiene` runs on uncommitted edits not ready to keep, follow the uncommitted snapshot procedure in [the agent-dispatch skill](../agent-dispatch/SKILL.md#snapshot-uncommitted-changes). Keep the snapshot commit at `HEAD` until any follow-up [verify](../verify/SKILL.md) run finishes.
4. At final handback of uncommitted edits, run `git reset --mixed <pre-temp-sha>`. Restore saved index entries **only for untouched out-of-scope paths**, never for cleaned in-scope files. Leave cleaned in-scope files unstaged for the user to re-stage, and never drop or `git reset --hard` the snapshot commit.

## Pass 1. Subtract bloat and AI slop

Inspect the diff for dead code, unused imports, unreachable branches, single-caller pass-through layers, unused compatibility paths, speculative defensive guards, and stray debug prints. If none are present, record `Pass 1: clean (no edits needed)` without spawning a no-op worker. Otherwise route cleanup edits to an `implementation` worktree worker under [the agent-dispatch skill](../agent-dispatch/SKILL.md) and [the tdd skill](../tdd/SKILL.md) (keep existing suites green without fabricating Red tests), then integrate accepted commits to `HEAD`:

- Delete dead code, unused imports, unreachable branches, single-caller pass-through layers, unused compatibility paths, speculative defensive guards, and stray debug prints.
- Delete unrelated edits only when confirmed to belong to the current agent run. Never delete or revert unrelated user edits or hunks.
- Migrate every caller and delete legacy internal APIs in the same change. Leave no compatibility shims unless an external contract requires one.

## Pass 2. Run a non-author comment and suppression audit

Skip Pass 2 **only** when the diff adds or modifies zero comments and zero lint, type, compiler, or analyzer suppressions (record `Pass 2: EXEMPT (no added or modified comments or suppressions)`). Whenever any comment or suppression is added or modified, Pass 2 is mandatory and must never be folded into a read-only `verify` Step 4 review lane.

Dispatch a fresh non-author reviewer with `delegate_task` (`role: "review"`, `isolation: "worktree"`) under [the agent-dispatch skill](../agent-dispatch/SKILL.md).

In the `Worker Rules` kickoff, override Red-before-Green TDD for comment and dead or style-only suppression deletions (including attributes such as `#[allow]` or `@SuppressWarnings`, keeping build, lint, and tests green). Forbid application-logic edits. Require the reviewer to flag guilty symbols and correctness-hiding suppressions as `MUST KILL`, commit its deletions, and return `branch`, `worktree_path`, and `base_sha..head_sha`.

Keep only these five comment types in the diff:

- Legal or license headers.
- Public API doc contracts.
- Verified constraints forced by an external dependency, platform, vendor, or protocol you cannot reshape.
- Formatting ignores and lint suppressions for faulty, pedantic, or style-only rules.
- Issue or RFC links for a constraint code cannot express.

Apply three audit rules:

- **Audit every suppression.** Look up every suppressed linter, type-checker, compiler, or analyzer rule. If the rule catches bugs or protects correctness or safety, leave the suppression in place during Pass 2 and mark the symbol `MUST KILL` for root-cause removal in Pass 4. Remove only dead or unjustified style-only suppressions in Pass 2 when checks stay green.
- **Verify claimed constraints.** Treat `IMPORTANT`, `do not remove`, `too risky`, `fine for now`, and long justifications as suspect. Trace the symbol and run [the why skill](../why/SKILL.md) to verify whether the claim holds on a live path today.
- **Eliminate own-code surprises.** Never keep a comment that apologizes for a surprise in code you own. Mark the symbol `MUST KILL` to rename, extract, tighten types, or redesign, then delete the comment. Delete any comment that stays doubtful. Never polish a bad comment into a shorter excuse.

Inspect the reviewer's report and diff in the main thread. Reject application-logic edits, out-of-scope touches, deletions of valid keep-list items, build-breaking suppression removals, or inaccurate `MUST KILL` claims. On rejection, discard the worktree branch without integrating and dispatch one fresh replacement naming the failure. If the second report also fails review, report the open audit gap and return `BLOCKED`.

## Pass 3. Audit structural elegance and architecture fit

Audit the full diff in the main thread. During standalone `/code-hygiene`, you may use one fresh non-author `review` worker instead. When invoked from [verify](../verify/SKILL.md), audit in the main thread and leave non-author sign-off to `verify` Step 4. Never edit production or test code in the main thread. Route every accepted fix through *Resolve accepted findings at the root cause*.

Check the diff against:

- **Reader load.** Confirm a new reader can answer "where does X come from?" and "what can change X?" within 30 seconds.
- **Consolidated decisions.** Put each repeated branch behind one source of truth.
- **Architecture and type discipline.** Check against the type, boundary, and concurrency rules in [the architect skill](../architect/SKILL.md#type-boundary-and-concurrency-checks) and its settled file scope (or agreed task scope when `architect` was skipped). Also reject unchecked type casts or escapes without prior validation.
- **Architecture fit.** Flag new branches on existing conditional chains, coupled boolean flags, boundary leaks, or indirection that removes no branch or invalid state.

## Resolve accepted findings at the root cause

1. **Reshape first when needed.** Run [the architect skill](../architect/SKILL.md) once if accepted findings require changing types or module boundaries.
2. **Fix in isolated worktrees under TDD.** Route every production fix, correctness suppression removal, and structural refactor to an `implementation` worktree worker under [agent-dispatch](../agent-dispatch/SKILL.md) and [tdd](../tdd/SKILL.md). Keep fixes in scope. If a root cause lives outside scope, land the minimal clean in-scope fix and record the follow-up.
3. **Encode verified own-code constraints.** Encode each verified constraint on owned code with the cheapest in-scope type, runtime check, test, or lint rule, then delete the comment. If the guard needs out-of-scope work or unavailable approval, delete the comment and report the constraint open.
4. **Integrate.** Integrate accepted comment deletions and reviewed fix commits to `HEAD`.

## Report the outcome

Report these items:

- **Bloat removed.** Dead code, unused paths, pass-through layers, or debug residue deleted.
- **Comments and suppressions.** Deletion count, kept exceptions, restored items, and suppressions fixed at the root cause.
- **Structural findings.** Every `MUST KILL` workaround and elegance or architecture-fit finding resolved, plus any `architect` update.
- **Constraint encodings.** Constraints encoded in code or tests, and any unenforced constraints left open.
- **Status.** `CLEAN` when all accepted findings are resolved at `HEAD`, `FAIL` with exact unresolved code or `MUST KILL` blockers, or `BLOCKED` when an audit gap or missing prerequisite prevented completion.

When standalone `/code-hygiene` modifies any tracked source, test, config, or script file (including pure comment or suppression deletions), route `HEAD` through [the verify skill](../verify/SKILL.md). Wait for that verdict before reporting completion or entering [the ship skill](../ship/SKILL.md).
