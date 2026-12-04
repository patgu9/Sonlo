# Architecture Questions and History: Sonlo

- Architecture: [System Architecture](architecture.md)
- Current architecture version: v1

## Questions and Decisions

### AQ1

- **State:** RESOLVED
- **Applies to:** `v1` `System Boundary and Non-Goals`, `Core Modules and Dependency Direction`, and `ADR-001`.
- **Statement and Impact:** Should `architecture.md` v1 document only the implemented Phase 0 workspace, or also model unimplemented `crates/sonlo-ffi` and `apps/macos` layers? Blocks approval: Yes, because it sets the v1 module boundary and ADR scope.
- **Evidence / Tradeoffs:** `.gitignore`, `crates/sonlo-core/src/types.rs`, and `scripts/verify-licenses.sh` reserve space for `crates/sonlo-ffi` and `apps/macos`. Neither directory exists yet, and live orchestration lives in `crates/sonlo-cli/src/ptt.rs`. Option A (implemented workspace only) avoids speculative doc rot; Option B (include planned layers) locks unverified boundaries early. User selected Option A (`2026-12-04`).
- **Follow-up:** Document only the five implemented modules in `v1` and defer `crates/sonlo-ffi` and `apps/macos` to a future Architecture Delta (`ADR-001`).

### AQ2

- **State:** RESOLVED
- **Applies to:** `v1` `Shared Contracts and Integration Boundaries`, `INV-9`, and `ADR-003`.
- **Statement and Impact:** Should `sonlo-ai` in `v1` lock its contract strictly to Gemini Live, or define a multi-provider adapter boundary with a `PLANNED` invariant? Blocks approval: Yes, because it governs the external AI boundary and `INV-9`.
- **Evidence / Tradeoffs:** `crates/sonlo-ai/src/client.rs` and `crates/sonlo-ai/src/credentials.rs` already isolate keys and auth headers for `GeminiLive`, `MicrosoftSpeech`, `OpenAiRealtime`, and `CustomLiveWs`. However, `crates/sonlo-ai/src/protocol.rs` currently implements only Gemini Live JSON framing. Option A locks `v1` to Gemini Live; Option B defines the multi-provider boundary now and gates non-Gemini protocols behind a `PLANNED` invariant. User selected Option B (`2026-12-04`).
- **Follow-up:** Define `sonlo-ai` as a multi-provider adapter layer in `architecture.md`, record `INV-9` as `PLANNED (target: multi-provider-adapters)`, and capture the tradeoff in `ADR-003`.

## Baseline History

None
