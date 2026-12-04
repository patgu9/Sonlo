# QA Verify Contract

## Workflow Interface and Isolation

Run independent black-box quality assurance (QA) in a fresh session outside the builder context. Never inherit builder conversation history or treat builder status claims as evidence.

Read `<project-root>/AGENTS.md` under `## Workflow Conventions` for project overrides:

| Setting | Default | Rule |
| --- | --- | --- |
| `docs_root` | `doc` | Root folder under `<project-root>` for Git-tracked workflow docs |
| `engineering_docs_lang` | `en` | Prose language for QA artifacts; user overrides take precedence |

Write prose in the resolved language using [Technical Writing](../../technical-writing/SKILL.md). Keep slugs, filenames, metadata keys, template headings, table headers, field labels, state literals, and IDs (`SC<n>`, `F<n>`, `F<n>-AC<m>`, `F<n>-E<m>`, `C<k>`, `BUG<n>`) in ASCII.

### Entry Gates and Primary Inputs

Verify these prerequisites before starting any QA round:

- **Clean tree & branch guard:** Halt if uncommitted Git edits exist. Run `git branch --show-current`; halt on protected branches (`main`, `master`, `develop`, `release/*`) or detached `HEAD`, and confirm the checked-out branch matches `Branch` in active `progress.md` before signing off.
- **Review gate & zero drift:** Require `gates.code_review_status === "passed"` and a non-null `gates.code_review_commit`. Run `git diff --name-only <code_review_commit>..HEAD`: allow only active `code-review.md`, `qa-report.md`, and `features.json`. If `features.json` changed, inspect its diff to confirm only gate or QA-status fields changed. Any other edit blocks QA until incremental `change-review` passes. If the user approves parallel `qa-verify` and `change-review`, both lock the same clean pre-review `HEAD` and run read-only checks concurrently. Serialize sign-off commits: `change-review` commits first, and `qa-verify` commits only after `code_review_status === "passed"` (if `change-review` returns `changes_requested`, report any live defects in conversation without committing `qa-report.md` or `features.json` and without burning a QA round).
- **Skip rule:** Skip `qa-verify` only if `gates.qa_status === "skipped"`, `gates.qa_commit === gates.code_review_commit` (non-null), zero post-review drift exists, and `code-review.md` (or `qa-report.md`) records `git diff --name-only` zero-runtime proof for that commit. Treat older or `null` skips as stale and run full QA.

