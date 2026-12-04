# Workflow Reference

This standalone reference summarizes the solo-development skill suite so `init` stays self-contained when installed alone.

## Three-Track Routing

Route every task to one of three tracks based on scope, blast radius, and architecture impact:

| Track | When to use | Skill sequence | Escalation trigger |
| --- | --- | --- | --- |
| **Track 0** | Standalone low-risk bug fix, copy/config edit, localized regression, or `pending-gates.md` regression test | `bugfix` | Product rule change, high-blast-radius path/`INV-<n>`, 2 failed passes, or active-task `CR<n>`/`BUG<n>` |
| **Track 1-Lite** | Single-module `Low`-risk feature (`1–2` hours, zero architecture delta) | `product-design` (`IN_REVIEW`) → `feature-tech-design` (combined self-review and approval committed on `feat/<slug>`) → `implement-slice` (reuses `feat/<slug>`) → optional `e2e-suite` → single-pass `change-review` → `qa-verify` (if runtime changed) → user merge → `compound` | Any slice rates `Medium`/`High` or adds an Architecture Delta → Track 2 |
| **Track 2** | `Medium`/`High`-risk, multi-module, release/phase work, or high-risk zero-product-change defect | `product-design` (omitted only for zero-product-change high-risk defects/tech changes) → `architecture-design` (0-to-1, delta, or split) → `feature-tech-design` (on `plan/<slug>`, merged non-squash) → `implement-slice` (`feat/<slug>`) → `e2e-suite` (user-facing change or missing harness) → `change-review` → `qa-verify` → user merge → `compound` | Mid-build `L3`/`L4` drift stops build for upstream sync and fresh approval |

## Hot and Cold Document Topology

Store all Git-tracked workflow files under `<project-root>/<docs_root>/` (default: `doc/`):

| Path | Zone | Purpose and Access Rule |
| --- | --- | --- |
| `<docs_root>/architecture/` | Hot (living) | `architecture.md` (`≤ 250` lines), immutable `adr/ADR-NNN-*.md`, optional `pending-gates.md` |
| `<docs_root>/active/<slug>/` | Hot (current) | Only the release, phase, or feature in progress |
| `<docs_root>/planned/<phase-slug>/` | Cold | Queued future phases split from an umbrella design; skip during routine coding |
| `<docs_root>/archive/<slug>/` | Cold | Shipped contracts (`ARCHIVED`) and split umbrella docs (`SUPERSEDED`); skip unless tracing a declared `Baseline` |
| `<docs_root>/fixes/` | Reference | Minimalist Track 0 bugfix postmortems (`YYYY-MM-DD-<bug-slug>.md`) |

## Skills, Deliverables, and State Transitions

Use this map to match each stage to its owning skill, deliverables, and state machine:

