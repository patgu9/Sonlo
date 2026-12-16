//! Native application FFI boundary (`sonlo-ffi`).
//!
//! Exposes a `Send + Sync` native engine and flat DTOs to the macOS shell
//! through the bundled sonlo-engine JSON Lines helper.

#![forbid(unsafe_code)]

pub mod dto;
pub mod voice_operations;
use sonlo_runtime::{run_session_with_personal_voice, voice_stage::TurnFault, xvc::WorkerFault};
use voice_operations::{personal_launch, session_lease};

use std::sync::{Arc, Mutex};
use std::thread::{JoinHandle, ThreadId};

use tokio::sync::mpsc;
use zeroize::Zeroizing;

use sonlo_ai::{resolve_provider_endpoint_url, AiProviderKind, TranslationPipeline};
use sonlo_audio::capture::{AecConfig, AecMode, MicSelector};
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

pub struct StartSecrets {
    pub api_key: Zeroizing<String>,
    pub profile_key: Option<sonlo_runtime::profile::ProfileKey>,
}

impl std::fmt::Debug for StartSecrets {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("StartSecrets")
            .field("api_key", &"<redacted>")
            .field("profile_key", &"<redacted>")
            .finish()
    }
}

pub use dto::{
    FfiAppEvent, FfiAudioDevice, FfiConfirmedSession, FfiDeviceSnapshot, FfiDiagnostic, FfiError,
    FfiPersonalVoiceConfig, FfiPersonalVoiceTaskResult, FfiPlatform, FfiPreflightInput,
    FfiPreflightReport, FfiSessionConfig, FfiStateSnapshot, FfiVoiceProfileSummary,
    FfiVoiceRuntimeStatus, RuntimeCategory,
};

/// Callback sink implemented by native UI hosts to receive session lifecycle events.
///
/// # Threading and Re-entrancy Contract
///
/// [`NativeEventSink::on_event`] executes synchronously on the dedicated `sonlo-ffi` session OS
/// thread. Native UI hosts should dispatch UI updates asynchronously onto the main/UI thread and
/// must avoid synchronously blocking on the main thread while another caller on the main thread
/// may be waiting inside [`NativeAppEngine::stop_session`]. Re-entrant calls into
/// [`NativeAppEngine::stop_session`] from inside `on_event` are non-blocking and safe (they signal
/// stop without self-joining). On natural session exit or startup error, the engine clears the
/// active session slot and updates [`NativeAppEngine::state_snapshot`] to `is_running == false`
/// before delivering the final [`FfiAppEvent::Error`] / [`FfiAppEvent::SessionStopped`] events.
pub trait NativeEventSink: Send + Sync {
    /// Invoked whenever the active session emits a state, transcript, or lifecycle event.
    fn on_event(&self, event: FfiAppEvent);

    /// Receives aggregate diagnostics on the session thread.
    fn on_diagnostic(&self, _diagnostic: FfiDiagnostic) {}

    /// Reports a started turn even if it never produces a transcript.
    fn on_turn_started(&self, _turn_gen: u64) {}

    /// Preserves the error event for sinks without a request protocol.
    fn on_language_rejected(&self, _busy: bool, reason: String) {
        self.on_event(FfiAppEvent::Error { message: reason });
    }
}

enum SessionSlot {
    Idle,
    Running {
        session_id: u64,
        tx_cmd: mpsc::Sender<SessionCommand>,
        thread_id: ThreadId,
        join: Option<JoinHandle<()>>,
    },
    Stopping {
        session_id: u64,
        self_stopping: bool,
    },
}

struct EngineSlotState {
    next_session_id: u64,
    slot: SessionSlot,
}

struct TrackedSnapshot {
    session_id: u64,
    snapshot: FfiStateSnapshot,
}

struct StoppingSlotGuard<'a> {
    active: &'a Mutex<EngineSlotState>,
    snapshot: &'a Mutex<TrackedSnapshot>,
    session_id: u64,
}

impl Drop for StoppingSlotGuard<'_> {
    fn drop(&mut self) {
        if let Ok(mut guard) = self.active.lock() {
            if matches!(
                guard.slot,
                SessionSlot::Stopping {
                    session_id,
                    self_stopping: false,
                } if session_id == self.session_id
            ) {
                guard.slot = SessionSlot::Idle;
            }
        }
        let _ = update_stopped_snapshot(self.snapshot, self.session_id, None);
    }
}

