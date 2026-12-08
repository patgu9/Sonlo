---
name: product-design
description: "Write a plain-language, example-driven product contract with SC<n>, F<n>-AC<m>, and F<n>-E<m> IDs. Use /product-design or route from dev_mode when work introduces or changes user-visible interactions, core behaviors, or external contracts without settled bounds."
disable-model-invocation: true
---

# Product design

Write a plain-language, example-driven product contract before you start architecture or implementation. Run `/product-design` directly or invoke this skill from `dev_mode`.

## When to run and when to skip

Check these trigger rules before you start a product contract:

- If the user asks for product design, run this skill.
- When a task introduces or changes user-visible interactions, core user flows, or external contracts, run this skill. If the task already has clear bounds or an approved `doc/<slug>/product-design.md`, skip this skill.
- Treat UI flows, CLI semantics, public API behavior, billing, permissions, and key state transitions as external contracts.
- Skip this skill for small non-interactive features with clear scope, bug fixes, pure technical refactors, performance work, copy tweaks, or tasks with a settled contract.

## Boundaries and pre-steps

Separate `product-design.md` from implementation and experiments, and load helper skills only when gaps exist:

- Keep this skill focused on the product contract, and never inline a prototype.
- If a task needs an empirical experiment, hand back or route separately to [the prototype playbook](../dev_mode/playbooks/prototype.md).
- Omit implementation details from `product-design.md`. Never put file trees, database schemas, struct layouts, internal APIs, or styling internals in the contract.
- If the problem or domain terms are vague, load [the reframe skill](../reframe/SKILL.md), [the sharpen skill](../sharpen/SKILL.md), or [the in-your-own-words skill](../in-your-own-words/SKILL.md).
- When existing product behavior or historical decisions are unclear, load [the how skill](../how/SKILL.md), [the why skill](../why/SKILL.md), or [the recall skill](../recall/SKILL.md).

## Define the goal and pick a mode

State the product goal first, then pick one mode for `product-design.md`:

- When the product targets external users or internal adoption, pick `Startup`. Require observed user pain, the current workaround, switching friction, and measurable outcomes with guardrails.
- If you build for yourself or a standalone demo, pick `Builder`. Accept personal utility or an observable demo without market sizing.

## Clarify product forks

Before you ask a question, exhaust existing code and records through read-only lookup. Then resolve open product forks by session mode:

- In `interactive` mode, ask 1 to 3 plain-language questions per turn with realistic options, tradeoffs, and one recommended default.
- Record every answered question in place under **Assumptions and Limits**. Never create separate question or review ledgers, even though the template mentions supporting records. Keep unanswered thresholds as `TBD`, and never treat silence as confirmation.
- In `unattended` mode, pick the recommended default for every reversible open item.
- Tag each assumed item as `Assumed default (TBD): <value>, <reason>` under **Assumptions and Limits**. Record each assumed item in [the decision-log skill](../decision-log/SKILL.md) when that skill is active.
- Never invent thresholds without user input in `interactive` mode or an `Assumed default (TBD):` tag in `unattended` mode.
- Stop in `unattended` mode only for irreversible security, billing, privacy, or public-contract commitments.

## Draft the product contract

Draft `product-design.md` from [the design doc template](assets/design-doc-template.md). Omit the legacy template fields `Stage`, archived `Baseline`, `Supporting Records`, `Q<n>` and `R<n>` ledger links, and `product_design_lang` comments, plus any unused optional field. Apply these rules to the overall contract:

- Choose user value over implementation convenience. Ship fewer polished features rather than more rough ones, and favor removals, merges, and sensible defaults over extra settings.
- For a shared library or developer tool, treat the caller as the user. Draft a usage example or README from the caller experience to specify the public contract.
- Keep the glossary minimal and include only unavoidable domain terms.
- Base **Problem Statement** on an observed user event, obstacle, and current workaround. Never write `"Users lack an X button"` as the problem.
- Document only the current chosen solution, and omit rejected alternatives. State v1 scope, removals, and explicit non-goals.
- Write **How It Works** as numbered steps that start with the trigger and end with the observable result. Include failure and recovery paths, and link each step to its `SC<n>` and `F<n>` IDs.
- Give every `SC<n>` row an external check. In `Startup` mode, specify numerator, denominator, baseline, target, units, population, window, and guardrails, or mark unknown values as `TBD`. In `Builder` mode, describe an observable demo or task completion check.

### Specify features by example

Use stable IDs and concrete examples for every feature in **Requirements**:

- Assign stable IDs for `SC<n>`, `F<n>`, `F<n>-AC<m>`, and `F<n>-E<m>`. Never reuse a deleted ID.
- Write each **User Story** as `To <outcome>, as a <role>, I want to <capability>`. Trace every `F<n>` to an `SC<n>` or an explicit constraint.
- State each `F<n>-AC<m>` rule in plain language with exact inclusive or exclusive bounds such as `>`, `>=`, or `<=`. Put every exception in a separate clause.
- Cover every `F<n>-AC<m>` rule with concrete `F<n>-E<m>` examples for normal cases, error recovery, and both sides of every boundary. For each boundary, show the accepted boundary value and the rejected next value with unchanged state.
- Pick one example format per feature without duplication. Use the 5-column table for single-step rules, and use a Decision Table for multi-factor matrices. For multi-step stateful flows, write inline `Given`, `When`, and `Then` blocks. When a state machine has `>= 4` states, add a transition table.
- If a feature produces non-deterministic AI outputs, specify representative inputs, unacceptable outputs, and user fallback paths. Never invent accuracy targets without evaluation data.

## Edit, audit, and hand off

Complete these steps in order before you begin architecture:

1. Edit the prose with [the technical-writing skill](../technical-writing/SKILL.md) and [the unslop skill](../unslop/SKILL.md). Keep every ID, exact bound, citation, `Inference:` label, record gap, and `TBD` marker intact.
2. Save the contract to `doc/<slug>/product-design.md`. For a compact feature that needs no audit, you may reply inline instead.
3. For high-risk or multi-PR contracts, dispatch one read-only cross-vendor `review` audit with `delegate_task`, `role: "review"`, and `isolation: "shared"` through [the agent-dispatch skill](../agent-dispatch/SKILL.md). Pass the saved file path without author commentary, and apply accepted audit fixes to `doc/<slug>/product-design.md`.
4. In `interactive` mode, get user approval before you proceed. After user approval, or after you save and audit the contract in `unattended` mode, hand off directly to [the architect skill](../architect/SKILL.md). Never hand off directly to coding.

## Update an existing contract

When product requirements change after approval, follow these steps:

1. Edit `product-design.md` in place, and use git for version history.
2. Reopen only the affected `SC<n>`, `F<n>`, `F<n>-AC<m>`, or `F<n>-E<m>` IDs.
3. Edit and audit the changed sections. Record any superseded defaults in [the decision-log skill](../decision-log/SKILL.md) when that skill is active.
4. Confirm the updated contract before you resume architecture or implementation.
