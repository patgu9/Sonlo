# Project Agent Guide

## Workflow Conventions

- `docs_root`: `doc`
- `product_design_lang`: `zh`
- `engineering_docs_lang`: `en`

Track `doc/` in Git. Keep `AGENTS.md` `≤ 50` lines (omit file trees, code mirrors, and release recaps).

## Track Routing

- **Track 0 (low-risk fix, copy/config tweak, localized regression):** `bugfix` (escalate on product, architecture, high-blast-radius, or 2-pass failure).
- **Track 1-Lite (`1–2`h single-module `Low`-risk feature, zero architecture delta):** `product-design` (`IN_REVIEW`) → `feature-tech-design` (combined approval committed on `feat/<slug>`) → `implement-slice` → optional `e2e-suite` → single-pass `change-review` → `qa-verify` (if runtime changed) → merge → `compound`.
- **Track 2 (`Medium`/`High`-risk, multi-module, or release work):** `product-design` → `architecture-design` (0-to-1 or Architecture Delta) → `feature-tech-design` (on `plan/<slug>`, merge non-squash) → `implement-slice` (`feat/<slug>`) → `e2e-suite` (user-facing change or missing harness) → `change-review` → `qa-verify` → merge → `compound`.

## When to Use Each Skill

| Trigger / Stage | Skill | Primary Output |
| --- | --- | --- |
| Frame idea, release delta, phase split, L4 product sync | `product-design` | `doc/active/<slug>/product-design.md` |
| 0-to-1 architecture, boundaries, `INV-<n>`, `ADR-NNN`, L3 sync | `architecture-design` | `doc/architecture/architecture.md`, `adr/` |
| Vertical slices `S<k>`, QA harness, `features.json`, L2 sync | `feature-tech-design` | `tech-design.md`, `features.json` |
| TDD slice build, `CR<n>`/`BUG<n>` code fixes, structural gates | `implement-slice` | Code commits, `progress.md`, `verification.md` |
| Durable E2E specs, `launch`/`doctor`/`seed`/`cleanup`, feature maps | `e2e-suite` | E2E tests, harness helpers, `features/` |
| Independent white-box review & `CR<n>` sign-off (fresh session) | `change-review` | `code-review.md`, `features.json` review gate |
| Independent live black-box QA & `BUG<n>` sign-off (fresh session) | `qa-verify` | `qa-report.md`, `features.json` QA gate |
| Standalone low-risk fix or `pending-gates.md` regression test | `bugfix` | Fix commit, `doc/fixes/YYYY-MM-DD-*.md` |
| Post-ship distillation, log pruning, archival, phase promotion | `compound` | Living docs, `pending-gates.md`, `doc/archive/` |
| Draft or tighten workflow docs or skills | `technical-writing` | Technical Writing + 80% STE-100 prose |

## Core Guardrails

- **Context hygiene:** Read `AGENTS.md`, `doc/architecture/architecture.md`, and `doc/active/` first. Skip `doc/archive/` and `doc/planned/` during routine coding unless tracing a declared `Baseline`.
- **Edit ownership:** Only `implement-slice` and `bugfix` edit production code. `e2e-suite` edits only E2E, harness, and feature-map assets. `change-review`, `qa-verify`, and `compound` stay read-only on code.
- **Git & approval gates:** Never edit on protected branches (`main`, `master`, `develop`, `release/*`). Use `plan/<slug>` (Track 2, non-squash merge), `feat/<slug>`, `fix/<slug>`, or `chore/closeout-<slug>`. Require explicit human approval for `APPROVED`, push, merge, and `doc/planned/` → `doc/active/` promotion.
- **Sync & verification:** Sync `L1`–`L4` doc-code drift before review. Run `change-review` and `qa-verify` in fresh sessions against one clean baseline commit SHA.

## Project Rules

- **Verification gates:** Put `~/.cargo/bin` on `PATH`, then run `./scripts/lint.sh`, `cargo test --workspace`, and `cargo test --workspace --no-default-features`.
