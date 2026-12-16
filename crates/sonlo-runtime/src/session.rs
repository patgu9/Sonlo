//! Single-actor real-time push-to-talk translation session orchestrator.

mod audio;
mod connection;
mod input;
mod turns;
use audio::{comfort_flush_chunk_20ms, flush_turn_to_output, PlaybackEnd};
use connection::{client_config, forward_server_events, spawn_preconnect_task, PreconnectReceiver};
use input::open_mic;
mod capture_health;
#[cfg(test)]
mod capture_health_tests;

use std::collections::VecDeque;
use std::fmt;
use std::future::Future;
use std::path::{Path, PathBuf};
use std::sync::Arc;
use std::time::{Duration, Instant};

mod input_format;
use input_format::{discard_input, release_discarded, ActorInput, MicInput};
use serde::{Deserialize, Serialize};
use serde_json::{json, Value};
use thiserror::Error;
use tokio::sync::{mpsc, oneshot};
use zeroize::Zeroizing;

use sonlo_ai::client::{
    AiClientConfig, AiError, AiLiveClient, AiProviderKind, SourceLangDeliveryMode,
};
use sonlo_ai::TranslationPipeline;
use sonlo_audio::capture::{select_qualified_physical_mic, AecConfig, MicSelector};
use sonlo_audio::cutoff::OrderedTurnAudioQueue;
use sonlo_audio::devices::qualify_input_devices;
use sonlo_audio::manifest::load_device_manifest;
use sonlo_audio::preroll::{PreRollConfig, RollingPreRollEngine, SpeechDecision};
use sonlo_audio::resampler::StreamingMonoResampler;
use sonlo_audio::virtual_mic::{pcm16_to_f32, StreamingPipelineStats};
use sonlo_audio::wav::{read_pcm16_wav, write_pcm16_wav};
use sonlo_core::languages::normalize_language_code;
use sonlo_core::state_machine::{
    CoreAction, CoreEvent, CoreStateMachine, ModelConfigInput, PreflightInput,
};
use sonlo_core::traits::{RealtimeTranslator, TranslatorEvent};
use sonlo_core::transcript::merge_transcription_fragment;
use sonlo_core::types::{ForceReleaseReason, OutputGateMode, SessionUsageMetrics, TransportState};

use crate::devices::{Capture, DeviceReason, DeviceSource, InputBinding, Output, SystemDevices};
use crate::diagnostics::{capture_report, format_aec_status_line, speaker_echo_advisory};
use crate::timing::{host_press, ptt_timing_enabled, TurnTiming, TurnTimingTracker};
use crate::{
    voice_stage::{TurnFault, VoiceStageEvent, VoiceTurn},
    xvc::WorkerFault,
    VoiceStage,
};

const PTT_TICK_MS: u64 = 20;
const PTT_TICK_SAMPLES_16K: usize = (16_000 * PTT_TICK_MS as usize) / 1000;
const LIVE_TAIL_FLUSH_CHUNKS: u32 = 90;
const LIVE_TAIL_MAX_FLUSH_CHUNKS: u32 = 350;
const LIVE_TAIL_SPEECH_ACTIVE_HOLD_MS: u64 = 1200;
const LIVE_TAIL_SILENCE_CONVERGE_SAMPLES_24K: usize = 36_000;
const INTER_TURN_PAUSE_MS: u32 = 150;

const MAX_PENDING_UPLINK_CHUNKS: usize = 100;
const OUTBOUND_SEND_TIMEOUT: Duration = Duration::from_millis(250);
const READY_CLIENT_MAX_AGE: Duration = Duration::from_secs(105);

/// Typed error returned by `sonlo-runtime` session orchestration.
#[derive(Debug, Error)]
pub enum RuntimeError {
    #[error("audio error: {0}")]
    Audio(String),
    #[error("AI translator error: {0}")]
    Ai(#[from] sonlo_ai::AiError),
    #[error("core state error: {0}")]
    Core(#[from] sonlo_core::SonloError),
    #[error("I/O error: {0}")]
    Io(#[from] std::io::Error),
    #[error("configuration error: {0}")]
    Config(String),
}

/// Keyboard / host PTT interaction mode.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum PttInputMode {
    Hold,
    Toggle,
}

impl PttInputMode {
    /// Human-readable mode label.
    pub fn label(self) -> &'static str {
        match self {
            Self::Hold => "HOLD (按住空格说话，松开结束)",
            Self::Toggle => "TOGGLE (按一次空格开始，再按一次结束)",
        }
    }
}

/// Audio input source driving a translation session.
#[derive(Debug, Clone)]
pub enum SessionInputSource {
    PhysicalMic {
        selector: Option<MicSelector>,
        aec_config: AecConfig,
    },
    WavPlaylist(Vec<PathBuf>),
    SyntheticMockVoice,
}

/// Runtime configuration for [`run_session`].
#[derive(Clone)]
pub struct SessionConfig {
    pub offline_voice_policy: sonlo_core::OfflineVoicePolicy,
    pub voice_name: Option<sonlo_ai::GeminiVoice>,
    pub pipeline: TranslationPipeline,
    pub backup_pipeline: Option<TranslationPipeline>,
    pub system_prompt: Option<String>,
    pub terms_prompt: Option<String>,
    pub provider: AiProviderKind,
    pub model_id: String,
    pub endpoint_url: String,
    pub api_key: Zeroizing<String>,
    pub credential_source: String,
    pub target_lang: String,
    pub source_lang: Option<String>,
    pub input_source: SessionInputSource,
    pub aec_config: AecConfig,
    pub dump_audio_dir: Option<PathBuf>,
    pub mock_local: bool,
    pub monitor_speakers: bool,
    pub mode: PttInputMode,
    pub hold_timeout_ms: u64,
    pub auto_exit_after_turns: Option<usize>,
}

impl fmt::Debug for SessionConfig {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.debug_struct("SessionConfig")
            .field("offline_voice_policy", &self.offline_voice_policy)
            .field("has_voice", &self.voice_name.is_some())
            .field("pipeline", &self.pipeline)
            .field("has_backup_pipeline", &self.backup_pipeline.is_some())
            .field(
                "system_prompt",
                &self.system_prompt.as_ref().map(|_| "<redacted>"),
            )
            .field(
                "terms_prompt",
                &self.terms_prompt.as_ref().map(|_| "<redacted>"),
            )
            .field("provider", &self.provider)
            .field("model_id", &self.model_id)
            .field("endpoint_url", &"<configured>")
            .field("api_key", &"<redacted>")
            .field("credential_source", &self.credential_source)
            .field("target_lang", &self.target_lang)
            .field("source_lang", &self.source_lang)
            .field("input_source", &self.input_source)
            .field("aec_config", &self.aec_config)
            .field("dump_audio_dir", &self.dump_audio_dir)
            .field("mock_local", &self.mock_local)
            .field("monitor_speakers", &self.monitor_speakers)
            .field("mode", &self.mode)
            .field("hold_timeout_ms", &self.hold_timeout_ms)
            .field("auto_exit_after_turns", &self.auto_exit_after_turns)
            .finish()
    }
}

/// Control commands delivered to a running [`run_session`] actor.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum SessionCommand {
    PttDown,
    SignalDown(Instant),
    SpaceAt(Instant),
    MacDown(Option<Instant>),
    PttUp,
    SpaceKeyEvent,
    ToggleInputMode,
    SetTargetLanguage(String),
    CycleLanguage,
    ScreenLock,
    Stop,
}

impl SessionCommand {
    pub fn mac_down(raw: u64) -> Self {
        if !ptt_timing_enabled() {
            return Self::PttDown;
        }
        let receipt = Instant::now();
        Self::MacDown(host_press(
            raw,
            sonlo_audio::platform::host_monotonic_ns(),
            receipt,
        ))
    }
}

/// Startup metadata emitted once the initial live connection completes setup.
#[derive(Debug, Clone)]
pub struct SessionStartupInfo {
    pub pipeline: TranslationPipeline,
    pub provider: AiProviderKind,
    pub credential_source: String,
    pub model_id: String,
    pub source_lang: Option<String>,
    pub source_lang_mode: SourceLangDeliveryMode,
    pub target_lang: String,
    pub mode: PttInputMode,
    pub route: String,
    pub input_source: String,
    pub input_device: Option<String>,
    pub monitor_speakers: bool,
    pub aec_status: String,
    pub echo_advisory: Option<String>,
    pub bluetooth_mic_warning: bool,
    pub mock_local: bool,
    pub initial_state: TransportState,
}

/// Typed lifecycle and diagnostic events emitted by [`run_session`].
#[derive(Clone)]
pub enum SessionEvent {
    PreparingVoice {
        step_ms: u16,
    },
    VoicePreparationFailed {
        code: String,
        message: String,
    },
    VoiceTurnFaulted {
        turn_gen: u64,
        reason: TurnFault,
    },
    VoiceWorkerFailed {
        reason: WorkerFault,
    },
    PttTiming(Value),
    StartupReady(SessionStartupInfo),
    StateChanged {
        state: TransportState,
        turn_gen: Option<u64>,
        target_lang: String,
        has_background_draining: bool,
    },
    InputModeChanged {
        mode: PttInputMode,
    },
    LanguageSwitching {
        target_lang: String,
        lang_ver: u64,
    },
    LanguageReady {
        target_lang: String,
        state: TransportState,
    },
    LanguageSwitchRejected {
        busy: bool,
        reason: String,
    },
    FirstAudioLatency {
        turn_gen: u64,
        latency_ms: u64,
        active_head_turn_gen: Option<u64>,
        route: String,
    },
    QueuedTurnUnblocked {
        done_turn_gen: u64,
        next_turn_gen: u64,
        buffered_chunks: usize,
    },
    TranscriptUpdate {
        turn_gen: u64,
        is_input: bool,
        text: String,
        language_code: Option<String>,
        finished: bool,
    },
    TurnDraining {
        turn_gen: u64,
        state: TransportState,
    },
    BackgroundTurnCompleted {
        turn_gen: u64,
        reason: String,
    },
    TurnCompleted {
        turn_gen: u64,
        turns_completed: usize,
        state: TransportState,
    },
    SilentDiscard {
        state: TransportState,
    },
    PassthroughReleased {
        state: TransportState,
    },
    PttReleaseRequired,
    PttStartRejected {
        reason: String,
    },
    ConnectionDegraded {
        state: TransportState,
        reason: String,
        backpressure_timeout: bool,
    },
    DrainingTurnDisconnected {
        turn_gen: u64,
        reason: String,
    },
    ConnectionRecovered {
        state: TransportState,
    },
    IdleRefreshStarted,
    DeviceStatusChanged {
        reason: crate::devices::DeviceReason,
        state: TransportState,
    },
    ScreenLockForcedRelease {
        state: TransportState,
    },
    Stopping,
    Notice {
        message: String,
    },
    SessionStopped {
        turns_completed: usize,
        prompt_audio_tokens: u64,
        response_audio_tokens: u64,
        estimated_audio_cost_usd: f64,
    },
}

