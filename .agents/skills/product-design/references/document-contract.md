# Product Design Contract

This contract defines configuration, routing, layout, discovery, specification, deltas, phase splits, versions, approval, and mid-build sync. The [template](../assets/design-doc-template.md) defines document layout, and [Product review](adversarial-review.md) defines review rules.

## Configuration and Routing

Before creating or revising docs, inspect `## Workflow Conventions` in `<project-root>/AGENTS.md` for these settings:

| Setting | Default | Rule |
| --- | --- | --- |
| `docs_root` | `doc` | Root folder under `<project-root>` for Git-tracked workflow docs |
| `product_design_lang` | `zh` | Prose language for product docs (`zh` or `en`); explicit user overrides take precedence |

- **Language and ASCII rules:** Write prose in `product_design_lang` using [Technical Writing](../../technical-writing/SKILL.md). Keep these elements in ASCII:
  - Directory slugs and filenames (`product-design.md`, `product-design-questions.md`, `product-design-review.md`).
  - Metadata keys (`Status`, `Version`, `Approval`, `Mode`, `Date`, `Stage`, `Baseline`, `Phase`, `Supporting Records`, `Shipped Date`, `Shipped Commit`), template section headings, table headers, and field labels.
  - Literals (`DRAFT`, `IN_REVIEW`, `APPROVED`, `ARCHIVED`, `SUPERSEDED`, `OPEN`, `INVESTIGATING`, `WAITING`, `RESOLVED`, `UNKNOWN`, `EXCLUDED`, `Startup`, `Builder`, `v<n>`, `TBD`).
  - Stable IDs (`SC<n>`, `F<n>`, `F<n>-AC<m>`, `F<n>-E<m>`, `Q<n>`, `R<n>`).
- **Three-track routing:** Route low-risk bug fixes, copy edits, and behavior-preserving refactors to **Track 0 (`bugfix`)** unless discovery changes user-visible behavior. For small single-module `Low`-risk features (1–2 hours, zero architecture delta), use **Track 1-Lite** on `feat/<slug>`. Bring the compact doc (omitting **Approaches Considered** if one realistic option exists) to `Status: IN_REVIEW` with zero unresolved blocking `Q<n>` and zero blocking `R<n>`. Skip `product-design-review.md` if a clean self-review finds zero blockers. Hand that `IN_REVIEW` draft to `feature-tech-design` to draft `tech-design.md` and `features.json`. Request one combined human approval for both exact versions. Record the same approval evidence in both docs, then commit the approved baseline on `feat/<slug>`. If `feature-tech-design` escalates Track 1-Lite to Track 2, move drafts onto `plan/<slug>` (rename `feat/<slug>` or delete the empty branch), reset `product-design.md` to `DRAFT`, restore **Approaches Considered** (`≥ 2` options) and Track 2 `product-design-review.md`, and obtain standalone `APPROVED` before `architecture-design`. Route `Medium` or `High` risk work to **Track 2** on `plan/<slug>`.
- **Downstream guarantee:** `product-design.md` is the product baseline guaranteeing stable `SC<n>`, `F<n>`, `F<n>-AC<m>`, and `F<n>-E<m>` IDs for downstream architecture, planning, build, review, quality assurance, and closeout. Keep internal architecture, structs, schemas, file trees, dynamic counts, and UI styling out of `product-design.md`.
- **Workspace intake:** Read `AGENTS.md`, `<docs_root>/architecture/architecture.md`, active docs, and code before asking questions; skip `archive/` and `planned/` unless tracing a declared baseline. Verify existing versions and approval evidence before revising or splitting. If required inputs conflict or are missing, block dependent edits. Never reconstruct an approved baseline from memory.

## Directory Layout and Supporting Files

Isolate active work from queued phases and archived history using this hot/cold layout:

| Path under `<project-root>/<docs_root>/` | Role | Lifecycle rule |
| --- | --- | --- |
| `active/<release-or-task-slug>/` | Hot — current work | Holds only the release, phase, or feature actively in progress |
| `planned/<phase-slug>/` | Cold — queued phases | Holds later phases after a split; skip during routine coding until promoted to `active/` |
| `archive/<release-or-task-slug>/` | Cold — completed or superseded | Holds shipped contracts (`ARCHIVED`) and split umbrella docs (`SUPERSEDED`) |

