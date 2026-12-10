//! Cross-platform real-time translation session runtime (`sonlo-runtime`).
//!
//! Orchestrates `sonlo-core`, `sonlo-audio`, and `sonlo-ai` via a single-actor
//! non-interrupting dual-connection turn pipeline without any terminal or UI I/O.

#![forbid(unsafe_code)]

pub mod diagnostics;
pub mod session;

pub use diagnostics::{capture_aec_report, format_aec_status_line, speaker_echo_advisory};
pub use session::{
    run_session, PttInputMode, RuntimeError, SessionCommand, SessionConfig, SessionEvent,
    SessionInputSource, SessionReport, SessionStartupInfo,
};
