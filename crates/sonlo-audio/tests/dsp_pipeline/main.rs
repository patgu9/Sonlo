//! Synthetic tests for speech gating, playback cutoff, FIFO turn ordering, raw passthrough,
//! clock drift correction, resampling, and device loopback protection.

mod capture_aec;
#[path = "../common/mod.rs"]
mod common;
mod cutoff_and_queue;
mod passthrough;
mod preroll_gate;
mod resampler_and_devices;
mod virtual_mic_pin;
