# ADR-003: Multi-Provider Live WebSocket Layer and Pipelined Turn Isolation

- Status: APPROVED
- Date: 2026-12-04
- Approval: v1 | 2026-12-04 | User | Chat approval ("APPROVED")
- Supersedes: None
- Related Invariants: INV-7, INV-8, INV-9

## Context

Live meeting translation faces three operational hazards:

- WebSocket sessions expire with `goAway` notices.
- Speakers start a new turn before the previous turn's translated tail finishes playing.
- Mid-turn network drops cannot leave the speaker muted mid-sentence.

Sonlo also isolates credentials across `GeminiLive`, `MicrosoftSpeech`, `OpenAiRealtime`, and `CustomLiveWs` without sharing keys across backends (`AQ2`).

## Options Considered

The table compares the three live translation transport and turn-isolation options.

| Option | Core Approach | Tradeoffs and Rejection Reason |
| --- | --- | --- |
| A: Multi-provider `RealtimeTranslator` layer, single standby prewarm, pipelined tail drain, and passthrough fallback | Isolate keys per `AiProviderKind` and run Gemini Live (`BidiGenerateContent`) with planned non-Gemini adapters. Prewarm one standby, drain detached tails in order, and fall back to `PassthroughLive`. | Adds connection-pool orchestration in `crates/sonlo-cli/src/ptt.rs`, but prevents clipped tails, cross-turn bleed, and mid-sentence blackouts. |
| B: Single persistent Gemini-only WebSocket with hard barge-in abort on new key press | Reuse one WebSocket across turns, discard Turn N audio when Turn N+1 starts, and share one global API key. | Rejected because barge-in clips translated endings during fast turns, global keys break provider isolation, and drops leave speakers silent. |
| C: Stateless REST batch pipeline for speech-to-text, translation, and text-to-speech | Upload each utterance after push-to-talk release to separate transcription, translation, and speech-synthesis HTTP APIs. | Rejected because batch turnaround adds multi-second latency and forfeits real-time original voiceprint preservation. |

## Decision

Adopt Option A. Define `sonlo-ai` as a multi-provider adapter layer behind `sonlo-core::traits::RealtimeTranslator`. Enforce per-provider `Zeroizing<String>` credential isolation and `wss://` or loopback `ws://` endpoints. Keep Gemini Live (`BidiGenerateContent`, omitting `speechConfig`) and compatible `CustomLiveWs` active in v1. Require isolated wire adapters and mock contract tests before opening live sessions on `MicrosoftSpeech` or `OpenAiRealtime` (`INV-9`). Combine single-standby `CandidateManager` prewarming with non-interrupting `DetachTailForDrain` ordered playback and `PassthroughIdle` / `PassthroughLive` disconnect fallback.

## Consequences and Non-Goals

- **Accepted costs:** Overlapping turns hold a detached draining connection beside the active connection until tail convergence or timeout. Non-Gemini providers stay gated behind `INV-9` until their protocol adapters land.
- **Explicit non-goals:** Simultaneous multi-provider failover within one session; synthetic voice selection (`speechConfig`); sharing legacy `SONLO_AI_API_KEY` across providers.
- **Executable guardrails:** `scripts/check-architecture.py` (`speechConfig` and `api_key: String` bans), `crates/sonlo-ai/tests/integration/` (`provider_credentials`, `handshake_and_protocol`, `heartbeat_and_standby`, `streaming_and_invalidation`), `crates/sonlo-core/tests/integration/` (`pipelined_turns`, `reconnect_and_standby`), and `crates/sonlo-cli/tests/e2e_offline/probes_mock.rs`.

## Revisit Triggers

Reopen this ADR when adding `MicrosoftSpeech` or `OpenAiRealtime` wire framing (`INV-9`). Reopen it also if upstream live APIs add clean server-side multi-turn isolation or forbid short-lived draining connections.
