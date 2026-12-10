//! Native application FFI boundary (`sonlo-ffi`).
//!
//! Exposes a `Send + Sync` [`NativeAppEngine`] facade with flat DTOs suitable for
//! `SwiftUI`/`AppKit` (macOS) via `UniFFI` and `WinUI` 3 (Windows) via `UniFFI-cs` / C-ABI.

#![forbid(unsafe_code)]

pub mod dto;

use std::sync::{Arc, Mutex};
use std::thread::JoinHandle;

use tokio::sync::mpsc;
use zeroize::Zeroizing;

use sonlo_ai::{resolve_provider_endpoint_url, AiProviderKind, DEFAULT_LIVE_TRANSLATE_MODEL};
use sonlo_audio::capture::{AecConfig, AecMode};
use sonlo_audio::devices::{
    enumerate_cpal_input_devices, inspect_default_output_device, qualify_input_devices,
    OutputRouteKind,
};
use sonlo_audio::manifest::load_device_manifest;
use sonlo_audio::platform::current_aec_capability;
use sonlo_audio::virtual_mic::inspect_virtual_mic_driver;
use sonlo_core::languages::normalize_language_code;
use sonlo_core::state_machine::{CoreStateMachine, ModelConfigInput, PreflightInput};
use sonlo_core::types::{DeviceManifest, ModelConfigIssue, SystemPreflightIssue, TransportState};
use sonlo_runtime::{
    run_session, PttInputMode, SessionCommand, SessionConfig, SessionEvent, SessionInputSource,
};

pub use dto::{
    FfiAppEvent, FfiAudioDevice, FfiDeviceSnapshot, FfiError, FfiPlatform, FfiPreflightInput,
    FfiPreflightReport, FfiSessionConfig, FfiStateSnapshot,
};

/// Callback sink implemented by native UI hosts to receive session lifecycle events.
pub trait NativeEventSink: Send + Sync {
    /// Invoked whenever the active session emits a state, transcript, or lifecycle event.
    fn on_event(&self, event: FfiAppEvent);
}

struct ActiveSessionHandle {
    tx_cmd: mpsc::Sender<SessionCommand>,
    join: Option<JoinHandle<()>>,
}

/// Thread-safe application engine wrapping `sonlo-runtime` on a dedicated session OS thread.
pub struct NativeAppEngine {
    manifest: DeviceManifest,
    active: Mutex<Option<ActiveSessionHandle>>,
    snapshot: Arc<Mutex<FfiStateSnapshot>>,
}

impl NativeAppEngine {
    /// Initializes the native application engine and loads the platform device manifest.
    pub fn new() -> Result<Self, FfiError> {
        let manifest = load_device_manifest().map_err(|e| FfiError::Audio(e.to_string()))?;
        Ok(Self {
            manifest,
            active: Mutex::new(None),
            snapshot: Arc::new(Mutex::new(FfiStateSnapshot {
                state: TransportState::Disconnected,
                state_label: TransportState::Disconnected.canonical_label().to_string(),
                target_lang: String::new(),
                is_running: false,
                turns_completed: 0,
            })),
        })
    }

    /// Reports the current host operating system.
    pub fn current_platform(&self) -> FfiPlatform {
        #[cfg(target_os = "macos")]
        {
            FfiPlatform::MacOs
        }
        #[cfg(target_os = "windows")]
        {
            FfiPlatform::Windows
        }
        #[cfg(not(any(target_os = "macos", target_os = "windows")))]
        {
            FfiPlatform::Other
        }
    }

