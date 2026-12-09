---
name: setup
description: "Configure which providers, models, and reasoning budgets pangu uses per role, and optionally bootstrap repo-local verification skills. Detects enabled T3 Code capabilities via orchestrator_capabilities and writes ~/.agents/pangu-models.md (or repo-local .agents/pangu-models.md). Use for /setup, configuring pangu models, or changing pangu reasoning budgets."
disable-model-invocation: true
---

# Setup

Configure per-role provider, model, and reasoning-budget choices for [pangu](../pangu/SKILL.md) and [agent-dispatch](../agent-dispatch/SKILL.md). Writes `~/.agents/pangu-models.md` as the user-wide default, with optional repo-local overrides in `.agents/pangu-models.md`.

## Steps

### 1. Detect available models

Call `orchestrator_capabilities` once to enumerate every enabled provider (`canRunChildTask: true`, noting `canRunCrossProviderChildTask: true` for cross-vendor roles), its exact `model` IDs, and each model's valid reasoning option key and allowed values (such as `reasoningEffort`, `thought_level`, `thinking`, or `effort`).

Never write a provider or model ID you have not confirmed is enabled and present in `orchestrator_capabilities`. If detection fails or returns no enabled providers, ask the user to paste the exact `providerInstanceId`, `model`, and allowed reasoning values they want to use.

The aliases `inherit-parent` and `auto` are always valid even though they do not appear in `orchestrator_capabilities`. Both mean: run the role on the parent thread's model and settings.

### 2. Choose target file and load current state

Check whether `~/.agents/pangu-models.md` and (when inside a repository) `.agents/pangu-models.md` exist.

