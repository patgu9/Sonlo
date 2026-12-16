//! Cross-platform real-time translation session runtime (`sonlo-runtime`).
//!
//! Orchestrates `sonlo-core`, `sonlo-audio`, and `sonlo-ai` via a single-actor
//! non-interrupting dual-connection turn pipeline without any terminal or UI I/O.

#![forbid(unsafe_code)]

pub mod devices;
pub mod diagnostics;
pub mod session;
mod timing;

pub use timing::ptt_timing_enabled;

pub use diagnostics::{capture_aec_report, format_aec_status_line, speaker_echo_advisory};
pub use session::{
    run_session, run_session_with_devices, PttInputMode, RuntimeError, SessionCommand,
    SessionConfig, SessionEvent, SessionInputSource, SessionReport, SessionStartupInfo,
};

pub mod voice_stage;
pub mod xvc;
pub use session::{
    run_session_with_personal_voice, run_session_with_personal_voice_and_devices,
    run_session_with_personal_voice_and_prepare, run_session_with_voice_stage, PersonalVoiceLaunch,
};
pub use voice_stage::{VoiceError, VoiceLimits, VoiceProcessor, VoiceStage};
pub mod profile;
