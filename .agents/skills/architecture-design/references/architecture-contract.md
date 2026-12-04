# Architecture Contract

## Workflow Interface and Configuration

Read `<project-root>/AGENTS.md` under `## Workflow Conventions` for project overrides:

| Setting | Default | Rule |
| --- | --- | --- |
| `docs_root` | `doc` | Root folder under `<project-root>` for Git-tracked living architecture files. |
| `engineering_docs_lang` | `en` | Prose language for architecture files; explicit user overrides take precedence. |

Write prose in the resolved language using [Technical Writing](../../technical-writing/SKILL.md). Keep these items in ASCII:

- **Identifiers:** Slugs, filenames, and IDs (`ADR-NNN`, `INV-<n>`, `AQ<n>`, `AR<n>`).
- **Structure & keys:** Metadata keys (`Status`, `Version`, `Approval`, `Date`, `Stage`, `Supersedes`, `Related Invariants`, `Supporting Records`), template headings, table headers, and field labels.
- **State literals:** `DRAFT`, `IN_REVIEW`, `APPROVED`, `SUPERSEDED`, `ENFORCED`, `PLANNED`, `RETIRED`, `OPEN`, `RESOLVED`, `EXCLUDED`.

### Workflow Boundaries

- **`product-design` (upstream):** Read active `<docs_root>/active/<slug>/product-design.md` (`F<n>`, `SC<n>`). Route product conflicts and user-approved phase splits back to `product-design`.
- **`feature-tech-design` (downstream):** Consumes `architecture.md`, `INV-<n>`, high-blast-radius paths, and `ADR-NNN`. Triggers `architecture-design` before build when a feature requires an Architecture Delta.
- **`implement-slice` / `change-review` (downstream):** Enforce `INV-<n>` gates, block undocumented Level 3 drift, and require human diff review on high-blast-radius paths.
- **`compound` (downstream):** Promotes durable post-ship findings and new executable invariants into `<docs_root>/architecture/`.

## Saving and File Layout

Save all living architecture artifacts under `<project-root>/<docs_root>/architecture/`:

| File | Purpose | Template |
| --- | --- | --- |
| `architecture.md` | Living system map: boundaries, ownership, contracts, `INV-<n>`, high-blast-radius map | [Architecture template](../assets/architecture-template.md) |
| `adr/ADR-NNN-<slug>.md` | Immutable record of one decision, rejected options, tradeoffs, revisit triggers | [ADR template](../assets/adr-template.md) |
| `architecture-questions.md` | Open/resolved `AQ<n>` records and `Baseline History` | [Questions template](../assets/questions-template.md) |
| `architecture-review.md` | Review attempts (`Attempt <n>`) and `AR<n>` findings | [Review template](../assets/review-template.md) |
| `pending-gates.md` (optional) | Queued mechanical code-gate handoffs and prose-deletion targets written by `compound` | Managed by `compound` / `implement-slice` / `bugfix` |

Create `architecture-questions.md` on the first `AQ<n>` or `Baseline History` entry. Create `architecture-review.md` when review begins. Zero-pad ADR numbers sequentially (`ADR-001-<slug>.md`).

## ID Stability and Immutability

- **`INV-<n>`:** Assign stable sequential IDs; never reuse retired numbers (`RETIRED (ADR-NNN)`). Declare an **Executable Gate** or `Irreducible judgment` (with reason). Flipping an existing `PLANNED` invariant to `ENFORCED` (updating only its `Executable Gate` path and `Status` without changing the rule) is allowed during `implement-slice` (`L2` sync or `pending-gates.md`), `bugfix` (`pending-gates.md`), or `compound` closeout without L3 stop-the-line or a new ADR.
- **`ADR-NNN`:** Never edit approved ADR content. Reverse a decision by writing a new `ADR-NNN` (`Supersedes: ADR-<old>`). Update only the old ADR's `Status:` to `SUPERSEDED (by ADR-<new>)`.
- **`AQ<n>` / `AR<n>`:** Keep IDs stable; never reuse deleted IDs. Mark approval-gating questions as blocking `AQ<n>` (`Blocks approval: Yes`). Write `TBD (AQ<n>)` inline in `architecture.md` or ADRs until resolved.

## Anti-Rot and Context Budget

- **Line budget:** Target **≤ 250 lines** for `architecture.md`. Move deep tradeoff history into `adr/ADR-NNN-*.md`.
- **Three-way pruning:**
  1. **Code restatements or volatile counts** (file trees, struct fields, CLI flags, dependency tables, test/line counts): Omit them and point to source files.
  2. **Mechanically enforceable rules:** Compile rules to code as an `INV-<n>` naming its exact `Executable Gate`. Keep prose to one sentence.
  3. **Irreducible judgment calls** (boundaries, ownership, tradeoffs, non-goals, revisit triggers, human gates): Keep them concise in `architecture.md` or `ADR-NNN`.

## Versions, Approval, and Level 3 Build Sync

- Start `architecture.md` at `Version: v1`. Increment `v<n>` only on substantive changes to an approved baseline, resetting `Status: DRAFT` and `Approval: Pending`. Log the prior baseline under `Baseline History` in `architecture-questions.md` with its Git commit SHA (linking any triggering `ADR-NNN`).
  - **Closeout `PLANNED` invariant exemption:** On `chore/closeout-<slug>`, `compound` may append a distilled `PLANNED (target: pending-gates)` `INV-<n>` without a new `ADR-NNN` or `architecture-review.md`. Increment `Version`, log `Compound closeout` in `architecture-questions.md` (updating `Supporting Records:` if created), and stamp `Status: APPROVED` with `Approval: v<n+1> | ...` only after explicit user approval.
- Keep `Approval: Pending` when `Status` is `DRAFT` or `IN_REVIEW`. Set `Approval: <version> | <YYYY-MM-DD> | <human approver> | <evidence reference>` only after explicit user confirmation.
- **Hot-folder log hygiene:** Clean architecture logs after an approved version merges (during `compound` closeout, or on the next `architecture-design` update for standalone `plan/arch-*` merges). Prune closed `AR<n>` attempts or delete tracked `architecture-review.md`. If you delete `architecture-review.md`, update `Supporting Records:` in `architecture.md` (remove the dead link or reset to `Not started`). Condense closed `AQ<n>` details and keep concise `Baseline History` records.
- **Git branch and baseline commits:** Never edit docs on protected branches (`main`, `master`, `develop`, `release/*`). Work on the active task's `plan/<slug>` branch, `plan/arch-<slug>` for standalone 0-to-1 or Architecture Delta work, or the active task branch (`feat/<slug>`) during Level 3 sync. Commit approved `architecture.md` and `ADR-NNN` baselines so `Baseline History` SHAs stay reachable. Merge `plan/*` branches with `--no-ff` or fast-forward (never squash) only after explicit user approval.
- **Level 3 Build Sync (Stop-the-Line):** If build or review changes dependency direction, data ownership, shared contracts, `INV-<n>` rules (excluding `PLANNED → ENFORCED` status flips), or high-blast-radius paths, stop coding. Update `architecture.md` and write or supersede an `ADR-NNN`. Get explicit user approval before resuming build. Cascade approved changes into active `tech-design.md`.
