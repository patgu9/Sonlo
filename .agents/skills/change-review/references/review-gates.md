# White-Box Review Gates

## Six Mandatory White-Box Gates

Evaluate every active task diff against Gates 1–5 (plus Gate 6 when triggered). Any failed gate creates a blocking `CR<n>` finding.

### 1. Doc-Code Drift Blocking Gate

Compare `git diff` against active `product-design.md` (omit when `spec_refs.product_design === "none"`), `tech-design.md`, `features.json`, and `<docs_root>/architecture/architecture.md` (or the boundary note in `tech-design.md`).

- Mark any undocumented divergence in behavior, contract, schema, slice boundary, or `INV-<n>` as `Blocks approval: Yes`, even when tests pass.
- Require a code fix or explicit spec sync before approval. Escalate invariant rule changes to `architecture-design` (flipping an existing `PLANNED` `INV-<n>` `Executable Gate` path and `Status` to `ENFORCED` without changing the rule is a valid `L2` sync) and behavior changes to `product-design`.

### 2. Correctness, Security, Blast-Radius, and Structural Quality Gate

- **No unfinished research:** Never file speculative findings when in-repo code is readable. Trace callers, consumers, schemas, and library code before reporting.
- **Correctness and security:** Block runtime bugs, cross-module or security defects, and gated features leaking outside their flag or internal boundary.
- **DevEx regressions:** Block undocumented changes that break local builds or runs (env vars, secret paths, ports, or manual setup).
- **Intended breakage calibration:** Do not flag a spec-approved breaking change as a bug unless the diff overlooks material downstream harm.
- **Structural hard blocks:** Block feature-to-shared layer leaks, silent invariant fallbacks, avoidable branch sprawl, and clear code-judo simplifications.

### 3. Test Integrity Audit

Compare test diffs against `features.json` `non_evidence` and every `F<n>-E<m>` boundary or rejection case. Apply the **two-edit behavioral test audit** to every added or changed test:

- **Edit 1 (Break behavior):** Imagine a wrong return value, skipped effect, or doubled side effect. If the test still passes, block it (tautological, loose assertion, or self-derived expected value).
- **Edit 2 (Change internals):** Imagine refactoring private helpers or call order while preserving observable results. If the test breaks, flag brittle implementation pinning.
- Block weakened assertions, `non_evidence`-banned mocks, and missing `F<n>-AC<m>` or `F<n>-E<m>` coverage.

### 4. Evidence, `IDEC-<n>`, and Safety-Fact Audit

Verify builder evidence from raw artifacts before reading summaries:

- Read raw commands and outputs in `verification.md` first. Run `git diff --name-only <Verified Commit>..<baseline_commit>` to audit freshness; if `features.json` appears, inspect its diff to verify zero immutable case-contract edits. Only pure record files (`progress.md`, `verification.md`, `code-review.md`, `qa-report.md`, and runtime or gate fields in `features.json`) keep `Verified Commit` valid. Block unsupported claims or any code, test, E2E/harness, config, migration, spec, or case-contract edit after `Verified Commit`.
- Scrutinize every `IDEC-<n>` default (timeouts, retries, fallbacks, error mappings, null handling) for hidden product or architecture risk.
- Audit `Blind Spots` for concrete failure modes tests could miss. If you cannot name concrete blind spots, escalate to a human diff read.
- **`High` risk safety-fact ladder:** Name the 1–2 core safety facts and record the proof level reached (never trust prose alone):
  1. Asserted in prose (unproven—blocks `High` risk unless justified).
  2. Cited exact `file:line` or pinned dependency source.
  3. Walked failure path step-by-step and showed bad state is unreachable.
  4. Ran a real script or focused test against actual code.
  5. Reproduced or confirmed in the running app.

### 5. Risk-Tiered Scrutiny

Re-classify task risk from actual diff content, never from author labels. Force `High` risk if the diff touches any trigger below:

- Database migrations or persistent storage schemas
- Authentication, authorization, credentials, or secrets
- Core state machines
- Public wire contracts or external interfaces
- Continuous integration, deployment, or release scripts
- Large deletions or structural removals
- Paths listed under `architecture.md` High-Blast-Radius Paths

Enforce agent-verifiable gates before setting `code_review_status: "passed"`, and list required human pre-merge inspections under `## Blind Spots & Human Attention`:

| Risk Tier | Agent-Verifiable Gate (For `code_review_status: "passed"`) | Human Pre-Merge Inspection (Before Merge Approval) |
| --- | --- | --- |
| `Low` | Automated sensors green and Gates 1–4 pass | Human scans `code-review.md` summary |
| `Medium` | Automated sensors green + real integration or E2E proof in `verification.md` matching `features.json` `verification_type` (or unmocked cross-module tests for pure libraries with no runtime surface) | Human inspects `verification.md`, `IDEC-<n>`, and boundary diffs |
| `High` | All `Medium` gates + safety-fact proof ladder (≥ Level 2) + rollback proof + disposable T3 `html_preview` + `html_render` walkthrough when logic is complex (if generated in a child session, record the disposable local HTML path outside Git in `code-review.md` or the handoff summary so the user's parent thread can render it) | Human reads core diff, safety facts, and rendered walkthrough before merge |

### 6. Pre-Release Subtraction and Dead-Feature Sweep

Run a subtraction sweep before a release ship or after major feature removals (`Not applicable` for routine non-release tasks without removals).

- Report dead artifacts linters miss (unused validated config, orphaned entries, unreachable flags, dead docs, dead types) as `CR<n>` for removal.

## Finding Classification Rules

Apply three strict filters to keep `code-review.md` actionable and low-noise:

- **`Important` vs. `Pre-existing`:** Label defects introduced or exposed by the diff as `Important`, and unchanged legacy issues as `Pre-existing`. Keep `Pre-existing` non-blocking unless this diff worsens them or breaks an `INV-<n>`.
- **`Blocks approval` (`Yes` / `No`):** Set `Yes` for any Gate 1–6 failure, confirmed `Important` regression, or incomplete agent-verifiable `High`-risk gate. Set `No` for optional improvements or `Pre-existing` notes.
- **Signal hygiene:** Group recurring defects by class, and omit praise or linter-covered style nits.