- Default to `~/.agents/pangu-models.md` for user-wide configuration.
- Write `.agents/pangu-models.md` only when the user asks for a repository-specific override (or when a repo-local file already exists and the user chooses to update it). At runtime, [agent-dispatch](../agent-dispatch/SKILL.md#model-routing-and-concurrency) merges `.agents/pangu-models.md` over `~/.agents/pangu-models.md` on a per-role basis.
- If the target file already exists, read its `# schema` line, `# budget` line, and per-role entries as the current choices. Drop any line whose role is not in Step 5 and tell the user which retired lines were dropped.
- If the target file has no `# schema: 1` line (older or hand-edited format), migrate valid role entries into the Step 5 schema, preserve explicit user choices (`inherit-parent`, `auto`, and valid detected entries), and tell the user every entry you migrated or replaced.
- If no file exists yet, seed the working table from the enabled providers detected in Step 1:
  - Pick strong enabled coding flagships for engineering roles (`feature, refactoring`, `bug-fix`, `perf-forensics`).
  - Pick fast or cost-effective enabled models (or the engineering flagship at lower effort) for `research, prototype` and `code-hygiene`.
  - Pick distinct enabled vendor families across Google, Anthropic, OpenAI, and DeepSeek (one flagship per family) for cross-vendor panels and pools (`verify`, `arena runners`, `arena cross-judge pool`, `interrogate`, `decision-log`).

### 3. Budget, map, and confirm

**(a) Ask for a budget.** Prefer structured choices (`ask_question`) over free text. Offer these three options with these exact labels, naming the current budget if a file already exists (or noting that `large` matches the default profile when no file exists):

- `large — xhigh reasoning`
- `medium — high reasoning`
- `small — medium reasoning`

**(b) Apply the budget.** Build the working table from the role baselines below. On a re-run, keep the user's chosen `providerInstanceId:model`, list membership, or alias (`inherit-parent`, `auto`) for each role, and recalculate only the effort value from the chosen budget.

Use the normalized effort ladder `xhigh` > `high` > `medium` > `low`:

- `large` keeps each role's baseline effort.
- `medium` lowers it one step on the ladder.
- `small` lowers it two steps on the ladder.
- Budget mapping never exceeds `xhigh` (never auto-selects `max` or `ultra`), and targets at the bottom of the ladder stay at `low`.

| Role | Baseline (`large`) | `medium` | `small` | Role type |
| --- | --- | --- | --- | --- |
| `feature, refactoring` | `xhigh` | `high` | `medium` | Single model |
| `bug-fix` | `xhigh` | `high` | `medium` | Single model |
| `perf-forensics` | `xhigh` | `high` | `medium` | Single model |
| `verify` | `high` | `medium` | `low` | Ordered cross-vendor pool |
| `arena runners` | `high` | `medium` | `low` | Parallel cross-vendor panel (2–3) |
| `arena cross-judge pool` | `high` | `medium` | `low` | Ordered cross-vendor pool |
| `interrogate` | `high` | `medium` | `low` | Parallel cross-vendor panel (2–3) |
| `decision-log` | `high` | `medium` | `low` | Ordered cross-vendor pool |
| `research, prototype` | `medium` | `low` | `low` | Single model |
| `code-hygiene` | `medium` | `low` | `low` | Single model |

Clamp every real entry's target effort against the exact allowed values reported by `orchestrator_capabilities` for that model:

- Pick the highest allowed non-`off` value at or below the role's target effort (for example, `xhigh` clamps to `high` on a model whose options are `low | medium | high`, and `xhigh` stays `xhigh` on a model whose options are `low | medium | high | xhigh | max | ultra`).
- If the model has no non-`off` value at or below the target (for example, `medium` on a model whose options are `off | high | max`), pick its lowest non-`off` value (`high`) instead of silently disabling thinking, and mark it as clamped in the confirmation table.
- If a model exposes no reasoning option, omit `@ <effort>` for that entry.
- Leave `inherit-parent` and `auto` unchanged.
- If a previously saved `providerInstanceId:model` is no longer in the detected set, mark the role as needing a choice.

**(c) Show the roles and confirm.** Present the complete working table showing each role, its resolved entry or list, any clamped efforts or dropped lines, and any entry needing a choice. Explain the three role shapes briefly when relevant:

- **Single-model roles:** one entry (`<providerInstanceId>:<model> @ <effort>`, `inherit-parent`, or `auto`).
- **Parallel panel roles** (`arena runners`, `interrogate`): comma-separated list of distinct vendor families; list length sets the fan-out count (alias entries still count toward fan-out).
- **Ordered cross-vendor pools** (`verify`, `arena cross-judge pool`, `decision-log`): ordered by preference; `verify` prefers entries whose vendor family differs from the implementation author, while `arena cross-judge pool` and `decision-log` pick the first entry whose vendor family differs from the parent thread (`inherit-parent` and `auto` never serve as cross-vendor judges or auditors).

Ask whether to accept as-is or edit specific roles, preferring structured choices over free text. Offer detected models (capped at `xhigh` by default; allow `max`/`ultra` only if the user explicitly overrides a role and confirms it) plus `inherit-parent` and `auto`.

### 4. Validate

Before writing, verify every entry:

- Every real `<providerInstanceId>:<model>` is enabled (`canRunChildTask: true`, and `canRunCrossProviderChildTask: true` for cross-provider panel/pool roles) and matches an exact ID returned by `orchestrator_capabilities`.
- Every `@ <effort>` value is an exact valid option value for that model (and at `xhigh` or below unless the user explicitly confirmed a higher override in Step 3c).
- `inherit-parent` and `auto` always pass.
- If any chosen entry fails validation, stop and ask the user to fix it rather than silently substituting another vendor or model.

### 5. Write the config

Overwrite the target file (`~/.agents/pangu-models.md`, or `.agents/pangu-models.md` for a repo-local override) completely so re-runs stay idempotent. Use `<providerInstanceId>:<model> @ <effort>` so model IDs containing `/` (such as `pi:deepseek/deepseek-v4-pro`) parse unambiguously on the first `:` and `@`.

Shape (replace example entries with the user's confirmed detected models):

```markdown
# pangu model configuration. One line per role. Delete a line to fall back to agent-dispatch defaults.
# Syntax: <providerInstanceId>:<model> @ <effort>  (or `inherit-parent` / `auto`). Omit `@ <effort>` if the model has no reasoning option.
# Precedence: repo-local .agents/pangu-models.md overrides ~/.agents/pangu-models.md per role.
# schema: 1
# budget: large (xhigh)
feature, refactoring: <provider>:<model> @ xhigh
bug-fix: <provider>:<model> @ xhigh
perf-forensics: <provider>:<model> @ xhigh
research, prototype: <provider>:<model> @ medium
code-hygiene: <provider>:<model> @ medium
verify: <provider-a>:<model-a> @ high, <provider-b>:<model-b> @ high, <provider-c>:<model-c> @ high
arena runners: <provider-a>:<model-a> @ high, <provider-b>:<model-b> @ high, <provider-c>:<model-c> @ high
arena cross-judge pool: <provider-a>:<model-a> @ high, <provider-b>:<model-b> @ high, <provider-c>:<model-c> @ high
interrogate: <provider-a>:<model-a> @ high, <provider-b>:<model-b> @ high, <provider-c>:<model-c> @ high
decision-log: <provider-a>:<model-a> @ high, <provider-b>:<model-b> @ high, <provider-c>:<model-c> @ high
```

### 6. Confirm

Report the written file path and summarize the active budget and role mapping. Tell the user that [agent-dispatch](../agent-dispatch/SKILL.md#model-routing-and-concurrency) reads this file on subsequent dispatches and new sessions, and that re-running `/setup` updates it. If you wrote a repo-local `.agents/pangu-models.md`, note whether it is ignored by `.gitignore` so personal model settings are not committed unintentionally.

### 7. Offer a live verification skill (optional)

When running inside a software repository, check whether the project already has a repo-local `verify-<app>` skill (or equivalent live verification harness). If not, offer once:

> Want a project-local `verify-<app>` skill so agents can drive the real app and collect proof? I can generate one with `/verify-infra`.

On yes, load and run Mode 1 of [verify-infra](../verify-infra/SKILL.md). On no, move on without pushing.

### 8. Offer a formal verification skill (optional)

When running inside a software repository, check whether the project already has a repo-local `verify-formal-<area>` skill (or formal verifier setup). If not, offer once:

> Want a formal verification skill so agents can prove a high-stakes invariant across every reachable state? I can generate one with `/verify-formal`.

On yes, load and run Mode 1 of [verify-formal](../verify-formal/SKILL.md). On no, finish cleanly.
