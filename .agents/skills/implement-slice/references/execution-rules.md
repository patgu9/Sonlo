# Slice Execution Rules

Apply these execution rules with the [build contract](build-contract.md) for every slice `S<k>`.

## Git Workflow and Worktree Rules

- **Clean pre-flight tree:** Run `git status --short` before branching or editing. If unrelated uncommitted changes exist, halt and ask the user. Never mix unrelated edits into a slice commit.
- **Protected-branch guard:** Run `git branch --show-current` before editing files. Never edit or commit on `main`, `master`, `develop`, `release/*`, or detached `HEAD`.
- **Task branch lifecycle:**
  - Before `S1`, verify approved specs are committed on a clean tree:
    - **Track 2 (plan-first merge):** Confirm `plan/<slug>` merged non-squash into the current base branch. Create and switch to `feat/<release-or-task-slug>` (or follow `AGENTS.md` or `git log` conventions), then record `Branch`, `Base` (base branch @ base commit SHA), and `Plan Commit` (`Merged in Base (Track 2)`) in `progress.md`.
    - **Track 1-Lite (single-branch reuse):** Reuse the existing clean `feat/<release-or-task-slug>` branch containing the committed combined-approval `docs(plan)` baseline. Record `Branch`, `Base` (base branch @ merge-base SHA), and `Plan Commit` in `progress.md`.
  - Before `S2+` or any `CR<n>`/`BUG<n>` fix, verify the exact branch recorded in `progress.md`.
  - Build one vertical slice `S<k>` at a time inside its declared file boundary, honoring `Depends On` order in `tech-design.md`.
- **Parallel worktree isolation:**
  - If `tech-design.md` marks `S<k>` as `Parallel worktree: Yes`, isolate it on `feat/<slug>-s<k>`. Edit only that slice's declared code and test paths. Never edit shared `progress.md`, `verification.md`, or `features.json` inside parallel worktrees.
  - After parallel slices pass slice tests, integrate them serially into `feat/<slug>`. Run full deterministic sensors on `feat/<slug>`. Update shared build records once on `feat/<slug>`.
- **Scoped staging and hooks:** Stage only slice-owned paths (`git add <paths>`). Never run `git add -A`, `git add .`, or `--no-verify`. Follow repo commit format or Conventional Commits, keeping each commit atomic to one slice or remediation unit.
- **History safety and remote boundaries:**
  - Record `CR<n>` and `BUG<n>` fixes as new forward commits. Never amend, rebase, or squash pushed or reviewed commits because downstream review anchors diffs to prior baseline SHAs.
  - Never run destructive Git commands (`git reset --hard`, `git checkout -- .`, `git clean -fd`) without explicit user approval.
  - Never push, force-push, open a pull request, or merge without explicit user approval.

## TDD Hard Rules and High-Risk Slices

Default every behavioral slice to test-driven development (TDD) driven by `F<n>-E<m>` and `features.json` `C<k>`:

- **Verified Red:** Run the new test before production code. Confirm failure on missing behavior, not import, syntax, or setup errors.
- **Never move the goalposts:** Never weaken assertions, drop `F<n>-E<m>` boundary or rejection cases, silence sensors, or use forbidden `non_evidence` mocks.
- **Narrow TDD exemptions:** Skip TDD only when `tech-design.md` marks `S<k>` as `Exempt` and names an alternative sensor. Record the exemption and raw sensor output in `verification.md`.
- **High-risk slices:** If `tech-design.md` rates `S<k>` as `High` risk, validate the declared rollback path. Highlight boundary diffs in `verification.md` for human review.

## Two-Round Reset and Clean Handoff

- **2-round reset:** If two correction passes on one slice fail to converge, stop patching. Record dead ends, observed symptoms, and active constraints in `progress.md`. Reset in a fresh session without destructive Git commands.
- **Verification proof:** Follow [Verification template](../assets/verification-template.md) for every completed slice, keeping `Verified Commit` at the latest integrated non-record commit SHA. Never replace raw terminal output with a summary phrase.
- **Clean handoff commit order:** Commit slice code, tests, and synced specs first. Capture final raw sensor outputs on that exact commit SHA before writing build records.
- **Pure build-record commit:** Commit only `progress.md`, `verification.md`, and builder-owned `features.json` fields with zero code edits so `git status --short` stays clean. Pure build-record commits do not stale `Verified Commit`.

## Post-Integration Verification and Merge Handoff

- Setting `builder_status: "claimed_pass"` never completes verification.
- After planned slices integrate on `feat/<slug>`, run `e2e-suite` whenever user-facing journeys changed or a live harness is missing. Complete `e2e-suite` before `change-review` and `qa-verify`.
- After an active-task `e2e-suite` run returns `changed` or `clean`: if an `L2` sync to `cases[*].command_or_method` or `tech-design.md` is needed, commit that spec sync first so it becomes the new `Verified Commit`; otherwise set `Verified Commit` to `e2e-suite`'s commit (for `changed`) or keep the existing `Verified Commit` (for `clean`). Re-run affected deterministic sensors on `Verified Commit` if new commits landed, record the harness runbook path, concrete E2E commands, and live proof in `verification.md`, and commit pure build records before `change-review`.
- Hand off task-wide to independent `change-review` and `qa-verify` in fresh sessions to bind gate statuses to the verified SHA.
- Wait until both gates pass on one baseline SHA with zero non-sign-off diff in `<baseline>..HEAD`. Present `code-review.md` `## Blind Spots & Human Attention` (and render any child-session `High`-risk walkthrough with `html_render` in the user's thread), then ask explicit user approval before pushing or merging (merge commit, fast-forward, or squash—never rebase reviewed commits).
- After explicit merge approval, record `Reviewed-Baseline: <code_review_commit>`, `Pre-Merge-Head: <HEAD>`, and `Pre-Merge-Tree: <git rev-parse HEAD^{tree}>` in the merge or squash commit message trailers (fast-forward merges retain `<pre-merge-HEAD>` directly) for `compound`. Never commit post-review edits into `progress.md`.
