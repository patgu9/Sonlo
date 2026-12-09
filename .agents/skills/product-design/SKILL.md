---
name: product-design
description: "Turn an idea or request into an example-driven product contract (doc/<slug>/product-design.md) with SC<n>, F<n>-AC<m>, and F<n>-E<m> IDs. Use /product-design or route from pangu."
disable-model-invocation: true
---

# Product design

Write a plain-language, example-driven product contract at `doc/<slug>/product-design.md` before planning, architecture, or implementation. Never create separate question or review files, and never inline a prototype or implementation details (file trees, DB schemas, struct layouts, internal APIs, or styling internals).

## When to run and status values

Keep this gate narrow so engineering work does not stall on abstract documentation. Run `product-design` **only** when at least one necessary condition holds:

1. **Explicit request.** The user invokes `/product-design` or asks for a PRD, product spec, or product-direction exploration.
2. **Open product direction or v1 scope.** The user states a problem, idea, or greenfield/major user-facing goal where *whether to build*, *which user journey to adopt*, *v1 boundaries*, or *success criteria* are genuinely open.
3. **Hard-to-reverse policy, multi-step UX, or public contract.** The change introduces or alters billing, quotas, pricing, SLAs, permissions/privacy/consent boundaries, multi-step interactive user journeys (e.g., 4+ states or user-facing recovery paths), or breaking/public external APIs with external consumers where wrong defaults are costly to reverse.

**Skip `product-design` and go straight to [architect](../architect/SKILL.md)** for:

- Directed engineering features whose goal is clear—even when they add reversible user-facing surfaces such as additive CLI flags, env vars, config knobs, JSON telemetry fields, or OS/hardware integrations (settle those surfaces, `Assumed default (TBD):` edge defaults, and Pre-ship outcome checks concisely in `architect`).
- Small non-interactive features, bug fixes, pure refactors, performance work, copy tweaks, or work already covered by an accepted contract below.

| Status | Meaning and downstream rule |
| --- | --- |
| `Draft` | Open or pending empirical experiment. Never settled for `architect`. |
| `Agreed` | Confirmed by user in `interactive` mode. Accepted downstream. |
| `Assumed (unattended)` | Auto-passed in `unattended` mode with `Assumed default (TBD):` tags. Accepted during active unattended runs. In a later interactive session, review defaults under *Update an existing contract* and promote to `Agreed`. |
| Legacy approved | Prior explicit user approval recorded in git history. Accepted downstream (treat `SC<n>` rows without `Check window` as `Pre-ship` until classified). |

Load [reframe](../reframe/SKILL.md), [sharpen](../sharpen/SKILL.md), [in-your-own-words](../in-your-own-words/SKILL.md), [how](../how/SKILL.md), [why](../why/SKILL.md), or [recall](../recall/SKILL.md) on demand when problem terms or history are unclear.

## Core decision gates

Apply these three gates before drafting `F<n>` specs. See [discovery-methods.md](references/discovery-methods.md) for worked examples.

### 1. Pick product mode and session mode

Keep **product mode** separate from **session mode**:

- **Product mode (`Startup` or `Builder`).** Pick `Startup` for external users or internal team adoption: require observed pain, workaround, switching friction, and measurable outcome targets with guardrails. Mark unobserved scenarios hypothetical and log the missing observation as the riskiest assumption. Pick `Builder` for personal tools, demos, learning, or open-source exploration: accept personal utility or a working demo, and never demand market sizing, revenue models, or customer interviews.
- **Session mode (`interactive` or `unattended`).** Default to `interactive` unless invoked from [autopilot](../pangu/playbooks/autopilot.md) or requested unattended. In `interactive` mode, direction alignment and final contract confirmation are explicit user checkpoints overriding `pangu`'s proceed-without-asking default. In `unattended` mode, auto-pass after saving and pause only for irreversible security, billing, privacy, or public-contract commitments.

### 2. Clarify before guessing

Exhaust repo docs, code, git history, and prior turns via read-only lookup before asking anything.