- **Saving and collisions:** Save new docs at `<project-root>/<docs_root>/active/<release-or-task-slug>/product-design.md` with a release slug (`v0.1`, `v1.0-stage-1`) or dated slug (`YYYY-MM-DD-task-slug`). If a folder already uses that slug, append `-02`, `-03`, or the next unused suffix; never overwrite unrelated files.
- **Lazy supporting files:** Create `product-design-questions.md` ([template](../assets/questions-template.md)) on the first `Q<n>`, assumption validation, or baseline record. Create `product-design-review.md` ([template](../assets/review-template.md)) when Track 2 review begins, or in Track 1-Lite only if review finds blocking defects. Never create empty supporting files. Link existing files in **Supporting Records** (or mark `Not started`), and link back to `[Product Design](product-design.md)`.
- **Template compliance:** Follow [design-doc-template.md](../assets/design-doc-template.md) section order, metadata keys, and columns; repeat only Feature blocks (`### Feature <n> — ...`). Only **Baseline**, **Phase**, **Constraints**, **Boundaries and Dependencies**, and (in Track 1-Lite) **Approaches Considered** are optional. Remove placeholders and HTML comments on save, and keep conversation logs outside saved docs.

## Discovery and Specification

- **Clarification protocol (`Q<n>`):** Log material unknowns in `product-design-questions.md` with stable, non-reused `Q<n>` IDs (`OPEN`, `INVESTIGATING`, `WAITING`, `RESOLVED`, `UNKNOWN`, `EXCLUDED`). Ask 1 question by default (at most 3 independent questions per turn). Give options, tradeoffs, and a recommendation for decisions, and give concrete counterexamples (such as `https://example.com/a` vs. `https://example.com/a/`) for ambiguous boundaries.
- **Applying answers:** Set answered items to `RESOLVED` and apply conclusions directly in `product-design.md`. For skipped or unknown items, set `UNKNOWN`, mark dependent text `TBD (Q<n>)`, and propose validation or scope exclusion. For dropped scope, set `EXCLUDED` and remove or defer the Feature. For reversed decisions, retain prior answers in `History`, reopen dependent questions, and update affected sections.
- **Evidence, assumptions, and review links:** Record each answer before its basis and source, distinguishing reported experience, direct observation, stated intent, agent inference, and hypothetical cases. Track unverified material assumptions as `Fact to investigate` `Q<n>` records. State what to observe, the method, a non-invented disconfirming threshold, linked `SC<n>`, and decisions to reopen. If a review finding (`R<n>`) needs user clarification, link `Q<n>` and `R<n>` in both files. Answering `Q<n>` does not close `R<n>` until review verifies the edit.
- **Mode (`Startup` vs. `Builder`):** **`Startup`** requires target-user pain evidence, current workarounds, switching friction, and measurable outcomes (separating stakeholder opinion from observed behavior). **`Builder`** accepts personal utility, learning, or a working demo without market sizing, revenue models, or customer interviews.
- **Approaches and subtraction:** Anchor problems in a concrete event before proposing solutions. Compare at least two realistic approaches (including status quo or minimal change) by effort (`S/M/L/XL`) and risk (`Low/Medium/High`). Because agent coding makes adding features cheap, test scope against additive bloat. Prefer replacing, merging, or simplifying existing features (or safe automatic inference over config). Limit v1 to the smallest coherent set. Record removals, mergers, and deferrals with reasons in **Scope**.
- **Workflow and `SC<n>`:** Write **How It Works** as a numbered end-to-end flow. Name actors, handoffs, failure and recovery paths, and linked `SC<n>` and `F<n>` IDs. For `Startup` quantitative `SC<n>`, state metric (numerator and denominator for rates), baseline, target, units, population, window, and verification method. Mark unknowns `TBD (Q<n>)`. If optimizing a primary metric can degrade another critical outcome, add a guardrail `SC<n>`. For `Builder`, an observable task completion or working demo is enough.
- **Features, rules, and examples (`F<n>`):** Preserve stable `SC<n>`, `F<n>`, `F<n>-AC<m>`, and `F<n>-E<m>` IDs across revisions and phase splits; never reuse deleted IDs. Write each User Story in `value → role → action` order (`To <outcome>, as a <role>, I want to <capability>`) linked to `SC<n>`. State condition, actor, required behavior, units, exact inclusive or exclusive bounds, and separate exceptions in `F<n>-AC<m>`.
- **Example testability and AI behavior:** Cover every `F<n>-AC<m>` with `≥ 1` `F<n>-E<m>` example across normal, both-sides boundary (`9 → 10` succeeds; `10 → 11` rejected), and rejection cases. Use the template table by default; for complex state, use inline narrative (`**F1-E1: <name>**` — `Related Rule` / `Given` / `When` / `Then`) without duplicating both. For AI or non-deterministic features, specify representative inputs, unacceptable outputs, and observable fallback or user-correction paths. Never promise accuracy targets without evaluation evidence.

## Multi-Version Deltas and Phase Splits

### Multi-Version Delta (`v1.0` → `v2.0`)

1. Confirm the prior release is archived at `<docs_root>/archive/<previous-slug>/product-design.md` with `Status: ARCHIVED`.
2. Set `Baseline: [product-design.md](../../archive/<previous-slug>/product-design.md) (<version>)`.
3. Specify only new capabilities, changed rules (citing original IDs), and removed capabilities (with migration or deprecation impact). Never copy-paste unchanged prose from the archived release.

