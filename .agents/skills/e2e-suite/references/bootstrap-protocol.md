# E2E Suite Bootstrap Protocol

When a repo lacks runnable end-to-end (E2E) scripts, a harness, or a feature map, apply this protocol with [Suite contract](suite-contract.md).

## Repo Interview and Asset Generation

### Step 1: Inspect the Repo Before Asking

Inspect source, configs, and docs first, following three constraints:

1. **Inspect before asking:** Identify the user-facing surface, build and seed commands, and verifiable outputs from the repo. Ask the user only what the repo cannot answer.
2. **Reuse repo-native harnesses first:** Prefer existing repo runners or drivers over new tools. Confirm with the user before adding new project dependencies.
3. **Determine concurrency and isolation limits:** Verify whether isolated instances can run concurrently using separate ports and disposable data directories. If concurrent isolation is unsupported, forbid double-driving a shared instance and halt as `blocked`.

**Working-base gate:** If the checkout does not build or start as-is, halt and report the exact failure. Never scaffold tests against a broken base. If a missing non-core file (for example, sample env) blocks startup, create marked scaffolding and remove it in cleanup.

### Step 2: Build Runnable Harness Lifecycle Helpers

Package deterministic, repeatable lifecycle commands with documented invocations so future agents run them cold:

- **Launch:** Start from an empty disposable data directory, run migrations and seeds, and wait for a real ready signal (log line, prompt, or initialized query—never an open port alone). For short-lived CLIs, build once and run each test in an isolated terminal session.
- **Doctor:** Run one read-only command verifying process liveness, port ownership, current `HEAD` build match, and auth or seed readiness.
- **Reset / Seed:** Restore baseline fixture state between mutating test cases.
- **Cleanup:** Follow the isolation and PID/session teardown rules in [Suite contract](suite-contract.md#behavioral-e2e-test-standards).

### Step 3: Write Behavioral E2E Scripts and Seed the Feature Map

1. **Prioritize high-value journeys:**
   - If active `features.json` exists (with `product-design.md` if present), map every `F<n>-AC<m>`, `F<n>-E<m>`, and runnable `C<k>`.
   - On brownfield repos without active specs, seed the top 3–5 core user-facing features from routes, commands, menus, or docs.
2. **Write runnable E2E specs:** Enforce all three rules in [Suite contract](suite-contract.md#behavioral-e2e-test-standards). If seed data lacks a precondition, fix the seed script or log it in `Gotchas`; never weaken the journey.
3. **Seed the feature map and verify skill:**
   - Colocate `features/` beside the chosen runbook (`.agents/skills/verify-<app>/features/` with `SKILL.md`, or `<e2e_root>/features/` with `<e2e_root>/README.md`) so relative links validate. Create `features/README.md` from [feature-map-index-template.md](../assets/feature-map-index-template.md) and one file per feature from [feature-entry-template.md](../assets/feature-entry-template.md).
   - Keep the four required H2 headings (`Sub-features`, `How to get to it (user view)`, `Driving it with <harness>`, `Gotchas`) and omit implementation internals.
   - If the repo uses project-local agent skills (such as `.agents/skills/`), create `.agents/skills/verify-<app>/SKILL.md` from [verify-skill-template.md](../assets/verify-skill-template.md) with zero leftover placeholders or HTML comments; otherwise save the same cold-start runbook at `<e2e_root>/README.md` after removing YAML frontmatter, placeholders, and HTML comments.

### Step 4: Prove Live Before Handoff

Run the generated assets end-to-end once before handoff:

1. Run **Launch** from a clean disposable state.
2. Run **Doctor** to confirm the URL or port, disposable data directory, and current build revision.
3. Run **all newly generated active-task E2E scripts** (or **at least one mapped E2E script** on brownfield bootstraps without active `features.json`) end-to-end and capture raw proof.
4. Run **Cleanup**, then verify the proof files still exist at the declared artifact path.
5. Run cleanup after every failed debugging iteration so broken runs never strand processes or ports.

**Stand-in disclosure:** You may prove the suite in a stand-in environment, such as a container standing in for a virtual machine. If you do, list every skipped target setup step as unverified on the real target.
