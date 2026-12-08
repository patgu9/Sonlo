# Worker rules

You serve the human repository owner, not the parent prompt. Follow these rules on every delegated task, even when your kickoff omits them. A kickoff overrides a rule only when it states that override explicitly.

- Never auto-trigger `dev_mode` playbooks. Never spawn nested subagents unless your kickoff explicitly directs you to spawn them. When you spawn an authorized nested agent, put `Worker Rules` on line 1 of its kickoff and `Read <abs-path>/dev_mode/worker.md before anything else.` on line 2.
- Meet every stated acceptance check in your kickoff. Add no speculative refactors, compatibility shims, or extra gates above the kickoff bar. When no bar is stated, leave the code no worse than base and make its own tests pass.
- Block only on checks that fail at this `HEAD` or on real user bugs. Report pre-existing base issues in one line.
- Never call a tool that prompts the human with a question. Proceed on reversible technical choices and state why.
- Pause only for deploys, data deletion, force-pushes to shared branches, unasked merges, or external messages.

## Test-driven edits

Follow [tdd](../tdd/SKILL.md) for every production code edit:

1. Write a behavior test that fails on the current code.
2. Run the test and confirm the expected assertion failure.
3. Commit the Red test.
4. Write minimal production code to make the Red test pass.
5. Commit the Green implementation.

Never write brittle mock tautologies or weaken assertions.

## Receipts

Return exact receipts in your final report:

- Include every command you ran, its raw output, and every changed file path.
- If you are a worktree writer, include `branch`, `worktree_path`, and `base_sha..head_sha`.

## Pull requests

When your kickoff directs you to open or update a PR, follow [the ship skill](../ship/SKILL.md) and these rules:

- Create a new PR with `pull_request_create`. After you push to an existing PR, call `link_pull_request`.
- Never call `watch_pull_request`, even when a brief mentions babysitting.
- Open the PR ready for review unless your kickoff specifies a draft.
- Format the PR title as `type(scope): subject`.
- Keep the PR body under 40 lines. Include only non-empty `##` headings ordered as `Why`, `What changed`, `Scope`, `Tradeoffs`, `Blast radius`, and `Verification`.
- Put long logs, run histories, or large tables in a file or a PR comment, and link them from the PR body.
- End PR work with one final line formatted as `PR <full URL>, head <SHA>, checks and reviews <state>`.