impl fmt::Debug for SessionEvent {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Self::PreparingVoice { step_ms } => f
                .debug_struct("PreparingVoice")
                .field("step_ms", step_ms)
                .finish(),
            Self::VoicePreparationFailed { code, .. } => f
                .debug_struct("VoicePreparationFailed")
                .field("code", code)
                .finish_non_exhaustive(),
            Self::PttTiming(row) => fmt::Debug::fmt(row, f),
            Self::StartupReady(info) => f.debug_tuple("StartupReady").field(info).finish(),
            Self::StateChanged {
                state,
                turn_gen,
                target_lang,
                has_background_draining,
            } => f
                .debug_struct("StateChanged")
                .field("state", state)
                .field("turn_gen", turn_gen)
                .field("target_lang", target_lang)
                .field("has_background_draining", has_background_draining)
                .finish(),
            Self::InputModeChanged { mode } => f
                .debug_struct("InputModeChanged")
                .field("mode", mode)
                .finish(),
            Self::LanguageSwitching {
                target_lang,
                lang_ver,
            } => f
                .debug_struct("LanguageSwitching")
                .field("target_lang", target_lang)
                .field("lang_ver", lang_ver)
                .finish(),
            Self::LanguageReady { target_lang, state } => f
                .debug_struct("LanguageReady")
                .field("target_lang", target_lang)
                .field("state", state)
                .finish(),
            Self::LanguageSwitchRejected { busy, reason } => f
                .debug_struct("LanguageSwitchRejected")
                .field("busy", busy)
                .field("reason", reason)
                .finish(),
            Self::FirstAudioLatency {
                turn_gen,
                latency_ms,
                active_head_turn_gen,
                route,
            } => f
                .debug_struct("FirstAudioLatency")
                .field("turn_gen", turn_gen)
                .field("latency_ms", latency_ms)
                .field("active_head_turn_gen", active_head_turn_gen)
                .field("route", route)
                .finish(),
            Self::QueuedTurnUnblocked {
                done_turn_gen,
                next_turn_gen,
                buffered_chunks,
            } => f
                .debug_struct("QueuedTurnUnblocked")
                .field("done_turn_gen", done_turn_gen)
                .field("next_turn_gen", next_turn_gen)
                .field("buffered_chunks", buffered_chunks)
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
            Self::TurnDraining { turn_gen, state } => f
                .debug_struct("TurnDraining")
                .field("turn_gen", turn_gen)
                .field("state", state)
                .finish(),
            Self::BackgroundTurnCompleted { turn_gen, reason } => f
                .debug_struct("BackgroundTurnCompleted")
                .field("turn_gen", turn_gen)
                .field("reason", reason)
                .finish(),
            Self::TurnCompleted {
                turn_gen,
                turns_completed,
                state,
            } => f
                .debug_struct("TurnCompleted")
                .field("turn_gen", turn_gen)
                .field("turns_completed", turns_completed)
                .field("state", state)
                .finish(),
            Self::SilentDiscard { state } => f
                .debug_struct("SilentDiscard")
                .field("state", state)
                .finish(),
            Self::PassthroughReleased { state } => f
                .debug_struct("PassthroughReleased")
                .field("state", state)
                .finish(),
            Self::PttReleaseRequired => f.write_str("PttReleaseRequired"),
            Self::PttStartRejected { reason } => f
                .debug_struct("PttStartRejected")
                .field("reason", reason)
                .finish(),
            Self::ConnectionDegraded {
                state,
                reason,
                backpressure_timeout,
            } => f
                .debug_struct("ConnectionDegraded")
                .field("state", state)
                .field("reason", reason)
                .field("backpressure_timeout", backpressure_timeout)
                .finish(),
            Self::DrainingTurnDisconnected { turn_gen, reason } => f
                .debug_struct("DrainingTurnDisconnected")
                .field("turn_gen", turn_gen)
                .field("reason", reason)
                .finish(),
            Self::ConnectionRecovered { state } => f
                .debug_struct("ConnectionRecovered")
                .field("state", state)
                .finish(),
            Self::IdleRefreshStarted => f.write_str("IdleRefreshStarted"),
            Self::DeviceStatusChanged { reason, state } => f
                .debug_struct("DeviceStatusChanged")
                .field("reason", reason)
                .field("state", state)
                .finish(),
            Self::ScreenLockForcedRelease { state } => f
                .debug_struct("ScreenLockForcedRelease")
                .field("state", state)
                .finish(),
            Self::VoiceTurnFaulted { turn_gen, reason } => f
                .debug_tuple("VoiceTurnFaulted")
                .field(turn_gen)
                .field(reason)
                .finish(),
            Self::VoiceWorkerFailed { reason } => {
                f.debug_tuple("VoiceWorkerFailed").field(reason).finish()
            }
            Self::Stopping => f.write_str("Stopping"),
            Self::Notice { message } => f.debug_struct("Notice").field("message", message).finish(),
            Self::SessionStopped {
                turns_completed,
                prompt_audio_tokens,
                response_audio_tokens,
                estimated_audio_cost_usd,
            } => f
                .debug_struct("SessionStopped")
                .field("turns_completed", turns_completed)
                .field("prompt_audio_tokens", prompt_audio_tokens)
                .field("response_audio_tokens", response_audio_tokens)
                .field("estimated_audio_cost_usd", estimated_audio_cost_usd)
                .finish(),
        }
    }
}

/// Structured summary produced when [`run_session`] finishes cleanly.
#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct SessionReport {
    pub pipeline: String,
    pub mock_local: bool,
    pub provider: String,
    pub credential_source: String,
    pub model: String,
    pub source_lang: Option<String>,
    pub source_lang_mode: String,
    pub target_lang: String,
    pub input_source: String,
    pub turns_completed: usize,
    pub state_transitions: Vec<String>,
    pub input_transcripts: Vec<String>,
    pub output_transcripts: Vec<String>,
    pub prompt_audio_tokens: u64,
    pub response_audio_tokens: u64,
    pub estimated_audio_cost_usd: f64,
    pub driver_tr24_isolation_passed: bool,
    pub audio_pipeline: StreamingPipelineStats,
    pub aec: Value,
    pub passed: bool,
}

impl SessionReport {
    /// Serializes this report into the exact 21-key CLI `P0-PTT-E2E` JSON contract.
    pub fn to_ptt_e2e_json(&self) -> Value {
        json!({
            "probe": "P0-PTT-E2E",
            "mock_local": self.mock_local,
            "provider": self.provider,
            "pipeline": self.pipeline,
            "credential_source": self.credential_source,
            "model": self.model,
            "source_lang": self.source_lang,
            "source_lang_mode": self.source_lang_mode,
            "target_lang": self.target_lang,
            "input_source": self.input_source,
            "turns_completed": self.turns_completed,
            "state_transitions": self.state_transitions,
            "input_transcripts": self.input_transcripts,
            "output_transcripts": self.output_transcripts,
            "prompt_audio_tokens": self.prompt_audio_tokens,
            "response_audio_tokens": self.response_audio_tokens,
            "estimated_audio_cost_usd": self.estimated_audio_cost_usd,
            "driver_tr24_isolation_passed": self.driver_tr24_isolation_passed,
            "audio_pipeline": self.audio_pipeline,
            "aec": self.aec,
            "passed": self.passed,
        })
    }
}

#[derive(Debug)]
struct TaggedServerEvent {
    lang_ver: u64,
    conn_gen: u64,
    event: TranslatorEvent,
}

trait SessionTranslator: RealtimeTranslator {
    fn conn_gen(&self) -> u64;
    fn usage_metrics(&self) -> SessionUsageMetrics;
    fn take_event_receiver(&mut self) -> Option<mpsc::Receiver<TranslatorEvent>>;
    async fn start_turn(&self, turn_gen: u64) -> Result<(), AiError>;
    async fn send_pcm16_chunk(&self, turn_gen: u64, pcm: &[i16]) -> Result<(), AiError>;
    async fn send_speech(
        &self,
        turn_gen: u64,
        pcm: &[i16],
        timing: Option<&Arc<sonlo_ai::client::NetworkTiming>>,
    ) -> Result<(), AiError> {
        let _ = timing;
        self.send_pcm16_chunk(turn_gen, pcm).await
    }
    async fn end_turn(&self, turn_gen: u64) -> Result<(), AiError>;
}

impl SessionTranslator for AiLiveClient {
    fn conn_gen(&self) -> u64 {
        self.conn_gen()
    }

    fn usage_metrics(&self) -> SessionUsageMetrics {
        self.usage_metrics()
    }

    fn take_event_receiver(&mut self) -> Option<mpsc::Receiver<TranslatorEvent>> {
        self.take_event_receiver()
    }

    async fn start_turn(&self, turn_gen: u64) -> Result<(), AiError> {
        self.start_turn(turn_gen).await
    }

    async fn send_pcm16_chunk(&self, turn_gen: u64, pcm: &[i16]) -> Result<(), AiError> {
        self.send_pcm16_chunk(turn_gen, pcm).await
    }

    async fn send_speech(
        &self,
        turn_gen: u64,
        pcm: &[i16],
        timing: Option<&Arc<sonlo_ai::client::NetworkTiming>>,
    ) -> Result<(), AiError> {
        self.send_speech(turn_gen, pcm, timing).await
    }
    async fn end_turn(&self, turn_gen: u64) -> Result<(), AiError> {
        self.end_turn(turn_gen).await
    }
}

struct PreconnectReady<T> {
    conn_gen: u64,
    lang: String,
    lang_ver: u64,
    client: T,
    connected_at: Instant,
}

struct TurnSession<T = AiLiveClient> {
    voice: Option<VoiceTurn>,
    tag: Option<sonlo_audio::playback::PlaybackTag>,
    voice_pending: Option<crate::voice_stage::VoiceReservation>,
    completion: Option<&'static str>,
    timing: Option<Arc<TurnTiming>>,
    turn_gen: u64,
    conn_gen: Option<u64>,
    connected_at: Option<Instant>,
    client: Option<T>,
    pending_uplink: VecDeque<Vec<i16>>,
    turn_started: bool,
    sent_any_audio: bool,
    started_at: Instant,
    first_audio_latency_ms: Option<u64>,
    last_audible_audio_at: Option<Instant>,
    non_silent_downlink_frames: u32,
    consecutive_silent_samples_24k: usize,
    tail_silence_chunks_remaining: u32,
    tail_silence_chunks_sent: u32,
    tail_end_turn_sent: bool,
    tail_end_turn_sent_at: Option<Instant>,
    tail_entered_at: Option<Instant>,
    input_buf: String,
    output_buf: String,
    input_finished: bool,
    output_finished: bool,
    dump_in_16k: Vec<i16>,
    dump_out_24k: Vec<i16>,
}

struct Actor<T, F, I> {
    sm: CoreStateMachine,
    session_start: Instant,
    on_event: F,
    state_transitions: Vec<String>,
    ready_client: Option<(u64, T, Instant)>,
    preconnect_failures: u32,
    next_preconnect_at: Option<Instant>,
    current_lang: String,
    stage: Option<VoiceStage>,
    window: Duration,
    timings: TurnTimingTracker,
    playback_queue: audio::PlaybackQueue,
    active_turn: Option<TurnSession<T>>,
    draining_turns: VecDeque<TurnSession<T>>,
    final_hw_drain: Option<(u64, Instant, Option<Instant>)>,
    turns_completed: usize,
    all_input_transcripts: Vec<String>,
    all_output_transcripts: Vec<String>,
    fault: Option<(String, bool)>,
    next_socket_loss: Option<String>,
    tail_fault: Option<(usize, String, bool)>,
    mic_capture: Option<MicInput<ActorInput<I>>>,
    binding: InputBinding,
    manifest: sonlo_core::types::DeviceManifest,
    preroll: RollingPreRollEngine,
    input_lost: bool,
    audio_error: Option<RuntimeError>,
    press_seq: u64,
    speech_confirmed_notified: bool,
    needs_tail_silence_flush: bool,
    system_capture: bool,
}

