# Product Design: $TITLE$

- Status: DRAFT
- Version: v1
- Approval: Pending
- Mode: $Startup | Builder$
- Date: $YYYY-MM-DD$
- Stage: Think
- Baseline: $Optional: [product-design.md](../../archive/<slug>/product-design.md) (v1); omit line if none$
- Phase: $Optional: Stage <k> of <N>; omit line if single-phase$
- Supporting Records: $Relative links to product-design-questions.md and product-design-review.md, or Not started$

<!-- Prose: product_design_lang (default zh). Keep keys, headings, table headers, literals, and IDs in ASCII. -->

## Glossary

| Term | Definition |
| --- | --- |
| $Domain term or abbreviation$ | $Meaning and boundary in this design$ |

## Background

### Problem Statement

$Actor, segment, trigger event, unmet need, current workaround, and consequences.$

- **Evidence:** $Observations, reported experience, or data with sources; mark inferences and hypotheticals.$
- **Constraints (optional):** $Time, resource, platform, or business limits.$

### What Makes This Cool

$Concrete value over existing alternatives (including status quo); mark untested claims.$

## Solution Design

### Approaches Considered

| Approach | Core Idea and Benefits | Main Costs and Risks |
| --- | --- | --- |
| A: $Realistic option A$ | $Journey, trigger, behavior change, value, reuse$ | $Effort: S/M/L/XL; Risk: Low/Medium/High; drawbacks; rejection reason if not chosen$ |
| B: $Realistic option B$ | $Journey, trigger, behavior change, value, reuse$ | $Effort: S/M/L/XL; Risk: Low/Medium/High; drawbacks; rejection reason if not chosen$ |

### Recommended Approach

**Recommendation:** $Chosen approach, strategic tradeoff, and retained complexity (or Pending).$

**How It Works:** $Numbered end-to-end flow: trigger, actor, action, handoffs, failure/recovery paths, observable result, and linked SC<n> / F<n> IDs.$

**Scope:** $Initial audience, included F<n> IDs, removals/mergers/simplifications (or None), and explicit deferrals with reasons.$

**Assumptions and Limits:**

$Material assumptions, limits, and unresolved approval blockers with Q<n> / R<n> links (or None).$

**Next Action:** $One concrete action and its observable result.$

### Success Criteria

| ID | Desired Outcome and Pass Condition | Measurement Context and Method |
| --- | --- | --- |
| SC1 | $Outcome, pass condition, metric (numerator/denominator), baseline, target, units, or Builder demo; link TBDs to Q<n>$ | $Eligible population, window, verification method, and guardrails$ |

## Requirements

### Feature 1 — $Capability Name$

#### User Story

> To $achieve a specific outcome$,
> as a $specific role$,
> I want to $use a specific capability$.

- **Related Success Criteria:** $SC<n> IDs$
- **Boundaries and Dependencies (optional):** $Limits or prerequisites$

#### Rules

- **F1-AC1:** $Condition, actor, required behavior, units, inclusive/exclusive bounds; state exceptions separately.$

#### Key Examples

| Example | Related Rule | Given: Context / Input | When: Action / Event | Then: Expected Outcome |
| --- | --- | --- | --- | --- |
| F1-E1: $Normal case$ | F1-AC1 | $Concrete state and input$ | $Business action$ | $Observable outcome$ |
| F1-E2: $Boundary or rejection$ | F1-AC1 | $Boundary or invalid state$ | $Business action$ | $Observable outcome and unchanged state$ |
