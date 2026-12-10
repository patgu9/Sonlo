//! L1 DSP & Audio Gating Integration Suite for `sonlo-audio`.
//!
//! Covers deterministic synthetic waveforms across rolling pre-roll (`P0-5`/`TR7`/`TR23`),
//! upstream-first downlink cutoff & multi-turn FIFO queueing (`TR3`/`TR20`/`F3-AC4`),
//! raw passthrough anti-reread & PI clock-drift compensation (`TR10`/`P0-6`),
//! anti-aliased resampling, and device manifest / anti-loopback qualification (`TR11`/`TR24`/`TR27`).

mod capture_aec;
#[path = "../common/mod.rs"]
mod common;
mod cutoff_and_queue;
mod passthrough;
mod preroll_gate;
mod resampler_and_devices;
mod virtual_mic_pin;
