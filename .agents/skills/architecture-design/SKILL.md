---
name: architecture-design
description: Use when the user wants to design 0-to-1 system architecture, define durable module boundaries, data ownership, shared contracts, architectural invariants (`INV-<n>`), write Architecture Decision Records (`ADR-NNN`), evolve architecture after an Architecture Delta, or split an oversized product design into delivery phases. Do not use for product discovery (`product-design`), single-feature incremental plans (`feature-tech-design`), low-risk bug fixes, or code implementation.
---

# Architecture Design

## Goal

Define or evolve durable system architecture (`<docs_root>/architecture/architecture.md`) and immutable Architecture Decision Records (`<docs_root>/architecture/adr/ADR-NNN-<slug>.md`).

## Core Constraints & Decision Gates

1. **Follow project conventions and stay in system architecture ([Architecture contract](references/architecture-contract.md#workflow-interface-and-configuration)):**
   - Read `<project-root>/AGENTS.md` under `## Workflow Conventions` for `docs_root` and `engineering_docs_lang`.
   - Write prose in the resolved language using [Technical Writing](../technical-writing/SKILL.md). Keep slugs, metadata keys, template headings, table headers, state literals, and IDs (`ADR-NNN`, `INV-<n>`, `AQ<n>`, `AR<n>`) in ASCII.
   - Own system boundaries, data ownership, shared contracts, invariants, and high-blast-radius paths. Leave slices and `features.json` to `feature-tech-design`.
   - Never edit protected branches. Work on `plan/<slug>` (or `plan/arch-<slug>` for standalone work, or `feat/<slug>` on Level 3 sync), commit approved baselines, and merge `plan/*` non-squash after user approval.
2. **Apply three-way claim pruning ([Architecture contract](references/architecture-contract.md#anti-rot-and-context-budget)):**
   - Target **≤ 250 lines** for `architecture.md`. Omit code restatements and volatile counts. Compile enforceable rules into `INV-<n>` `Executable Gate` entries. Keep only irreducible judgment calls in prose.
3. **Clarify tradeoffs and evaluate phasing ([Architecture methods](references/architecture-methods.md)):**
   - Read active `product-design.md`, existing `architecture.md`, and relevant code first. Ask **1–3 focused `AQ<n>` questions** before locking high-cost tradeoffs.
   - If active `product-design.md` spans too many coupled boundaries, propose a phase split (`Stage 1..N`) using [Architecture methods](references/architecture-methods.md#architecture-driven-phase-splitting). After user approval, hand the split back to `product-design`.
4. **Enforce deliverable and ID rules ([Architecture contract](references/architecture-contract.md#saving-and-file-layout)):**
   - Follow [architecture-template.md](assets/architecture-template.md) and [adr-template.md](assets/adr-template.md). Group high-blast-radius paths by directory (`≤ 6` entries across all five risk categories).
   - Create `architecture-questions.md` on the first `AQ<n>` or `Baseline History` entry. Create `architecture-review.md` when review begins.
   - Never edit approved ADR content; update only `Status:` to `SUPERSEDED (by ADR-<new>)` when superseding.
5. **Run review and human approval gates ([Architecture review](references/architecture-review.md)):**
   - Run up to 3 review attempts per `Version` (`AR<n>`). Set `Status: IN_REVIEW` only at zero blocking `AR<n>` and zero unresolved blocking `AQ<n>`. Never auto-pass at Attempt 3.
   - Set `Status: APPROVED` only after explicit user confirmation. Route product conflicts back to `product-design`.
6. **Enforce Level 3 Build Sync (Stop-the-Line) ([Architecture contract](references/architecture-contract.md#versions-approval-and-level-3-build-sync)):**
   - If build or review changes boundaries, ownership, contracts, `INV-<n>` rules (excluding `PLANNED → ENFORCED` status flips), or high-blast-radius paths, stop coding, update `architecture.md`/ADR, get user approval, and cascade to `tech-design.md`.

## Working References

| Reference | When to read |
| --- | --- |
| [Architecture contract](references/architecture-contract.md) | Config defaults, architecture layout, ID stability, anti-rot rules, and Level 3 build sync |
| [Architecture methods](references/architecture-methods.md) | Greenfield vs. delta rules, core elements, `INV-<n>` format, and phase splitting |
| [Architecture review](references/architecture-review.md) | Final review checks, structural validation, and 3-attempt stop conditions |
| Templates | [architecture](assets/architecture-template.md), [ADR](assets/adr-template.md), [questions](assets/questions-template.md), [review](assets/review-template.md) |

## Gotchas

1. **Turning `architecture.md` into a code mirror:** Copying file trees, structs, CLI flags, dependency tables, or volatile counts. Keep only boundaries, ownership, contracts, non-goals, and file pointers.
2. **Writing prose instead of executable gates:** Describing a dependency ban in prose without naming the linter, type, or structural script enforcing `INV-<n>`.
3. **Leaking feature plans into system architecture:** Putting sprint slices, temporary migrations, or single-feature tasks in `architecture.md` instead of `feature-tech-design`.
4. **Overriding product rules silently:** Changing or dropping `F<n>-AC<m>` for a technical limit instead of blocking and routing back to `product-design`.
5. **Splitting architecture without splitting `product-design.md`:** Defining Stage 1–3 in `architecture.md` and leaving one monolithic active product doc.
6. **Editing approved ADRs in place:** Rewriting `ADR-001` content instead of writing `ADR-002` (`Supersedes: ADR-001`) and updating only `ADR-001`'s `Status:`.