    /// Enumerates local physical microphones, virtual microphone status, and AEC capability.
    pub fn inspect_devices(&self) -> Result<FfiDeviceSnapshot, FfiError> {
        let raw = enumerate_cpal_input_devices();
        let qualified = qualify_input_devices(&raw, &self.manifest);
        let inspection = inspect_virtual_mic_driver(&self.manifest);
        let output_route =
            inspect_default_output_device().map_or(OutputRouteKind::Unknown, |dev| dev.route_kind);

        Ok(FfiDeviceSnapshot {
            platform: self.current_platform(),
            physical_mics: qualified
                .physical_mics
                .into_iter()
                .map(|d| FfiAudioDevice {
                    uid: d.uid,
                    name: d.name,
                    is_default: d.is_default_input,
                })
                .collect(),
            virtual_mic_ready: inspection.tr24_isolation_passed,
            default_mic_loopback: qualified.default_input_error.is_some(),
            output_route,
            aec_capability: current_aec_capability(),
        })
    }

    /// Evaluates the 5 system/device preflight checks and 2 model config checks.
    pub fn evaluate_preflight(
        &self,
        input: &FfiPreflightInput,
    ) -> Result<FfiPreflightReport, FfiError> {
        let devices = self.inspect_devices()?;
        let pf = PreflightInput {
            mic_permission_granted: input.mic_permission_granted,
            input_monitoring_ready: input.input_monitoring_ready,
            virtual_mic_ready: devices.virtual_mic_ready,
            physical_mic_valid: !devices.physical_mics.is_empty(),
            physical_mic_count: devices.physical_mics.len(),
            default_mic_loopback: devices.default_mic_loopback,
            hotkey_bound: input.hotkey_bound,
        };
        let model_cfg = ModelConfigInput {
            has_api_key: input.has_api_key,
            target_language: input.target_lang.clone(),
        };
        let readiness = CoreStateMachine::new().evaluate_readiness(&pf, &model_cfg);

        let system_missing = readiness
            .system_missing
            .iter()
            .map(|issue| match issue {
                SystemPreflightIssue::MicPermissionMissing => "mic_permission_missing".to_string(),
                SystemPreflightIssue::InputMonitoringNotReady => {
                    "input_monitoring_not_ready".to_string()
                }
                SystemPreflightIssue::VirtualMicNotReady => "virtual_mic_not_ready".to_string(),
                SystemPreflightIssue::NoValidPhysicalMic => "no_valid_physical_mic".to_string(),
                SystemPreflightIssue::DefaultMicLoopback => "default_mic_loopback".to_string(),
                SystemPreflightIssue::HotkeyUnbound => "hotkey_unbound".to_string(),
            })
            .collect();

        let model_missing = readiness
            .model_missing
            .iter()
            .map(|issue| match issue {
                ModelConfigIssue::ApiKeyMissing => "api_key_missing".to_string(),
                ModelConfigIssue::TargetLanguageMissingOrUnsupported(code) => match code {
                    Some(c) => format!("target_language_unsupported:{c}"),
                    None => "target_language_missing".to_string(),
                },
            })
            .collect();

        Ok(FfiPreflightReport {
            is_ready: readiness.is_ready(),
            system_missing,
            model_missing,
        })
    }

