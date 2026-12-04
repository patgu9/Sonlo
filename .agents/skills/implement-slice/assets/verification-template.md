# Slice Verification: $TASK_SLUG$

- Stage: Build
- Tech Design: [tech-design.md](tech-design.md) ($v<n>$)
- Verification Contract: [features.json](features.json)
- Branch: `$feat/<release-or-task-slug>$`
- Base Commit: `$<base-commit-sha>$`
- Verified Commit: `$git-commit-sha$`
- Date: $YYYY-MM-DD$

<!-- Repeat `## Slice S<k>` per completed slice. Remove placeholders and comments. -->

## Slice `S<k>` — Test-Driven Development Proof

- **Slice Commit:** `$git-commit-sha$`
- **Cases:** `C1`, `C2` (`F1-AC1`, `F1-E1`)
- **Test Mode:** `TDD` (or `Exempt — <alternative sensor from tech-design.md>`)
- **Test Path:** `$path/to/test_file$`
- **Verified Red Reason:** `$Exact missing-behavior failure observed before production code$`
- **Green Command:** `$exact test command$`
- **Green Raw Output:**

```text
$Paste raw terminal output showing pass count and exit status$
```

## Deterministic Sensor Output

- **Command:** `$exact lint, typecheck, build, or structural check command from tech-design.md$`
- **Raw Output:**

```text
$Paste raw terminal output$
```

## High-Risk Rollback & Post-Integration E2E Proof (Optional)

- **Rollback Validation & Boundary Diffs (`High`-risk slices):** $Rollback verification result and highlighted boundary diffs, or Not applicable$
- **Post-`e2e-suite` Live Proof:** $E2E commit SHA, harness runbook path, exact E2E commands, affected sensor output, and live proof summary, or Not applicable$

## Implicit Decisions (`IDEC-<n>`)

| ID | Slice | Decision and Tradeoff | Reversibility |
| --- | --- | --- | --- |
| `IDEC-1` | `S1` | $Non-obvious L1 default or edge handling$ | $Easy / Moderate$ |

## Spec & Doc Sync Manifest

| Level | Trigger | Updated Files | Approval Status |
| --- | --- | --- | --- |
| `L1` / `L2` / `L3` / `L4` | $Exact change trigger or None (L1 internal only)$ | `$file paths or None$` | `N/A` / `User approved ($date$)` |

## Blind Spots

1. **$Failure mode 1$:** $Concrete runtime, concurrency, persistence, or user-flow risk that automated tests could miss.$
2. **$Failure mode 2$:** $Second concrete risk for downstream code review and live verification.$
