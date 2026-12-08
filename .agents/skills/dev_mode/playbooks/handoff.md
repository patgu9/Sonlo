# Resume or pause a session

Resume prior work from a thread or branch, or pause an active session at a clean boundary.

## Resume prior work

Before you edit code on a prior task, follow these four steps in order.

1. **Read the prior record.** When the user gives a T3 Code thread link or ID, read the thread with `t3_thread_read`. For work that spans multiple threads, run [the recall skill](../../recall/SKILL.md). Read the overview and last messages first, then scan back for decision points. Inspect `git status`, `git log`, and `git diff` against the base branch. Read `decisions.tsv` when the file exists. When a transcript is long, delegate transcript review through `delegate_task` with `role: "research"` and `isolation: "shared"` under [the agent-dispatch skill](../../agent-dispatch/SKILL.md).
2. **Set the resume point.** Treat the prior record as authoritative input. Diff completed work against the remaining scope and name the exact resume point. Never re-run settled reproductions or redo work that already has verified evidence.
3. **Verify inherited claims.** Check every inherited claim against real files, tests, or commits before you count an item as done. A passing prior self-report is not proof.
4. **Pick a verdict and route.** Select one pickup verdict below, then route the remaining work to the matching playbook.

Choose one pickup verdict when you resume a prior run.

- **Continue execution.** Resume the remaining implementation or verification steps in the matching playbook.
- **Ship a finished recommendation.** Confirm verification through [the verify skill](../../verify/SKILL.md) and deliver through [the ship skill](../../ship/SKILL.md) when work already reached a complete conclusion.
- **Ratify or override a prior conclusion.** Confirm or replace an earlier decision with fresh evidence before new edits start.
- **Postmortem a failed run.** Diagnose why the prior run failed before you start a replacement attempt.

In your resume report, state where the prior run stopped and what you inherited versus redid. Include the exact resume point and the outcome.

## Pause at a clean boundary

Pause only on an explicit user request. Never pause during an active "keep going" or "do not stop" directive.

Run these three steps in sequence to leave a clean checkpoint.

1. **Close the active step.** Finish or revert the current atomic step. Start no new work, cancel active background workers with `task_cancel`, and call `unwatch_pull_request` for every PR that the thread watches.
2. **Block irreversible actions.** Do not open an unasked PR, merge code, or push a branch that has no open PR.
3. **Save uncommitted work.** Commit uncommitted edits on the current branch as one `wip:` commit. When tests are red or the tree is broken, record the failure in one line in the commit body.

## Write the pause checkpoint and report

After the `wip:` commit, write a short resume checkpoint or point to `decisions.tsv` instead of duplicating that file. Include these five fields.

- **Intent.** State the original user goal in one sentence.
- **Progress.** Summarize the steps completed in the current session.
- **Verified items.** List every item that passed live tests or verification commands.
- **Files.** Name the changed files and the active branch.
- **First resume action.** Give the exact first command or edit the next session should run.

In your pause report, state where you stopped and what is on disk versus still in context. List file paths instead of diff dumps. Report the commits you made, whether the working tree is clean, and the first action on resume. Note that this reply is a pause and not a final report.
