//! Flat, FFI-safe DTOs shared across `SwiftUI`/`AppKit` (macOS) and `WinUI` 3 (Windows) shells.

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

/// Session launch configuration passed from native shells.
///
/// API keys are passed separately as `Zeroizing<String>` to prevent accidental serialization or logging.
#[derive(Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct FfiSessionConfig {
    #[serde(default)]
    pub voice_name: Option<String>,
    pub pipeline: Option<String>,
    #[serde(default)]
    pub system_prompt: Option<String>,
    #[serde(default)]
    pub terms_prompt: Option<String>,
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

impl fmt::Debug for FfiSessionConfig {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        let redacted_endpoint = self.endpoint_url.as_ref().map(|_| "<redacted>");
        f.debug_struct("FfiSessionConfig")
            .field("has_voice", &self.voice_name.is_some())
            .field("pipeline", &self.pipeline)
            .field(
                "system_prompt",
                &self.system_prompt.as_ref().map(|_| "<redacted>"),
            )
            .field(
                "terms_prompt",
                &self.terms_prompt.as_ref().map(|_| "<redacted>"),
            )
            .field("provider", &self.provider)
            .field("model", &self.model)
            .field("endpoint_url", &redacted_endpoint)
            .field("target_lang", &self.target_lang)
            .field("source_lang", &self.source_lang)
            .field("input_device", &self.input_device)
            .field("aec_mode", &self.aec_mode)
            .field("monitor_speakers", &self.monitor_speakers)
            .field("mock_local", &self.mock_local)
            .finish()
    }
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
#[derive(Clone, PartialEq, Eq, Serialize, Deserialize)]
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

impl fmt::Debug for FfiAppEvent {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Self::SessionReady {
                target_lang,
                route,
                aec_status,
            } => f
                .debug_struct("SessionReady")
                .field("target_lang", target_lang)
                .field("route", route)
                .field("aec_status", aec_status)
                .finish(),
            Self::StateChanged {
                state,
                state_label,
                target_lang,
            } => f
                .debug_struct("StateChanged")
                .field("state", state)
                .field("state_label", state_label)
                .field("target_lang", target_lang)
                .finish(),
            Self::LanguageChanged { target_lang, ready } => f
                .debug_struct("LanguageChanged")
                .field("target_lang", target_lang)
                .field("ready", ready)
                .finish(),
            Self::TranscriptUpdate {
                turn_gen,
                is_input,
                text,
                language_code,
                finished,
            } => f
                .debug_struct("TranscriptUpdate")
                .field("turn_gen", turn_gen)
                .field("is_input", is_input)
                .field("text", &format_args!("<redacted len={}>", text.len()))
                .field("language_code", language_code)
                .field("finished", finished)
                .finish(),
            Self::TurnCompleted {
                turn_gen,
                turns_completed,
            } => f
                .debug_struct("TurnCompleted")
                .field("turn_gen", turn_gen)
                .field("turns_completed", turns_completed)
                .finish(),
            Self::ScreenLockReleased { state } => f
                .debug_struct("ScreenLockReleased")
                .field("state", state)
                .finish(),
            Self::ConnectionStatus { degraded, message } => f
                .debug_struct("ConnectionStatus")
                .field("degraded", degraded)
                .field("message", message)
                .finish(),
            Self::Error { message } => f.debug_struct("Error").field("message", message).finish(),
            Self::SessionStopped { turns_completed } => f
                .debug_struct("SessionStopped")
                .field("turns_completed", turns_completed)
                .finish(),
        }
    }
}