struct SessionThreadExitGuard {
    active: Arc<Mutex<EngineSlotState>>,
    snapshot: Arc<Mutex<TrackedSnapshot>>,
    session_id: u64,
}

impl Drop for SessionThreadExitGuard {
    fn drop(&mut self) {
        let _ = finalize_session_exit(&self.active, &self.snapshot, self.session_id, None);
    }
}

/// Thread-safe application engine wrapping `sonlo-runtime` on a dedicated session OS thread.
pub struct NativeAppEngine {
    manifest: DeviceManifest,
    active: Arc<Mutex<EngineSlotState>>,
    snapshot: Arc<Mutex<TrackedSnapshot>>,
}

impl NativeAppEngine {
    /// Initializes the native application engine and loads the platform device manifest.
    pub fn new() -> Result<Self, FfiError> {
        let manifest = load_device_manifest().map_err(|e| FfiError::Audio(e.to_string()))?;
        Ok(Self {
            manifest,
            active: Arc::new(Mutex::new(EngineSlotState {
                next_session_id: 1,
                slot: SessionSlot::Idle,
            })),
            snapshot: Arc::new(Mutex::new(TrackedSnapshot {
                session_id: 0,
                snapshot: FfiStateSnapshot {
                    state: TransportState::Disconnected,
                    state_label: TransportState::Disconnected.canonical_label().to_string(),
                    target_lang: String::new(),
                    is_running: false,
                    turns_completed: 0,
                    confirmed: None,
                    degraded: false,
                },
            })),
        })
    }

