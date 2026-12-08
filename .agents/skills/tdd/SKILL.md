---
name: tdd
description: "Enforce mandatory Red, Green, Refactor test-driven development across every production code change with behavior-based assertions and verifiable commit ordering. Run /tdd directly. Both dev_mode and workers must follow this skill for every production code edit."
disable-model-invocation: true
---

# Test-driven development

Before you edit production code, write a test that fails. Test-driven development is mandatory for every production code change in the repository.

Every `dev_mode` playbook and worker must follow this skill for `feature`, `bug-fix`, `refactoring`, and `perf-forensics` tasks. Apply this skill to every code fix from failures in [the verify skill](../verify/SKILL.md) or from `pr-babysit` review comments.

Only throwaway experiment code that [the prototype playbook](../dev_mode/playbooks/prototype.md) creates inside an isolated `.tmp/` directory is exempt. Never move that experiment code into a tracked production path.

When a module lacks a cheap unit-test boundary, never skip test-driven development. Follow [the architect skill](../architect/SKILL.md) to extract a pure testable boundary. Otherwise, write an executable integration, CLI, or contract test as the Red and Green check.

## Run the Red, Green, Refactor cycle

Follow these three phases in order for every behavior you add or change:

1. **Red.** Before you edit production code, write the smallest focused test that specifies the intended observable behavior. Run the test. Confirm that it fails on the expected assertion. If the test passes, fix the test or reproduction first. Reject failures from a syntax error, a broken import, or a missing fixture. Record the exact command and the failing assertion output. Commit the Red test first.
2. **Green.** Write the smallest production change that makes the Red test pass and keeps every existing test green. Commit the production change after the Red commit. Git history must show that the Red commit preceded the Green commit.
3. **Refactor.** Remove duplication and make the code easier to read. Keep every test green after each edit.

## Apply test-driven development by task type

Match the Red test to the task type before you edit production code.

### Feature

Derive Red tests from `F<n>-AC<m>`, `F<n>-E<m>`, and public types in [the architect skill](../architect/SKILL.md). Cover normal cases, boundary values on both sides of each limit, and error recovery cases.

For high-risk features, the main thread may dispatch an independent `test` worker first to commit Red contract tests. After that worker commits the Red tests, dispatch an `implementation` worker to make those tests pass.

### Bug fix

Reproduce the defect on the real app or CLI first. Before you fix the code, commit a minimal Red regression test that fails because of the root-cause mechanism.

For a flaky bug, make the test deterministic. Record the exact failure signal that the test verifies. When a bug exposes a broader class of failures, land the focused regression fix first. Then add Red and Green tests for the sibling failure cases.

### Refactoring

Before you move code or change structure, write characterization tests or equivalence checks. Run a deliberate mutation check to confirm that those tests fail when behavior breaks.

After you verify that the tests fail on broken behavior, refactor in green commits. For any newly exposed contract, commit a Red test first.

### Performance

Keep all correctness tests green first. Before you optimize, commit a baseline threshold or metric check that fails on the current code. Optimize the code until that check passes and every correctness test stays green.

### Review and verify fixes

Before you fix a defect from [the verify skill](../verify/SKILL.md) or `pr-babysit`, add a Red test that reproduces the defect. If an existing test covers that behavior, tighten that test instead. Commit the Red test before you edit production code.

## Test behavior, not implementation

Every test you commit must satisfy two checks:

- If you break user-visible or caller-visible behavior, the test fails.
- If you change internal implementation and preserve external behavior, the test still passes.

Rewrite or delete any test that fails either check. Follow these rules in every test suite:

- Drive the code through its public interface with concrete inputs. Assert return values, state that callers can read back, and effects sent to external systems.
- Do not test private helpers, internal call order, internal call counts, or intermediate state.
- Compute expected values independently from the requirement. Never reuse the code under test to produce expected values. Reject tests that verify only stubbed return values or data that the test built itself.
- Assert the error type or code that callers branch on, not the error message.
- When a test asserts that an event never happens, add a case where that event does happen.
- Unless the product contract changed, never weaken or rewrite an existing assertion to match broken code.

## Keep tests focused and deterministic

Apply these rules to keep every test suite stable and in scope:

- Prefer the closest existing test suite for the affected codepath.
- Focus each test on the target behavior. Avoid broad fixture churn and unrelated coverage expansion.
- Keep every test deterministic. Do not depend on wall-clock time, sleeps, or unrelated global state.

## Record verifiable receipts

Include these four items in your final report so a reviewer can verify commit order and test output:

- The exact Red command and the failing assertion output.
- The Red commit SHA.
- The exact Green command, the passing output, and any nearby validation runs.
- The Green commit SHA.