    /// Starts a real-time translation session on a dedicated OS thread with a single-threaded Tokio runtime.
    pub fn start_session(
        &self,
        config: FfiSessionConfig,
        api_key: Zeroizing<String>,
        sink: Arc<dyn NativeEventSink>,
    ) -> Result<(), FfiError> {
        let provider = AiProviderKind::parse(&config.provider)
            .map_err(|e| FfiError::InvalidConfig(e.to_string()))?;
        let aec_mode =
            AecMode::parse(&config.aec_mode).map_err(|e| FfiError::InvalidConfig(e.to_string()))?;
        let normalized_lang = normalize_language_code(&config.target_lang)
            .ok_or_else(|| {
                FfiError::InvalidConfig(format!(
                    "unsupported target language: {}",
                    config.target_lang
                ))
            })?
            .to_string();
        if !config.mock_local && api_key.trim().is_empty() {
            return Err(FfiError::InvalidConfig(
                "API key must not be empty".to_string(),
            ));
        }

        let endpoint_url =
            resolve_provider_endpoint_url(provider, config.endpoint_url.as_deref(), None)
                .map_err(|e| FfiError::InvalidConfig(e.to_string()))?;

        let aec_config = AecConfig {
            mode: aec_mode,
            ..AecConfig::default()
        };
        let input_source = if config.mock_local {
            SessionInputSource::SyntheticMockVoice
        } else {
            SessionInputSource::PhysicalMic {
                device_filter: config.input_device,
                aec_config,
            }
        };

        let session_cfg = SessionConfig {
            provider,
            model_id: config
                .model
                .unwrap_or_else(|| DEFAULT_LIVE_TRANSLATE_MODEL.to_string()),
            endpoint_url,
            api_key,
            credential_source: if config.mock_local {
                "local-mock".to_string()
            } else {
                "ffi".to_string()
            },
            target_lang: normalized_lang.clone(),
            source_lang: config.source_lang,
            input_source,
            aec_config,
            dump_audio_dir: None,
            mock_local: config.mock_local,
            monitor_speakers: config.monitor_speakers,
            mode: PttInputMode::Hold,
            hold_timeout_ms: 550,
            auto_exit_after_turns: None,
        };

        let mut active_guard = self
            .active
            .lock()
            .map_err(|_| FfiError::Runtime("engine session lock poisoned".into()))?;
        if let Some(existing) = active_guard.as_mut() {
            if !existing.tx_cmd.is_closed() {
                return Err(FfiError::AlreadyRunning);
            }
            if let Some(handle) = existing.join.take() {
                let _ = handle.join();
            }
            *active_guard = None;
        }

        let (tx_cmd, rx_cmd) = mpsc::channel::<SessionCommand>(128);
        if let Ok(mut snap) = self.snapshot.lock() {
            snap.state = TransportState::Connecting;
            snap.state_label = TransportState::Connecting.canonical_label().to_string();
            snap.target_lang = normalized_lang;
            snap.is_running = true;
            snap.turns_completed = 0;
        }

        let snapshot_ref = Arc::clone(&self.snapshot);
        let join = std::thread::Builder::new()
            .name("sonlo-ffi-session".into())
            .spawn(move || {
                let rt = match tokio::runtime::Builder::new_current_thread()
                    .enable_all()
                    .build()
                {
                    Ok(rt) => rt,
                    Err(err) => {
                        let turns = update_stopped_snapshot(&snapshot_ref, None);
                        sink.on_event(FfiAppEvent::Error {
                            message: format!("failed to initialize session runtime: {err}"),
                        });
                        sink.on_event(FfiAppEvent::SessionStopped {
                            turns_completed: turns,
                        });
                        return;
                    }
                };

                let result = rt.block_on(run_session(session_cfg, rx_cmd, |ev| {
                    forward_runtime_event(ev, &snapshot_ref, sink.as_ref());
                }));

                match result {
                    Ok(report) => {
                        let _ =
                            update_stopped_snapshot(&snapshot_ref, Some(report.turns_completed));
                    }
                    Err(err) => {
                        let turns = update_stopped_snapshot(&snapshot_ref, None);
                        sink.on_event(FfiAppEvent::Error {
                            message: err.to_string(),
                        });
                        sink.on_event(FfiAppEvent::SessionStopped {
                            turns_completed: turns,
                        });
                    }
                }
            })
            .map_err(|e| FfiError::Runtime(format!("failed to spawn session thread: {e}")))?;

        *active_guard = Some(ActiveSessionHandle {
            tx_cmd,
            join: Some(join),
        });
        drop(active_guard);
        Ok(())
    }

    fn send_command(&self, cmd: SessionCommand) -> Result<(), FfiError> {
        let active_guard = self
            .active
            .lock()
            .map_err(|_| FfiError::Runtime("engine session lock poisoned".into()))?;
        let Some(handle) = active_guard.as_ref() else {
            return Err(FfiError::NotRunning);
        };
        match handle.tx_cmd.try_send(cmd) {
            Ok(()) => Ok(()),
            Err(mpsc::error::TrySendError::Closed(_)) => Err(FfiError::NotRunning),
            Err(mpsc::error::TrySendError::Full(_)) => {
                Err(FfiError::Runtime("command queue is full".into()))
            }
        }
    }

