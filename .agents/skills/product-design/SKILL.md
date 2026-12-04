---
name: product-design
description: Use to frame an idea, feature request, or release goal into `product-design.md`, write a delta release spec, split a design into phases after architecture planning, specify testable examples, or sync an approved baseline after mid-build changes. Skip for low-risk bug fixes, UI visual styling, system architecture, technical design, or code implementation.
---

# Product Design

## Goal

Write a verified, delta-only, example-driven Product Design (`product-design.md`) under `<project-root>/<docs_root>/active/<release-or-task-slug>/`.

## Core Constraints

1. **Resolve conventions and route work ([Configuration and routing](references/document-contract.md#configuration-and-routing)):**
   - Read `## Workflow Conventions` in `<project-root>/AGENTS.md` for `docs_root` and `product_design_lang`.
   - Write prose in `product_design_lang` (default: `zh`) using [Technical Writing](../technical-writing/SKILL.md). Keep slugs, metadata keys, template headings, table headers, status literals, and IDs in ASCII.
   - Route low-risk bug fixes, copy edits, and behavior-preserving refactors to Track 0 (`bugfix`).
   - Route small single-module `Low`-risk features (1–2h, zero architecture delta) to **Track 1-Lite** (combined approval on `feat/<slug>` with `feature-tech-design`). Route `Medium` or `High` risk work to Track 2 (`plan/<slug>`).
   - Never edit protected branches. Commit each `APPROVED` baseline and pre-split umbrella so Git SHAs stay reachable, and merge `plan/<slug>` non-squash after user approval.
2. **Investigate, clarify, and frame scope ([Discovery and specification](references/document-contract.md#discovery-and-specification)):**
   - Read `AGENTS.md`, `<docs_root>/architecture/architecture.md`, active docs, and code before asking the user. Skip `archive/` and `planned/` unless tracing a declared baseline.
   - Apply **`Startup`** mode (pain evidence, workarounds, measurable targets) or **`Builder`** mode (utility, learning, or working demo).
   - If a missing fact or tradeoff affects the design, ask **1–3 focused questions**. Log material unknowns as `Q<n>` in `product-design-questions.md`.
   - Compare at least two realistic approaches (optional in Track 1-Lite). Record removals, mergers, or simplifications in **Scope**.
3. **Follow delta, phase-split, and ID rules ([Document contract](references/document-contract.md)):**
   - For a new release version, reference the archived baseline. Specify only new, changed, or removed capabilities.
   - If architecture planning splits delivery into N phases, archive the umbrella doc as `SUPERSEDED`. Write N phase docs preserving original IDs, with the active phase in `active/` and later phases in `planned/`.
   - Follow [design-doc-template.md](assets/design-doc-template.md). Trace every `F<n>` to an `SC<n>`, and cover every `F<n>-AC<m>` with normal, boundary, and rejection `F<n>-E<m>` examples.
   - Create `product-design-questions.md` on the first `Q<n>`, assumption validation, or baseline record. Create `product-design-review.md` when review begins.
4. **Gate review, approval, and mid-build sync ([Product review](references/adversarial-review.md)):**
   - Run up to 3 review attempts per `Version` against [adversarial-review.md](references/adversarial-review.md). Log findings as `R<n>` in `product-design-review.md` (Track 1-Lite skips the file if a clean self-review finds zero blockers).
   - Set `Status: IN_REVIEW` only at zero approval-blocking `R<n>` and zero unresolved blocking `Q<n>`.
   - Set `Status: APPROVED` only after explicit human approval of that exact version.
   - If downstream work changes user-visible behavior or rules, update `product-design.md` before code ships. Record the previous baseline and increment `Version`. Get fresh human approval before cascading changes.

## Working References

Read each file when you reach the matching task:

| Reference | When to read |
| --- | --- |
| [Document contract](references/document-contract.md) | Config defaults, routing, layout, discovery, specification, deltas, phase splits, IDs, versions, and mid-build sync |
| [Product review](references/adversarial-review.md) | Reviewing a draft before `DRAFT` → `IN_REVIEW` |
| [Product Design template](assets/design-doc-template.md) | Writing `product-design.md` |
| [Questions template](assets/questions-template.md) | Logging `Q<n>`, assumption validation, or baseline history |
| [Review template](assets/review-template.md) | Logging review attempts and `R<n>` findings |

## Gotchas

1. **Invented thresholds or policies:** Never fabricate limits (`max 10 items`), latency targets, or retention windows. Mark unknown values `TBD (Q<n>)` and ask the user.
2. **Assumed approval or silent resolution:** Never mark `Q<n>` as `RESOLVED` or `Status: APPROVED` from silence, skipped questions, or agent recommendations.
3. **One-sided boundary examples:** Never stop at happy paths. Test both sides of every limit (`9 → 10` accepted; `10 → 11` rejected) so downstream tests do not guess.
4. **Additive bloat and strawman options:** Never pack future milestones into v1 or invent weak dummy options just to fill **Approaches Considered**.
5. **Implementation leakage:** Never put file trees, schemas, struct layouts, UI styling, or dynamic counts into `product-design.md`.
6. **Memory-based baselines:** Never reconstruct an approved baseline from memory. Read the archived file first.
