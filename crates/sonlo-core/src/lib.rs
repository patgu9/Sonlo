//! Sonlo core domain library (`sonlo-core`).
//!
//! Pure Rust domain crate with zero platform audio or network dependencies.
//! Owns the single-actor state machine, lock-free `SafetyGate`,
//! `AudioBackend` / `RealtimeTranslator` traits, in-memory `TranscriptStore`,
//! BCP-47 language registry, and usage metric types.

#![forbid(unsafe_code)]

pub mod languages;
pub mod safety;
pub mod state_machine;
pub mod traits;
pub mod transcript;
pub mod types;

pub use safety::{GateOpenRejected, SafetyGate};
pub use state_machine::{
    CoreAction, CoreEvent, CoreStateMachine, ModelConfigInput, PreflightInput,
};
pub use traits::{AudioBackend, EndpointingMode, RealtimeTranslator, TranslatorEvent};
pub use transcript::{
    merge_transcription_fragment, TranscriptConsumerTracker, TranscriptDelta, TranscriptDeltaOp,
    TranscriptEntry, TranscriptEntryKind, TranscriptSnapshot, TranscriptStore,
};
pub use types::{
    AlertEvent, AlertSeverity, CommandAck, DeviceManifest, ForceReleaseReason, ModalityTokenCount,
    ModelConfigIssue, OfflineVoicePolicy, OutputGateMode, PendingTurn, ReadinessReport,
    SessionUsageMetrics, SonloError, StateSnapshot, SystemPreflightIssue, TransportState,
    WaitReason,
};