type PreconnectResult<T> =
    Result<Result<PreconnectReady<T>, (u64, String)>, oneshot::error::RecvError>;

enum ActorEvent<T> {
    Voice(VoiceStageEvent),
    Observation(Result<Option<crate::devices::DeviceSnapshot>, ()>),
    Command(Option<SessionCommand>),
    Preconnect(PreconnectResult<T>),
    Server(Option<TaggedServerEvent>),
    Tick((Duration, Option<sonlo_audio::capture::CaptureProgress>)),
}

/// Runs a session with platform audio streams owned by the calling actor.
pub async fn run_session<F: FnMut(SessionEvent)>(
    config: SessionConfig,
    rx_cmd: mpsc::Receiver<SessionCommand>,
    on_event: F,
) -> Result<SessionReport, RuntimeError> {
    let manifest = load_device_manifest().map_err(|e| RuntimeError::Audio(e.to_string()))?;
    run_session_with_devices(config, rx_cmd, SystemDevices::new(manifest), on_event).await
}

pub async fn run_session_with_devices<F: FnMut(SessionEvent), D: DeviceSource>(
    config: SessionConfig,
    rx_cmd: mpsc::Receiver<SessionCommand>,
    devices: D,
    on_event: F,
) -> Result<SessionReport, RuntimeError> {
    Box::pin(run_actor(
        config,
        rx_cmd,
        on_event,
        devices,
        AiLiveClient::connect_ready,
        None,
        #[cfg(test)]
        Default::default(),
    ))
    .await
}

fn can_retry_capture_gate(
    trigger_ptt_up: bool,
    hold_elapsed: Option<Duration>,
    hold_timeout: Duration,
) -> bool {
    !trigger_ptt_up && hold_elapsed.is_none_or(|elapsed| elapsed < hold_timeout)
}

/// Processes only translated PCM. The stage remains fixed until this session ends.
pub async fn run_session_with_voice_stage<F>(
    config: SessionConfig,
    rx_cmd: mpsc::Receiver<SessionCommand>,
    on_event: F,
    stage: VoiceStage,
) -> Result<SessionReport, RuntimeError>
where
    F: FnMut(SessionEvent),
{
    let manifest = load_device_manifest().map_err(|e| RuntimeError::Audio(e.to_string()))?;
    Box::pin(run_actor(
        config,
        rx_cmd,
        on_event,
        SystemDevices::new(manifest),
        AiLiveClient::connect_ready,
        Some(stage),
        #[cfg(test)]
        Default::default(),
    ))
    .await
}

