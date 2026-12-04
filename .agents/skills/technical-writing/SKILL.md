---
name: technical-writing
description: Use when the user asks to draft, rewrite, tighten, or review technical prose—such as design docs, requirements, API docs, READMEs, runbooks, or Skill instructions—or requests Google Technical Writing or ASD-STE100 style. Do not use for creative writing, marketing copy, or code-only changes.
---

# Technical Writing

## Goal

Produce clear, unambiguous, scan-friendly technical prose using **Google Technical Writing** (structure and paragraph focus) and an **80% ASD-STE100 adaptation** (controlled syntax and single-meaning vocabulary), while preserving 100% of the source's technical facts, logic, language, and required template.

## Hard Constraints

1. **Macro structure & paragraphs (Google Tech Writing):**
   - State scope, prerequisites, and **non-goals** early; order content by reader purpose so concepts and prerequisites appear before the steps or rules that use them.
   - Keep exceptions and boundary conditions directly beside the rule they limit; prefix unapproved items or unknowns explicitly (`Proposal:`, `Open question:`, `Not verified:`).
   - Start every paragraph with its **topic sentence** (state the conclusion, behavior, or rule in sentence 1).
   - Limit paragraphs to **≤ 6 sentences** in English (**≤ 4 sentences** in Chinese), covering one topic per paragraph.
   - Use one representation per fact: convert any sentence with **≥ 3 parallel items, branches, or steps** into a vertical list (introduced by a complete clause ending in `:`) or a comparison table; use diagrams for flows or state transitions.
   - Introduce diagrams, tables, and code samples *before* showing them and state the key takeaway without narrating every arrow or cell.
   - Lock terminology: **one term per concept** (no synonym rotation). Spell out acronyms on first use, and **never introduce an acronym used fewer than 3 times**.
2. **Micro syntax & 80% STE-100 boundary:**
   - **Instructions (Procedural):** Imperative verb, **1 action per sentence** (unless two actions are simultaneous), **condition first** (`If X, do Y`), **≤ 20 words** in English (**≤ 30 chars** in Chinese). Never put required actions inside `Note:` or `Tip:` blocks.
   - **System descriptions & requirements:** Active voice (**≥ 90%**), simple present tense, **≤ 25 words** in English (**≤ 45 chars** in Chinese). Requirements must keep explicit `Actor + must / must not / may + verb`.
   - **Noun clusters:** Max **3 consecutive nouns** in English (unpack longer clusters with `of`, `for`, `in`, `from`) or max **2 nested `的` modifiers** in Chinese.
   - **80% software adaptation:** Preserve exact code identifiers, CLI flags, file paths, API fields, UI labels, and direct quotations (wrap code literals in backticks; count a literal, path, or URL as 1 word). Allow standard single-meaning software verbs (`authenticate`, `configure`, `deploy`, `parse`, `query`, `retry`, `validate`, `verify`, etc.); enforce the strict aerospace STE dictionary only when explicitly requested.
3. **English vocabulary & grammar controls:**
   - **Grammar & logical force:** Remove nominalizations (`perform a validation` → `validate`) and dangling `-ing` clauses; anchor demonstrative pronouns (`This lock`, not `This`); use restrictive `that` (no commas) vs. non-restrictive `, which` (commas, or split sentences); preserve exact modal force (`must`/`must not` = mandatory, `should` = recommendation, `may` = permission only, `can` = capability/possibility) and explicit bounds (`larger than 10 MB` / `> 10 MB`, `at least 10 MB` / `≥ 10 MB`, `10 MB or smaller` / `≤ 10 MB`).
   - **Controlled verbs:** `utilize`/`leverage` → `use`; `perform`/`execute` + noun → direct verb or `run`; `ensure` → `make sure` (or `verify`); `check` (verb) → `examine`/`verify` (`check` is a noun only); `initiate`/`commence` → `start`; `terminate`/`cease` → `stop`; `modify`/`alter` → `change`; `attempt` → `try`; `indicate`/`denote` → `show`; `obtain`/`acquire` → `get`; `provide`/`supply` → `give`/`send`/`return`/`include`; `eliminate`/`purge` → `remove`/`delete`.
   - **Controlled connectors & modifiers:** `since`/`as` (cause) → `because` (`since` = time only); `while` (contrast) → `although` (`while` = simultaneous time only); `in order to` → `to`; `in the event that` → `if`; `prior to` → `before`; `subsequent to`/`following` → `after`; `via` → `by`/`through`/`with`; `additional` → `more`/`other`; `sufficient` → `enough`; `approximately` → `about`; `numerous`/`multiple` → exact count or `many`/`several`.
4. **Chinese & cross-language controls:**
   - Do not apply English word counts or morphological rules to non-English prose.
   - Delete bureaucratic dummy verbs (`进行`, `加以`, `予以`, `实现`, `完成`, `开展`, `做出`) and use direct verbs (`校验参数合法性`, not `对参数进行合法性校验`).
   - Keep actors explicit and use active voice instead of subjectless clauses or vague `被` passives.
   - Place conditions first (`如果……，`, `当……时，`, `仅当……时，`) and replace ambiguous bounds (`超过`, `以内`, `左右`) with explicit operators (`大于` / `> 10 MB`, `不少于` / `≥ 10 MB`, `不超过` / `≤ 10 MB`).

## Gotchas (Common Agent Mistakes)

1. **Corrupting logic to meet length targets:** Dropping `only` from `only if`, rewriting `> 10 MB` as ambiguous `exceeds / up to 10 MB` (or Chinese `超过 10 MB`), weakening `must` into a plain descriptive verb, or turning a `Proposal` / `Not verified` item into established fact. If a shorter rewrite alters meaning, keep the longer phrasing.
2. **Hallucinating an actor to fix passive voice:** Rewriting `The payload is validated` as `The gateway validates the payload` when the source never specified which component validates it. When the actor is unknown, retain passive voice and flag the ambiguity.
3. **Renaming code literals or UI labels:** Applying STE vocabulary replacements to code identifiers, CLI flags, config keys, file paths, or UI text (for example, changing `max_retry_attempts` to `max_retry_tries`). Keep exact identifiers untouched.
4. **Falling into STE lexical traps:**
   - Using `check` as a verb (`Check the logs` → use `Examine` or `Verify the logs`; in STE, `check` is a noun only, as in `run a health check`).
   - Using `since` or `as` to mean `because` (`since` is for time only; always use `because` for cause).
   - Using `while` to mean `although` (`while` is for simultaneous time only; use `although` or split sentences).
   - Starting a sentence with a naked pronoun (`This`, `It`, `That`) without its noun (`This prevents data loss` → `This lock prevents data loss`).
5. **Hiding required actions inside informational notes:** Putting a step the reader must execute inside a `Note:` or `Warning:` callout where skimmers miss it (violates STE Rule 5.5).
6. **Writing Chinese "officialese" (公文腔) and nested `的` chains:** Using empty dummy verbs (`对参数进行合法性校验的工作` → `校验参数合法性`), vague subjectless `被` clauses (`保存后将被重建` → `用户保存配置后，工作进程重建连接池`), or stacking 3+ `的` modifiers.
