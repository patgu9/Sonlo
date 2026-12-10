//! Flat, FFI-safe DTOs shared across SwiftUI/AppKit (macOS) and WinUI 3 (Windows) shells.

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
    Windows,
    Other,
}

/// FFI-safe error boundary for [`crate::NativeAppEngine`] calls.
#[derive(Debug, Clone, PartialEq, Eq, Error, Serialize, Deserialize)]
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
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct FfiAudioDevice {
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

/// Separated 5+2 preflight readiness report exposed to native shells.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct FfiPreflightReport {
    pub is_ready: bool,
    pub system_missing: Vec<String>,
    pub model_missing: Vec<String>,
}

/// Session launch configuration passed from native shells.
///
/// API keys are passed separately as `Zeroizing<String>` to prevent accidental serialization or logging.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct FfiSessionConfig {
    pub provider: String,
    pub model: Option<String>,
    pub endpoint_url: Option<String>,
    pub target_lang: String,
    pub source_lang: Option<String>,
    pub input_device: Option<String>,
    pub aec_mode: String,
    pub monitor_speakers: bool,
    pub mock_local: bool,
}

/// Observable runtime snapshot polled by native UI shells.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct FfiStateSnapshot {
    pub state: TransportState,
    pub state_label: String,
    pub target_lang: String,
    pub is_running: bool,
    pub turns_completed: usize,
}

/// Flat application lifecycle event delivered to [`crate::NativeEventSink`].
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub enum FfiAppEvent {
    SessionReady {
        target_lang: String,
        route: String,
        aec_status: String,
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
