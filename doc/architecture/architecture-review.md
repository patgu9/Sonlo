# Architecture Review: Sonlo

- Architecture: [System Architecture](architecture.md)
- Questions: [Questions and History](architecture-questions.md)
- Reviewed baseline: `v1` (`ADR-001`, `ADR-002`, `ADR-003`), uncommitted working tree on `plan/arch-baseline` (base `150dca1`)
- Attempts used (current Version): 2 / 3
- Open blocking findings: None

## Attempts

### v1 — Attempt 1

- **Reviewer and date:** 2026-12-04, independent reviewer (fresh read-only `research` child session).
- **Scope and result:** Completed across `architecture.md`, `architecture-questions.md`, and `ADR-001` through `ADR-003` against the repository and workflow contracts. Result: Failed (`4` blocking findings, `2` grouped non-blocking findings).
- **Findings and next step:** Raised `AR1` through `AR6`. Fix all findings across the five documents and re-run an independent Attempt 2 review.

### v1 — Attempt 2

- **Reviewer and date:** 2026-12-04, independent reviewer (fresh read-only `research` child session).
- **Scope and result:** Completed re-review of all changed sections and `AR1` through `AR6` across all five architecture files, with live verification of `./scripts/verify-licenses.sh` and `scripts/check-architecture.py`. Result: Passed (`0` blocking findings, `2` optional micro-polish notes applied before handoff).
- **Findings and next step:** Resolved `AR1` through `AR6`. Set `Status: IN_REVIEW` across `architecture.md` and `ADR-001` through `ADR-003` and request human `APPROVED` sign-off.

## Findings

### AR1

- **State:** RESOLVED
- **Location:** `architecture.md` (`Core Modules and Dependency Direction`, `Shared Contracts and Integration Boundaries`, `INV-5`) and `ADR-002` (`Options Considered`, `Decision`).
- **Problem:** Docs inaccurately claim real-time audio callbacks read `SafetyGate` directly, cite a source file (`crates/sonlo-core/src/safety.rs`) as an executable gate for lock-free/alloc-free callbacks, and assign `SafetyGate` and physical-mic stream ownership inconsistently across crates.
- **Basis:** `crates/sonlo-audio/src/virtual_mic.rs` IOProcs read `ringbuf` rings and stream-local atomics; `crates/sonlo-cli/src/ptt.rs` owns the physical-mic `cpal` stream and reads `mic_capture_active`; `CpalAudioBackend` and `ptt.rs` also mutate `SafetyGate`. Rust has no compile-time no-alloc/no-lock lint for callbacks.
- **Remedy:** Reconcile module ownership across `sonlo-core`, `sonlo-audio`, and `sonlo-cli`, update `ADR-002` to match actual callback synchronization, and split `INV-5` into a manifest/qualification `ENFORCED` invariant and a real-time callback `Irreducible judgment` invariant (`INV-6`).
- **Approval impact:** Blocks approval: Yes, because boundary ownership and invariant gates contradict the codebase.
- **Verification history:** Raised in `v1` Attempt 1; fixed in `architecture.md` and `ADR-002`; verified `RESOLVED` in `v1` Attempt 2 (plus micro-polish `read` → `access` for SPSC ring push/pop accuracy).

### AR2

- **State:** RESOLVED
- **Location:** `architecture.md` (`INV-4`, `INV-5`, `INV-6`, `INV-7`).
- **Problem:** `INV-6` omits TLS/URL validation tests, misattributes secret and URL `Debug` redaction tests to `sonlo-core`, and `INV-4` through `INV-7` wrap `cargo test` filters in `*` globs that match zero tests.
- **Basis:** `cargo test` uses literal substring matching, so `*` runs `0` tests. URL policy and secret/URL redaction tests live in `crates/sonlo-ai/src/{client.rs,credentials.rs,protocol.rs}`.
- **Remedy:** Replace `*` globs with verified runnable `cargo test` substrings and add `endpoint_url_policy` and `sonlo-ai` `debug_redact` filters to the security invariant gate.
- **Approval impact:** Blocks approval: Yes, because cited executable gates fail to run or omit stated rules.
- **Verification history:** Raised in `v1` Attempt 1; fixed in `architecture.md` (`INV-4`, `INV-5`, `INV-7`, `INV-8`, `INV-9`) and verified every substring filter matches live tests (`cargo test -- --list`); confirmed `RESOLVED` in `v1` Attempt 2.

### AR3