async fn run_actor<T, F, C, Fut, D: DeviceSource>(
    mut config: SessionConfig,
    mut rx_cmd: mpsc::Receiver<SessionCommand>,
    mut on_event: F,
    mut devices: D,
    connect: C,
    stage: Option<VoiceStage>,
    #[cfg(test)] (mut fixture, mut recording): (
        Option<capture_health_tests::Fixture>,
        tests::Recording,
    ),
) -> Result<SessionReport, RuntimeError>
where
    T: SessionTranslator + 'static,
    F: FnMut(SessionEvent),
    C: Fn(u64, u64, Zeroizing<String>, AiClientConfig, Duration) -> Fut + Send,
    Fut: Future<Output = Result<(T, SourceLangDeliveryMode), AiError>> + Send + 'static,
{
    if stage.is_some() {
        validate_personal_voice(&config)?;
    }
    if config.backup_pipeline.is_some_and(|backup| {
        backup == config.pipeline || config.provider != AiProviderKind::GeminiLive
    }) {
        return Err(RuntimeError::Config(
            "expected a different Gemini backup pipeline".into(),
        ));
    }
    let manifest = load_device_manifest().map_err(|e| RuntimeError::Audio(e.to_string()))?;
    #[cfg(test)]
    let injected = fixture.is_some();
    #[cfg(not(test))]
    let injected = false;
    let initial = if injected {
        crate::devices::DeviceSnapshot {
            inputs: Vec::new(),
            writer_id: None,
        }
    } else {
        devices
            .observations()
            .recv()
            .await
            .ok_or_else(|| RuntimeError::Audio("device observer stopped".into()))?
    };
    let driver_ready = initial.writer_id.is_some();
    let qualified = qualify_input_devices(&initial.inputs, &manifest);

    if let Some(ref dir) = config.dump_audio_dir {
        std::fs::create_dir_all(dir)?;
    }

    let input::PreparedInput {
        binding,
        mut mic_capture,
        scripted_wavs_16k,
        effective_aec_config,
        input_source_label,
    } = input::prepare(
        &config,
        &devices,
        &qualified,
        &manifest,
        #[cfg(test)]
        &mut fixture,
    )
    .await?;
    let has_input_wav = !scripted_wavs_16k.is_empty();
    let sink_only = config.mock_local && !config.monitor_speakers;
    let expected_writer = initial.writer_id.filter(|_| !sink_only);
    let output_pipeline =
        devices.open_output(config.monitor_speakers, sink_only, expected_writer)?;
    #[cfg(test)]
    let output_pipeline = tests::SessionOutput(
        output_pipeline,
        recording.pending.clone(),
        recording.next_press.take().into(),
    );
    let mut writer_id = output_pipeline.writer_id();
    if (expected_writer.is_some() && expected_writer != writer_id) || output_pipeline.failed() {
        return Err(RuntimeError::Audio("writer changed during startup".into()));
    }
    let uses_writer = writer_id.is_some();

    let mut sm = CoreStateMachine::with_offline_voice_policy(config.offline_voice_policy);
    let pf = PreflightInput {
        mic_permission_granted: true,
        input_monitoring_ready: true,
        virtual_mic_ready: driver_ready || config.mock_local || config.monitor_speakers,
        physical_mic_valid: !qualified.physical_mics.is_empty()
            || has_input_wav
            || config.mock_local,
        physical_mic_count: qualified.physical_mics.len().max(1),
        default_mic_loopback: qualified.default_input_error.is_some(),
        hotkey_bound: true,
    };

    let session_start = Instant::now();
    let mut state_transitions = vec![sm.state().canonical_label().to_string()];

    let _ = sm.start_session(
        pf.clone(),
        ModelConfigInput {
            has_api_key: true,
            target_language: Some(config.target_lang.clone()),
        },
        session_start.elapsed(),
    )?;
    let current_lang = normalize_language_code(&config.target_lang)
        .unwrap_or_else(|| config.target_lang.trim())
        .to_owned();
    state_transitions.push(sm.state().canonical_label().to_string());

    let mut next_conn_gen = sm.active_conn_gen().unwrap_or(1);
    let mut lang_ver = 1u64;

    // The client retries without unsupported source-language hints on WebSocket close code 1007.
    let initial_conn_gen = next_conn_gen;
    let mut startup_snapshot = None;
    let mut pending = VecDeque::new();
    let mut backup = config.backup_pipeline.take();
    let mut using_backup = false;
    let initial_result = 'setup: loop {
        let attempt = connect(
            initial_conn_gen,
            lang_ver,
            config.api_key.clone(),
            client_config(&config, &current_lang),
            Duration::from_secs(10),
        );
        tokio::pin!(attempt);
        let mut outcome = None;
        let result = loop {
            let command = match connection::startup_event(
                attempt.as_mut(),
                &mut outcome,
                &mut rx_cmd,
                &mut devices,
                injected,
                &mut startup_snapshot,
            )
            .await?
            {
                connection::StartupEvent::Command(command) => command,
                connection::StartupEvent::Complete(result) => break result,
            };
            let Some(command) = command else {
                break 'setup None;
            };
            let press = matches!(
                command,
                SessionCommand::PttDown
                    | SessionCommand::SpaceKeyEvent
                    | SessionCommand::SpaceAt(_)
                    | SessionCommand::MacDown(_)
                    | SessionCommand::SignalDown(_)
            );
            if matches!(command, SessionCommand::Stop | SessionCommand::ScreenLock)
                || (using_backup && press)
                || pending.len() >= 128
            {
                if command == SessionCommand::ScreenLock {
                    sm.force_release_ptt(ForceReleaseReason::ScreenLock, session_start.elapsed());
                    if let Some(cap) = &mut mic_capture {
                        cap.cancel();
                    }
                    output_pipeline.flush_barge_in();
                    state_transitions.push(sm.state().canonical_label().to_string());
                    on_event(SessionEvent::ScreenLockForcedRelease { state: sm.state() });
                }
                break 'setup None;
            }
            if stage.is_some() && press {
                continue;
            }
            if press {
                backup = None;
            }
            pending.push_back(command);
        };
        match result {
            Ok(ready) => break Some(ready),
            Err(error) => {
                let Some(pipeline) = backup.take().filter(|_| error.allows_initial_backup()) else {
                    return Err(error.into());
                };
                config.pipeline = pipeline;
                config.model_id = pipeline.default_model().into();
                using_backup = true;
            }
        }
    };
    let needs_tail_silence_flush =
        !config.mock_local && config.pipeline.requires_tail_silence_flush();
    let preconnect = |conn_gen, lang: &str, version| {
        let connection = connect(
            conn_gen,
            version,
            config.api_key.clone(),
            client_config(&config, lang),
            Duration::from_secs(10),
        );
        spawn_preconnect_task(conn_gen, lang.to_owned(), version, connection)
    };
    let (mut tx_srv, mut rx_srv) = mpsc::channel::<TaggedServerEvent>(512);
    let source_lang_mode = initial_result.as_ref().map(|(_, mode)| *mode);
    let ready_client = initial_result.map(|(mut client, _)| {
        forward_server_events(&mut client, lang_ver, &tx_srv);
        (initial_conn_gen, client, Instant::now())
    });
    let mut preconnect_rx: Option<PreconnectReceiver<T>> = None;
    let preconnect_failures: u32 = 0;
    let next_preconnect_at: Option<Instant> = None;
    let mut key_zero_deadline: Option<Duration> = None;
    let hold_timeout = Duration::from_millis(config.hold_timeout_ms);
    #[cfg(test)]
    let test_clock = fixture
        .as_ref()
        .map(|_| std::cell::Cell::new(Duration::ZERO));
    let capture_time = || {
        #[cfg(test)]
        if let Some(clock) = &test_clock {
            return clock.get();
        }
        session_start.elapsed()
    };
    let mut sm_tick_counter: u32 = 0;

    let mut input_mode = config.mode;
    if let Some(source_lang_mode) = source_lang_mode {
        sm.handle_event(
            CoreEvent::SetupComplete {
                conn_gen: initial_conn_gen,
                lang_ver,
                preflight_recheck: pf.clone(),
            },
            session_start.elapsed(),
        );
        state_transitions.push(sm.state().canonical_label().to_string());
        let telemetry = mic_capture
            .as_ref()
            .and_then(|mic| mic.source.as_ref())
            .map(ActorInput::telemetry);
        on_event(SessionEvent::StartupReady(SessionStartupInfo {
            pipeline: config.pipeline,
            provider: config.provider,
            credential_source: config.credential_source.clone(),
            model_id: config.model_id.clone(),
            source_lang: config.source_lang.clone(),
            source_lang_mode,
            target_lang: current_lang.clone(),
            mode: input_mode,
            route: output_pipeline.route().to_string(),
            input_source: input_source_label.clone(),
            input_device: telemetry.map(|capture| capture.device_name.clone()),
            monitor_speakers: output_pipeline.monitors_speakers(),
            aec_status: format_aec_status_line(
                effective_aec_config,
                telemetry,
                config.mock_local,
                has_input_wav,
            ),
            echo_advisory: speaker_echo_advisory(
                telemetry,
                config.monitor_speakers,
                config.mock_local,
            ),
            bluetooth_mic_warning: telemetry.is_some_and(|t| t.bluetooth_mic_warning),
            mock_local: config.mock_local,
            initial_state: sm.state(),
        }));
    }
    let mut pipeline_stats = output_pipeline.stats();
    let mut playback = Some(output_pipeline);
    let mut offline_reason = None;
    let mut stale_commands = 0usize;
    let mut held = false;
    let mut last_capture_report = None;
    let preroll_config = PreRollConfig::default_16k();
    let window = Duration::from_millis(u64::from(preroll_config.preroll_ms));
    let preroll = RollingPreRollEngine::new(preroll_config);
    let enabled = ptt_timing_enabled();
    let timings = TurnTimingTracker::default();
    let playback_queue = audio::PlaybackQueue::default();
    let active_turn: Option<TurnSession<T>> = None;
    let draining_turns: VecDeque<TurnSession<T>> = VecDeque::new();
    let final_hw_drain: Option<(u64, Instant, Option<Instant>)> = None;

    let press_seq = 0u64;
    let speech_confirmed_notified = false;
    let turns_completed = 0usize;
    let mut ptt_is_down = false;
    let mut explicit_hotkey_down = false;
    let mut terminal_toggle = false;
    let mut last_space_key_at: Option<Duration> = None;
    let mut toggle_quiet_until = None;
    let mut wav_cursor = 0usize;
    let mut active_wav_idx = 0usize;
    let mut next_wav_idx = 0usize;
    let all_input_transcripts = Vec::<String>::new();
    let all_output_transcripts = Vec::<String>::new();
    let mut total_prompt_audio_tokens = 0u64;
    let mut total_response_audio_tokens = 0u64;
    let mut total_cost_usd = 0.0_f64;

    let mut tick = tokio::time::interval(Duration::from_millis(PTT_TICK_MS));
    let lang_cycle = ["en", "ja", "es", "fr", "zh"];

    let mut accumulate_conn_usage = |c: &T| {
        let m = c.usage_metrics();
        if config.mock_local {
            total_prompt_audio_tokens += m.prompt_audio_tokens;
            total_response_audio_tokens += m.response_audio_tokens;
            total_cost_usd += m.estimated_audio_cost_usd();
        } else {
            total_prompt_audio_tokens += m.incremental_prompt_audio_tokens;
            total_response_audio_tokens += m.incremental_response_audio_tokens;
            total_cost_usd += m.estimated_incremental_audio_cost_usd();
        }
    };

    let mut start_ptt_down = None;
    let mut trigger_ptt_up = false;
    let audio_error = None;
    let input_lost = false;

    let fault: Option<(String, bool)> = None;
    let next_socket_loss: Option<String> = None;
    let apply_next_socket_loss = |sm: &mut CoreStateMachine,
                                  loss: &mut Option<String>,
                                  has_client: bool,
                                  on_event: &mut F| {
        if sm.state() != TransportState::Ready || has_client {
            return;
        }
        if let (Some(conn_gen), Some(reason)) = (sm.active_conn_gen(), loss.take()) {
            sm.handle_event(
                CoreEvent::ConnectionLost {
                    conn_gen,
                    reason: reason.clone(),
                },
                session_start.elapsed(),
            );
            on_event(SessionEvent::ConnectionDegraded {
                state: sm.state(),
                reason,
                backpressure_timeout: false,
            });
        }
    };
    let tail_fault: Option<(usize, String, bool)> = None;
    let mut actor = Actor {
        sm,
        session_start,
        on_event,
        state_transitions,
        ready_client,
        preconnect_failures,
        next_preconnect_at,
        current_lang,
        stage,
        window,
        timings,
        playback_queue,
        active_turn,
        draining_turns,
        final_hw_drain,
        turns_completed,
        all_input_transcripts,
        all_output_transcripts,
        fault,
        next_socket_loss,
        tail_fault,
        mic_capture,
        binding,
        manifest,
        preroll,
        input_lost,
        audio_error,
        press_seq,
        speech_confirmed_notified,
        needs_tail_silence_flush,
        system_capture: D::SYSTEM_CAPTURE && !injected,
    };
    'session: loop {
        if source_lang_mode.is_none() || actor.audio_error.is_some() {
            break;
        }

        actor.handle_faults(playback.as_ref(), &mut accumulate_conn_usage);
        if actor.sm.state() == TransportState::Ready && actor.next_socket_loss.is_some() {
            apply_next_socket_loss(
                &mut actor.sm,
                &mut actor.next_socket_loss,
                actor.ready_client.is_some(),
                &mut actor.on_event,
            );
            actor
                .state_transitions
                .push(actor.sm.state().canonical_label().to_string());
        }
        if let Some(limit) = config.auto_exit_after_turns {
            if actor.turns_completed >= limit
                && actor.sm.state() == TransportState::Ready
                && actor.draining_turns.is_empty()
                && actor.final_hw_drain.is_none()
            {
                break;
            }
        }

        if offline_reason.is_none()
            && actor.ready_client.is_none()
            && preconnect_rx.is_none()
            && actor.next_preconnect_at.is_none_or(|t| Instant::now() >= t)
        {
            next_conn_gen += 1;
            let pre_cg = actor.sm.standby_conn_gen().unwrap_or(next_conn_gen);
            next_conn_gen = next_conn_gen.max(pre_cg);
            preconnect_rx = Some(preconnect(pre_cg, &actor.current_lang, lang_ver));
        }

        if matches!(
            actor.sm.state(),
            TransportState::OfflineMuted | TransportState::PassthroughIdle
        ) && actor.draining_turns.is_empty()
            && offline_reason.is_none()
        {
            let ready_is_fresh = actor
                .ready_client
                .as_ref()
                .is_some_and(|(_, _, ts)| ts.elapsed() < READY_CLIENT_MAX_AGE);
            if ready_is_fresh {
                if let Ok(rec_actions) = actor.sm.reconnect(actor.session_start.elapsed()) {
                    if let Some(rec_cg) = rec_actions.iter().find_map(|a| match a {
                        CoreAction::PrewarmStandby { conn_gen, .. } => Some(*conn_gen),
                        _ => None,
                    }) {
                        let _ = actor.sm.handle_event(
                            CoreEvent::StandbySetupComplete {
                                conn_gen: rec_cg,
                                lang_ver: actor.sm.requested_lang_ver(),
                            },
                            actor.session_start.elapsed(),
                        );
                        actor
                            .state_transitions
                            .push(actor.sm.state().canonical_label().to_string());
                        (actor.on_event)(SessionEvent::ConnectionRecovered {
                            state: actor.sm.state(),
                        });
                    }
                }
            } else if let Some((cg, expired, _)) = actor.ready_client.take() {
                accumulate_conn_usage(&expired);
                expired.close_connection(cg);
                continue;
            }
        }

        let input_error = std::mem::take(&mut actor.input_lost)
            || actor.mic_capture.as_ref().is_some_and(MicInput::failed);
        let writer_error = uses_writer && playback.as_ref().is_some_and(Output::failed);
        let blocked = held
            || ptt_is_down
            || key_zero_deadline.is_some()
            || actor.sm.requires_key_zero_before_rearm()
            || actor
                .mic_capture
                .as_mut()
                .and_then(MicInput::health)
                .is_some_and(|cap| cap.recovery.held);
        let mut drain_finished = false;
        let event = tokio::select! {
            biased;
            observation = async {
                if input_error || writer_error {
                    Ok(None)
                } else if let Some(snapshot) = startup_snapshot.take() {
                    Ok(Some(snapshot))
                } else {
                    devices.observations().recv().await.map(Some).ok_or(())
                }
            }, if !injected => ActorEvent::Observation(observation),
            maybe_cmd = async {
                if let Some(command) = pending.pop_front() { Some(command) }
                else { rx_cmd.recv().await }
            } => ActorEvent::Command(maybe_cmd),
            pre_res = async {
                if let Some(ref mut rx) = preconnect_rx {
                    rx.await
                } else {
                    std::future::pending().await
                }
            } => ActorEvent::Preconnect(pre_res),
            voice = async {
                if let Some(stage)=&actor.stage {stage.recv_event().await} else {std::future::pending().await}
            }=>ActorEvent::Voice(voice),
            maybe_tagged = rx_srv.recv() => ActorEvent::Server(maybe_tagged),
            tick_input = async {
                #[cfg(test)]
                if let Some(f) = &mut fixture {
                    if let Some((now, progress)) = f.ticks.recv().await { return (now, Some(progress)); }
                    return std::future::pending().await;
                }
                tick.tick().await;
                (session_start.elapsed(), None::<sonlo_audio::capture::CaptureProgress>)
            } => ActorEvent::Tick(tick_input),
        };
        match event {
            ActorEvent::Observation(observation) => {
                let observer_closed = observation.is_err();
                let snapshot = observation.unwrap_or(None);
                let inputs = snapshot
                    .as_ref()
                    .map(|s| qualify_input_devices(&s.inputs, &actor.manifest));
                let target = inputs
                    .as_ref()
                    .map_or(Err(DeviceReason::InputLost), |q| actor.binding.resolve(q));
                let next_writer = snapshot.as_ref().and_then(|s| s.writer_id);
                let failure = if writer_error {
                    Some(DeviceReason::WriterLost)
                } else if let Err(reason) = target {
                    Some(reason)
                } else if uses_writer
                    && (next_writer.is_none()
                        || (offline_reason.is_none() && next_writer != writer_id))
                {
                    Some(DeviceReason::WriterLost)
                } else if target.ok().flatten().is_some_and(|mic| {
                    actor
                        .mic_capture
                        .as_ref()
                        .and_then(|mic| mic.source.as_ref())
                        .is_some_and(|cap| cap.telemetry().device_uid != mic.uid)
                }) {
                    Some(DeviceReason::DefaultChanged)
                } else {
                    None
                };
                if let (Some(previous), Some(reason)) = (offline_reason, failure) {
                    if previous != reason {
                        offline_reason = Some(reason);
                        (actor.on_event)(SessionEvent::DeviceStatusChanged {
                            reason,
                            state: actor.sm.state(),
                        });
                    }
                } else if let Some(reason) = failure {
                    offline_reason = Some(reason);
                    stale_commands = rx_cmd.len() + pending.len();
                    if input_mode == PttInputMode::Toggle {
                        toggle_quiet_until =
                            Some(Instant::now() + Duration::from_millis(config.hold_timeout_ms));
                    }
                    let mut invalid = pf.clone();
                    invalid.default_mic_loopback = reason == DeviceReason::Loopback;
                    invalid.virtual_mic_ready = reason != DeviceReason::WriterLost;
                    invalid.physical_mic_valid = reason == DeviceReason::WriterLost;
                    actor.sm.handle_event(
                        CoreEvent::DeviceStatusUpdated(invalid),
                        actor.session_start.elapsed(),
                    );
                    if let Some(cap) = &actor.mic_capture {
                        cap.set_capture_active(false);
                    }
                    if let Some(output) = &playback {
                        output.flush_barge_in();
                    }
                    actor.preroll.reset_idle();
                    actor.playback_queue.clear_all();
                    actor
                        .timings
                        .resolve(None, None, actor.window, &mut actor.on_event);
                    preconnect_rx = None;
                    actor.next_socket_loss = None;
                    actor.final_hw_drain = None;
                    ptt_is_down = false;
                    start_ptt_down = None;
                    trigger_ptt_up = false;
                    if !held {
                        actor.sm.set_physical_hotkey_pressed(false);
                    }
                    for turn in actor
                        .active_turn
                        .take()
                        .into_iter()
                        .chain(actor.draining_turns.drain(..))
                    {
                        if let Some(client) = turn.client {
                            client.invalidate_turn(client.conn_gen(), turn.turn_gen);
                            client.close_connection(client.conn_gen());
                            accumulate_conn_usage(&client);
                        }
                    }
                    if let Some((cg, client, _)) = actor.ready_client.take() {
                        client.close_connection(cg);
                        accumulate_conn_usage(&client);
                    }
                    (tx_srv, rx_srv) = mpsc::channel(512);
                    if let Some(cap) = actor.mic_capture.take().and_then(|mic| mic.source) {
                        last_capture_report = Some(cap.report(effective_aec_config));
                    }
                    if uses_writer {
                        if let Some(output) = playback.take() {
                            pipeline_stats = output.stats();
                        }
                    }
                    actor
                        .state_transitions
                        .push(actor.sm.state().canonical_label().to_string());
                    (actor.on_event)(SessionEvent::DeviceStatusChanged {
                        reason,
                        state: actor.sm.state(),
                    });
                }
                if observer_closed {
                    return Err(RuntimeError::Audio("device observer stopped".into()));
                }
                if offline_reason.is_none() || (uses_writer && next_writer.is_none()) {
                    continue;
                }
                let Ok(target) = target else {
                    continue;
                };
                let capture = if let Some(input) = target {
                    let Ok(mic) = open_mic(
                        &devices,
                        input,
                        matches!(actor.binding, InputBinding::Default),
                        &actor.manifest,
                        effective_aec_config,
                    )
                    .await
                    else {
                        continue;
                    };
                    Some(mic)
                } else {
                    None
                };
                if uses_writer {
                    let Ok(output) =
                        devices.open_output(config.monitor_speakers, false, next_writer)
                    else {
                        continue;
                    };
                    if output.writer_id() != next_writer || output.failed() {
                        continue;
                    }
                    writer_id = next_writer;
                    #[cfg(test)]
                    let output =
                        tests::SessionOutput(output, recording.pending.clone(), None.into());
                    playback = Some(output);
                }
                actor.mic_capture = capture;
                offline_reason = None;
                stale_commands = rx_cmd.len() + pending.len();
                actor.sm.handle_event(
                    CoreEvent::DeviceStatusUpdated(pf.clone()),
                    actor.session_start.elapsed(),
                );
                (actor.on_event)(SessionEvent::DeviceStatusChanged {
                    reason: DeviceReason::Restored,
                    state: actor.sm.state(),
                });
                continue;
            }
            ActorEvent::Command(maybe_cmd) => {
                let Some(cmd) = maybe_cmd else {
                    break;
                };
                let reject_press = stale_commands > 0 || offline_reason.is_some();
                stale_commands = stale_commands.saturating_sub(1);
                match cmd {
                    SessionCommand::Stop => {
                        break;
                    }
                    SessionCommand::ToggleInputMode => {
                        if blocked
                            && key_zero_deadline.is_none()
                            && !(actor.sm.requires_key_zero_before_rearm()
                                && last_space_key_at.is_none()
                                && (!ptt_is_down
                                    || actor.sm.state() == TransportState::OfflineMuted))
                        {
                            continue;
                        }
                        input_mode = match input_mode {
                            PttInputMode::Hold => PttInputMode::Toggle,
                            PttInputMode::Toggle => PttInputMode::Hold,
                        };
                        (actor.on_event)(SessionEvent::InputModeChanged { mode: input_mode });
                    }
                    SessionCommand::SpaceKeyEvent | SessionCommand::SpaceAt(_) => {
                        terminal_toggle = input_mode == PttInputMode::Toggle;
                        if let Some(deadline) = &mut key_zero_deadline {
                            *deadline = capture_time() + hold_timeout;
                            continue;
                        }
                        if held && last_space_key_at.is_none() {
                            continue;
                        }
                        match input_mode {
                            PttInputMode::Hold => {
                                last_space_key_at = Some(capture_time());
                                if reject_press {
                                    held = true;
                                    (actor.on_event)(SessionEvent::PttReleaseRequired);
                                    continue;
                                }
                                if !held
                                    && !ptt_is_down
                                    && !actor.sm.requires_key_zero_before_rearm()
                                {
                                    held = true;
                                    start_ptt_down = Some(cmd);
                                }
                            }
                            PttInputMode::Toggle => {
                                let now = Instant::now();
                                if reject_press
                                    || toggle_quiet_until.is_some_and(|deadline| now < deadline)
                                {
                                    toggle_quiet_until = Some(now + hold_timeout);
                                    (actor.on_event)(SessionEvent::PttReleaseRequired);
                                    continue;
                                }
                                if let Some(cap) = actor
                                    .mic_capture
                                    .as_mut()
                                    .and_then(MicInput::health)
                                    .filter(|cap| cap.recovery.held)
                                {
                                    let cancel = cap.recovery.wants_speech;
                                    cap.release();
                                    if cancel {
                                        continue;
                                    }
                                }
                                if ptt_is_down {
                                    trigger_ptt_up = true;
                                } else if !actor.sm.requires_key_zero_before_rearm() {
                                    start_ptt_down = Some(cmd);
                                }
                            }
                        }
                    }
                    SessionCommand::PttDown
                    | SessionCommand::SignalDown(_)
                    | SessionCommand::MacDown(_) => {
                        terminal_toggle = false;
                        last_space_key_at = None;
                        if reject_press || (held && !ptt_is_down) {
                            held = true;
                            (actor.on_event)(SessionEvent::PttReleaseRequired);
                            continue;
                        }
                        held = true;
                        if !ptt_is_down && !actor.sm.requires_key_zero_before_rearm() {
                            explicit_hotkey_down = true;
                            start_ptt_down = Some(cmd);
                        }
                    }
                    SessionCommand::PttUp => {
                        toggle_quiet_until = None;
                        held = false;
                        explicit_hotkey_down = false;
                        last_space_key_at = None;
                        if let Some(cap) = actor.mic_capture.as_mut().and_then(MicInput::health) {
                            cap.release();
                        }
                        if ptt_is_down {
                            trigger_ptt_up = true;
                        } else {
                            actor.sm.set_physical_hotkey_pressed(false);
                            key_zero_deadline = None;
                        }
                    }
                    SessionCommand::ScreenLock => {
                        let require_release = explicit_hotkey_down
                            && (config.offline_voice_policy
                                == sonlo_core::OfflineVoicePolicy::AllowOnFreshPress
                                || actor.next_socket_loss.is_some()
                                || actor.sm.active_press_id().is_none()
                                || actor.sm.requires_key_zero_before_rearm()
                                || matches!(
                                    actor.sm.state(),
                                    TransportState::OfflineMuted
                                        | TransportState::PassthroughIdle
                                        | TransportState::PassthroughLive
                                ));
                        // Screen lock must mute capture synchronously before any asynchronous teardown.
                        let _ = actor.sm.force_release_ptt(
                            ForceReleaseReason::ScreenLock,
                            actor.session_start.elapsed(),
                        );
                        if let Some(cap) = &mut actor.mic_capture {
                            cap.set_capture_active(false);
                            cap.cancel();
                        }
                        let was_keyboard_hold = key_zero_deadline.is_some()
                            || (blocked
                                && input_mode == PttInputMode::Hold
                                && last_space_key_at.is_some());
                        ptt_is_down = false;
                        last_space_key_at = None;
                        held = false;
                        if was_keyboard_hold {
                            key_zero_deadline = Some(capture_time() + hold_timeout);
                        } else if !require_release {
                            explicit_hotkey_down = false;
                            actor.sm.set_physical_hotkey_pressed(false);
                        }
                        actor.preroll.reset_idle();
                        let teardown = actor
                            .stage
                            .as_mut()
                            .filter(|s| s.streaming())
                            .map(VoiceStage::invalidate_all_sync);
                        for turn in actor
                            .active_turn
                            .iter_mut()
                            .chain(&mut actor.draining_turns)
                        {
                            turn.voice = None;
                        }
                        actor.playback_queue.clear_all();
                        if let Some(output_pipeline) = &playback {
                            output_pipeline.flush_barge_in();
                        }
                        actor
                            .timings
                            .resolve(None, None, actor.window, &mut actor.on_event);
                        actor.final_hw_drain = None;
                        if let Some(mut t) = actor.active_turn.take() {
                            t.cancel(&mut accumulate_conn_usage);
                        }
                        while let Some(mut t) = actor.draining_turns.pop_front() {
                            t.cancel(&mut accumulate_conn_usage);
                        }
                        apply_next_socket_loss(
                            &mut actor.sm,
                            &mut actor.next_socket_loss,
                            actor.ready_client.is_some(),
                            &mut actor.on_event,
                        );
                        actor
                            .state_transitions
                            .push(actor.sm.state().canonical_label().to_string());
                        (actor.on_event)(SessionEvent::ScreenLockForcedRelease {
                            state: actor.sm.state(),
                        });
                        if let Some(handle) = teardown {
                            handle.shutdown().await;
                            break;
                        }
                    }
                    SessionCommand::SetTargetLanguage(_) | SessionCommand::CycleLanguage => {
                        if offline_reason.is_none()
                            && !blocked
                            && actor.sm.state() == TransportState::Ready
                            && actor.draining_turns.is_empty()
                            && actor.final_hw_drain.is_none()
                        {
                            let requested_lang =
                                if let SessionCommand::SetTargetLanguage(lang) = cmd {
                                    lang
                                } else {
                                    let next_idx = lang_cycle
                                        .iter()
                                        .position(|&lang| lang == actor.current_lang)
                                        .map_or(0, |i| (i + 1) % lang_cycle.len());
                                    lang_cycle[next_idx].to_owned()
                                };
                            match actor
                                .sm
                                .set_target_language(&requested_lang, actor.session_start.elapsed())
                            {
                                Ok((new_lang_ver, lang_actions)) => {
                                    if lang_actions.is_empty() && new_lang_ver == lang_ver {
                                        (actor.on_event)(SessionEvent::LanguageReady {
                                            target_lang: actor.current_lang.clone(),
                                            state: actor.sm.state(),
                                        });
                                    } else {
                                        let normalized = actor
                                            .sm
                                            .state_snapshot()
                                            .pending_target_language
                                            .unwrap_or(requested_lang);
                                        actor.current_lang = normalized;
                                        lang_ver = new_lang_ver;
                                        if let Some((cg, old_c, _)) = actor.ready_client.take() {
                                            accumulate_conn_usage(&old_c);
                                            old_c.close_connection(cg);
                                        }
                                        actor.preconnect_failures = 0;
                                        actor.next_preconnect_at = None;
                                        let standby_cg = lang_actions
                                            .iter()
                                            .find_map(|a| match a {
                                                CoreAction::PrewarmStandby { conn_gen, .. } => {
                                                    Some(*conn_gen)
                                                }
                                                _ => None,
                                            })
                                            .or_else(|| actor.sm.standby_conn_gen())
                                            .unwrap_or_else(|| {
                                                next_conn_gen += 1;
                                                next_conn_gen
                                            });
                                        next_conn_gen = next_conn_gen.max(standby_cg);
                                        preconnect_rx = Some(preconnect(
                                            standby_cg,
                                            &actor.current_lang,
                                            lang_ver,
                                        ));
                                        (actor.on_event)(SessionEvent::LanguageSwitching {
                                            target_lang: actor.current_lang.clone(),
                                            lang_ver,
                                        });
                                    }
                                }
                                Err(err) => {
                                    (actor.on_event)(SessionEvent::LanguageSwitchRejected {
                                        busy: false,
                                        reason: err.to_string(),
                                    });
                                }
                            }
                        } else {
                            (actor.on_event)(SessionEvent::LanguageSwitchRejected {
                                busy: true,
                                reason: "session is currently translating or draining tail".into(),
                            });
                        }
                    }
                }
            }

            ActorEvent::Preconnect(pre_res) => {
                preconnect_rx = None;
                if !actor
                    .handle_preconnect(
                        pre_res,
                        lang_ver,
                        &tx_srv,
                        ptt_is_down,
                        playback.as_ref(),
                        &mut accumulate_conn_usage,
                    )
                    .await
                {
                    continue;
                }
            }
            ActorEvent::Voice(event) => {
                if let Some(output) = &playback {
                    actor.handle_voice_event(event, output, &config);
                }
            }
            ActorEvent::Server(maybe_tagged) => {
                let Some(output_pipeline) = &playback else {
                    continue;
                };
                if !actor.handle_server_event(
                    maybe_tagged,
                    lang_ver,
                    output_pipeline,
                    &config,
                    &mut accumulate_conn_usage,
                    #[cfg(test)]
                    &mut recording,
                ) {
                    continue;
                }
            }
            ActorEvent::Tick(tick_input) => {
                let Some(_) = actor.refresh_input(
                    ptt_is_down,
                    None,
                    playback.as_ref(),
                    &mut accumulate_conn_usage,
                ) else {
                    continue;
                };
                let (now, injected) = tick_input;
                let hold_elapsed = last_space_key_at
                    .filter(|_| input_mode == PttInputMode::Hold)
                    .map(|last| now.saturating_sub(last));
                #[cfg(test)]
                if let Some(clock) = &test_clock {
                    clock.set(now);
                }
                if let Some(mic) = &mut actor.mic_capture {
                    let deferred = mic.deferred();
                    if let Some(ActorInput::System(cap)) = &mut mic.source {
                        if ptt_is_down
                            && !deferred
                            && matches!(
                                actor.sm.state(),
                                TransportState::Translating | TransportState::PassthroughLive
                            )
                        {
                            let progress = if cap.waiting {
                                sonlo_audio::capture::CaptureProgress::default()
                            } else {
                                injected.unwrap_or_else(|| cap.control.progress())
                            };
                            if let Some(capture_fault) = cap.watch.poll(now, progress) {
                                let _ = actor
                                    .sm
                                    .force_release_ptt(ForceReleaseReason::MicDisconnected, now);
                                cap.set_capture_active(false);
                                if let Some(output) = &playback {
                                    output.flush_barge_in();
                                }
                                actor.playback_queue.clear_all();
                                actor.timings.resolve(
                                    None,
                                    None,
                                    actor.window,
                                    &mut actor.on_event,
                                );
                                actor.final_hw_drain = None;
                                actor.preroll.reset_idle();
                                ptt_is_down = false;
                                for turn in actor
                                    .active_turn
                                    .take()
                                    .into_iter()
                                    .chain(actor.draining_turns.drain(..))
                                {
                                    if let Some(client) = turn.client {
                                        let cg = client.conn_gen();
                                        client.invalidate_turn(cg, turn.turn_gen);
                                        accumulate_conn_usage(&client);
                                        client.close_connection(cg);
                                    }
                                }
                                if let Some((cg, client, _)) = actor.ready_client.take() {
                                    accumulate_conn_usage(&client);
                                    client.close_connection(cg);
                                }
                                (tx_srv, rx_srv) = mpsc::channel(512);
                                cap.fault();
                                if terminal_toggle {
                                    cap.release();
                                    actor.sm.set_physical_hotkey_pressed(false);
                                } else if last_space_key_at.take().is_some() {
                                    key_zero_deadline = Some(now + hold_timeout);
                                }
                                actor
                                    .state_transitions
                                    .push(actor.sm.state().canonical_label().to_string());
                                (actor.on_event)(SessionEvent::StateChanged {
                                    state: actor.sm.state(),
                                    turn_gen: None,
                                    target_lang: actor.current_lang.clone(),
                                    has_background_draining: false,
                                });
                                (actor.on_event)(SessionEvent::PttStartRejected {
                                    reason: capture_fault.reason().into(),
                                });
                            } else if cap.waiting
                                && can_retry_capture_gate(
                                    trigger_ptt_up,
                                    hold_elapsed,
                                    hold_timeout,
                                )
                                && pending.is_empty()
                                && rx_cmd.is_empty()
                                && !rx_cmd.is_closed()
                            {
                                cap.try_open_gate(&mut mic.consumer);
                            }
                        }
                        if !ptt_is_down
                            && last_space_key_at
                                .is_some_and(|t| now.saturating_sub(t) >= hold_timeout)
                        {
                            last_space_key_at = None;
                            held = false;
                            cap.release();
                        }
                        if pending.is_empty() && rx_cmd.is_empty() && !rx_cmd.is_closed() {
                            match cap.poll_open() {
                                Some(Ok((consumer, start))) => {
                                    mic.replace_consumer(consumer);
                                    if start {
                                        start_ptt_down = Some(SessionCommand::PttDown);
                                    }
                                }
                                Some(Err(())) => {
                                    if terminal_toggle {
                                        cap.release();
                                    }
                                    (actor.on_event)(SessionEvent::PttStartRejected {
                                        reason: "原麦克风不可用，请松开后重试".into(),
                                    });
                                }
                                None => {}
                            }
                        }
                    }
                }
                sm_tick_counter = sm_tick_counter.wrapping_add(1);
                if sm_tick_counter % 5 == 0 {
                    let tick_actions = actor
                        .sm
                        .handle_event(CoreEvent::Tick, actor.session_start.elapsed());
                    if tick_actions
                        .iter()
                        .any(|a| matches!(a, CoreAction::DiscardPendingAudio))
                    {
                        preconnect_rx = None;
                        actor.fault = Some(("pending speech timed out".into(), false));
                        continue;
                    }
                    if tick_actions
                        .iter()
                        .any(|a| matches!(a, CoreAction::StateChanged(_)))
                    {
                        actor
                            .state_transitions
                            .push(actor.sm.state().canonical_label().to_string());
                    }
                }
                if let Some(deadline) = key_zero_deadline {
                    if now >= deadline {
                        key_zero_deadline = None;
                        held = false;
                        if let Some(cap) = actor.mic_capture.as_mut().and_then(MicInput::health) {
                            cap.release();
                        }
                        actor.sm.set_physical_hotkey_pressed(false);
                    }
                }

                if input_mode == PttInputMode::Hold && held {
                    if let Some(last_sp) = last_space_key_at {
                        if now.saturating_sub(last_sp) >= hold_timeout {
                            held = false;
                            trigger_ptt_up = ptt_is_down;
                            actor.sm.set_physical_hotkey_pressed(false);
                            last_space_key_at = None;
                        }
                    }
                }

                let Some(output_pipeline) = &playback else {
                    continue;
                };
                // Refresh before the server closes idle connections at 120 seconds (code 1008).
                if !config.mock_local
                    && offline_reason.is_none()
                    && actor.sm.state() == TransportState::Ready
                    && actor.draining_turns.is_empty()
                    && actor.active_turn.is_none()
                {
                    let should_refresh = actor
                        .ready_client
                        .as_ref()
                        .is_some_and(|(_, _, ts)| ts.elapsed() >= READY_CLIENT_MAX_AGE);
                    if should_refresh {
                        if let Some((cg, old_c, _)) = actor.ready_client.take() {
                            accumulate_conn_usage(&old_c);
                            old_c.close_connection(cg);
                        }
                        next_conn_gen += 1;
                        preconnect_rx =
                            Some(preconnect(next_conn_gen, &actor.current_lang, lang_ver));
                        (actor.on_event)(SessionEvent::IdleRefreshStarted);
                    }
                }

                if ptt_is_down
                    && (actor.sm.state() == TransportState::Translating
                        || actor.sm.state() == TransportState::PassthroughLive)
                {
                    let timing = actor
                        .active_turn
                        .as_ref()
                        .and_then(|turn| turn.timing.as_ref());
                    let chunk_f32: Vec<f32> = if let Some(wav) =
                        scripted_wavs_16k.get(active_wav_idx)
                    {
                        let take = PTT_TICK_SAMPLES_16K.min(wav.len().saturating_sub(wav_cursor));
                        let slice = wav[wav_cursor..wav_cursor + take].to_vec();
                        wav_cursor += take;
                        slice
                    } else if matches!(config.input_source, SessionInputSource::SyntheticMockVoice)
                    {
                        (0..PTT_TICK_SAMPLES_16K)
                            .map(|i| {
                                0.2 * (2.0 * std::f32::consts::PI * 240.0 * (i as f32 / 16000.0))
                                    .sin()
                            })
                            .collect()
                    } else {
                        actor
                            .mic_capture
                            .as_mut()
                            .map_or_else(Vec::new, |mic| mic.read_timed(false, timing))
                    };

                    if !actor.send_input(chunk_f32, &config, output_pipeline).await {
                        continue;
                    }
                }
                if !actor.advance_tails(&config).await {
                    continue;
                }
                if let Some((_, started_wait, ref mut drained_at)) = actor.final_hw_drain {
                    let ring_empty = output_pipeline.is_drained();
                    let timed_out = started_wait.elapsed() >= Duration::from_secs(4);
                    if ring_empty && drained_at.is_none() {
                        *drained_at = Some(Instant::now());
                    }
                    let hw_margin_ok =
                        drained_at.is_some_and(|t| t.elapsed() >= Duration::from_millis(350));

                    drain_finished = (ring_empty && hw_margin_ok) || timed_out;
                }
                #[cfg(test)]
                if let Some(f) = &fixture {
                    let _ = f.observed.send((
                        actor.sm.state(),
                        ptt_is_down,
                        output_pipeline.stats().pushed_output_samples,
                    ));
                }
            }
        }

        if drain_finished || start_ptt_down.is_some() {
            if let Some((done_tg, _, _)) = actor.final_hw_drain.take() {
                let _ = actor.sm.handle_event(
                    CoreEvent::TailRenderConfirmed { turn_gen: done_tg },
                    actor.session_start.elapsed(),
                );
                apply_next_socket_loss(
                    &mut actor.sm,
                    &mut actor.next_socket_loss,
                    actor.ready_client.is_some(),
                    &mut actor.on_event,
                );
                actor
                    .state_transitions
                    .push(actor.sm.state().canonical_label().to_string());
                if drain_finished {
                    (actor.on_event)(SessionEvent::TurnCompleted {
                        turn_gen: done_tg,
                        turns_completed: actor.turns_completed,
                        state: actor.sm.state(),
                    });
                }
            }
        }

        let Some(output_pipeline) = &playback else {
            continue;
        };

        actor.render_turns(output_pipeline, &config, &mut accumulate_conn_usage);
        if let Some(command) = start_ptt_down.take() {
            let Some(_) =
                actor.refresh_input(false, None, playback.as_ref(), &mut accumulate_conn_usage)
            else {
                continue;
            };
            if let Some(cap) = actor.mic_capture.as_mut().and_then(MicInput::health) {
                if actor.sm.requires_key_zero_before_rearm() || !cap.can_start() {
                    continue;
                }
            }
            if actor.sm.state() == TransportState::Tail
                && actor.next_socket_loss.is_some()
                && actor.ready_client.is_none()
            {
                ptt_is_down = true;
                actor.sm.set_physical_hotkey_pressed(true);
                continue;
            }
            let previous_turn = actor.sm.active_turn_gen();
            match actor.sm.on_ptt_down(actor.session_start.elapsed()) {
                Ok(actions) => {
                    if actions.contains(&CoreAction::DiscardPendingAudio) {
                        if actor.stage.as_ref().is_some_and(VoiceStage::streaming) {
                            actor.cancel_voice(previous_turn, output_pipeline);
                        }
                        if let Some(index) = actor
                            .draining_turns
                            .iter()
                            .position(|t| t.turn_gen == previous_turn)
                        {
                            if let Some(mut old) = actor.draining_turns.remove(index) {
                                old.cancel(&mut accumulate_conn_usage);
                            }
                        }
                        flush_turn_to_output(
                            previous_turn,
                            PlaybackEnd::Cancel,
                            &mut actor.timings,
                            actor.window,
                            &mut actor.playback_queue,
                            output_pipeline,
                            &mut actor.on_event,
                        );
                    }
                    ptt_is_down = true;
                    actor.press_seq = actor.sm.active_press_id().unwrap_or(actor.press_seq + 1);
                    let new_turn_gen = actor.sm.active_turn_gen();
                    actor.speech_confirmed_notified = false;
                    if !scripted_wavs_16k.is_empty() {
                        active_wav_idx = next_wav_idx % scripted_wavs_16k.len();
                        next_wav_idx = next_wav_idx.wrapping_add(1);
                    }
                    wav_cursor = 0;

                    actor.preroll.begin_press(actor.press_seq);
                    if let Some(mic) = &mut actor.mic_capture {
                        mic.begin_press(capture_time());
                    }

                    if actor.sm.state() == TransportState::Translating {
                        actor.playback_queue.enqueue_turn(new_turn_gen);

                        let timing = enabled.then(|| {
                            let t = Arc::new(TurnTiming::new(
                                new_turn_gen,
                                actor.press_seq,
                                &config.input_source,
                                &command,
                            ));
                            actor.timings.0.insert(new_turn_gen, Arc::clone(&t));
                            t
                        });
                        let mut turn = TurnSession::new(new_turn_gen, timing, actor.stage.as_ref());
                        if turn.voice_pending.is_some() {
                            turn.tag = output_pipeline.register_playback_turn(new_turn_gen);
                        }
                        if let Some((cg, client, connected_at)) = actor.ready_client.take() {
                            if config.mock_local || connected_at.elapsed() < READY_CLIENT_MAX_AGE {
                                if !turn.attach_client(cg, connected_at, client).await {
                                    actor.active_turn = Some(turn);
                                    actor.fault = Some(("initial audio flush failed".into(), true));
                                    continue;
                                }
                            } else {
                                accumulate_conn_usage(&client);
                                client.close_connection(cg);
                            }
                        }
                        actor.active_turn = Some(turn);
                    }

                    if actor.ready_client.is_none()
                        && preconnect_rx.is_none()
                        && actor.next_preconnect_at.is_none_or(|t| Instant::now() >= t)
                    {
                        next_conn_gen += 1;
                        let pre_cg = actor.sm.standby_conn_gen().unwrap_or(next_conn_gen);
                        next_conn_gen = next_conn_gen.max(pre_cg);
                        preconnect_rx = Some(preconnect(pre_cg, &actor.current_lang, lang_ver));
                    }

                    actor
                        .state_transitions
                        .push(actor.sm.state().canonical_label().to_string());
                    (actor.on_event)(SessionEvent::StateChanged {
                        state: actor.sm.state(),
                        turn_gen: Some(new_turn_gen),
                        target_lang: actor.current_lang.clone(),
                        has_background_draining: !actor.draining_turns.is_empty(),
                    });
                }
                Err(sonlo_core::SonloError::SessionNotReady)
                    if actor.sm.state() == TransportState::OfflineMuted =>
                {
                    ptt_is_down = true;
                }
                Err(err) => {
                    ptt_is_down = true;
                    (actor.on_event)(SessionEvent::PttStartRejected {
                        reason: err.to_string(),
                    });
                }
            }
        }

        if trigger_ptt_up {
            trigger_ptt_up = false;
            ptt_is_down = false;
            if let Some(mic) = &mut actor.mic_capture {
                mic.set_capture_active(false);
                if let Some(cap) = mic.health() {
                    cap.watch = capture_health::CaptureWatch::default();
                    cap.release();
                }
            }

            if actor.sm.active_press_id().is_none() {
                actor.sm.on_ptt_up(actor.session_start.elapsed());
                continue;
            }

            let Some(discarded) =
                actor.refresh_input(false, None, playback.as_ref(), &mut accumulate_conn_usage)
            else {
                continue;
            };

            // Raw microphone audio has no translated tail and must stop at release.
            if actor.sm.state() == TransportState::PassthroughLive {
                let _ = actor.sm.on_ptt_up(actor.session_start.elapsed());
                output_pipeline.flush_barge_in();
                actor.playback_queue.clear_all();
                actor.final_hw_drain = None;
                actor.preroll.reset_idle();
                if let Some(mic) = &mut actor.mic_capture {
                    mic.reset();
                }
                if let Some(mut dead) = actor.active_turn.take() {
                    dead.cancel(&mut accumulate_conn_usage);
                }
                actor
                    .state_transitions
                    .push(actor.sm.state().canonical_label().to_string());
                (actor.on_event)(SessionEvent::PassthroughReleased {
                    state: actor.sm.state(),
                });
                continue;
            }

            if discarded {
                let previous = actor.sm.state();
                release_discarded(&mut actor.sm, actor.session_start.elapsed());
                if actor.sm.state() != previous {
                    actor
                        .state_transitions
                        .push(actor.sm.state().canonical_label().to_string());
                    (actor.on_event)(SessionEvent::SilentDiscard {
                        state: actor.sm.state(),
                    });
                }
                continue;
            }
            let timing = actor
                .active_turn
                .as_ref()
                .and_then(|turn| turn.timing.clone());
            let rem_16k = actor
                .mic_capture
                .as_mut()
                .map_or_else(Vec::new, |mic| mic.read_timed(true, timing.as_ref()));

            let record_dump = actor.stage.is_none() && config.dump_audio_dir.is_some();
            if !rem_16k.is_empty() {
                let chunks = actor.preroll.push_samples(&rem_16k);
                if actor.preroll.is_speech_confirmed() {
                    if let Some(t) = &timing {
                        t.confirmed.get_or_init(Instant::now);
                    }
                }
                if let Some(ref mut turn) = actor.active_turn {
                    for pcm16 in chunks {
                        if !turn.send_or_buffer_pcm16(pcm16, record_dump).await {
                            actor.sm.on_ptt_up(actor.session_start.elapsed());
                            actor.fault = Some(("release audio failed".into(), true));
                            continue 'session;
                        }
                    }
                }
            }
            let finish = actor.preroll.finish_press(actor.preroll.current_cap_seq());
            if finish.decision == SpeechDecision::ConfirmedSpeech {
                if let Some(t) = timing {
                    t.confirmed.get_or_init(Instant::now);
                }
            }
            if let Some(ref mut turn) = actor.active_turn {
                for pcm16 in &finish.trailing_chunks {
                    if !turn.send_or_buffer_pcm16(pcm16.clone(), record_dump).await {
                        actor.sm.on_ptt_up(actor.session_start.elapsed());
                        actor.fault = Some(("release audio failed".into(), true));
                        continue 'session;
                    }
                }
            }

            if finish.decision == SpeechDecision::SilentDiscard {
                if let Some(mut discarded) = actor.active_turn.take() {
                    if let Some(stage) = &actor.stage {
                        stage.cancel_turn(discarded.turn_gen);
                    }
                    if let Some(tag) = discarded.tag.take() {
                        output_pipeline.cancel_tagged_turn(tag);
                    }
                    flush_turn_to_output(
                        discarded.turn_gen,
                        PlaybackEnd::Cancel,
                        &mut actor.timings,
                        actor.window,
                        &mut actor.playback_queue,
                        output_pipeline,
                        &mut actor.on_event,
                    );
                    if !discarded.sent_any_audio && !discarded.turn_started {
                        if let (Some(cg), Some(client)) = (discarded.conn_gen, discarded.client) {
                            let original_ts = discarded.connected_at.unwrap_or_else(Instant::now);
                            if actor.ready_client.is_none()
                                && (config.mock_local
                                    || original_ts.elapsed() < READY_CLIENT_MAX_AGE)
                            {
                                actor.ready_client = Some((cg, client, original_ts));
                                actor.next_socket_loss = None;
                            } else {
                                client.close_connection(cg);
                            }
                        }
                    } else {
                        discarded.cancel(&mut accumulate_conn_usage);
                    }
                }
                let _ = actor.sm.on_ptt_up(actor.session_start.elapsed());
                apply_next_socket_loss(
                    &mut actor.sm,
                    &mut actor.next_socket_loss,
                    actor.ready_client.is_some(),
                    &mut actor.on_event,
                );
                actor
                    .state_transitions
                    .push(actor.sm.state().canonical_label().to_string());
                (actor.on_event)(SessionEvent::SilentDiscard {
                    state: actor.sm.state(),
                });
            } else {
                if !actor.speech_confirmed_notified {
                    actor.speech_confirmed_notified = true;
                    let _ = actor.sm.handle_event(
                        CoreEvent::SpeechConfirmed {
                            press_id: actor.press_seq,
                        },
                        actor.session_start.elapsed(),
                    );
                }
                let _ = actor.sm.on_ptt_up(actor.session_start.elapsed());
                actor
                    .state_transitions
                    .push(actor.sm.state().canonical_label().to_string());

                if let Some(mut turn) = actor.active_turn.take() {
                    turn.tail_entered_at = Some(Instant::now());
                    if actor.needs_tail_silence_flush {
                        turn.tail_silence_chunks_remaining = LIVE_TAIL_FLUSH_CHUNKS;
                    } else {
                        turn.tail_silence_chunks_remaining = 0;
                        if !turn.end_turn().await {
                            actor.draining_turns.push_back(turn);
                            actor.fault = Some(("tail end failed".into(), true));
                            continue;
                        }
                    }
                    let tg = turn.turn_gen;
                    actor.draining_turns.push_back(turn);
                    (actor.on_event)(SessionEvent::TurnDraining {
                        turn_gen: tg,
                        state: actor.sm.state(),
                    });
                }
            }
        }
    }

    let raw_live = actor.sm.state() == TransportState::PassthroughLive;
    if actor.stage.is_some() {
        actor.sm.force_release_ptt(
            ForceReleaseReason::StopSession,
            actor.session_start.elapsed(),
        );
    }
    if let Some(cap) = &mut actor.mic_capture {
        cap.set_capture_active(false);
        cap.cancel();
    }
    actor.preroll.reset_idle();
    let teardown = actor.stage.as_mut().map(VoiceStage::invalidate_all_sync);
    actor.sm.stop_session(actor.session_start.elapsed());
    (actor.on_event)(SessionEvent::Stopping);
    if let Some(output) = &playback {
        if raw_live || actor.stage.is_some() || actor.audio_error.is_some() {
            for turn in actor
                .active_turn
                .iter_mut()
                .chain(&mut actor.draining_turns)
            {
                turn.voice = None;
            }
            actor.playback_queue.clear_all();
            output.flush_barge_in();
        } else {
            output.wait_for_drain(Duration::from_secs(2));
        }
        pipeline_stats = output.stats();
    }
    if let Some(handle) = teardown {
        handle.shutdown().await;
    }
    actor
        .timings
        .resolve(None, None, actor.window, &mut actor.on_event);
    if let Some(mut t) = actor.active_turn.take() {
        t.cancel(&mut accumulate_conn_usage);
    }
    while let Some(mut t) = actor.draining_turns.pop_front() {
        t.cancel(&mut accumulate_conn_usage);
    }
    if let Some((cg, c, _)) = actor.ready_client.take() {
        accumulate_conn_usage(&c);
        c.close_connection(cg);
    }
    let aec = actor
        .mic_capture
        .as_ref()
        .and_then(|mic| mic.source.as_ref())
        .map(|cap| cap.report(effective_aec_config))
        .or(last_capture_report)
        .unwrap_or_else(|| capture_report(None, effective_aec_config));
    drop(actor.mic_capture);
    actor
        .state_transitions
        .push(actor.sm.state().canonical_label().to_string());

    (actor.on_event)(SessionEvent::SessionStopped {
        turns_completed: actor.turns_completed,
        prompt_audio_tokens: total_prompt_audio_tokens,
        response_audio_tokens: total_response_audio_tokens,
        estimated_audio_cost_usd: total_cost_usd,
    });

    if let Some(error) = actor.audio_error {
        return Err(error);
    }
    Ok(SessionReport {
        pipeline: config.pipeline.as_str().to_string(),
        mock_local: config.mock_local,
        provider: if config.mock_local {
            "local-mock".into()
        } else {
            config.provider.as_str().into()
        },
        credential_source: config.credential_source,
        model: config.model_id,
        source_lang: config.source_lang,
        source_lang_mode: source_lang_mode
            .map_or("cancelled", SourceLangDeliveryMode::label)
            .into(),
        target_lang: actor.current_lang,
        input_source: input_source_label,
        turns_completed: actor.turns_completed,
        state_transitions: actor.state_transitions,
        input_transcripts: actor.all_input_transcripts,
        output_transcripts: actor.all_output_transcripts,
        prompt_audio_tokens: total_prompt_audio_tokens,
        response_audio_tokens: total_response_audio_tokens,
        estimated_audio_cost_usd: total_cost_usd,
        driver_tr24_isolation_passed: driver_ready,
        audio_pipeline: pipeline_stats,
        aec,
        passed: actor.turns_completed >= 1 && actor.sm.state() == TransportState::Disconnected,
    })
}

