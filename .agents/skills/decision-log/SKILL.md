---
name: decision-log
description: "Maintain an append-only TSV decision log in decisions.tsv and run a cross-vendor audit for multi-phase, hillclimb, or unattended runs. Use this skill for /decision-log or from autopilot, perf-forensics, or product-design."
disable-model-invocation: true
---

# Decision log

Log real decisions in one append-only TSV file. Audit this run's rows and run a cross-vendor review before you send the final report.

## Set up the log file

Store the log in `decisions.tsv` inside the working directory for a single effort. When parallel efforts share a repository, store each log in `.audit/<slug>.tsv` instead. Unless a reviewer needs the log to trust the result, leave the log out of git.

Start a new log with this tab-separated header row:

```tsv
ts	phase	decision	why	evidence	result
```

Keep every row on one line with these six columns:

- `ts` holds the ISO 8601 timestamp.
- `phase` names the workflow stage.
- `decision` states the action or choice.
- `why` gives the reason in plain words. If a principle drives the choice, state that principle in plain words instead of a jargon tag.
- `evidence` holds a commit SHA, a PR number, a `file:line` pointer, or an artifact path. Traces and screenshots count as artifacts. Never put prose in `evidence`.
- `result` states the outcome or predicate state, such as `tests green`, `reverted`, `pixel-diff 0`, `INCONCLUSIVE`, or `open`.

Before you append a row, strip embedded tabs and newlines from every cell. If a cell starts with `=`, `+`, `-`, or `@`, prefix the cell with a single quote. That quote prevents spreadsheet formula injection.

To inspect a local log in a terminal, run `column -s$'\t' -t decisions.tsv`.

## Keep the log append-only

Log real forks, completed work units with proof, pivots or reverts with triggers, fixed gates, assumed `TBD` defaults, and blockers. For loop runs, log one row per iteration. Skip trivial actions, such as routine file reads or status checks.

Write every entry in plain words that name concrete actions. Apply [the unslop skill](../unslop/SKILL.md) to all log text.

Prefer evidence from committed scripts over manual one-off checks.

Never edit or delete earlier rows. If an earlier row is wrong or outdated, append a new row that supersedes that row.

## Mark run boundaries with start

One thread forms a single run across all of its turns and summaries. A pickup, a replacement worker, or a new thread starts a new run.

When you return to a log in a later turn, read its last rows first. Check whether another run wrote since your last row. Append a `start` phase row first in two cases:

- This run writes its first row to a log that already has rows.
- Another run wrote a `start` row since this run's last row.

In each `start` row, name the `ts` range of the prior rows that this run did not write. Put this run's thread ID or worker ID in `evidence`. Use the `start` phase for nothing else.

## Audit this run against thread history

Before you send the final report, audit this run's rows against git history, artifacts, and thread history from `t3_thread_read`.

This run's stretches begin at each of this run's `start` rows, or at row 1 if this run created the log. Each stretch ends at the next `start` row from another run.

Audit this run's stretches with three rules:

- Check that every row maps to a real decision or action.
- Verify that every evidence pointer resolves and proves the row's claim.
- Append a row for any fork, pivot, or abandoned approach that shaped the work but is not in the log.

Never edit or delete a row during the audit, even an invented row. Append a new row that supersedes any row with wrong evidence, a wrong claim, or no real decision or action. In that row, record what happened and include a pointer that resolves.

Do not audit rows outside this run's stretches. If this run's own work disproves an earlier row, append a new row that supersedes that earlier row.

## Run a cross-vendor review

After you audit this run's stretches, run a cross-vendor review before you send the final report. Self-review never replaces cross-vendor review.

Follow [the agent-dispatch skill](../agent-dispatch/SKILL.md) to dispatch one read-only worker with `delegate_task`, `role: "review"`, and `isolation: "shared"`. Choose a model from a different vendor family than the main thread uses. Have the review worker read the decision log and the thread history from `t3_thread_read`. Ask the worker for a risk scan rather than a redo of the work.

Instruct the review worker to flag four issues:

- Decisions logged with weak or missing evidence.
- Verification steps that the run skipped or claimed without proof in the thread history.
- Choices that look risky in hindsight, such as premature work, scope creep, or fixes that hide a symptom.
- Gaps that a reader would miss on a quick skim.

End the final report with an **Attention** section. Put `reviewed by <model>` with the real reviewer model name on the first line. Below that line, list each flagged row or moment. If the reviewer finds no issues, write `No flags`. Never omit the reviewer model name.

Format the **Attention** section like this example:

```markdown
## Attention

reviewed by <model>
- 2026-04-12T10:15:00Z verify. Evidence cites an old commit SHA.
```

## Compose this skill from other skills

Other skills route their decision logs to `decision-log` and never invent a separate log format. Reference `decision-log` by name and let this skill own the format. Never restate the six columns in another skill.
