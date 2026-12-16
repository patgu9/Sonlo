//! Flat, FFI-safe DTOs for the native application protocol.

use std::fmt;

use serde::{Deserialize, Serialize};
use thiserror::Error;

use sonlo_audio::devices::OutputRouteKind;
use sonlo_audio::platform::PlatformAecCapability;
use sonlo_core::types::TransportState;

/// Host operating system classification reported to native shells.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum FfiPlatform {
    MacOs,
    Other,
}

/// FFI-safe error boundary for [`crate::NativeAppEngine`] calls.
#[derive(Clone, PartialEq, Eq, Error, Serialize, Deserialize)]
pub enum FfiError {
    #[error("session is already running")]
    AlreadyRunning,
    #[error("session is not running")]
    NotRunning,
    #[error("invalid configuration: {0}")]
    InvalidConfig(String),
    #[error("runtime error: {0}")]
    Runtime(String),
    #[error("audio error: {0}")]
    Audio(String),
}

/// Flat audio input device metadata exposed over FFI.
#[derive(Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct FfiAudioDevice {
    #[serde(default)]
    pub uid_reliable: bool,
    pub uid: String,
    pub name: String,
    pub is_default: bool,
}

/// Snapshot of local physical microphones, virtual microphone status, and AEC capability.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct FfiDeviceSnapshot {
    pub platform: FfiPlatform,
    pub physical_mics: Vec<FfiAudioDevice>,
    pub virtual_mic_ready: bool,
    pub default_mic_loopback: bool,
    pub output_route: OutputRouteKind,
    pub aec_capability: PlatformAecCapability,
}

/// Native inputs for system, device, and model readiness checks.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct FfiPreflightInput {
    pub has_api_key: bool,
    pub target_lang: Option<String>,
    pub mic_permission_granted: bool,
    pub input_monitoring_ready: bool,
    pub hotkey_bound: bool,
}

/// Reports system and device issues separately from model configuration issues.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct FfiPreflightReport {
    pub is_ready: bool,
    pub system_missing: Vec<String>,
    pub model_missing: Vec<String>,
}

#[derive(Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct FfiPersonalVoiceConfig {
    pub profile_id: String,
    pub profile_version: u16,
    pub step_ms: u16,
    pub runtime_dir: Option<String>,
    pub profile_dir: Option<String>,
}

#[derive(Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct FfiVoiceProfileSummary {
    pub id: String,
    pub format_version: u16,
    pub created_at_unix: u64,
}
#[derive(Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct FfiVoiceRuntimeStatus {
    pub ready: bool,
    pub error_code: Option<String>,
    pub expected_dir: String,
    pub model_version: Option<String>,
}
#[derive(Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct FfiPersonalVoiceTaskResult {
    pub task_id: String,
    pub ok: bool,
    pub error_code: Option<String>,
    pub profile: Option<FfiVoiceProfileSummary>,
    pub preview_artifact_id: Option<String>,
    pub duration_ms: Option<u32>,
}

/// Session launch configuration passed from native shells.
///
/// API keys are passed separately as `Zeroizing<String>` to prevent accidental serialization or logging.
#[derive(Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct FfiSessionConfig {
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub personal_voice: Option<FfiPersonalVoiceConfig>,
    #[serde(default)]
    pub allow_offline_passthrough: bool,
    #[serde(default)]
    pub voice_name: Option<String>,
    pub pipeline: Option<String>,
    pub backup_pipeline: Option<String>,
    #[serde(default)]
    pub system_prompt: Option<String>,
    #[serde(default)]
    pub terms_prompt: Option<String>,
    pub provider: String,
    pub model: Option<String>,
    pub endpoint_url: Option<String>,
    pub target_lang: String,
    pub source_lang: Option<String>,
    pub input_device_uid: Option<String>,
    pub input_device: Option<String>,
    pub aec_mode: String,
    pub monitor_speakers: bool,
    pub mock_local: bool,
}

impl fmt::Debug for FfiSessionConfig {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        let redacted_endpoint = self.endpoint_url.as_ref().map(|_| "<redacted>");
        f.debug_struct("FfiSessionConfig")
            .field("allow_offline_passthrough", &self.allow_offline_passthrough)
            .field("has_personal_voice", &self.personal_voice.is_some())
            .field("has_voice", &self.voice_name.is_some())
            .field("has_backup_pipeline", &self.backup_pipeline.is_some())
            .field("has_input_device_uid", &self.input_device_uid.is_some())
            .field(
                "system_prompt",
                &self.system_prompt.as_ref().map(|_| "<redacted>"),
            )
            .field(
                "terms_prompt",
                &self.terms_prompt.as_ref().map(|_| "<redacted>"),
            )
            .field("endpoint_url", &redacted_endpoint)
            .field("monitor_speakers", &self.monitor_speakers)
            .field("mock_local", &self.mock_local)
            .finish_non_exhaustive()
    }
}