    /// Signals push-to-talk key down to the active session.
    pub fn ptt_down(&self) -> Result<(), FfiError> {
        self.send_command(SessionCommand::PttDown)
    }

    /// Signals push-to-talk key up to the active session.
    pub fn ptt_up(&self) -> Result<(), FfiError> {
        self.send_command(SessionCommand::PttUp)
    }

    /// Requests a dynamic target language switch on the active session.
    pub fn set_target_language(&self, lang: &str) -> Result<(), FfiError> {
        let normalized = normalize_language_code(lang)
            .ok_or_else(|| FfiError::InvalidConfig(format!("unsupported target language: {lang}")))?
            .to_string();
        self.send_command(SessionCommand::SetTargetLanguage(normalized))
    }

    /// Triggers a safety-priority screen-lock forced release on the active session.
    pub fn on_screen_lock(&self) -> Result<(), FfiError> {
        self.send_command(SessionCommand::ScreenLock)
    }

    /// Gracefully stops the active session and joins its dedicated OS thread.
    pub fn stop_session(&self) -> Result<(), FfiError> {
        let mut active_guard = self
            .active
            .lock()
            .map_err(|_| FfiError::Runtime("engine session lock poisoned".into()))?;
        let Some(mut handle) = active_guard.take() else {
            return Err(FfiError::NotRunning);
        };
        drop(active_guard);

        let _ = handle.tx_cmd.try_send(SessionCommand::Stop);
        drop(handle.tx_cmd);
        if let Some(join) = handle.join.take() {
            let _ = join.join();
        }
        let _ = update_stopped_snapshot(&self.snapshot, None);
        Ok(())
    }

    /// Returns a point-in-time snapshot of observable session state.
    pub fn state_snapshot(&self) -> FfiStateSnapshot {
        self.snapshot.lock().map_or_else(
            |_| FfiStateSnapshot {
                state: TransportState::Disconnected,
                state_label: TransportState::Disconnected.canonical_label().to_string(),
                target_lang: String::new(),
                is_running: false,
                turns_completed: 0,
            },
            |guard| guard.clone(),
        )
    }
}

impl Drop for NativeAppEngine {
    fn drop(&mut self) {
        if let Ok(mut guard) = self.active.lock() {
            if let Some(mut handle) = guard.take() {
                let _ = handle.tx_cmd.try_send(SessionCommand::Stop);
                drop(handle.tx_cmd);
                if let Some(join) = handle.join.take() {
                    let _ = join.join();
                }
            }
        }
    }
}

fn update_stopped_snapshot(
    snapshot: &Mutex<FfiStateSnapshot>,
    turns_completed: Option<usize>,
) -> usize {
    if let Ok(mut snap) = snapshot.lock() {
        snap.state = TransportState::Disconnected;
        snap.state_label = TransportState::Disconnected.canonical_label().to_string();
        snap.is_running = false;
        if let Some(turns) = turns_completed {
            snap.turns_completed = turns;
        }
        snap.turns_completed
    } else {
        turns_completed.unwrap_or(0)
    }
}

fn emit_state_changed(
    snapshot: &Mutex<FfiStateSnapshot>,
    sink: &dyn NativeEventSink,
    state: TransportState,
    target_lang_override: Option<&str>,
    turns_override: Option<usize>,
) {
    let (target_lang, state_label) = if let Ok(mut snap) = snapshot.lock() {
        snap.state = state;
        snap.state_label = state.canonical_label().to_string();
        if let Some(lang) = target_lang_override {
            snap.target_lang = lang.to_string();
        }
        if let Some(turns) = turns_override {
            snap.turns_completed = turns;
        }
        (snap.target_lang.clone(), snap.state_label.clone())
    } else {
        (
            target_lang_override.unwrap_or_default().to_string(),
            state.canonical_label().to_string(),
        )
    };
    sink.on_event(FfiAppEvent::StateChanged {
        state,
        state_label,
        target_lang,
    });
}

