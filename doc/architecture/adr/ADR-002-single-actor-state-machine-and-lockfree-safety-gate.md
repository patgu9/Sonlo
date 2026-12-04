# ADR-002: Single-Actor State Machine and Lock-Free Safety Gate

- Status: APPROVED
- Date: 2026-12-04
- Approval: v1 | 2026-12-04 | User | Chat approval ("APPROVED")
- Supersedes: None
- Related Invariants: INV-2, INV-4, INV-6, INV-8

## Context

Push-to-talk speech translation coordinates asynchronous events from keyboard handlers, process signals, real-time CoreAudio callbacks, and WebSocket streams. Any lock contention in CoreAudio callbacks causes audible glitches. Any race between key release, screen lock (`SIGHUP`), and turn startup can leak microphone or translated audio into a meeting.

## Options Considered

The table compares the three concurrency and safety-gate options.

| Option | Core Approach | Tradeoffs and Rejection Reason |
| --- | --- | --- |
| A: Synchronous single-actor `CoreStateMachine`, packed `AtomicU64` `SafetyGate`, and lock-free callback rings | Keep transitions and transcripts inside synchronous `CoreStateMachine` returning `Vec<CoreAction>`; coordinate callers with `AtomicU64` compare-and-swap generations and keep callbacks on lock-free rings and stream atomics. | Callers must snapshot generations and dispatch returned actions, but this model eliminates real-time locks and reopen races. |
| B: Shared `Arc<Mutex<SessionState>>` read by audio callbacks and Tokio tasks | Protect transport state, gate flags, and buffers under one mutex acquired by signal handlers, async tasks, and CoreAudio callbacks. | Rejected because mutex blocking in real-time audio callbacks causes priority inversion, audio dropouts, and shutdown deadlock risk. |
| C: Separate atomic booleans (`capture_open`, `output_mode`) without generation counters | Control capture and output with independent `AtomicBool` and `AtomicU8` flags updated by callers and async tasks. | Rejected because a delayed push-to-talk task can overwrite a concurrent screen-lock or key-release close and reopen audio. |

## Decision

Adopt Option A. Own the seven canonical `TransportState` transitions and in-memory `TranscriptStore` (`clear_gen` watermarks) inside pure-Rust `CoreStateMachine`. Synchronize audio safety state across `CoreStateMachine`, `CpalAudioBackend`, and `crates/sonlo-cli/src/ptt.rs` with one packed `AtomicU64` `SafetyGate`. Forced releases (`stop_session`, `force_release_ptt`, `SIGHUP`) and `on_ptt_up` advance `safety_gen` or `capture_gen` synchronously so stale `try_open_gate` compare-and-swap calls fail atomically. Real-time CoreAudio and `cpal` callbacks access single-producer single-consumer rings and stream-local atomics (`mic_capture_active`, `flush_epoch`, `draining`) without locks or allocations.

## Consequences and Non-Goals

- **Accepted costs:** Every orchestrator (`crates/sonlo-cli/src/ptt.rs` and future shells) must dispatch `CoreAction` outputs and pass captured generations to `on_ptt_down_with_gens`. Lock handlers must call `force_release_ptt` before teardown.
- **Explicit non-goals:** Concurrent multi-writer mutation of `CoreStateMachine` or `TranscriptStore`; persisting state or transcripts across process restarts.
- **Executable guardrails:** `scripts/check-architecture.py` (`transition_to` `debug_assert!` and `SimulateScreenLock` order guards), `crates/sonlo-core/src/safety.rs` unit tests, and `crates/sonlo-core/tests/integration/` (`lifecycle_and_safety`, `transcript_stream`).

## Revisit Triggers

Reopen this ADR if a future native shell requires multi-process core hosting, durable transcript storage, or direct `SafetyGate` reads inside real-time callbacks. Reopen it also if sessions ever approach the 29-bit `capture_gen` wrap bound.