use crate::profile::{ProfileKey, ProfileRef};
use crate::voice_stage::StepTier;
use crate::xvc::{prepare_voice, Cancellation, PreparationError, VoiceStageSource};

pub struct PersonalVoiceLaunch {
    pub runtime_dir: Option<PathBuf>,
    pub tier: StepTier,
    pub profile_ref: ProfileRef,
    pub profile_key: ProfileKey,
    pub profile_store_root: PathBuf,
}
impl fmt::Debug for PersonalVoiceLaunch {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.debug_struct("PersonalVoiceLaunch")
            .field("tier", &self.tier)
            .field("profile_key", &"<redacted>")
            .finish_non_exhaustive()
    }
}

fn validate_personal_voice(config: &SessionConfig) -> Result<(), RuntimeError> {
    if config.pipeline != TranslationPipeline::LivePrompt
        || config.voice_name.is_some()
        || config.backup_pipeline == Some(TranslationPipeline::LiveTranslate)
    {
        return Err(RuntimeError::Config(
            "Personal voice requires LivePrompt without a preset or LiveTranslate fallback".into(),
        ));
    }
    Ok(())
}

pub async fn run_session_with_personal_voice<F: FnMut(SessionEvent)>(
    config: SessionConfig,
    launch: PersonalVoiceLaunch,
    rx_cmd: mpsc::Receiver<SessionCommand>,
    on_event: F,
) -> Result<SessionReport, RuntimeError> {
    run_session_with_personal_voice_and_prepare(
        config,
        launch,
        rx_cmd,
        on_event,
        |launch, cancel| async move {
            let source = VoiceStageSource::EncryptedProfile {
                profile_ref: launch.profile_ref,
                profile_key: launch.profile_key,
                profile_store_root: launch.profile_store_root,
            };
            prepare_voice(
                launch.runtime_dir.as_deref(),
                launch.tier,
                source,
                &[],
                &cancel,
            )
            .await
            .map(|(stage, _)| stage)
        },
    )
    .await
}

