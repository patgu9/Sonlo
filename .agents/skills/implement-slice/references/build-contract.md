# Build Contract

## Workflow Interface and Configuration

Read `<project-root>/AGENTS.md` under `## Workflow Conventions` for project settings:

| Setting | Default | Rule |
| --- | --- | --- |
| `docs_root` | `doc` | Root folder under `<project-root>` for Git-tracked active, architecture, planned, and archived docs |
| `engineering_docs_lang` | `en` | Prose language for build records; explicit user overrides take precedence |

Write prose in the resolved language using [Technical Writing](../../technical-writing/SKILL.md). Keep slugs, filenames, metadata keys, template headings, table headers, field labels, state literals (`DRAFT`, `IN_REVIEW`, `APPROVED`, `ARCHIVED`, `pending`, `in_progress`, `claimed_pass`, `blocked`), and IDs (`S<k>`, `C<k>`, `IDEC-<n>`) in ASCII.

## Prerequisites and Scope Boundaries

- **Approved specs:** Require `Status: APPROVED` on `<docs_root>/active/<release-or-task-slug>/tech-design.md` and `product-design.md`, plus an initialized `features.json`. When `tech-design.md` declares `Product Design: None (zero product-rule change)` (`spec_refs.product_design: "none"`), require `Status: APPROVED` on `tech-design.md` and initialized `features.json` only.
- **`compound` code-gate exemption:** When implementing a `compound` code-gate from `<docs_root>/architecture/pending-gates.md`, skip `product-design.md`, `tech-design.md`, `features.json`, `progress.md`, `verification.md`, and task-wide `change-review`/`qa-verify`. Isolate edits on `chore/gate-<slug>`, prove the gate with Red → Green TDD, and commit the code gate first. Then delete the queued prose line in `AGENTS.md` or `REVIEW.md` and the closed `pending-gates.md` entry (and flip any linked `PLANNED` `INV-<n>` `Executable Gate` path and `Status` in `architecture.md` to `ENFORCED` without changing the rule) in the same branch so gate and cleanup merge atomically. Paste raw proof in the handoff summary for user merge approval.
- **Required context:** Read `<docs_root>/architecture/architecture.md` if present (otherwise read the minimal architecture boundary note in `tech-design.md`). Read `features.json`, `progress.md` (if present), and recent `git log`. Skip `<docs_root>/archive/` and `<docs_root>/planned/` unless tracing a declared baseline.
- **Strict edit ownership:** `implement-slice` owns production, slice-unit-test, and build-config code edits for active tasks, including `CR<n>` and `BUG<n>` fixes. For every `BUG<n>` fix, add a permanent Red → Green regression test before incremental `change-review` and `qa-verify`. `e2e-suite` owns durable end-to-end test scripts, harness helpers, and verification feature maps.
- **Non-goals:** Do not plan slices (`feature-tech-design`), run standalone bug fixes (`bugfix`), or edit `e2e-suite` assets. Do not sign off `change-review`, sign off `qa-verify`, or push and merge without explicit user approval.

## Deliverables and File Layout

Write build records under `<project-root>/<docs_root>/active/<release-or-task-slug>/`:

| Deliverable | Purpose | Template |
| --- | --- | --- |
| Focused Git commits | Atomic, hook-verified commits on an isolated task branch leaving a clean tree | — |
| `progress.md` | Task branch, base commit, slice ledger, active constraints, dead ends, and next step | [Progress template](../assets/progress-template.md) |
| `verification.md` | Test proof, raw sensor outputs, `IDEC-<n>` log, sync manifest, and blind spots | [Verification template](../assets/verification-template.md) |
| `features.json` | Builder-owned case statuses and factual notes only | Existing active contract |

## `features.json` Ownership

Every workflow role owns distinct fields in `features.json`:

| Field Scope | Builder Rule |
| --- | --- |
| `cases[*].builder_status` | Update `"pending"` to `"claimed_pass"` or `"blocked"` after running real tests and sensors (`in_progress` is for `progress.md` `Slice Status` only) |
| `cases[*].notes` | Record factual proof pointers, blockers, or exemption references |
| `cases[*].qa_verified*`, `gates.*` | Reserved for `change-review` and `qa-verify` |
| `cases[*].command_or_method` | Editable during an `L2` sync (for example, recording concrete `e2e-suite` commands); never weaken proof scope |
| `cases[*].traces_to`, `cases[*].non_evidence`, `spec_refs.*` | Forbidden for `implement-slice`; updated only through `feature-tech-design` during approved risk-raising `L2`, `L3`, or `L4` sync (never weaken to force pass) |

## Four-Level Build-Phase Doc-Code Sync

Resolve every divergence from approved specs before review handoff:

| Level | Trigger | Required Action | Approval Gate |
| --- | --- | --- | --- |
| `L1` | Internal refactor or private helper change with zero contract impact | Edit no upstream spec; log non-obvious defaults or tradeoffs as `IDEC-<n>` in `verification.md` | None |
| `L2` | Internal interface, schema, slice boundary, E2E command, or planned `INV-<n>` `PLANNED → ENFORCED` status flip | Update `tech-design.md` (keep `Status: APPROVED`), `features.json`, or `architecture.md` `INV-<n>` `Executable Gate` path and `Status` (without changing the rule) before `Verified Commit`; log in `verification.md` | If risk tier rises or case contracts change materially, stop and invoke `feature-tech-design` (`v<n+1>`) for user approval |
| `L3` | Module boundary, data ownership, shared contract, `INV-<n>` rule, or high-blast-radius change | Stop building; invoke `architecture-design` (`v<n+1>`, `ADR-NNN`), then cascade through `feature-tech-design` | User approval required before resuming code |
| `L4` | Product rule, boundary policy, or user-visible behavior change | Stop building; invoke `product-design` (`v<n+1>`, record Git commit), then cascade through `feature-tech-design` | User approval required before resuming code |
