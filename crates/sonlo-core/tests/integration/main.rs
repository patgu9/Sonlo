//! L1 Integration Test Suite for `sonlo-core`.
//!
//! Covers all 7 canonical transport states, 21 runtime transition edges, preflight/transaction
//! guards, atomic `SafetyGate` concurrency races (`TR19`), `PendingTurn` language commit barrier
//! (`TR21`), standby promotion vs active-turn passthrough (`TR22`), non-interrupting pipelined
//! turns (`F3-AC4`/`TR20`), and in-memory `TranscriptStore` watermark self-healing (`TR14`/`TR25`).

mod common;
mod language_barrier;
mod lifecycle_and_safety;
mod pipelined_turns;
mod preflight_and_guards;
mod reconnect_and_standby;
mod transcript_stream;