Load active `<docs_root>/active/<slug>/progress.md` (`Branch`), `product-design.md` (if present; omit when `spec_refs.product_design === "none"` and verify against `tech-design.md` defect-repro or technical invariants), and `features.json` (`C<k>`, `non_evidence`, gates). Locate the reviewed `e2e-suite` runbook from `verification.md` (`Post-e2e-suite Live Proof`), `.agents/skills/verify-<app>/SKILL.md`, or `<e2e_root>/README.md` first; otherwise fall back to `tech-design.md` `## QA Harness and Testability Setup`. If harness assets are broken or missing, record `BLOCKED` and route per [Defect Routing Rules](qa-protocol.md#defect-routing-rules). Skip `<docs_root>/archive/` and `<docs_root>/planned/` unless tracing a declared baseline.

## Real-Environment, Harness Hygiene, and Non-Evidence

Verify behavior on the real built surface: Web (T3 `preview_*` or Playwright), Desktop/Electron (Chrome DevTools Protocol by stable root selector), CLI/terminal (real shell, `tmux`, or pseudo-terminal), or services (real local server and database).

Enforce these hygiene rules across every QA run:

- **Doctor & readiness:** Run read-only Doctor before the first drive, on each fresh session, and after any failed drive. Confirm process liveness, port ownership, and completed init (auth, migrations, seeds—an open port alone is insufficient). Confirm the live build matches current `HEAD` (equivalent to `code_review_commit` by the zero-non-sign-off-diff entry gate; never a stale dev server). Reset or relaunch wedged processes.
- **Real paths & side effects:** Drive public user flows without internal setters or backdoors. Confirm persistent side effects (files, DB rows, emitted requests/events) and verify dry-run modes through real filesystem, network, or Git observations.
- **Isolation, safe teardown & redaction:** Isolate ports, disposable data dirs, browser contexts, and `tmux` sessions; never double-drive a shared instance. After both passed and failed iterations, stop only QA-started PIDs, sessions, and `preview_*` tabs (never `pkill`/`killall`), confirm proof files still exist on disk, and redact secrets before writing `qa-report.md`.
- **Non-evidence & read-only boundary:** Disqualify all `cases[*].non_evidence` and `tech-design.md` global bans (mocked tests, builds, typechecks, code reading, builder claims). Never edit production code, migrations, tests, or build configs; route `BUG<n>` per [Defect Routing Rules](qa-protocol.md#defect-routing-rules).

## Commit-Bound Sign-Off and Deliverables

Save `<docs_root>/active/<slug>/qa-report.md` from [qa-report-template.md](../assets/qa-report-template.md) (updated across rounds) and update only QA-owned fields in `features.json`:

### `features.json` Ownership and Ship Gate

| Role | Writable Fields | Forbidden Actions |
| --- | --- | --- |
| `qa-verify` | `cases[*].qa_verified`, `cases[*].qa_verified_at_commit`, `gates.qa_status`, `gates.qa_commit`, `gates.qa_skip_reason` | Editing review gates, builder fields, or immutable case fields |

Allowed `gates.qa_status` values: `"pending"`, `"passed"`, `"failed"`, `"skipped"`, `"blocked"`, `"awaiting_manual"`, `"escalated"`.

Match accepted evidence to each case's `verification_type` without violating `non_evidence`:

| `verification_type` | Accepted Proof at Baseline | `qa_verified` Rule |
| --- | --- | --- |
| `static` | Deterministic schema, lint, or build sensor audited by `change-review` | Eligible for `gates.qa_status: "skipped"` when every case is `static` and `git diff` proves zero runtime changes; otherwise set `true` after confirming sensor output at baseline |
| `unit` | Unmocked deterministic test output on pure self-contained logic, audited by `change-review` Gate 3/4 and re-run (or exercised through its live caller) by `qa-verify` | Set `true` after confirming Gate 3/4 audit and independent baseline run |
| `integration` | Real local service, database, filesystem, or CLI boundary run with persistent side-effect readback | Set `true` after independent real-boundary run at baseline |
| `e2e` | Live built app driven through public UI, CLI, or HTTP surface with Doctor readiness and side-effect proof | Set `true` after independent live-app run at baseline |
| `manual` | Explicit human observation on the baseline commit matching stated pass criteria | Keep `false` (`gates.qa_status: "awaiting_manual"`) until human confirms pass |

Apply these sign-off rules:

- **Case binding:** Set `qa_verified: true` and bind `qa_verified_at_commit` only after accepted raw proof satisfies every mapped `F<n>-AC<m>` and `F<n>-E<m>`, or carry forward per [return-round rules](qa-protocol.md#round-limit-and-hard-stop). Set `qa_verified: false` and clear `qa_verified_at_commit` for any unverified case.
- **Pass rule:** Set `gates.qa_status: "passed"` and `gates.qa_commit: "<baseline SHA>"` only when all required cases pass (or carry forward cleanly). Require zero open `Blocker`/`Major` defects, zero `BLOCKED`/`INCONCLUSIVE` cases, and recorded user approval for deferred `Minor` defects.
- **Fail rule:** If any `FAIL` case, open `Blocker`/`Major` defect, or unapproved `Minor` defect exists before Round 3, set `gates.qa_status: "failed"`, `gates.qa_commit: null`, and `Gate Verdict: FAIL`.
- **Other gate states & human follow-up:**
  - Set `gates.qa_commit: null` with `"awaiting_manual"` (only `manual` cases or an unapproved Round 3 `Minor` deferral remain), `"blocked"` (any `BLOCKED`/`INCONCLUSIVE` stop with zero `FAIL`), or `"escalated"` (Round 3 stop with any `FAIL`, open `Blocker`/`Major`, or user-rejected `Minor` deferral).
  - When the user confirms `manual` passes or approves deferring a `Minor` defect, record that evidence in `qa-report.md` without burning a round. Bind passing `manual` cases and `gates.qa_commit` to `code_review_commit`, set `gates.qa_status: "passed"`, and commit pure sign-off files.
  - When stamping `"skipped"` directly, confirm all cases are `static` with zero runtime changes in `git diff --name-only`, record that proof in `qa-report.md` (`Gate Verdict: SKIPPED`), and set `gates.qa_status: "skipped"`, `qa_skip_reason: "no runtime behavior change"`, and `qa_commit` to the reviewed commit.
- **Pure sign-off commit & ship gate:** Commit only `qa-report.md` and QA-owned `features.json` edits (`chore(gate): record qa-verify <status> for <slug>`). Shipping requires `code_review_status === "passed"`, `qa_status === "passed"` (or valid `"skipped"`), `code_review_commit === qa_commit`, and zero non-sign-off drift to `HEAD`.