pub async fn run_session_with_personal_voice_and_prepare<F, P, Fut>(
    config: SessionConfig,
    launch: PersonalVoiceLaunch,
    rx_cmd: mpsc::Receiver<SessionCommand>,
    on_event: F,
    prepare_fn: P,
) -> Result<SessionReport, RuntimeError>
where
    F: FnMut(SessionEvent),
    P: FnOnce(PersonalVoiceLaunch, Cancellation) -> Fut,
    Fut: Future<Output = Result<VoiceStage, PreparationError>>,
{
    run_session_with_personal_voice_and_devices(
        config,
        launch,
        rx_cmd,
        on_event,
        prepare_fn,
        || {
            let manifest =
                load_device_manifest().map_err(|e| RuntimeError::Audio(e.to_string()))?;
            Ok(SystemDevices::new(manifest))
        },
    )
    .await
}

pub async fn run_session_with_personal_voice_and_devices<F, P, Fut, D: DeviceSource>(
    config: SessionConfig,
    launch: PersonalVoiceLaunch,
    mut rx_cmd: mpsc::Receiver<SessionCommand>,
    mut on_event: F,
    prepare_fn: P,
    devices: impl FnOnce() -> Result<D, RuntimeError>,
) -> Result<SessionReport, RuntimeError>
where
    F: FnMut(SessionEvent),
    P: FnOnce(PersonalVoiceLaunch, Cancellation) -> Fut,
    Fut: Future<Output = Result<VoiceStage, PreparationError>>,
{
    validate_personal_voice(&config)?;
    let deadline = tokio::time::Instant::now() + Duration::from_secs(30);
    on_event(SessionEvent::PreparingVoice {
        step_ms: launch.tier.ms() as u16,
    });
    let cancel = Cancellation::default();
    let result = {
        let preparing = prepare_fn(launch, cancel.clone());
        tokio::pin!(preparing);
        loop {
            tokio::select! {
                biased;
                cmd = rx_cmd.recv() => match cmd {
                    Some(SessionCommand::Stop | SessionCommand::ScreenLock) | None => {
                        cancel.cancel();
                        break Err(PreparationError::Cancelled);
                    }
                    Some(_) => {}
                },
                () = tokio::time::sleep_until(deadline) => {
                    cancel.cancel();
                    break Err(PreparationError::Timeout);
                }
                ready = &mut preparing => {
                    if tokio::time::Instant::now() >= deadline {
                        break Err(PreparationError::Timeout);
                    }
                    break ready;
                }
            }
        }
    };
    match result {
        Ok(stage) => {
            Box::pin(run_actor(
                config,
                rx_cmd,
                on_event,
                devices()?,
                AiLiveClient::connect_ready,
                Some(stage),
                #[cfg(test)]
                Default::default(),
            ))
            .await
        }
        Err(error) => {
            let code = match error {
                PreparationError::Cancelled => None,
                PreparationError::Timeout => Some("timeout"),
                PreparationError::Profile(_) => Some("profile_failed"),
                PreparationError::Worker(_) => Some("worker_failed"),
                PreparationError::Setup(ref err) => Some(err.safe_code()),
                PreparationError::Quality(_) => Some("recording_rejected"),
            };
            if let Some(code) = code {
                on_event(SessionEvent::VoicePreparationFailed {
                    code: code.into(),
                    message: error.to_string(),
                });
            }
            on_event(SessionEvent::SessionStopped {
                turns_completed: 0,
                prompt_audio_tokens: 0,
                response_audio_tokens: 0,
                estimated_audio_cost_usd: 0.0,
            });
            Ok(unstarted_report(config))
        }
    }
}

fn unstarted_report(config: SessionConfig) -> SessionReport {
    SessionReport {
        pipeline: config.pipeline.as_str().into(),
        mock_local: config.mock_local,
        provider: if config.mock_local {
            "local-mock".into()
        } else {
            config.provider.as_str().into()
        },
        credential_source: config.credential_source,
        model: config.model_id,
        source_lang: config.source_lang,
        source_lang_mode: "cancelled".into(),
        target_lang: config.target_lang,
        input_source: "not_started".into(),
        turns_completed: 0,
        state_transitions: vec![],
        input_transcripts: vec![],
        output_transcripts: vec![],
        prompt_audio_tokens: 0,
        response_audio_tokens: 0,
        estimated_audio_cost_usd: 0.0,
        driver_tr24_isolation_passed: false,
        audio_pipeline: StreamingPipelineStats {
            route: "not_started".into(),
            output_sample_rate: 0,
            pushed_output_samples: 0,
            output_underruns: 0,
            loopback_captured_samples: 0,
            loopback_peak: 0.0,
        },
        aec: Value::Null,
        passed: false,
    }
}

#[cfg(test)]
mod tests;

#[cfg(test)]
mod translator_tests;
