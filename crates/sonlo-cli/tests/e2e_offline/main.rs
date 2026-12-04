//! L2 Offline End-to-End Test Suite for `sonlo-cli`.
//!
//! 100% deterministic, zero external network, zero real API keys, zero real mic hardware.
//! Runs against the compiled `sonlo-cli` binary using `--mock-local` and `tests/fixtures/tts/`.

#[path = "../common/mod.rs"]
mod common;
mod eval_metrics;
mod probes_mock;
mod ptt_signals;
mod tts_pipeline;