- **State:** RESOLVED
- **Location:** `architecture.md` (`Shared Contracts and Integration Boundaries`, `DeviceManifest` row).
- **Problem:** The `DeviceManifest` contract attributes SHA-256, duplicate UID/name, and schema validation uniformly to both `sonlo-audio` and `install-transaction.sh`, overstating what each consumer enforces.
- **Basis:** `crates/sonlo-audio/src/manifest.rs` validates `schema_version == 1`, `duplex_fallback_allowed == false`, `channels > 0`, and distinct non-empty UIDs/names (not `binary_sha256`); `drivers/macos-blackhole/install-transaction.sh` validates `duplex_fallback_allowed == false`, bundle ID, and 64-hex `binary_sha256`.
- **Remedy:** State each consumer's exact validation scope and add `crates/sonlo-audio/src/manifest.rs` and `drivers/macos-blackhole/install-transaction.sh` to the Source of Truth column.
- **Approval impact:** Blocks approval: Yes, because the shared contract misstates cross-boundary verification guarantees.
- **Verification history:** Raised in `v1` Attempt 1; fixed in `architecture.md`; verified `RESOLVED` in `v1` Attempt 2.

### AR4

- **State:** RESOLVED
- **Location:** `architecture.md`, `architecture-questions.md`, `ADR-001`, `ADR-002`, `ADR-003`.
- **Problem:** Prose violates `technical-writing` and 80% ASD-STE100 rules: banned verb `execute` (`ADR-002`), contrastive `while` (`architecture-questions.md`, `ADR-003`), unexpanded or `< 3`-use acronyms (`PTT`, `HAL`, `SPSC`, `RT`, `CAS`, `TOCTOU`, `DSP`, `TTY`, `PII`, `FFI`, `DB`, `UI`, `FIFO`, `DAG`, `STT`, `MT`, `TTS`, undefined `TR24`), sentences `> 25` words, and noun chains `> 3` nouns.
- **Basis:** Direct audit against `.agents/skills/technical-writing/SKILL.md` hard constraints.
- **Remedy:** Replace banned verbs and connectors, spell out `Hardware Abstraction Layer (HAL)` on first use, replace `< 3`-use acronyms with plain terms, split long sentences to `≤ 25` words, and break `> 3`-noun clusters.
- **Approval impact:** Blocks approval: Yes, because `architecture-review.md` requires compliance with `technical-writing`.
- **Verification history:** Raised in `v1` Attempt 1; fixed across all five files; verified `RESOLVED` in `v1` Attempt 2 (`0` banned terms, max `24` words per sentence).

### AR5

- **State:** RESOLVED
- **Location:** `architecture.md` (`Core Modules`, `INV-1`, `INV-8`, `High-Blast-Radius Paths`) and `ADR-003`.
- **Problem:** Minor precision gaps: `INV-1` omits sibling isolation between `sonlo-audio` and `sonlo-ai`, `INV-8` overstates the partial endpoint-default guard, `CandidateManager` is a standalone policy struct rather than active `ptt.rs` slots, `ptt.rs` `unsafe` `libc::termios` blocks are omitted from blast-radius notes, and two paths are not repo-relative.
- **Basis:** `scripts/check-architecture.py` (`FORBIDDEN_DEPS`), `crates/sonlo-cli/src/ptt.rs` (`L303`, `L309`, `L342`), `crates/sonlo-cli/src/probes.rs:488`, and `crates/sonlo-ai/src/client.rs:548`.
- **Remedy:** Clarify sibling isolation, partial endpoint guard scope, `CandidateManager` policy scope, `unsafe` terminal FFI in `ptt.rs`, and full repo-relative paths.
- **Approval impact:** Blocks approval: No, because these are precision improvements rather than contract contradictions.
- **Verification history:** Raised in `v1` Attempt 1; fixed in `architecture.md`, `ADR-003`, and `architecture-questions.md`; verified `RESOLVED` in `v1` Attempt 2.

### AR6

- **State:** RESOLVED
- **Location:** `architecture.md` (`Supporting Records`), `ADR-001` through `ADR-003` (`Options Considered`).
- **Problem:** `Supporting Records` does not yet link `architecture-review.md`, and ADR option tables omit one-line introductory sentences.
- **Basis:** `technical-writing/SKILL.md` recommends introducing each table before showing it, and `architecture-contract.md` requires linking active review logs.
- **Remedy:** Link `architecture-review.md` in `Supporting Records` and add a concise one-line intro before each ADR options table.
- **Approval impact:** Blocks approval: No, because this is a minor structural polish item.
- **Verification history:** Raised in `v1` Attempt 1; fixed in `architecture.md` and `ADR-001` through `ADR-003`; verified `RESOLVED` in `v1` Attempt 2.
