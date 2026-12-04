# Bugfix: $BUG_SLUG$

- Date: $YYYY-MM-DD$ | Track: `Track 0` | Commit: `$git-commit-hash$`

<!-- Target 20–35 lines total. Paste raw proof output; remove comments and placeholders. -->

## Symptom & Scope

- **Symptom:** $Observed broken behavior and reproduction context$
- **Scope:** $Affected component and why Track 0 applies$

## Root Cause & Disproven Hypotheses

- **Root cause:** $Verified defect cause$
- **Disproven hypotheses:** $Rejected hypotheses or None$

## Minimal Fix & Files Changed

- **Fix:** $Smallest safe change applied$
- **Files:** `$path/to/changed_file$`

## Regression Proof

- **Test mode:** `Red → Green` (or `Exempt — <non-test sensor>`)
- **Verified Red:** `$test command or path$` failed on `$actual defect reason$`
- **Green & sensors:** `$exact test, lint, typecheck, and build commands$` — `$raw pass summary and exit code$`
- **Live verification:** `$real running build verification result, or Not applicable (non-UI, non-interactive logic)$`

## Doc Sync

- `$Updated doc paths (AGENTS.md, README, architecture.md factual pointer) or None$`

## Prevention / Follow-up

- `$Candidate guard or rule for compound, or None$`
