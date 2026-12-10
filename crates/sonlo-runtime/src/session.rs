//! Single-actor real-time push-to-talk translation session orchestrator.

use std::fmt;
use std::path::PathBuf;

use serde::{Deserialize, Serialize};
use serde_json::{json, Value};
use thiserror::Error;
use tokio::sync::mpsc;
use zeroize::Zeroizing;

use sonlo_ai::client::{AiProviderKind, SourceLangDeliveryMode};
use sonlo_audio::capture::AecConfig;
use sonlo_audio::virtual_mic::StreamingPipelineStats;
use sonlo_core::types::TransportState;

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
        device_filter: Option<String>,
        aec_config: AecConfig,
    },
    WavPlaylist(Vec<PathBuf>),
    SyntheticMockVoice,
}

/// Runtime configuration for [`run_session`].
#[derive(Clone)]
pub struct SessionConfig {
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
    PttUp,
    SpaceKeyEvent,
    ToggleInputMode,
    SetTargetLanguage(String),
    CycleLanguage,
    ScreenLock,
    Stop,
}

/// Startup metadata emitted once the initial live connection completes setup.
#[derive(Debug, Clone)]
pub struct SessionStartupInfo {
    pub provider: AiProviderKind,
    pub credential_source: String,
    pub model_id: String,
    pub source_lang: Option<String>,
    pub source_lang_mode: SourceLangDeliveryMode,
    pub target_lang: String,
    pub mode: PttInputMode,
    pub route: String,
    pub input_source: String,
    pub aec_status: String,
    pub echo_advisory: Option<String>,
    pub bluetooth_mic_warning: bool,
    pub mock_local: bool,
    pub initial_state: TransportState,
}

/// Typed lifecycle and diagnostic events emitted by [`run_session`].
#[derive(Clone)]
pub enum SessionEvent {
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
            Self::ScreenLockForcedRelease { state } => f
                .debug_struct("ScreenLockForcedRelease")
                .field("state", state)
                .finish(),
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
    /// Serializes this report into the exact 20-key CLI `P0-PTT-E2E` JSON contract.
    pub fn to_ptt_e2e_json(&self) -> Value {
        json!({
            "probe": "P0-PTT-E2E",
            "mock_local": self.mock_local,
            "provider": self.provider,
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

/// Runs the single-actor real-time translation session until stopped or `auto_exit_after_turns` is reached.
pub async fn run_session<F>(
    _config: SessionConfig,
    _rx_cmd: mpsc::Receiver<SessionCommand>,
    _on_event: F,
) -> Result<SessionReport, RuntimeError>
where
    F: FnMut(SessionEvent),
{
    Err(RuntimeError::Config(
        "session runtime not yet implemented".into(),
    ))
}