- **Interactive mode.** Ask 1 focused question by default (at most 3 independent questions per turn) with realistic options, tradeoffs, and one recommended default with reason. Probe ambiguous boundaries with concrete counterexamples. Apply confirmed answers directly, keep skipped or unknown values as `TBD` (never treat silence or recommendations as confirmation), and reopen dependent items if a prior decision reverses (logging superseded choices in [decision-log](../decision-log/SKILL.md) when active).
- **Unattended mode.** Pick the recommended default for every reversible open item, tag it `Assumed default (TBD): <value>, <reason>` under **Assumptions and limits**, and log it in [decision-log](../decision-log/SKILL.md) when active.
- **Never invent policy.** Never make up business limits, thresholds, SLAs, or metrics without user input (`interactive`) or an `Assumed default (TBD):` tag (`unattended`).

### 3. Compare three approaches and confirm direction

Compare three realistic options in discussion before drafting `F<n>` rules (reject strawmen): **1. Status quo**, **2. Minimal-change**, and **3. Cleanest standard**. Compare them on user journey, value, effort (`S`, `M`, `L`, `XL`), and risk (`Low`, `Medium`, `High`). Confirm direction and v1 scope in `interactive` mode (or pick and log the recommended option in `unattended` mode). Stop without drafting specs if **Status quo** wins. Omit the comparison table and rejected approaches from `product-design.md`, keeping only the chosen approach under **Recommendation** (use **Value over alternatives** only for external alternatives and the status quo).

## Draft the product contract

Draft `doc/<slug>/product-design.md` from [the design doc template](assets/design-doc-template.md), removing all HTML comments and unused optional fields:

- Set `- Status:` to `Draft`, `Agreed`, or `Assumed (unattended)`.
- For a shared library or developer tool, treat the caller as the user and include a usage example or README snippet.
- Keep **Glossary** minimal with only unavoidable domain terms.
- Anchor **Problem statement** in a concrete event (actor, trigger, obstacle, workaround, consequence), never restating a proposed feature as the problem. Distinguish direct observation, reported experience, stated intent, `Inference:`, and hypothetical claims under **Evidence**.
- State v1 inclusions, removals, deferrals, removed or deferred IDs, and non-goals under **Scope**.
- Write **How it works** as numbered steps from trigger to observable result, including failure and recovery paths and linked `SC<n>` and `F<n>` IDs.
- Record resolved choices, unresolved `TBD`s, `Assumed default (TBD):` entries, and the riskiest assumption plus validation plan under **Assumptions and limits**. Keep transient next-step instructions in your handoff reply, not in the file.
- Tag every `SC<n>` row's **Check window** as `Pre-ship` or `Post-launch`. Use `Pre-ship` for demos, task checks, instrumentation hooks, and local latency or error guardrails checked by [verify](../verify/SKILL.md). Use `Post-launch` for live release metrics: in `Startup` mode specify numerator, denominator, baseline, target, units, population, window, method, and guardrails (or `TBD`). In `Builder` mode prefer `Pre-ship` checks.

### Specify features by example

- Assign stable IDs (`SC<n>`, `F<n>`, `F<n>-AC<m>`, `F<n>-E<m>`). Never reuse a deleted ID.
- Write each **User story** as `To <outcome>, as a <role>, I want to <capability>`, tracing every `F<n>` to an `SC<n>` or explicit constraint.
- State each `F<n>-AC<m>` rule with units and exact inclusive or exclusive bounds (`>`, `>=`, `<=`), putting exceptions in separate clauses.
- Cover every `F<n>-AC<m>` with concrete `F<n>-E<m>` examples for normal cases, recovery, and both sides of every boundary (accepted boundary value and rejected next value with unchanged state).
- Pick one example format per feature without duplication, keeping explicit `F<n>-E<m>` and `F<n>-AC<m>` IDs (5-column table, Decision Table, or inline `Given`, `When`, `Then` blocks). Add a state transition table when a state machine has 4 or more states.
- For non-deterministic AI outputs, specify representative inputs, unacceptable outputs, and observable user fallbacks without inventing unmeasured accuracy targets.

## Save, gate, and hand off