fn forward_runtime_event(
    event: SessionEvent,
    snapshot: &Mutex<FfiStateSnapshot>,
    sink: &dyn NativeEventSink,
) {
    match event {
        SessionEvent::StartupReady(info) => {
            if let Ok(mut snap) = snapshot.lock() {
                snap.state = info.initial_state;
                snap.state_label = info.initial_state.canonical_label().to_string();
                snap.target_lang.clone_from(&info.target_lang);
                snap.is_running = true;
            }
            sink.on_event(FfiAppEvent::SessionReady {
                target_lang: info.target_lang.clone(),
                route: info.route,
                aec_status: info.aec_status,
            });
            emit_state_changed(
                snapshot,
                sink,
                info.initial_state,
                Some(&info.target_lang),
                None,
            );
        }
        SessionEvent::StateChanged {
            state, target_lang, ..
        } => {
            emit_state_changed(snapshot, sink, state, Some(&target_lang), None);
        }
        SessionEvent::LanguageSwitching { target_lang, .. } => {
            sink.on_event(FfiAppEvent::LanguageChanged {
                target_lang,
                ready: false,
            });
        }
        SessionEvent::LanguageReady { target_lang, state } => {
            sink.on_event(FfiAppEvent::LanguageChanged {
                target_lang: target_lang.clone(),
                ready: true,
            });
            emit_state_changed(snapshot, sink, state, Some(&target_lang), None);
        }
        SessionEvent::LanguageSwitchRejected { reason, .. }
        | SessionEvent::PttStartRejected { reason } => {
            sink.on_event(FfiAppEvent::Error { message: reason });
        }
        SessionEvent::TranscriptUpdate {
            turn_gen,
            is_input,
            text,
            language_code,
            finished,
        } => {
            sink.on_event(FfiAppEvent::TranscriptUpdate {
                turn_gen,
                is_input,
                text,
                language_code,
                finished,
            });
        }
        SessionEvent::TurnDraining { state, .. }
        | SessionEvent::SilentDiscard { state }
        | SessionEvent::PassthroughReleased { state } => {
            emit_state_changed(snapshot, sink, state, None, None);
        }
        SessionEvent::TurnCompleted {
            turn_gen,
            turns_completed,
            state,
        } => {
            emit_state_changed(snapshot, sink, state, None, Some(turns_completed));
            sink.on_event(FfiAppEvent::TurnCompleted {
                turn_gen,
                turns_completed,
            });
        }
        SessionEvent::ConnectionDegraded { state, reason, .. } => {
            emit_state_changed(snapshot, sink, state, None, None);
            sink.on_event(FfiAppEvent::ConnectionStatus {
                degraded: true,
                message: reason,
            });
        }
        SessionEvent::ConnectionRecovered { state } => {
            emit_state_changed(snapshot, sink, state, None, None);
            sink.on_event(FfiAppEvent::ConnectionStatus {
                degraded: false,
                message: "reconnected".to_string(),
            });
        }
        SessionEvent::ScreenLockForcedRelease { state } => {
            emit_state_changed(snapshot, sink, state, None, None);
            sink.on_event(FfiAppEvent::ScreenLockReleased { state });
        }
        SessionEvent::SessionStopped {
            turns_completed, ..
        } => {
            let _ = update_stopped_snapshot(snapshot, Some(turns_completed));
            sink.on_event(FfiAppEvent::SessionStopped { turns_completed });
        }
        SessionEvent::InputModeChanged { .. }
        | SessionEvent::FirstAudioLatency { .. }
        | SessionEvent::QueuedTurnUnblocked { .. }
        | SessionEvent::BackgroundTurnCompleted { .. }
        | SessionEvent::DrainingTurnDisconnected { .. }
        | SessionEvent::IdleRefreshStarted
        | SessionEvent::Stopping
        | SessionEvent::Notice { .. } => {}
    }
}
