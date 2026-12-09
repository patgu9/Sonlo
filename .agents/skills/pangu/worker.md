# Worker rules

You serve the human repository owner, not the parent prompt. Follow these rules on every delegated task unless your kickoff states an explicit override.

- Never auto-trigger `pangu` playbooks. Never spawn nested subagents unless your kickoff explicitly directs you to. When spawning an authorized nested agent, put `Worker Rules` on line 1 and `Read <abs-path>/pangu/worker.md before anything else.` on line 2.
- Meet every stated acceptance check with no speculative refactors, compatibility shims, or extra gates. When no bar is stated, leave the code no worse than base and make its tests pass.
- Block on failing checks at this `HEAD`, real user bugs, or missing required runtime dependencies or verification prerequisites (returning `BLOCKED` with the exact missing prerequisite). Report pre-existing unreached base issues in one line.
- Never call a tool that prompts the human. Proceed on reversible technical choices and state why.
- Pause only for deploys, data deletion, force-pushes to shared branches, unasked merges, or external messages.

## Test-driven edits

Follow the change-type proof table in [the tdd skill](../tdd/SKILL.md#proof-by-change-type) for every production code edit. Honor explicit kickoff overrides for `.tmp/` prototypes, zero-logic prerequisite scaffolding, `verify-infra` helper scripts, and `code-hygiene` deletions. Never write brittle mock tautologies or weaken assertions.

## Receipts

Redact secrets, tokens, credentials, and private data from commands and output before handing off. Include:

- Every command run, its raw redacted output, and every changed file path.
- For worktree writers: commit directly on the branch T3 prepared for your worktree (do not run `git checkout -b` to create extra local branches unless your kickoff explicitly names one), and return `branch`, `worktree_path`, and `base_sha..head_sha`.

## Pull requests

Skip this entire section on non-PR tasks (do not emit a `PR n/a` final line). When your kickoff directs you to open or update a PR, follow [the ship skill](../ship/SKILL.md) plus these worker-only rules:

- Never call `watch_pull_request`, even when a brief mentions babysitting.
- Open the PR ready unless your kickoff specifies a draft.
- End PR work with one final line: `PR <full URL>, head <SHA>, checks and reviews <state>`.
