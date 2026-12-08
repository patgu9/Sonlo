# Product Design: {{ title }}

<!-- Use Startup or Builder for mode and YYYY-MM-DD for date.
     If a baseline exists, link its archived product-design.md and include its version.
     Omit the Baseline line otherwise. For a multi-phase design, use "Stage k of N"
     for phase. Omit the Phase line for a single-phase design.
     Link product-design-questions.md and product-design-review.md using relative
     paths, or use "Not started" for supporting_records. -->

- Status: DRAFT
- Version: v1
- Approval: Pending
- Mode: {{ mode }}
- Date: {{ date }}
- Stage: Think
- Baseline: {{ baseline }}
- Phase: {{ phase }}
- Supporting Records: {{ supporting_records }}

<!-- Prose: product_design_lang (default zh). Keep keys, headings, table headers, literals, and IDs in ASCII. -->

## Glossary

| Term | Definition |
| ---- | ---------- |
| {{ domain_term }} | {{ definition_and_boundary }} |

## Background

### Problem Statement

<!-- Identify the actor, segment, trigger, unmet need, current workaround, and consequences. -->
{{ problem_statement }}

<!-- Cite observations, reported experience, or data. Label inferences and hypothetical claims.
     Include time, resource, platform, or business constraints when relevant. -->
- **Evidence:** {{ evidence }}
- **Constraints (optional):** {{ constraints }}

### What Makes This Cool

<!-- Describe concrete value over alternatives, including the status quo. Mark untested claims. -->
{{ value_over_alternatives }}

## Solution Design

<!-- Identify the chosen approach, strategic tradeoff, and retained complexity, or use "Pending". -->
**Recommendation:** {{ recommendation }}

<!-- Number the steps from trigger to observable result. Include actors, actions, handoffs,
     failure and recovery paths, and the relevant success criterion and feature IDs. -->
**How It Works:** {{ end_to_end_flow }}

<!-- Name the initial audience and included feature IDs. List removals, mergers, or
     simplifications (or "None") and explain any deferrals. -->
**Scope:** {{ scope }}

**Assumptions and Limits:**

<!-- List material assumptions, limits, and unresolved approval blockers.
     Link the relevant question or review IDs (e.g. Q1 or R1), or use "None". -->
{{ assumptions_and_limits }}

<!-- Specify one concrete action and its observable result. -->
**Next Action:** {{ next_action }}

### Success Criteria

<!-- State the pass condition. For a metric, specify numerator, denominator, baseline,
     target, and units. For Builder mode, describe the demo when applicable. Link
     unknowns to question IDs. Include population, window, method, and guardrails. -->
| ID | Desired Outcome and Pass Condition | Measurement Context and Method |
| -- | ---------------------------------- | ------------------------------ |
| SC1 | {{ outcome_and_pass_condition }} | {{ measurement_context_and_method }} |

## Requirements

### Feature 1 — {{ capability_name }}

#### User Story

> To {{ desired_outcome }},
> as a {{ user_role }},
> I want to {{ user_action }}.

- **Related Success Criteria:** {{ success_criterion_ids }}
- **Boundaries and Dependencies (optional):** {{ limits_or_prerequisites }}

#### Rules

<!-- Specify the condition, actor, required behavior, units, and inclusive or exclusive
     bounds. State exceptions separately. -->
- **F1-AC1:** {{ acceptance_rule }}

#### Key Examples

| Example | Related Rule | Given: Context / Input | When: Action / Event | Then: Expected Outcome |
| ------- | ------------ | ---------------------- | -------------------- | ---------------------- |
| F1-E1: {{ normal_case_name }} | F1-AC1 | {{ normal_state_and_input }} | {{ normal_action }} | {{ normal_outcome }} |
| F1-E2: {{ boundary_or_rejection_name }} | F1-AC1 | {{ boundary_or_invalid_state }} | {{ boundary_action }} | {{ boundary_outcome_and_unchanged_state }} |
