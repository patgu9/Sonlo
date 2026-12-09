---
name: tdd
description: "Enforce Red, Green, Refactor test-driven development across every production code change with behavior-based assertions and verifiable commit ordering. Run /tdd directly, or follow it from pangu and workers."
disable-model-invocation: true
---

# Test-driven development

Write a failing behavior test before editing production code. Every `pangu` playbook and worker must follow this skill for production edits.

When a module lacks a cheap unit-test seam, extract one through [the architect skill](../architect/SKILL.md) or write an executable integration, CLI, or contract test.

## Proof by change type

Match the TDD proof to the change type.

| Change type | Required proof |
| --- | --- |
| Feature (`F<n>-AC<m>`, `F<n>-E<m>`, or `architect` signatures) | Commit Red tests covering normal, boundary (both sides), and recovery cases before minimal Green commits. For high-risk features, an independent `test` worker may commit Red tests first. |
| Bug fix or `verify` / `pr-babysit` fix | Reproduce on the real channel first. Commit a deterministic Red regression test (or tighten an existing test) before the minimal Green fix. Add sibling failure cases after landing the focused fix. |
| Refactoring | Commit green characterization tests or equivalence checks first. Prove they fail on a temporary mutation, revert the mutation, then refactor in green commits. Commit Red tests first for any new contract. |
| Performance | Keep correctness tests green. Commit a failing baseline threshold check before optimizing, then optimize until it passes. |
| `architect` or `feature` prerequisite scaffolding | Zero-logic shared types, interface contracts, compile-only starter stubs (avoiding lint-banned placeholders like `todo!()`), test helpers, and `architect`-scoped dead-code removal keep existing suites green with an explicit kickoff override. May be a separate prerequisite worker (for parallel fan-out) or Commit 1 (`scaffold -> red -> green`) inside a single-owner slice. |
| `verify-infra` helper and driver scripts | Live `Doctor` plus feature-drive proof (Mode 1), or failing-then-passing drive or unit test proof (Mode 2), with an explicit kickoff override. |
| `code-hygiene` deletions | Dead-code, comment, or style-suppression subtractions keep existing suites green with an explicit kickoff override. |
| Throwaway `.tmp/` prototype | Fully exempt from TDD only inside isolated `.tmp/` under [the prototype playbook](../pangu/playbooks/prototype.md). Never move `.tmp/` code into tracked paths. |

## Cycle rules

1. **Red.** Run the smallest behavior test and confirm the expected assertion fails. Reject failures from syntax errors, broken imports, or missing fixtures. In strongly-typed languages (Rust, Go, TypeScript), put compile-only zero-logic type/signature stubs in a preceding scaffolding commit rather than mixing large fake implementations into the Red commit or using lint-banned `todo!()` placeholders. Record the exact command and failing output, then commit the Red test.
2. **Green.** Commit the minimal production change that makes the Red test pass and keeps existing tests green. Git history must place the Red commit before the Green commit.
3. **Refactor.** Refactor in green commits.

## Test quality rules

- Each test must fail when caller-visible behavior breaks and pass when internal implementation changes.
- Drive code through its public interface with concrete inputs. Never assert private helpers, internal call order, internal call counts, or error message text (assert the error type or code instead), and never add lint suppressions on production code just to match a Red test signature.
- Compute expected values independently from the requirement. Never reuse the code under test to produce expected values, and reject tests that check only stubbed or self-built data.
- Pair every "event never happens" assertion with a case where that event happens.
- Never weaken an existing assertion unless the product contract changed.
- Prefer the closest existing test suite. Keep tests deterministic without wall-clock sleeps, unrelated global state, or broad fixture churn.

## Verifiable receipts

Include these items in your report:

- Exact Red command and failing assertion output.
- Red commit SHA.
- Exact Green command, passing output, and nearby validation runs.
- Green commit SHA.
