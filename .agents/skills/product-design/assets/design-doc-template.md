# Product design: {{ title }}

<!-- Set Status to Draft, Agreed, or Assumed (unattended).
     Set Mode to Startup or Builder, and Date to YYYY-MM-DD.
     For a multi-phase design, set Phase to "Stage k of N". Omit the Phase line for a single-phase design.
     Remove all HTML comments and unused optional fields before saving. -->

- Status: {{ status }}
- Mode: {{ mode }}
- Date: {{ date }}
- Phase: {{ phase }}

## Glossary

<!-- Include only unavoidable domain terms and abbreviations, with one definition and boundary per concept.
     Omit this section if no specialized terms exist. -->

| Term | Definition |
| ---- | ---------- |
| {{ domain_term }} | {{ definition_and_boundary }} |

## Background

### Problem statement

<!-- Anchor in a concrete event: actor, segment, trigger, unmet need, current workaround, and consequences.
     Never restate a proposed feature as the problem. -->
{{ problem_statement }}

<!-- Cite direct observations, reported experience, or data. Label stated intent, "Inference:", and hypothetical claims.
     Include time, resource, platform, or business constraints when relevant. -->
- **Evidence.** {{ evidence }}
- **Constraints (optional).** {{ constraints }}

### Value over alternatives

<!-- State concrete value over external alternatives and the current status quo. Omit rejected internal design approaches here. Mark untested claims. -->
{{ value_over_alternatives }}

## Solution design

### Recommendation

<!-- Name only the selected approach, why it serves the goal, the strategic tradeoff, and retained complexity.
     Omit rejected alternatives from this document. Mark the recommendation Pending until the user confirms the direction. -->
{{ recommendation }}

### How it works

<!-- Number the steps from trigger to observable result. Name the actor, action, handoffs,
     failure and recovery paths, and linked SC<n> and F<n> IDs. -->
{{ end_to_end_flow }}

### Scope

<!-- Name the initial audience, smallest usable outcome, and included Feature IDs.
     List removals, mergers, simplifications, removed or deferred IDs, and explicit non-goals with reasons. -->
{{ scope }}

### Assumptions and limits

<!-- Record material premises, resolved user decisions, non-blocking TBD items,
     "Assumed default (TBD): <value>, <reason>" entries in unattended mode,
     and the riskiest assumption with its validation plan. Use None if none apply. -->
{{ assumptions_and_limits }}

### Success criteria

<!-- Set Check window to Pre-ship (verifiable before merge: demos, task checks, instrumentation hooks,
     or local latency or error guardrails) or Post-launch (measured after release over a live window).
     In Startup mode, specify numerator, denominator, baseline, target, units, population, window, method,
     and guardrails, or mark unknowns as TBD. In Builder mode, prefer Pre-ship task or demo checks. -->
| ID | Check window | Desired outcome and pass condition | Measurement context and method |
| -- | ------------ | ---------------------------------- | ------------------------------ |
| SC1 | {{ Pre-ship or Post-launch }} | {{ outcome_and_pass_condition }} | {{ measurement_context_and_method }} |

## Requirements

### Feature 1: {{ capability_name }}

#### User story

> To {{ desired_outcome }},
> as a {{ user_role }},
> I want to {{ user_action }}.

- **Related success criteria.** {{ success_criterion_ids }}
- **Boundaries and dependencies (optional).** {{ limits_or_prerequisites }}

#### Rules

<!-- State the condition, actor, required behavior, units, and exact inclusive or exclusive bounds.
     Put every exception in a separate clause. -->
- **F1-AC1.** {{ acceptance_rule }}

#### Key examples

<!-- Pick one format per feature without duplication (attach F<n>-E<m> and F<n>-AC<m> IDs).
     Add a state transition table for 4 or more states. See `references/discovery-methods.md`. -->
| Example | Related rule | Given: context and input | When: action or event | Then: expected outcome |
| ------- | ------------ | ------------------------ | --------------------- | ---------------------- |
| F1-E1: {{ normal_case_name }} | F1-AC1 | {{ normal_state_and_input }} | {{ normal_action }} | {{ normal_outcome }} |
| F1-E2: {{ boundary_or_rejection_name }} | F1-AC1 | {{ boundary_or_invalid_state }} | {{ boundary_action }} | {{ boundary_outcome_and_unchanged_state }} |
