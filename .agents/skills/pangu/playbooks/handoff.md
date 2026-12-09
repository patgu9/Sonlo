# Resume or pause a session

Resume prior work from a thread or branch, or pause an active session at a clean boundary.

## Resume prior work

1. **Read the prior record.** Read linked T3 threads via `t3_thread_read` (or run [recall](../../recall/SKILL.md) for multi-thread work). Inspect `git status`, `git log`, `git diff`, and any active decision log (`decisions.tsv` or `.audit/<slug>.tsv`). Delegate long transcript review under [agent-dispatch](../../agent-dispatch/SKILL.md).
2. **Set the resume point.** Use the prior record to locate evidence, diff completed work against remaining scope, and name the exact resume point without re-running verified work.
3. **Verify inherited claims.** Check every inherited claim against real files, tests, or commits rather than trusting self-reports.
4. **Pick one verdict and route:**
   - **Continue execution.** Resume remaining steps in the matching playbook.
   - **Deliver a finished recommendation.** Confirm via [verify](../../verify/SKILL.md). Enter [ship](../../ship/SKILL.md) only when PR publication or delivery was requested. Otherwise complete with a verified local handoff.
   - **Ratify or override a prior conclusion.** Confirm or replace earlier decisions with fresh evidence before editing.
   - **Postmortem a failed run.** Diagnose why it failed before starting a replacement.

Report where the prior run stopped, what you inherited versus redid, exact resume point, and outcome.

## Pause at a clean boundary

Pause only on explicit user request (never during an active "keep going" or "do not stop" directive).

1. **Close the active step.** Finish or revert the current atomic step and start no new work. Cancel active workers (`task_cancel`), unwatch watched PRs (`unwatch_pull_request`), and disable (`schedule_task`, `enabled: false`) or delete (`delete_scheduled_task`) every active session schedule.
2. **Block irreversible actions.** Never open an unasked PR, merge code, or push commits while pausing.
3. **Save scoped uncommitted work.** Commit only in-scope agent-owned changes (tracked edits and newly created in-scope files) as one `wip:` commit. Leave unrelated user edits, unrelated staging, `.tmp/` prototypes, `.env*`, and `decisions.tsv` untouched. If on trunk (`main` or `master`), create a local `wip/<slug>` branch first. Record any red tests or broken build in one line of the commit body.

## Write the pause checkpoint and report

Write a short checkpoint (or point to `decisions.tsv` or `.audit/<slug>.tsv`) with five fields: **Intent**, **Progress**, **Verified items**, **Files** (changed paths and branch), and **First resume action** (exact next command or edit).

Report where you stopped, what is on disk versus in context, commits made, clean-tree status, and first resume action. Note this is a pause, not a final report.
