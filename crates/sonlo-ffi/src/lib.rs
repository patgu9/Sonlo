//! Native application FFI boundary (`sonlo-ffi`).
//!
//! Exposes a `Send + Sync` [`NativeAppEngine`] facade with flat DTOs suitable for
//! SwiftUI/AppKit (macOS) via UniFFI and WinUI 3 (Windows) via UniFFI-cs / C-ABI.

#![forbid(unsafe_code)]

pub mod dto;

use std::sync::Arc;

use zeroize::Zeroizing;

use sonlo_core::types::TransportState;

pub use dto::{
    FfiAppEvent, FfiAudioDevice, FfiDeviceSnapshot, FfiError, FfiPlatform, FfiPreflightReport,
    FfiSessionConfig, FfiStateSnapshot,
};

/// Callback sink implemented by native UI hosts to receive session lifecycle events.
pub trait NativeEventSink: Send + Sync {
    /// Invoked whenever the active session emits a state, transcript, or lifecycle event.
    fn on_event(&self, event: FfiAppEvent);
}

/// Thread-safe application engine wrapping `sonlo-runtime` on a dedicated session OS thread.
pub struct NativeAppEngine;

impl NativeAppEngine {
    /// Initializes the native application engine and loads the platform device manifest.
    pub fn new() -> Result<Self, FfiError> {
        Ok(Self)
    }

    /// Reports the current host operating system.
    pub fn current_platform(&self) -> FfiPlatform {
        FfiPlatform::Other
    }

    /// Enumerates local physical microphones, virtual microphone status, and AEC capability.
    pub fn inspect_devices(&self) -> Result<FfiDeviceSnapshot, FfiError> {
        Err(FfiError::Runtime("not yet implemented".into()))
    }

    /// Evaluates the 5 system/device preflight checks and 2 model config checks.
    pub fn evaluate_preflight(
        &self,
        _has_api_key: bool,
        _target_lang: Option<&str>,
        _mic_permission_granted: bool,
        _input_monitoring_ready: bool,
        _hotkey_bound: bool,
    ) -> Result<FfiPreflightReport, FfiError> {
        Err(FfiError::Runtime("not yet implemented".into()))
    }

    /// Starts a real-time translation session on a dedicated OS thread with a single-threaded Tokio runtime.
    pub fn start_session(
        &self,
        _config: FfiSessionConfig,
        _api_key: Zeroizing<String>,
        _sink: Arc<dyn NativeEventSink>,
    ) -> Result<(), FfiError> {
        Err(FfiError::Runtime("not yet implemented".into()))
    }

    /// Signals push-to-talk key down to the active session.
    pub fn ptt_down(&self) -> Result<(), FfiError> {
        Err(FfiError::NotRunning)
    }

    /// Signals push-to-talk key up to the active session.
    pub fn ptt_up(&self) -> Result<(), FfiError> {
        Err(FfiError::NotRunning)
    }

    /// Requests a dynamic target language switch on the active session.
    pub fn set_target_language(&self, _lang: &str) -> Result<(), FfiError> {
        Err(FfiError::NotRunning)
    }

    /// Triggers a safety-priority screen-lock forced release on the active session.
    pub fn on_screen_lock(&self) -> Result<(), FfiError> {
        Err(FfiError::NotRunning)
    }

    /// Gracefully stops the active session and joins its dedicated OS thread.
    pub fn stop_session(&self) -> Result<(), FfiError> {
        Err(FfiError::NotRunning)
    }

    /// Returns a point-in-time snapshot of observable session state.
    pub fn state_snapshot(&self) -> FfiStateSnapshot {
        FfiStateSnapshot {
            state: TransportState::Disconnected,
            state_label: TransportState::Disconnected.canonical_label().to_string(),
            target_lang: String::new(),
            is_running: false,
            turns_completed: 0,
        }
    }
}

impl Drop for NativeAppEngine {
    fn drop(&mut self) {}
}
