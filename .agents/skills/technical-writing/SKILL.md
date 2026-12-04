---
name: technical-writing
description: Use to draft, tighten, or review technical docs or Skill instructions in Google Technical Writing and 80% ASD-STE100 style. Skip for creative writing, marketing copy, or code-only changes.
---

# Technical Writing

## Goal

Write unambiguous, scan-friendly technical prose using **Google Technical Writing** structure and **80% ASD-STE100** controls. Preserve 100% of source facts, logic, language, and required templates.

## Hard Constraints

### 1. Macro Structure (Google Technical Writing)

- State scope, prerequisites, and non-goals first.
- Keep exceptions and boundary conditions beside the rule they limit.
- Prefix unapproved or unverified items explicitly (`Proposal:`, `Open question:`, `Not verified:`).
- Start every paragraph with its topic sentence.
- Limit each paragraph to `≤ 6` sentences in English (`≤ 4` sentences in Chinese).
- Convert `≥ 3` parallel items, branches, or steps into a vertical list or table.
- Introduce each table, diagram, or code sample before showing it without cell-by-cell narration.
- Lock one term per concept. Spell out acronyms on first use, and never introduce an acronym used `< 3` times.

### 2. Micro Syntax and 80% STE-100 Boundary

- **Procedural instructions:** Use an imperative verb, 1 action per sentence (unless simultaneous), and condition first (`If X, do Y`). Limit each sentence to `≤ 20` words in English (`≤ 30` chars in Chinese).
- **No hidden steps:** Never place required actions inside `Note:`, `Tip:`, or `Warning:` blocks.
- **Descriptions and requirements:** Use active voice (`≥ 90%`), simple present tense, and `≤ 25` words in English (`≤ 45` chars in Chinese). Keep `Actor + must / must not / may + verb` in requirements.
- **Noun clusters:** Limit noun chains to `≤ 3` consecutive nouns in English or `≤ 2` nested `的` modifiers in Chinese.
- **80% software adaptation:** Never rename code identifiers, CLI flags, file paths, API fields, UI labels, or direct quotes. Wrap code literals in backticks and count each literal, path, or URL as 1 word.
- **Software verbs:** Allow single-meaning software verbs (`authenticate`, `configure`, `deploy`, `parse`, `query`, `retry`, `validate`, `verify`). Apply the strict aerospace STE dictionary only when requested.

### 3. High-Risk English Lexical and Logical Controls

- **Banned STE verbs:** Replace `utilize`/`leverage` → `use`; `perform`/`execute` + noun → direct verb or `run`; `ensure` → `make sure`/`verify`; `check` (verb) → `examine`/`verify` (`check` is noun-only); `modify`/`alter` → `change`; `provide`/`supply` → `give`/`send`/`return`/`include`.
- **Banned STE connectors:** Replace `since`/`as` (cause) → `because` (`since` is time-only); `while` (contrast) → `although` (`while` is simultaneous-only); `in order to` → `to`; `prior to` → `before`; `via` → `by`/`through`/`with`.
- **Logical precision:** Anchor demonstratives (`This lock`, not `This`). Keep modal force exact (`must`/`must not` = mandatory, `should` = recommended, `may` = permission, `can` = capability). State bounds explicitly (`>` / `≥` / `≤`).

### 4. Chinese and Cross-Language Controls

- Never apply English word-count or morphology rules to non-English prose.
- Delete Chinese dummy verbs (`进行`, `加以`, `予以`, `实现`, `完成`, `开展`, `做出`) and vague subjectless `被` passives.
- Place Chinese conditions first (`如果……，`, `当……时，`, `仅当……时，`). Replace ambiguous bounds (`超过`, `以内`, `左右`) with `>` / `≥` / `≤`.

## Gotchas

1. **Corrupting logic to hit length caps:** Never drop `only` from `only if`, soften `must`, or turn `Proposal:` into fact. If a shorter rewrite changes meaning, keep the longer phrasing.
2. **Hallucinating an actor to fix passive voice:** If the source omits the actor (for example, `The payload is validated`), retain passive voice and flag the ambiguity.