### Architecture-Driven Phase Split

When `architecture-design` or `feature-tech-design` splits a Product Design into N delivery phases:

1. Confirm the umbrella doc and any `product-design-questions.md` or `product-design-review.md` are committed on `plan/<slug>` (commit them first if uncommitted) and record the umbrella's Git commit SHA. Set `Status: SUPERSEDED (Split into <phase slugs>)` and set `Supporting Records:` to `Pruned on archival (retained in Git history)`. Delete the tracked supporting files, move `product-design.md` to `<docs_root>/archive/<umbrella-slug>/`, and delete the empty `active/<umbrella-slug>/` folder.
2. Create N phase docs (`<slug>-stage-1` .. `<slug>-stage-N`) preserving original `SC<n>`, `F<n>`, `F<n>-AC<m>`, and `F<n>-E<m>` IDs. Never renumber later phases back to `F1`.
3. Set `Baseline: [product-design.md](../../archive/<umbrella-slug>/product-design.md) (<version>)` and `Phase: Stage <k> of <N>` in each phase doc.
4. Place only the active phase in `<docs_root>/active/`. Queue later phases in `<docs_root>/planned/` at `Status: DRAFT` and `Approval: Pending`.
5. Run a focused review pass to verify zero orphaned or duplicated `F<n>` items. Get explicit human approval (`Status: APPROVED`) for the active phase before downstream technical design starts.

## Versions, Approval, and Mid-Build Sync

- **Versioning and history:** Start at `Version: v1`. Increment `v<n>` only for substantive changes to a version already delivered for review or approval (typographic edits do not increment). Before changing a delivered version, log its prior baseline under `Baseline and Feedback History` in `product-design-questions.md` using its Git commit SHA (or `uncommitted working tree` for delivered `IN_REVIEW` drafts).
- **Approval field:** Keep `Approval: Pending` when `Status` is `DRAFT` or `IN_REVIEW`. Set `Approval: <version> | <YYYY-MM-DD> | <human approver> | <evidence reference>` only after explicit human approval of that exact version.
- **Status rules:**
  - `DRAFT`: Discovery is incomplete, unresolved blocking `Q<n>` (`Blocks approval: Yes`, state not `RESOLVED` or `EXCLUDED`) remain, or approval-blocking `R<n>` remain open.
  - `IN_REVIEW`: Required sections are complete, zero approval-blocking `R<n>` remain open, and zero unresolved blocking `Q<n>` remain.
  - `APPROVED`: A human explicitly approved the current `Version`.
  - `ARCHIVED`: The release or phase shipped and moved to `<docs_root>/archive/`.
  - `SUPERSEDED`: The umbrella doc was split, cancelled before Build, or replaced and moved to `<docs_root>/archive/`.
- **Git branch and baseline commits:**
  - Never edit docs on protected branches (`main`, `master`, `develop`, `release/*`). Use `plan/<slug>` for Track 2 planning (including deltas and phase splits), `feat/<slug>` for Track 1-Lite, and the active task branch (`feat/<slug>`) for mid-build sync.
  - Commit each `APPROVED` baseline (`docs(product): approve product-design v<n> for <slug>`) so `Baseline and Feedback History` SHAs stay reachable. Never push or merge without explicit user approval.
  - Merge `plan/<slug>` into the base branch with `--no-ff` or fast-forward (never squash) so intermediate baselines and deleted supporting files stay in Git history.
  - **Cancelled-plan exit:** If a merged Track 2 plan is cancelled before Build, branch `chore/cancel-<slug>`. Set `Status: SUPERSEDED (Cancelled — <reason>)` on `product-design.md` (and `tech-design.md` if present). Set `Supporting Records:` to `Pruned on archival (retained in Git history)`. Confirm Git tracking and delete supporting logs, move contracts to `<docs_root>/archive/<slug>/`, update `architecture.md` `## Delivery Phases` if present, and delete the empty active folder. If the cancelled plan already merged a `PLANNED` `INV-<n>` or `ADR-NNN`, route its retirement or superseding to `architecture-design`.

### Mid-Build Sync Rule

If technical design, build, review, or quality assurance changes user-visible behavior, rules, boundaries, or scope inside an active task:

1. Never ship code that disagrees with active `product-design.md`.
2. Log the previous approved Git commit SHA and increment `Version`.
3. Update only affected `SC<n>`, `F<n>`, `F<n>-AC<m>`, or `F<n>-E<m>` items. Log the trigger (`Tech constraint`, `Build change`, `QA finding BUG<n>`, `Production feedback`, or `User scope change`) in `product-design-questions.md`.
4. Reset `Status: DRAFT` and `Approval: Pending`. Re-verify changed sections and get explicit human approval before downstream `tech-design.md` and `features.json` cascade.