Do not run a cross-vendor document audit on `product-design.md`.

1. **Edit prose.** Clean with [technical-writing](../technical-writing/SKILL.md) and [unslop](../unslop/SKILL.md), keeping template headings, IDs, exact bounds, citations, `Inference:`, `TBD`, and `Assumed default (TBD):` intact.
2. **Run the readiness gate.**
   - Non-blocking `TBD`s (such as unknown `Post-launch` baselines) may pass downstream.
   - Blocking functional `TBD`s (missing bounds, limits, state rules, or public contracts in `F<n>-AC<m>` or `F<n>-E<m>`) must be resolved or cut from v1 (`interactive`) or given `Assumed default (TBD):` defaults (`unattended`).
   - If an empirical experiment is still needed (and [prototype](../pangu/playbooks/prototype.md) has not already returned `inconclusive` or `no executable fork`), keep `- Status: Draft`, skip step 3, and route to `prototype` in step 5. If `prototype` already returned `inconclusive` or `no executable fork`, keep `Draft` and stop to rescope.
3. **Confirm or auto-pass.** Once readiness passes, get user confirmation and set `- Status: Agreed` (`interactive`), or auto-pass and set `- Status: Assumed (unattended)` (`unattended`).
4. **Save and commit.** Save `doc/<slug>/product-design.md` and commit it to `HEAD` before any worktree worker starts (reply inline only for a standalone discussion that will not enter implementation).
5. **Route by readiness then caller** (never hand off directly to coding):
   - **Status quo or dropped scope.** Log the non-build decision ([decision-log](../decision-log/SKILL.md) when active) and stop.
   - **Empirical experiment needed.** Keep `Draft` and route to [prototype](../pangu/playbooks/prototype.md) with caller `product-design` and active session mode.
   - **Standalone or design-only request.** Present the handoff summary and stop.
   - **Autopilot run (any PR count).** Return directly to [autopilot](../pangu/playbooks/autopilot.md)'s *Plan and log decisions* step (never route to `multi-phase-plan`).
   - **Multi-phase or multi-PR interactive scope.** Route to [multi-phase-plan](../pangu/playbooks/multi-phase-plan.md) for `doc/<slug>/plan.md` before per-PR `architect` runs.
   - **Single-PR or local implementation.** Hand off to [architect](../architect/SKILL.md).

End with a 5-item handoff summary:

- **Contract:** path or `inline`, commit SHA, and `- Status:`
- **Modes:** product mode and session mode
- **Active IDs:** `F<n>`, `Pre-ship` `SC<n>`, and `Post-launch` `SC<n>`
- **Open assumptions:** non-blocking `TBD`s, `Assumed default (TBD):` entries to carry to [ship](../ship/SKILL.md), and `decisions.tsv` path
- **Next route:** `stop`, `prototype then return`, `autopilot`, `multi-phase-plan`, or `architect`, plus the first step

## Update an existing contract

When requirements change, a later interactive session promotes `Assumed (unattended)` to `Agreed`, or downstream work surfaces a contract gap:

1. Edit `doc/<slug>/product-design.md` in place (git tracks history). Reopen only affected IDs, never reusing removed IDs, and log removed or deferred IDs under **Scope**.
2. Clean edited prose with [technical-writing](../technical-writing/SKILL.md) and [unslop](../unslop/SKILL.md), and log superseded defaults in [decision-log](../decision-log/SKILL.md) when active.
3. Re-run steps 2 through 4 of *Save, gate, and hand off* (readiness gate, confirmation, commit to `HEAD`).
4. Re-run [architect](../architect/SKILL.md) on reopened IDs (update `doc/<slug>/plan.md` when present), then update Red tests under [tdd](../tdd/SKILL.md) before editing production code.

## Working references

| Reference | When to read |
| --- | --- |
| [Discovery and specification methods](references/discovery-methods.md) | Worked examples for problem framing, `SC<n>` tables, 3-approach comparison, counterexamples, and all example formats |
| [Design doc template](assets/design-doc-template.md) | Creating `doc/<slug>/product-design.md` |
