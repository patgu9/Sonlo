//! L1 Integration Test Suite for `sonlo-core`.
//!
//! Covers readiness, transport transitions, concurrent releases, language changes,
//! standby promotion, overlapping turns, and transcript recovery after a clear.

mod common;
mod language_barrier;
mod lifecycle_and_safety;
mod pipelined_turns;
mod preflight_and_guards;
mod reconnect_and_standby;
mod transcript_stream;