| Stage & Skill | Primary Deliverables | State Transitions & Gate Rules |
| --- | --- | --- |
| **Init** (`init`) | `<project-root>/AGENTS.md` (`≤ 50` lines) | Idempotent setup; confirms conflicts before editing |
| **Think** (`product-design`) | `active/<slug>/product-design.md`, lazy `*-questions.md` (`Q<n>`), `*-review.md` (`R<n>`) | Branch `plan/<slug>` (Track 2) or `feat/<slug>` (Track 1-Lite); `DRAFT` → `IN_REVIEW` (`≤ 3` attempts per `Version`, 0 unresolved blocking `R<n>`/`Q<n>`; 1-Lite skips `*-review.md` if clean) → `APPROVED` (human, committed) → `ARCHIVED` or `SUPERSEDED` (split or `chore/cancel-<slug>`); queued `planned/` docs start `DRAFT`; `L4` sync increments `Version` and resets to `DRAFT` |
| **Arch** (`architecture-design`) | `architecture/architecture.md`, `adr/ADR-NNN-*.md`, lazy `*-questions.md` (`AQ<n>`), `*-review.md` (`AR<n>`) | Branch `plan/<slug>` (or `plan/arch-<slug>`, or `feat/<slug>` on `L3` sync); `architecture.md`: `DRAFT` → `IN_REVIEW` (`≤ 3` attempts per `Version`) → `APPROVED` (committed); `ADR-NNN`: immutable once `APPROVED`, only `Status:` becomes `SUPERSEDED (by ADR-<new>)`; `INV-<n>`: `PLANNED` → `ENFORCED` → `RETIRED` |
| **Plan** (`feature-tech-design`) | `active/<slug>/tech-design.md` (`≤ 200` lines), `features.json`, lazy `*-questions.md` (`TQ<n>`), `*-review.md` (`TR<n>`) | Track 2 commits `APPROVED` specs on `plan/<slug>` and merges non-squash before Build (allows `product_design: "none"` for zero-product-change high-risk defects/tech changes); Track 1-Lite commits combined `APPROVED` specs on `feat/<slug>` (skips `*-review.md` if clean); mid-build `v<n+1>` cascades stay on `feat/<slug>` and preserve existing downstream fields; `tech-design.md`: `DRAFT` → `IN_REVIEW` (`≤ 3` attempts per `Version`) → `APPROVED` → `ARCHIVED` / `SUPERSEDED`; initial `features.json` starts with all case statuses `"pending"`, `qa_verified: false`, and gates `"pending"`/`null` |
| **Build** (`implement-slice`) | Atomic commits on `feat/<slug>`, `progress.md`, `verification.md`, builder fields in `features.json` | Slice (`progress.md`): `pending` → `in_progress` → `claimed_pass` / `blocked`; Case (`features.json`): `pending` → `claimed_pass` / `blocked`; 2-round reset per slice; `L1`–`L4` drift sync (`L3`/`L4` and risk-raising `L2` stop build and invoke upstream skills) |
| **E2E Prep** (`e2e-suite`) | Durable end-to-end (E2E) tests, `launch`/`doctor`/`seed`/`cleanup` helpers, `features/` map, runbook (`verify-<app>` or `<e2e_root>/README.md`) | Runs after slice integration and before review; outcome: `clean` or `changed` (both return verified commit SHA, runbook path, commands, and live proof on active tasks to refresh `verification.md`), or `blocked`; skipped paths: `verified-unreachable` |
| **White-Box Review** (`change-review`) | `active/<slug>/code-review.md`, `gates.code_review_*` in `features.json` | Fresh read-only session (`≤ 3` rounds; `QA Round <r> Re-Verify Pass 1..2` for `BUG<n>` or `BLOCKED` harness fixes): `pending` → `passed` (bound to baseline SHA), `changes_requested`, or `escalated`; `CR<n>`: `OPEN` → `RESOLVED` / `EXCLUDED`; proves `static`/zero-runtime `qa_status: "skipped"` when eligible |
| **Black-Box QA** (`qa-verify`) | `active/<slug>/qa-report.md`, `cases[*].qa_verified*` and `gates.qa_*` in `features.json` | Fresh read-only session (`≤ 3` product-defect rounds; `BLOCKED`, `INCONCLUSIVE`, and human `manual`/`Minor` confirmations do not burn rounds): `pending` → `passed` (bound to reviewed SHA), `failed`, `blocked`, `awaiting_manual`, `skipped`, or `escalated`; `BUG<n>`: `OPEN` → `VERIFIED` / `DEFERRED` (human-approved non-contract `Minor` only) |
| **Track 0 Fix** (`bugfix`) | Fix + regression test commit on `fix/<bug-slug>`, separate `fixes/YYYY-MM-DD-<bug-slug>.md` (skipped for `pending-gates.md` handoffs) | Hypothesis → `Red → Green` (or static exemption) → commit fix → commit postmortem; closes `pending-gates.md` prose and linked `PLANNED` `INV-<n>` atomically in the same branch/PR |
| **Closeout** (`compound`) | Updated living docs, `pending-gates.md`, archived contracts in `archive/<slug>/`, closeout summary | Documentation-only; verifies `code_review_commit === qa_commit` and shipped parity (or merge/squash trailers); marks `ARCHIVED`, deletes ephemeral logs, archives contracts; routes new ADRs to `architecture-design`; requires user approval and `product-design` refresh before building a promoted `planned/` phase |
| **Writing** (`technical-writing`) | Any workflow doc or skill prose | Google Technical Writing + 80% ASD-STE100 standard |

## Ship Gate and Strict Ownership Summary

- **Code edit ownership:** Only `implement-slice` and `bugfix` edit production code, migrations, and slice unit tests. `e2e-suite` edits only E2E tests, harness helpers, and feature maps. `change-review`, `qa-verify`, `compound`, and `init` stay read-only on production code.
- **Ship gate:** Merging requires `gates.code_review_status === "passed"`, `gates.qa_status === "passed"` (or valid `"skipped"`), `gates.code_review_commit === gates.qa_commit`, zero non-sign-off diff to `HEAD`, presenting `code-review.md` `## Blind Spots & Human Attention` (and any `High`-risk walkthrough), and explicit user approval (merge commit, fast-forward, or squash—never rebase reviewed commits).