    /// Reports the current host operating system.
    pub fn current_platform(&self) -> FfiPlatform {
        #[cfg(target_os = "macos")]
        {
            FfiPlatform::MacOs
        }
        #[cfg(not(target_os = "macos"))]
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
                .iter()
                .map(|d| FfiAudioDevice {
                    uid_reliable: qualified.uid_reliable(&d.uid),
                    uid: d.uid.clone(),
                    name: d.name.clone(),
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
        self.start_session_with_secrets(
            config,
            StartSecrets {
                api_key,
                profile_key: None,
            },
            sink,
        )
    }

    pub fn start_session_with_secrets(
        &self,
        config: FfiSessionConfig,
        secrets: StartSecrets,
        sink: Arc<dyn NativeEventSink>,
    ) -> Result<(), FfiError> {
        let StartSecrets {
            api_key,
            profile_key,
        } = secrets;
        let selector = config.mic_selector()?;
        let provider = AiProviderKind::parse(&config.provider)
            .map_err(|e| FfiError::InvalidConfig(e.to_string()))?;
        let voice_name = config
            .voice_name
            .as_deref()
            .map(|name| {
                sonlo_ai::GeminiVoice::new(name)
                    .ok_or_else(|| FfiError::InvalidConfig("invalid prebuilt voice name".into()))
            })
            .transpose()?;
        let pipeline = config
            .pipeline
            .as_deref()
            .map(str::trim)
            .filter(|name| !name.is_empty())
            .map(TranslationPipeline::parse)
            .transpose()
            .map_err(|e| FfiError::InvalidConfig(e.to_string()))?
            .unwrap_or_default();
        let backup_pipeline = config
            .backup_pipeline
            .as_deref()
            .map(|name| {
                let backup = TranslationPipeline::parse(name)
                    .map_err(|_| FfiError::InvalidConfig("invalid backup pipeline".into()))?;
                if provider != AiProviderKind::GeminiLive
                    || backup == pipeline
                    || name != backup.as_str()
                {
                    return Err(FfiError::InvalidConfig(
                        "expected a different Gemini backup pipeline".into(),
                    ));
                }
                Ok(backup)
            })
            .transpose()?;
        let launch = if let Some(pv) = &config.personal_voice {
            if pipeline != TranslationPipeline::LivePrompt
                || voice_name.is_some()
                || backup_pipeline == Some(TranslationPipeline::LiveTranslate)
            {
                return Err(FfiError::InvalidConfig("personal_voice".into()));
            }
            Some(personal_launch(
                pv,
                profile_key.ok_or_else(|| FfiError::InvalidConfig("missing profile key".into()))?,
            )?)
        } else {
            None
        };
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
                selector: Some(selector),
                aec_config,
            }
        };

        let session_cfg = SessionConfig {
            offline_voice_policy: if config.allow_offline_passthrough {
                sonlo_core::OfflineVoicePolicy::AllowOnFreshPress
            } else {
                sonlo_core::OfflineVoicePolicy::Mute
            },
            voice_name,
            pipeline,
            backup_pipeline,
            system_prompt: config.system_prompt,
            terms_prompt: config.terms_prompt,
            provider,
            model_id: config
                .model
                .filter(|model| !model.trim().is_empty())
                .unwrap_or_else(|| pipeline.default_model().to_string()),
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

        loop {
            let mut active_guard = self
                .active
                .lock()
                .map_err(|_| FfiError::Runtime("engine session lock poisoned".into()))?;
            match &active_guard.slot {
                SessionSlot::Idle => {
                    let lease = session_lease(launch.as_ref())?;
                    let session_id = active_guard.next_session_id;
                    active_guard.next_session_id = active_guard.next_session_id.wrapping_add(1);
                    let (tx_cmd, rx_cmd) = mpsc::channel::<SessionCommand>(128);
                    let active_ref = Arc::clone(&self.active);
                    let snapshot_ref = Arc::clone(&self.snapshot);

                    let join = std::thread::Builder::new()
                        .name("sonlo-ffi-session".into())
                        .stack_size(4 * 1024 * 1024)
                        .spawn(move || {
                            // Synchronize with `start_session` publishing `SessionSlot::Running`
                            // and initializing `TrackedSnapshot` for `session_id`.
                            drop(active_ref.lock());
                            let _exit_guard = SessionThreadExitGuard {
                                active: Arc::clone(&active_ref),
                                snapshot: Arc::clone(&snapshot_ref),
                                session_id,
                            };

                            let rt = match tokio::runtime::Builder::new_current_thread()
                                .enable_all()
                                .build()
                            {
                                Ok(rt) => rt,
                                Err(err) => {
                                    drop(lease);
                                    let turns = finalize_session_exit(
                                        &active_ref,
                                        &snapshot_ref,
                                        session_id,
                                        None,
                                    );
                                    sink.on_diagnostic(FfiDiagnostic::RuntimeError(
                                        RuntimeCategory::Io,
                                    ));
                                    sink.on_event(FfiAppEvent::Error {
                                        message: format!(
                                            "failed to initialize session runtime: {err}"
                                        ),
                                    });
                                    sink.on_event(FfiAppEvent::SessionStopped {
                                        turns_completed: turns,
                                    });
                                    return;
                                }
                            };

                            let forward = |ev| {
                                forward_runtime_event(
                                    ev,
                                    &snapshot_ref,
                                    session_id,
                                    sink.as_ref(),
                                    config.voice_name.as_deref(),
                                    config.personal_voice.as_ref(),
                                );
                            };
                            let result = match launch {
                                Some(pv) => rt.block_on(Box::pin(run_session_with_personal_voice(
                                    session_cfg,
                                    pv,
                                    rx_cmd,
                                    forward,
                                ))),
                                None => {
                                    rt.block_on(Box::pin(run_session(session_cfg, rx_cmd, forward)))
                                }
                            };
                            if config.personal_voice.is_some() {
                                // A cancelled manifest hash may still run on a blocking thread.
                                rt.shutdown_background();
                            } else {
                                drop(rt);
                            }
                            drop(lease);

                            match result {
                                Ok(report) => {
                                    let turns = finalize_session_exit(
                                        &active_ref,
                                        &snapshot_ref,
                                        session_id,
                                        Some(report.turns_completed),
                                    );
                                    sink.on_diagnostic(FfiDiagnostic::audio_health(
                                        &report.aec,
                                        report.audio_pipeline.output_underruns,
                                    ));
                                    sink.on_event(FfiAppEvent::SessionStopped {
                                        turns_completed: turns,
                                    });
                                }
                                Err(err) => {
                                    let turns = finalize_session_exit(
                                        &active_ref,
                                        &snapshot_ref,
                                        session_id,
                                        None,
                                    );
                                    sink.on_diagnostic(FfiDiagnostic::RuntimeError((&err).into()));
                                    sink.on_event(FfiAppEvent::Error {
                                        message: err.to_string(),
                                    });
                                    sink.on_event(FfiAppEvent::SessionStopped {
                                        turns_completed: turns,
                                    });
                                }
                            }
                        })
                        .map_err(|e| {
                            FfiError::Runtime(format!("failed to spawn session thread: {e}"))
                        })?;

                    if let Ok(mut tracked) = self.snapshot.lock() {
                        tracked.session_id = session_id;
                        tracked.snapshot = FfiStateSnapshot {
                            state: TransportState::Connecting,
                            state_label: TransportState::Connecting.canonical_label().to_string(),
                            target_lang: normalized_lang,
                            is_running: true,
                            turns_completed: 0,
                            confirmed: None,
                            degraded: false,
                        };
                    }

                    let thread_id = join.thread().id();
                    active_guard.slot = SessionSlot::Running {
                        session_id,
                        tx_cmd,
                        thread_id,
                        join: Some(join),
                    };
                    drop(active_guard);
                    return Ok(());
                }
                SessionSlot::Stopping { .. } => return Err(FfiError::AlreadyRunning),
                SessionSlot::Running { tx_cmd, .. } if !tx_cmd.is_closed() => {
                    return Err(FfiError::AlreadyRunning);
                }
                SessionSlot::Running { .. } => {
                    let prev = std::mem::replace(&mut active_guard.slot, SessionSlot::Idle);
                    if let SessionSlot::Running {
                        session_id,
                        thread_id,
                        mut join,
                        ..
                    } = prev
                    {
                        if thread_id == std::thread::current().id() {
                            drop(join);
                        } else {
                            active_guard.slot = SessionSlot::Stopping {
                                session_id,
                                self_stopping: false,
                            };
                            drop(active_guard);
                            let _guard = StoppingSlotGuard {
                                active: &self.active,
                                snapshot: &self.snapshot,
                                session_id,
                            };
                            if let Some(handle) = join.take() {
                                let _ = handle.join();
                            }
                        }
                    }
                }
            }
        }
    }

    fn send_command(&self, cmd: SessionCommand) -> Result<(), FfiError> {
        let active_guard = self
            .active
            .lock()
            .map_err(|_| FfiError::Runtime("engine session lock poisoned".into()))?;
        let SessionSlot::Running { tx_cmd, .. } = &active_guard.slot else {
            return Err(FfiError::NotRunning);
        };
        match tx_cmd.try_send(cmd) {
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

    pub fn ptt_down_at(&self, raw_ns: u64) -> Result<(), FfiError> {
        self.send_command(SessionCommand::mac_down(raw_ns))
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
    ///
    /// When called re-entrantly from inside a [`NativeEventSink`] callback on the session thread,
    /// signals stop without self-joining so the session thread exits cleanly.
    pub fn stop_session(&self) -> Result<(), FfiError> {
        let mut active_guard = self
            .active
            .lock()
            .map_err(|_| FfiError::Runtime("engine session lock poisoned".into()))?;
        if !matches!(active_guard.slot, SessionSlot::Running { .. }) {
            return Err(FfiError::NotRunning);
        }
        let prev = std::mem::replace(&mut active_guard.slot, SessionSlot::Idle);
        let SessionSlot::Running {
            session_id,
            tx_cmd,
            thread_id,
            mut join,
        } = prev
        else {
            return Err(FfiError::NotRunning);
        };

        let is_self = thread_id == std::thread::current().id();
        active_guard.slot = SessionSlot::Stopping {
            session_id,
            self_stopping: is_self,
        };
        drop(active_guard);

        let _ = tx_cmd.try_send(SessionCommand::Stop);
        drop(tx_cmd);

        if is_self {
            drop(join);
            return Ok(());
        }

        let _guard = StoppingSlotGuard {
            active: &self.active,
            snapshot: &self.snapshot,
            session_id,
        };
        if let Some(handle) = join.take() {
            let _ = handle.join();
        }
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
                confirmed: None,
                degraded: false,
            },
            |guard| guard.snapshot.clone(),
        )
    }
}

impl Drop for NativeAppEngine {
    fn drop(&mut self) {
        let extracted = if let Ok(mut guard) = self.active.lock() {
            if matches!(guard.slot, SessionSlot::Running { .. }) {
                let prev = std::mem::replace(&mut guard.slot, SessionSlot::Idle);
                if let SessionSlot::Running {
                    session_id,
                    tx_cmd,
                    thread_id,
                    join,
                } = prev
                {
                    let is_self = thread_id == std::thread::current().id();
                    guard.slot = SessionSlot::Stopping {
                        session_id,
                        self_stopping: is_self,
                    };
                    Some((session_id, tx_cmd, is_self, join))
                } else {
                    None
                }
            } else {
                None
            }
        } else {
            None
        };

        if let Some((session_id, tx_cmd, is_self, mut join)) = extracted {
            let _ = tx_cmd.try_send(SessionCommand::Stop);
            drop(tx_cmd);
            if is_self {
                drop(join);
            } else {
                let _guard = StoppingSlotGuard {
                    active: &self.active,
                    snapshot: &self.snapshot,
                    session_id,
                };
                if let Some(handle) = join.take() {
                    let _ = handle.join();
                }
            }
        }
    }
}

fn finalize_session_exit(
    active: &Mutex<EngineSlotState>,
    snapshot: &Mutex<TrackedSnapshot>,
    session_id: u64,
    turns_completed: Option<usize>,
) -> usize {
    if let Ok(mut guard) = active.lock() {
        let should_clear = matches!(
            guard.slot,
            SessionSlot::Running { session_id: id, .. }
                | SessionSlot::Stopping {
                    session_id: id,
                    self_stopping: true,
                }
                if id == session_id
        );
        if should_clear {
            guard.slot = SessionSlot::Idle;
        }
    }
    update_stopped_snapshot(snapshot, session_id, turns_completed)
}

fn update_stopped_snapshot(
    snapshot: &Mutex<TrackedSnapshot>,
    session_id: u64,
    turns_completed: Option<usize>,
) -> usize {
    if let Ok(mut tracked) = snapshot.lock() {
        if tracked.session_id == session_id {
            tracked.snapshot.state = TransportState::Disconnected;
            tracked.snapshot.state_label =
                TransportState::Disconnected.canonical_label().to_string();
            tracked.snapshot.is_running = false;
            tracked.snapshot.confirmed = None;
            tracked.snapshot.degraded = false;
            if let Some(turns) = turns_completed {
                tracked.snapshot.turns_completed = turns;
            }
            return tracked.snapshot.turns_completed;
        }
    }
    turns_completed.unwrap_or(0)
}

fn forward_runtime_event(
    event: SessionEvent,
    snapshot: &Mutex<TrackedSnapshot>,
    session_id: u64,
    sink: &dyn NativeEventSink,
    voice_name: Option<&str>,
    personal: Option<&FfiPersonalVoiceConfig>,
) {
    let update_state = |state: TransportState, apply: &dyn Fn(&mut FfiStateSnapshot)| {
        let state_label = state.canonical_label().to_string();
        let mut target_lang = String::new();
        if let Ok(mut tracked) = snapshot.lock() {
            if tracked.session_id == session_id {
                let current = &mut tracked.snapshot;
                current.state = state;
                current.state_label.clone_from(&state_label);
                apply(current);
                target_lang.clone_from(&current.target_lang);
            }
        }
        FfiAppEvent::StateChanged {
            state,
            state_label,
            target_lang,
        }
    };
    match event {
        SessionEvent::PreparingVoice { step_ms } => {
            sink.on_event(FfiAppEvent::PreparingVoice { step_ms });
        }
        SessionEvent::VoicePreparationFailed { code, message } => {
            sink.on_event(FfiAppEvent::VoicePreparationFailed { code, message });
        }
        SessionEvent::VoiceTurnFaulted { turn_gen, reason } => {
            let active_tier = personal.map_or(160, |v| v.step_ms);
            let reason = match reason {
                TurnFault::BufferCapExceeded => "buffer_cap_exceeded",
                TurnFault::StepWatchdogTimeout => "step_timeout",
                TurnFault::SustainedOverload => "sustained_overload",
                TurnFault::Closed => "closed",
                TurnFault::PlaybackFull => "playback_full",
            };
            sink.on_event(FfiAppEvent::VoiceTurnFaulted {
                turn_gen,
                reason: reason.into(),
                active_tier,
                recommended_tier: (active_tier == 160).then_some(200),
            });
        }
        SessionEvent::VoiceWorkerFailed { reason } => {
            let code = match reason {
                WorkerFault::Protocol => "protocol",
                WorkerFault::Exited => "exited",
                WorkerFault::Unresponsive => "unresponsive",
                WorkerFault::SampleCountMismatch => "sample_count_mismatch",
            };
            sink.on_event(FfiAppEvent::VoiceWorkerFailed {
                code: code.into(),
                message: reason.to_string(),
            });
        }
        SessionEvent::PttTiming(row) => eprintln!("SONLO_PTT_TIMING {row}"),
        SessionEvent::StartupReady(info) => {
            let confirmed = FfiConfirmedSession {
                personal_voice_id: personal.map(|v| v.profile_id.clone()),
                personal_voice_step_ms: personal.map(|v| v.step_ms),
                pipeline: info.pipeline.as_str().into(),
                model_id: info.model_id,
                input_device: info.input_device,
                monitor_speakers: info.monitor_speakers,
                voice_name: voice_name.map(str::to_owned),
            };
            let changed = update_state(info.initial_state, &|current| {
                current.target_lang.clone_from(&info.target_lang);
                current.confirmed = Some(confirmed.clone());
            });
            sink.on_event(FfiAppEvent::SessionReady {
                target_lang: info.target_lang,
                route: info.route,
                aec_status: info.aec_status,
                confirmed: Some(confirmed),
            });
            sink.on_event(changed);
        }
        SessionEvent::StateChanged {
            state, turn_gen, ..
        } => {
            let changed = update_state(state, &|_| {});
            if let Some(turn) = turn_gen {
                sink.on_turn_started(turn);
            }
            sink.on_event(changed);
        }
        SessionEvent::LanguageSwitching { target_lang, .. } => {
            sink.on_event(FfiAppEvent::LanguageChanged {
                target_lang,
                ready: false,
            });
        }
        SessionEvent::LanguageReady { target_lang, state } => {
            let changed = update_state(state, &|current| {
                current.target_lang.clone_from(&target_lang);
            });
            sink.on_event(FfiAppEvent::LanguageChanged {
                target_lang,
                ready: true,
            });
            sink.on_event(changed);
        }
        SessionEvent::LanguageSwitchRejected { busy, reason } => {
            sink.on_language_rejected(busy, reason);
        }
        SessionEvent::PttStartRejected { reason } => {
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
            sink.on_event(update_state(state, &|_| {}));
        }
        SessionEvent::TurnCompleted {
            turn_gen,
            turns_completed,
            state,
        } => {
            sink.on_event(update_state(state, &|current| {
                current.turns_completed = turns_completed;
            }));
            sink.on_event(FfiAppEvent::TurnCompleted {
                turn_gen,
                turns_completed,
            });
        }
        SessionEvent::ConnectionDegraded { state, reason, .. } => {
            sink.on_event(update_state(state, &|current| current.degraded = true));
            sink.on_event(FfiAppEvent::ConnectionStatus {
                degraded: true,
                message: reason,
            });
        }
        SessionEvent::ConnectionRecovered { state } => {
            sink.on_event(update_state(state, &|current| current.degraded = false));
            sink.on_event(FfiAppEvent::ConnectionStatus {
                degraded: false,
                message: "reconnected".to_string(),
            });
        }
        SessionEvent::DeviceStatusChanged { reason, state } => {
            sink.on_event(update_state(state, &|_| {}));
            sink.on_event(FfiAppEvent::DeviceStatusChanged { reason, state });
        }
        SessionEvent::ScreenLockForcedRelease { state } => {
            sink.on_event(update_state(state, &|_| {}));
            sink.on_event(FfiAppEvent::ScreenLockReleased { state });
        }
        SessionEvent::SessionStopped { .. }
        | SessionEvent::PttReleaseRequired
        | SessionEvent::InputModeChanged { .. }
        | SessionEvent::FirstAudioLatency { .. }
        | SessionEvent::QueuedTurnUnblocked { .. }
        | SessionEvent::BackgroundTurnCompleted { .. }
        | SessionEvent::DrainingTurnDisconnected { .. }
        | SessionEvent::IdleRefreshStarted
        | SessionEvent::Stopping
        | SessionEvent::Notice { .. } => {}
    }
}

impl FfiSessionConfig {
    pub fn mic_selector(&self) -> Result<MicSelector, FfiError> {
        match (&self.input_device_uid, &self.input_device) {
            (Some(uid), None) if !uid.trim().is_empty() => Ok(MicSelector::ExactUid(uid.clone())),
            (None, Some(name)) => Ok(MicSelector::ExactName(name.clone())),
            (None, None) => Ok(MicSelector::SystemDefault),
            _ => Err(FfiError::InvalidConfig(
                "invalid microphone selection".into(),
            )),
        }
    }
}

#[cfg(test)]
mod device_events {
    use super::*;
    use sonlo_runtime::devices::DeviceReason;

    #[derive(Default)]
    struct Events(Mutex<Vec<FfiAppEvent>>);

    impl NativeEventSink for Events {
        fn on_event(&self, event: FfiAppEvent) {
            self.0.lock().expect("event lock").push(event);
        }
    }

    /// [TC-FFI-021]
    #[test]
    fn device_events_runtime_status_reaches_engine_json() {
        let engine = NativeAppEngine::new().expect("engine");
        let sink = Events::default();
        for (reason, code) in [
            (DeviceReason::WriterLost, "writer_lost"),
            (DeviceReason::Restored, "restored"),
        ] {
            forward_runtime_event(
                SessionEvent::DeviceStatusChanged {
                    reason,
                    state: TransportState::Ready,
                },
                &engine.snapshot,
                0,
                &sink,
                None,
                None,
            );
            let events = sink.0.lock().expect("event lock");
            assert_eq!(
                serde_json::to_value(events.last()).expect("event JSON"),
                serde_json::json!({"DeviceStatusChanged":{"reason":code,"state":"Ready"}})
            );
            assert_eq!(engine.state_snapshot().state, TransportState::Ready);
        }
    }

    /// [TC-FFI-022]
    #[test]
    fn device_events_stale_press_preserves_recovery_and_reports_real_rejections() {
        let engine = NativeAppEngine::new().expect("engine");
        let sink = Events::default();
        let forward = |event| forward_runtime_event(event, &engine.snapshot, 0, &sink, None, None);
        for reason in [DeviceReason::InputLost, DeviceReason::Restored] {
            forward(SessionEvent::DeviceStatusChanged {
                reason,
                state: TransportState::Ready,
            });
        }
        let events = || sink.0.lock().expect("event lock");
        assert!(matches!(
            events().as_slice(),
            [
                FfiAppEvent::StateChanged { .. },
                FfiAppEvent::DeviceStatusChanged {
                    reason: DeviceReason::InputLost,
                    ..
                },
                FfiAppEvent::StateChanged { .. },
                FfiAppEvent::DeviceStatusChanged {
                    reason: DeviceReason::Restored,
                    ..
                }
            ]
        ));
        forward(SessionEvent::PttReleaseRequired);
        assert_eq!(events().len(), 4);

        forward(SessionEvent::PttStartRejected {
            reason: "capture failed".into(),
        });
        assert!(matches!(&events()[4..], [FfiAppEvent::Error { .. }]));
        forward(SessionEvent::LanguageSwitchRejected {
            busy: false,
            reason: "unsupported language".into(),
        });
        assert!(matches!(&events()[5..], [FfiAppEvent::Error { .. }]));
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    struct PollingSink<'a>(&'a NativeAppEngine, bool, &'static str);

    impl NativeEventSink for PollingSink<'_> {
        fn on_event(&self, _: FfiAppEvent) {
            let snap = self.0.state_snapshot();
            assert_eq!(snap.target_lang, self.2);
            assert_eq!(
                serde_json::to_value(snap).expect("snapshot")["degraded"],
                self.1
            );
        }
    }

    /// [TC-FFI-022] Callbacks can poll the current connection and confirmed language.
    #[test]
    fn ffi_callbacks_during_recovery_observe_committed_snapshot() {
        let engine = NativeAppEngine::new().expect("engine");
        let state = TransportState::Ready;
        for (event, degraded, lang) in [
            (
                SessionEvent::LanguageReady {
                    target_lang: "en".into(),
                    state,
                },
                false,
                "en",
            ),
            (
                SessionEvent::ConnectionDegraded {
                    state,
                    reason: "offline".into(),
                    backpressure_timeout: false,
                },
                true,
                "en",
            ),
            (
                SessionEvent::StateChanged {
                    state,
                    target_lang: "ja".into(),
                    turn_gen: None,
                    has_background_draining: false,
                },
                true,
                "en",
            ),
            (SessionEvent::ConnectionRecovered { state }, false, "en"),
            (
                SessionEvent::LanguageReady {
                    target_lang: "ja".into(),
                    state,
                },
                false,
                "ja",
            ),
        ] {
            forward_runtime_event(
                event,
                &engine.snapshot,
                0,
                &PollingSink(&engine, degraded, lang),
                None,
                None,
            );
        }
    }
}
