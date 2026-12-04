# System Architecture: $PROJECT_NAME$

- Status: DRAFT
- Version: v1
- Approval: Pending
- Date: $YYYY-MM-DD$
- Stage: Arch
- Supporting Records: $Relative links to architecture-questions.md / architecture-review.md, or Not started$

<!-- Target ≤ 250 lines. Omit code restatements and volatile counts. Remove placeholders and comments. -->

## System Boundary and Non-Goals

$2–4 sentences: system scope, external systems outside the boundary, core tech stack, and runtime topology.$

- **Non-Goals:** $Architectural capabilities this system refuses to own.$

## Core Modules and Dependency Direction

| Module / Layer | Responsibility | Allowed Dependencies | Mutation Ownership |
| --- | --- | --- | --- |
| `$module$` | $Single responsibility$ | `$allowed targets or None$` | $Owned stores/entities, or Read-only$ |

## Shared Contracts and Integration Boundaries

| Contract | Producer → Consumer | Boundary Guarantee | Source of Truth |
| --- | --- | --- | --- |
| `$contract$` | `$producer$ → $consumer$` | $Versioning, idempotency, schema, or ordering guarantee$ | `$path to schema or interface$` |

## Architectural Invariants (`INV-<n>`)

| ID | Invariant Rule | Executable Gate | Failure Mode Prevented | Status |
| --- | --- | --- | --- | --- |
| INV-1 | $One active sentence (dependency, consistency, security, reliability, or performance rule)$ | $Exact linter, type, script, test, or Irreducible judgment (reason)$ | $Concrete defect prevented$ | `ENFORCED` / `PLANNED (target: <slug or pending-gates>)` / `RETIRED (ADR-NNN)` |

## High-Blast-Radius Paths

| Path / Pattern | Risk Reason | Required Safeguard |
| --- | --- | --- |
| `$path or glob$` | $Why silent defects here are costly$ | $Human diff read, rollback plan, or live verification$ |

## Architecture Decision Records

| ADR | Decision Summary | Status |
| --- | --- | --- |
| [ADR-001](adr/ADR-001-$slug$.md) | $One-line summary$ | `DRAFT` / `IN_REVIEW` / `APPROVED` / `SUPERSEDED (by ADR-<new>)` |

## Delivery Phases (Optional)

<!-- Include only after splitting an umbrella product design; remove after all phases ship. -->

| Phase | Product Design Path | Mapped Features & SC (`F<n>`, `SC<n>`) | Architecture Exit Gate |
| --- | --- | --- | --- |
| Stage 1 | `$<docs_root>/active/<slug>-stage-1/product-design.md$` | `$F1, F2; SC1$` | $Required invariant or end-to-end milestone$ |
