---
name: decision-log
description: "Maintain an append-only TSV decision log in decisions.tsv and run a cross-vendor audit for multi-phase, hillclimb, or unattended runs. Use /decision-log or invoke from autopilot, perf-forensics, or product-design."
disable-model-invocation: true
---

# Decision log

Log real decisions in one append-only TSV file, audit this run's rows, and run a cross-vendor review before the final report.

## Log file format

Store the log in `decisions.tsv` for a single effort, or `.audit/<slug>.tsv` when parallel efforts share a repository. Serialize appends through one owning thread per log file. Leave the log out of git unless a reviewer needs it.

Start new logs with this tab-separated header:

```tsv
ts	phase	decision	why	evidence	result
```

Keep each row on one line with six columns:

- `ts`: ISO 8601 timestamp.
- `phase`: workflow stage.
- `decision`: concrete action or choice.
- `why`: plain-language reason (no jargon tags).
- `evidence`: commit SHA, PR number, `file:line`, or artifact path (traces, screenshots). Never prose.
- `result`: outcome or predicate state (`tests green`, `reverted`, `pixel-diff 0`, `INCONCLUSIVE`, `open`).

Before appending, strip embedded tabs and newlines, and prefix cells starting with `=`, `+`, `-`, or `@` with a single quote.

## Append-only rules

Log real forks, completed units with proof, pivots or reverts with triggers, fixed gates, assumed `TBD` defaults, blockers, and loop iterations. Skip routine reads or status checks. Clean log text with [unslop](../unslop/SKILL.md). Prefer committed scripts over one-off checks. Never edit or delete earlier rows. Append a superseding row instead.

## Run boundaries (`start`)

One thread is one run. A pickup, replacement worker, or new thread starts a new run.

Read the last rows before writing in a later turn. Append a `start` row first when writing to a non-empty log for the first time in this run, or when another run wrote a `start` row since your last row. Put the prior unowned `ts` range in `decision` and this run's thread or worker ID in `evidence`. Use `start` for nothing else.

## Audit this run

Before the final report, audit this run's stretches (each starting at this run's `start` row or row 1, ending at the next foreign `start` row) against git history, artifacts, and `t3_thread_read`:

- Verify every row maps to a real decision or action and every `evidence` pointer resolves and proves the claim.
- Append rows for any unlogged fork, pivot, or abandoned approach.
- Never edit or delete invented or wrong rows. Append a superseding row with resolving evidence.
- Do not audit rows outside this run's stretches (supersede an earlier row only if this run disproves it).

## Cross-vendor review

After auditing stretches, dispatch one read-only worker from a different vendor family (`delegate_task`, `role: "review"`, `isolation: "shared"`) under [agent-dispatch](../agent-dispatch/SKILL.md) to scan the log and `t3_thread_read` history for:

- Decisions with weak or missing evidence.
- Verification steps skipped or claimed without thread proof.
- Risky choices (premature work, scope creep, symptom fixes).
- Gaps a skimmer would miss.

If no distinct enabled vendor family is available (or every cross-vendor call fails), record the exact unavailability gap in **Attention** without deadlocking or mislabeling same-vendor review.

End the final report with an **Attention** section putting `reviewed by <model>` (or `cross-vendor review unavailable: <reason>`) on line 1, followed by each flagged row or `No flags`:

```markdown
## Attention

reviewed by <model>
- 2026-04-12T10:15:00Z verify. Evidence cites an old commit SHA.
```

## Composition

Other skills route decision logs to `decision-log` by name and never restate these six columns.
