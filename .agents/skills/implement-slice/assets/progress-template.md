# Build Progress: $TASK_SLUG$

- Stage: Build
- Tech Design: [tech-design.md](tech-design.md) ($v<n>$)
- Verification Contract: [features.json](features.json)
- Branch: `$feat/<release-or-task-slug>$`
- Base: `$<base-branch>$` @ `$<base-commit-sha>$`
- Plan Commit: `$<Track 1-Lite docs(plan) SHA, or Merged in Base (Track 2)>$`
- Last Updated: $YYYY-MM-DD$
- Last Commit: `$git-commit-sha$`

<!-- Keep concise and current for cross-session recovery. Allowed Slice Status literals: pending, in_progress, claimed_pass, blocked. -->

## Slice Status

| Slice | Cases (`C<k>`) | Status | Commit | Notes |
| --- | --- | --- | --- | --- |
| `S1` | `C1`, `C2` | `claimed_pass` | `$sha$` | $Short outcome or None$ |
| `S2` | `C3` | `in_progress` | `-` | $Current blocker or next step$ |

## Active Constraints

- $Runtime, schema, environment, or invariant constraint the next session must honor$

## Dead Ends and Reset Notes

- **Round $1/2$ (`S<k>`):** $Failed approach, exact symptom, and reason it did not converge; write None if clean$

## Next Session Handoff

- **Next Slice:** `$S<k>$ | Ready for e2e-suite | Ready for change-review and qa-verify`
- **Starting Files:** `$paths$`
- **Immediate Action:** $Single concrete next step$