/// Local configuration adopted at startup, excluding credentials and prompts.
#[derive(Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct FfiConfirmedSession {
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub personal_voice_id: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub personal_voice_step_ms: Option<u16>,
    pub pipeline: String,
    pub model_id: String,
    pub input_device: Option<String>,
    pub monitor_speakers: bool,
    pub voice_name: Option<String>,
}

impl fmt::Debug for FfiConfirmedSession {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.debug_struct("FfiConfirmedSession")
            .field("pipeline", &self.pipeline)
            .field("monitor_speakers", &self.monitor_speakers)
            .field("has_voice", &self.voice_name.is_some())
            .finish_non_exhaustive()
    }
}

/// Observable runtime snapshot polled by native UI shells.
#[derive(Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct FfiStateSnapshot {
    pub state: TransportState,
    pub state_label: String,
    pub target_lang: String,
    pub is_running: bool,
    pub confirmed: Option<FfiConfirmedSession>,
    #[serde(default)]
    pub degraded: bool,
    pub turns_completed: usize,
}

/// Flat application lifecycle event delivered to [`crate::NativeEventSink`].
#[derive(Clone, PartialEq, Eq, Serialize, Deserialize)]
pub enum FfiAppEvent {
    PreparingVoice {
        step_ms: u16,
    },
    VoicePreparationFailed {
        code: String,
        message: String,
    },
    VoiceTurnFaulted {
        turn_gen: u64,
        reason: String,
        active_tier: u16,
        recommended_tier: Option<u16>,
    },
    VoiceWorkerFailed {
        code: String,
        message: String,
    },
    PersonalVoiceTaskResult(FfiPersonalVoiceTaskResult),
    SessionReady {
        target_lang: String,
        route: String,
        aec_status: String,
        confirmed: Option<FfiConfirmedSession>,
    },
    StateChanged {
        state: TransportState,
        state_label: String,
        target_lang: String,
    },
    LanguageChanged {
        target_lang: String,
        ready: bool,
    },
    TranscriptUpdate {
        turn_gen: u64,
        is_input: bool,
        text: String,
        language_code: Option<String>,
        finished: bool,
    },
    TurnCompleted {
        turn_gen: u64,
        turns_completed: usize,
    },
    DeviceStatusChanged {
        reason: sonlo_runtime::devices::DeviceReason,
        state: TransportState,
    },
    ScreenLockReleased {
        state: TransportState,
    },
    ConnectionStatus {
        degraded: bool,
        message: String,
    },
    Error {
        message: String,
    },
    SessionStopped {
        turns_completed: usize,
    },
}

impl fmt::Debug for FfiAppEvent {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str("FfiAppEvent(<redacted>)")
    }
}

/// Closed runtime categories for native diagnostics.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize)]
#[serde(rename_all = "snake_case")]
pub enum RuntimeCategory {
    Audio,
    Ai,
    Core,
    Io,
    Config,
}

/// Numeric session health or a typed error, independent of UI events.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize)]
#[serde(rename_all = "snake_case")]
pub enum FfiDiagnostic {
    AudioHealth {
        dropped_frames: Option<u64>,
        render_errors: Option<u64>,
        output_underruns: usize,
    },
    RuntimeError(RuntimeCategory),
}

impl FfiDiagnostic {
    /// Selects numeric capture counters and output underruns.
    pub fn audio_health(aec: &serde_json::Value, underruns: usize) -> Self {
        let stats = &aec["runtime_stats"];
        Self::AudioHealth {
            dropped_frames: stats["dropped_frames"].as_u64(),
            render_errors: stats["render_errors"].as_u64(),
            output_underruns: underruns,
        }
    }
}

impl From<&sonlo_runtime::RuntimeError> for RuntimeCategory {
    fn from(error: &sonlo_runtime::RuntimeError) -> Self {
        use sonlo_runtime::RuntimeError;
        match error {
            RuntimeError::Audio(_) => Self::Audio,
            RuntimeError::Ai(_) => Self::Ai,
            RuntimeError::Core(_) => Self::Core,
            RuntimeError::Io(_) => Self::Io,
            RuntimeError::Config(_) => Self::Config,
        }
    }
}

impl fmt::Debug for FfiError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str("FfiError(<redacted>)")
    }
}

impl fmt::Debug for FfiAudioDevice {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str("FfiAudioDevice(<redacted>)")
    }
}

impl fmt::Debug for FfiStateSnapshot {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str("FfiStateSnapshot(<redacted>)")
    }
}
