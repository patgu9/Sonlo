//! Single-actor real-time push-to-talk translation session orchestrator.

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
use crate::timing::{host_press, ptt_timing_enabled, TurnTiming, TurnTimingTracker};
use crate::{voice_stage::VoiceTurn, VoiceStage};
use crate::diagnostics::{capture_report, format_aec_status_line, speaker_echo_advisory};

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
    async fn send_speech(&self, turn_gen: u64, pcm: &[i16], timing: Option<&Arc<sonlo_ai::client::NetworkTiming>>) -> Result<(), AiError> {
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

    async fn send_speech(&self, turn_gen: u64, pcm: &[i16], timing: Option<&Arc<sonlo_ai::client::NetworkTiming>>) -> Result<(), AiError> {
        self.send_speech(turn_gen, pcm, timing).await
    }
    async fn end_turn(&self, turn_gen: u64) -> Result<(), AiError> {
        self.end_turn(turn_gen).await
    }
}

fn forward_server_events(
    client: &mut impl SessionTranslator,
    lang_ver: u64,
    tx_events: &mpsc::Sender<TaggedServerEvent>,
) {
    let conn_gen = client.conn_gen();
    if let Some(mut rx) = client.take_event_receiver() {
        let tx = tx_events.clone();
        tokio::spawn(async move {
            while let Some(ev) = rx.recv().await {
                if tx
                    .send(TaggedServerEvent {
                        conn_gen,
                        lang_ver,
                        event: ev,
                    })
                    .await
                    .is_err()
                {
                    break;
                }
            }
        });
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

impl<T: SessionTranslator> TurnSession<T> {
    fn new(turn_gen: u64, timing: Option<Arc<TurnTiming>>, stage: Option<&VoiceStage>) -> Self {
        Self {
            voice: stage.map(|_| VoiceTurn::default()),
            completion: None,
            timing,
            turn_gen,
            conn_gen: None,
            connected_at: None,
            client: None,
            pending_uplink: VecDeque::new(),
            turn_started: false,
            sent_any_audio: false,
            started_at: Instant::now(),
            first_audio_latency_ms: None,
            last_audible_audio_at: None,
            non_silent_downlink_frames: 0,
            consecutive_silent_samples_24k: 0,
            tail_silence_chunks_remaining: 0,
            tail_silence_chunks_sent: 0,
            tail_end_turn_sent: false,
            tail_end_turn_sent_at: None,
            tail_entered_at: None,
            input_buf: String::new(),
            output_buf: String::new(),
            input_finished: false,
            output_finished: false,
            dump_in_16k: Vec::new(),
            dump_out_24k: Vec::new(),
        }
    }

    fn complete(&mut self, reason: &'static str, stage: Option<&VoiceStage>) {
        if self.completion.is_none() {
            self.completion = Some(reason);
            if let (Some(voice), Some(stage)) = (&mut self.voice, stage) {
                // Submission failures are terminal and observed by poll in this actor iteration.
                let _ = voice.finish(stage);
            }
        }
    }

    fn cancel(&mut self, accumulate_usage: &mut impl FnMut(&T)) {
        if let Some(client) = self.client.take() {
            let conn_gen = client.conn_gen();
            client.invalidate_turn(conn_gen, self.turn_gen);
            accumulate_usage(&client);
            client.close_connection(conn_gen);
        }
    }

    async fn attach_client(
        &mut self,
        conn_gen: u64,
        connected_at: Instant,
        client: T,
    ) -> bool {
        if let Some(timing) = &self.timing { let _ = timing.conn_gen.set(conn_gen); }
        self.conn_gen = Some(conn_gen);
        self.connected_at = Some(connected_at);
        self.client = Some(client);
        while let Some(chunk) = self.pending_uplink.pop_front() {
            if !self.send_or_buffer_pcm16(chunk, false).await {
                return false;
            }
        }
        true
    }

    async fn end_turn(&mut self) -> bool {
        if let Some(client) = &self.client {
            self.tail_end_turn_sent = true;
            self.tail_end_turn_sent_at = Some(Instant::now());
            self.consecutive_silent_samples_24k = 0;
            return matches!(
                tokio::time::timeout(OUTBOUND_SEND_TIMEOUT, client.end_turn(self.turn_gen)).await,
                Ok(Ok(()))
            );
        }
        true
    }

    async fn send_or_buffer_pcm16(&mut self, pcm16: Vec<i16>, record_dump: bool) -> bool {
        if pcm16.is_empty() {
            return true;
        }
        if record_dump {
            self.dump_in_16k.extend_from_slice(&pcm16);
        }
        if let Some(ref client) = self.client {
            // A silent press must leave the socket reusable, with no open activity.
            if !self.turn_started {
                if !matches!(
                    tokio::time::timeout(OUTBOUND_SEND_TIMEOUT, client.start_turn(self.turn_gen))
                        .await,
                    Ok(Ok(()))
                ) {
                    return false;
                }
                self.turn_started = true;
            }
            match tokio::time::timeout(
                OUTBOUND_SEND_TIMEOUT,
                client.send_speech(
                    self.turn_gen,
                    &pcm16,
                    self.timing.as_ref().map(|t| &t.network),
                ),
            )
            .await
            {
                Ok(Ok(())) => {
                    self.sent_any_audio = true;
                    true
                }
                _ => false,
            }
        } else {
            while self.pending_uplink.len() >= MAX_PENDING_UPLINK_CHUNKS {
                self.pending_uplink.pop_front();
            }
            self.pending_uplink.push_back(pcm16);
            true
        }
    }
}

fn comfort_flush_chunk_20ms(chunk_idx: u32) -> [i16; PTT_TICK_SAMPLES_16K] {
    let mut buf = [0i16; PTT_TICK_SAMPLES_16K];
    let mut state = chunk_idx.wrapping_mul(0x9E37_79B9) ^ 0xA5A5_1234;
    for s in &mut buf {
        state = state.wrapping_mul(1_664_525).wrapping_add(1_013_904_223);
        let r = ((state >> 29) & 0b11) as i16;
        *s = r - 1;
    }
    buf
}

fn dump_turn_audio_if_enabled(dir: Option<&Path>, turn: &TurnSession<impl SessionTranslator>) {
    let Some(dir) = dir else {
        return;
    };
    if !turn.dump_in_16k.is_empty() {
        let p = dir.join(format!("turn_{}_in_16k.wav", turn.turn_gen));
        if let Err(e) = write_pcm16_wav(&p, 16_000, &turn.dump_in_16k) {
            tracing::warn!(error = %e, path = %p.display(), "failed to dump turn input WAV");
        }
    }
    if !turn.dump_out_24k.is_empty() {
        let p = dir.join(format!("turn_{}_out_24k.wav", turn.turn_gen));
        if let Err(e) = write_pcm16_wav(&p, 24_000, &turn.dump_out_24k) {
            tracing::warn!(error = %e, path = %p.display(), "failed to dump turn output WAV");
        }
    }
}

#[derive(Clone, Copy)]
enum PlaybackEnd {
    Complete { has_follower: bool },
    Cancel,
}

fn flush_turn_to_output<F>(
    done_tg: u64,
    end: PlaybackEnd,
    timings: &mut TurnTimingTracker,
    window: Duration,
    playback_queue: &mut OrderedTurnAudioQueue,
    output_pipeline: &impl Output,
    on_event: &mut F,
) where
    F: FnMut(SessionEvent),
{
    let was_head = playback_queue.head_turn_gen() == Some(done_tg);
    let (unblocked, has_follower, cancelled) = match end {
        PlaybackEnd::Complete { has_follower } => (playback_queue.mark_turn_complete(done_tg), has_follower, None),
        PlaybackEnd::Cancel => (playback_queue.cancel_turn(done_tg), false, Some(done_tg)),
    };
    let first = |tg| timings.0.get(&tg).map(|t| &t.written);
    if was_head && cancelled.is_none() {
        let followed_by_audio = !unblocked.is_empty() || has_follower;
        output_pipeline.finish_turn_observed(
            if followed_by_audio {
                INTER_TURN_PAUSE_MS
            } else {
                0
            },
            first(done_tg),
        );
    }

    let current_head = playback_queue.head_turn_gen();
    let total_unblocked = unblocked.len();
    for (idx, (next_tg, chunks)) in unblocked.into_iter().enumerate() {
        if !chunks.is_empty() {
            on_event(SessionEvent::QueuedTurnUnblocked {
                done_turn_gen: done_tg,
                next_turn_gen: next_tg,
                buffered_chunks: chunks.len(),
            });
            for ch in chunks {
                output_pipeline.push_pcm24k_observed(&ch, first(next_tg));
            }
        }
        let next_already_completed = current_head != Some(next_tg);
        if next_already_completed {
            let more_follow = idx + 1 < total_unblocked || current_head.is_some() || has_follower;
            output_pipeline.finish_turn_observed(
                if more_follow { INTER_TURN_PAUSE_MS } else { 0 },
                first(next_tg),
            );
        }
    }

    timings.resolve(current_head, cancelled, window, on_event);
    if cancelled.is_none() && !has_follower && playback_queue.is_empty() {
        output_pipeline.mark_turn_draining();
    }
}

type PreconnectReceiver<T> = oneshot::Receiver<Result<PreconnectReady<T>, (u64, String)>>;

fn spawn_preconnect_task<T: SessionTranslator + 'static>(
    conn_gen: u64,
    lang: String,
    lang_ver: u64,
    connection: impl Future<Output = Result<(T, SourceLangDeliveryMode), AiError>> + Send + 'static,
) -> PreconnectReceiver<T> {
    let (tx, rx) = oneshot::channel();
    tokio::spawn(async move {
        let res = connection
            .await
            .map(|(client, _mode)| PreconnectReady {
                conn_gen,
                lang,
                lang_ver,
                client,
                connected_at: Instant::now(),
            })
            .map_err(|e| (conn_gen, e.to_string()));
        if let Err(Ok(ready)) = tx.send(res) {
            ready.client.close_connection(ready.conn_gen);
        }
    });
    rx
}

fn client_config(config: &SessionConfig, lang: &str) -> AiClientConfig {
    AiClientConfig {
        voice_name: config.voice_name.clone(),
        provider: config.provider,
        model: config.model_id.clone(),
        endpoint_url: config.endpoint_url.clone(),
        source_language: config.source_lang.clone(),
        system_prompt: config.system_prompt.clone(),
        terms_prompt: config.terms_prompt.clone(),
        ..AiClientConfig::for_pipeline(
            config.pipeline,
            lang,
            config.pipeline.default_endpointing_mode(),
        )
    }
}


async fn open_mic<D: DeviceSource>(
    devices: &D,
    selected: &sonlo_audio::devices::AudioDeviceInfo,
    follow_default: bool,
    manifest: &sonlo_core::types::DeviceManifest,
    config: AecConfig,
) -> Result<MicInput<ActorInput<D::Input>>, RuntimeError> {
    let mic = if D::SYSTEM_CAPTURE {
        let (opened, owner) = capture_health::start(selected.uid.clone(), follow_default, manifest.clone(), config).await?;
        ActorInput::system(opened, owner)
    } else {
        let (cap, cons) = devices.open_input(selected, follow_default, config)?;
        MicInput::new(ActorInput::Device(cap), cons)
    };
    if mic.source.as_ref().is_none_or(|cap| cap.telemetry().device_uid != selected.uid) || mic.failed() {
        return Err(RuntimeError::Audio("input changed during startup".into()));
    }
    Ok(mic)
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
    run_actor(config, rx_cmd, on_event, devices, AiLiveClient::connect_ready, None,
        #[cfg(test)] Default::default(),
    ).await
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
    run_actor(config, rx_cmd, on_event, SystemDevices::new(manifest), AiLiveClient::connect_ready, Some(stage),
        #[cfg(test)] Default::default(),
    ).await
}

async fn run_actor<T, F, C, Fut, D: DeviceSource>(
    mut config: SessionConfig,
    mut rx_cmd: mpsc::Receiver<SessionCommand>,
    mut on_event: F,
    mut devices: D,
    connect: C,
    stage: Option<VoiceStage>,
    #[cfg(test)] (mut fixture, mut recording): (Option<capture_health_tests::Fixture>, tests::Recording),
) -> Result<SessionReport, RuntimeError>
where
    T: SessionTranslator + 'static,
    F: FnMut(SessionEvent),
    C: Fn(u64, u64, Zeroizing<String>, AiClientConfig, Duration) -> Fut + Send,
    Fut: Future<Output = Result<(T, SourceLangDeliveryMode), AiError>> + Send + 'static,
{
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
        crate::devices::DeviceSnapshot { inputs: Vec::new(), writer_id: None }
    } else {
        devices.observations().recv().await.ok_or_else(|| RuntimeError::Audio("device observer stopped".into()))?
    };
    let driver_ready = initial.writer_id.is_some();
    let qualified = qualify_input_devices(&initial.inputs, &manifest);
    let mut binding = InputBinding::Scripted;

    if let Some(ref dir) = config.dump_audio_dir {
        std::fs::create_dir_all(dir)?;
    }

    // Opening Bluetooth hands-free input can change the output sample rate.
    // Let the profile settle before the monitor queries the output configuration.
    let mut scripted_wavs_16k = Vec::<Vec<f32>>::new();
    let mut mic_capture = None;
    let mut has_input_wav = false;
    let mut effective_aec_config = config.aec_config;

    let input_source_label = match &config.input_source {
        SessionInputSource::WavPlaylist(paths) => {
            has_input_wav = !paths.is_empty();
            scripted_wavs_16k.reserve(paths.len());
            for wav_path in paths {
                let (sr, pcm16) = read_pcm16_wav(wav_path)?;
                let f32_samples = pcm16_to_f32(&pcm16);
                let resampled = if sr == 16_000 {
                    f32_samples
                } else {
                    let mut rs = StreamingMonoResampler::new(sr, 16_000);
                    let mut out = rs.push(&f32_samples);
                    out.extend(rs.flush());
                    out
                };
                scripted_wavs_16k.push(resampled);
            }
            if paths.len() == 1 {
                format!("WAV file ({})", paths[0].display())
            } else {
                format!("WAV playlist ({} files)", paths.len())
            }
        }
        SessionInputSource::PhysicalMic {
            selector,
            aec_config,
        } => {
            effective_aec_config = *aec_config;
            let open = async {
                let follow_default = matches!(selector, None | Some(MicSelector::SystemDefault));
                let selected = select_qualified_physical_mic(
                    &qualified,
                    Some(selector.as_ref().unwrap_or(&MicSelector::SystemDefault)),
                )
                .map_err(|error| {
                    if follow_default {
                        RuntimeError::Audio(error.to_string())
                    } else {
                        RuntimeError::Core(error)
                    }
                })?;
                binding = if follow_default {
                    InputBinding::Default
                } else {
                    InputBinding::Fixed(selected.uid.clone())
                };
                let selected = binding.resolve(&qualified).ok().flatten()
                    .ok_or_else(|| RuntimeError::Audio("input unavailable".into()))?;
                open_mic(&devices, selected, follow_default, &manifest, *aec_config).await
            };
            #[cfg(test)]
            let mic = if let Some(f) = &mut fixture {
                ActorInput::system(f.initial.take().expect("initial mic"), capture_health::Owner::new(f.requests.clone(), None))
            } else { open.await? };
            #[cfg(not(test))]
            let mic = open.await?;
            let telemetry = mic.source.as_ref().expect("opened").telemetry();
            if telemetry.bluetooth_mic_warning {
                tokio::time::sleep(Duration::from_millis(180)).await;
            }
            let sample_rate = telemetry.sample_rate;
            let label = format!(
                "{} ({sample_rate} Hz -> 16 kHz rubato SincFixedIn, backend={})",
                telemetry.device_name,
                telemetry.active_backend.as_str(),
            );
            mic_capture = Some(mic);
            label
        }
        SessionInputSource::SyntheticMockVoice => "mock synthetic voice (16 kHz)".into(),
    };

    let sink_only = config.mock_local && !config.monitor_speakers;
    let expected_writer = initial.writer_id.filter(|_| !sink_only);
    let output_pipeline =
        devices.open_output(config.monitor_speakers, sink_only, expected_writer)?;
    #[cfg(test)]
    let output_pipeline = tests::SessionOutput(output_pipeline, recording.pending.clone(), recording.next_press.take().into());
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
    let mut current_lang = normalize_language_code(&config.target_lang)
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
        loop {
            // Check the queue again after the handshake resolves, before publishing or retrying.
            let command = tokio::select! {
                biased;
                command = rx_cmd.recv() => command,
                () = std::future::ready(()), if outcome.is_some() => break,
                snapshot = devices.observations().recv(), if !injected => {
                    startup_snapshot = Some(snapshot.ok_or_else(|| RuntimeError::Audio("device observer stopped".into()))?);
                    continue;
                }
                result = &mut attempt, if outcome.is_none() => {
                    outcome = Some(result);
                    continue;
                }
            };
            let Some(command) = command else {
                break 'setup None;
            };
            let press = matches!(
                command,
                SessionCommand::PttDown | SessionCommand::SpaceKeyEvent | SessionCommand::SpaceAt(_) | SessionCommand::MacDown(_) | SessionCommand::SignalDown(_)
            );
            if matches!(command, SessionCommand::Stop | SessionCommand::ScreenLock)
                || (using_backup && press)
                || pending.len() >= 128
            {
                if command == SessionCommand::ScreenLock {
                    sm.force_release_ptt(ForceReleaseReason::ScreenLock, session_start.elapsed());
                    if let Some(cap) = &mut mic_capture { cap.cancel(); }
                    output_pipeline.flush_barge_in();
                    state_transitions.push(sm.state().canonical_label().to_string());
                    on_event(SessionEvent::ScreenLockForcedRelease { state: sm.state() });
                }
                break 'setup None;
            }
            if press {
                backup = None;
            }
            pending.push_back(command);
        }
        match outcome.ok_or(sonlo_ai::AiError::Closed)? {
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
    let needs_tail_silence_flush = !config.mock_local && config.pipeline.requires_tail_silence_flush();
    let preconnect = |conn_gen, lang: &str, version| {
        let connection = connect(conn_gen, version, config.api_key.clone(), client_config(&config, lang), Duration::from_secs(10));
        spawn_preconnect_task(conn_gen, lang.to_owned(), version, connection)
    };
    let (mut tx_srv, mut rx_srv) = mpsc::channel::<TaggedServerEvent>(512);
    let source_lang_mode = initial_result.as_ref().map(|(_, mode)| *mode);
    let mut ready_client = initial_result.map(|(mut client, _)| {
        forward_server_events(&mut client, lang_ver, &tx_srv);
        (initial_conn_gen, client, Instant::now())
    });
    let mut preconnect_rx: Option<PreconnectReceiver<T>> = None;
    let mut preconnect_failures: u32 = 0;
    let mut next_preconnect_at: Option<Instant> = None;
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
        sm.handle_event(CoreEvent::SetupComplete {
            conn_gen: initial_conn_gen, lang_ver, preflight_recheck: pf.clone(),
        }, session_start.elapsed());
        state_transitions.push(sm.state().canonical_label().to_string());
        let telemetry = mic_capture.as_ref().and_then(|mic| mic.source.as_ref()).map(ActorInput::telemetry);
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
            echo_advisory: speaker_echo_advisory(telemetry, config.monitor_speakers, config.mock_local),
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
    let mut preroll = RollingPreRollEngine::new(preroll_config);
    let enabled = ptt_timing_enabled();
    let mut timings = TurnTimingTracker::default();
    let mut playback_queue = OrderedTurnAudioQueue::new();
    let mut active_turn: Option<TurnSession<T>> = None;
    let mut draining_turns: VecDeque<TurnSession<T>> = VecDeque::new();
    let mut final_hw_drain: Option<(u64, Instant, Option<Instant>)> = None;

    let mut press_seq = 0u64;
    let mut speech_confirmed_notified = false;
    let mut turns_completed = 0usize;
    let mut ptt_is_down = false;
    let mut explicit_hotkey_down = false;
    let mut terminal_toggle = false;
    let mut last_space_key_at: Option<Duration> = None;
    let mut toggle_quiet_until = None;
    let mut wav_cursor = 0usize;
    let mut active_wav_idx = 0usize;
    let mut next_wav_idx = 0usize;
    let mut all_input_transcripts = Vec::<String>::new();
    let mut all_output_transcripts = Vec::<String>::new();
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
    let mut audio_error = None;
    let mut input_lost = false;

    // All four boundaries run on the actor. Errors must leave through the common connection teardown.
    macro_rules! refresh_input {
        ($held:expr $(, $ready:ident)?) => {{
            let changed = match mic_capture.as_mut().map(|mic| mic.refresh($held)).transpose() {
                Ok(value) => value.unwrap_or(false),
                Err(error) => {
                    $($ready.client.close_connection($ready.conn_gen);)?
                    // An unplug can reach the format probe before the next device observation.
                    if D::SYSTEM_CAPTURE && !injected {
                        let inputs = sonlo_audio::devices::enumerate_cpal_input_devices();
                        let qualified = qualify_input_devices(&inputs, &manifest);
                        let current = mic_capture.as_ref().and_then(|mic| mic.source.as_ref());
                        if binding.resolve(&qualified).ok().flatten().is_none_or(|target| {
                            current.is_some_and(|cap| cap.telemetry().device_uid != target.uid)
                        }) {
                            input_lost = true;
                            continue;
                        }
                    }
                    audio_error = Some(error);
                    break;
                }
            };
            if changed {
                let Some(output_pipeline) = &playback else { continue; };
                if sm.state() == TransportState::PassthroughLive {
                    output_pipeline.flush_barge_in();
                }
                discard_input(&mut preroll, &mut active_turn, &mut draining_turns, |mut turn| {
                    let turn_gen = turn.turn_gen;
                    flush_turn_to_output(turn_gen, PlaybackEnd::Cancel, &mut timings, window, &mut playback_queue, output_pipeline, &mut on_event);
                    turn.cancel(&mut accumulate_conn_usage);
                    input_format::discard_turn(
                        &mut sm, turn_gen, session_start.elapsed(),
                        &mut state_transitions, &mut on_event,
                    );
                });
            }
            changed
        }};
    }

    let mut fault: Option<(String, bool)> = None;
    // A failed next socket must not interrupt the current translation or its tail.
    let mut next_socket_loss: Option<String> = None;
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
    let mut tail_fault: Option<(usize, String, bool)> = None;
    'session: loop {
        if source_lang_mode.is_none() { break; }
        if let Some((idx, reason, backpressure)) = tail_fault.take() {
            // No command or server event runs between detection and this cleanup.
            let tg = draining_turns[idx].turn_gen;
            if tg == sm.active_turn_gen() {
                fault = Some((reason, backpressure));
            } else {
                if let Some(mut turn) = draining_turns.remove(idx) {
                    turn.cancel(&mut accumulate_conn_usage);
                }
                on_event(SessionEvent::DrainingTurnDisconnected {
                    turn_gen: tg,
                    reason,
                });
                if let Some(output) = &playback {
                    if playback_queue.head_turn_gen() == Some(tg) { output.flush_barge_in(); }
                    flush_turn_to_output(tg, PlaybackEnd::Cancel, &mut timings, window, &mut playback_queue, output, &mut on_event);
                }
                sm.handle_event(
                    CoreEvent::TailRenderConfirmed { turn_gen: tg },
                    session_start.elapsed(),
                );
            }
        }
        if let Some((reason, backpressure_timeout)) = fault.take() {
            next_socket_loss = None;
            sm.safety_gate().sync_force_close_all();
            if let Some(cap) = &mut mic_capture { cap.cancel(); }
            if let Some(output) = &playback { output.flush_barge_in(); }
            playback_queue.clear_all();
            timings.resolve(None, None, window, &mut on_event);
            final_hw_drain = None;
            preroll.reset_idle();
            if let Some(conn_gen) = sm.active_conn_gen() {
                sm.handle_event(
                    CoreEvent::ConnectionLost {
                        conn_gen,
                        reason: reason.clone(),
                    },
                    session_start.elapsed(),
                );
            } else {
                sm.force_release_ptt(ForceReleaseReason::LostKeyUp, session_start.elapsed());
            }
            for mut turn in active_turn.take().into_iter().chain(draining_turns.drain(..)) {
                turn.cancel(&mut accumulate_conn_usage);
            }
            state_transitions.push(sm.state().canonical_label().to_string());
            on_event(SessionEvent::ConnectionDegraded {
                state: sm.state(),
                reason,
                backpressure_timeout,
            });
        }
        if sm.state() == TransportState::Ready && next_socket_loss.is_some() {
            apply_next_socket_loss(
                &mut sm,
                &mut next_socket_loss,
                ready_client.is_some(),
                &mut on_event,
            );
            state_transitions.push(sm.state().canonical_label().to_string());
        }
        if let Some(limit) = config.auto_exit_after_turns {
            if turns_completed >= limit
                && sm.state() == TransportState::Ready
                && draining_turns.is_empty()
                && final_hw_drain.is_none()
            {
                break;
            }
        }

        if offline_reason.is_none() && ready_client.is_none()
            && preconnect_rx.is_none()
            && next_preconnect_at.is_none_or(|t| Instant::now() >= t)
        {
            next_conn_gen += 1;
            let pre_cg = sm.standby_conn_gen().unwrap_or(next_conn_gen);
            next_conn_gen = next_conn_gen.max(pre_cg);
            preconnect_rx = Some(preconnect(pre_cg, &current_lang, lang_ver));
        }

        if matches!(
            sm.state(),
            TransportState::OfflineMuted | TransportState::PassthroughIdle
        ) && draining_turns.is_empty() && offline_reason.is_none()
        {
            let ready_is_fresh = ready_client
                .as_ref()
                .is_some_and(|(_, _, ts)| ts.elapsed() < READY_CLIENT_MAX_AGE);
            if ready_is_fresh {
                if let Ok(rec_actions) = sm.reconnect(session_start.elapsed()) {
                    if let Some(rec_cg) = rec_actions.iter().find_map(|a| match a {
                        CoreAction::PrewarmStandby { conn_gen, .. } => Some(*conn_gen),
                        _ => None,
                    }) {
                        let _ = sm.handle_event(
                            CoreEvent::StandbySetupComplete {
                                conn_gen: rec_cg,
                                lang_ver: sm.requested_lang_ver(),
                            },
                            session_start.elapsed(),
                        );
                        state_transitions.push(sm.state().canonical_label().to_string());
                        on_event(SessionEvent::ConnectionRecovered { state: sm.state() });
                    }
                }
            } else if let Some((cg, expired, _)) = ready_client.take() {
                accumulate_conn_usage(&expired);
                expired.close_connection(cg);
                continue;
            }
        }

        let input_error = std::mem::take(&mut input_lost) || mic_capture.as_ref().is_some_and(MicInput::failed);
        let writer_error = uses_writer && playback.as_ref().is_some_and(Output::failed);
        let blocked = held || ptt_is_down || key_zero_deadline.is_some()
            || sm.requires_key_zero_before_rearm()
            || mic_capture.as_mut().and_then(MicInput::health).is_some_and(|cap| cap.recovery.held);
        let mut drain_finished = false;
        tokio::select! {
            biased;
            observation = async {
                if input_error || writer_error {
                    Ok(None)
                } else if let Some(snapshot) = startup_snapshot.take() {
                    Ok(Some(snapshot))
                } else {
                    devices.observations().recv().await.map(Some).ok_or(())
                }
            }, if !injected => {
                let observer_closed = observation.is_err();
                let snapshot = observation.unwrap_or(None);
                let inputs = snapshot.as_ref().map(|s| qualify_input_devices(&s.inputs, &manifest));
                let target = inputs.as_ref().map_or(Err(DeviceReason::InputLost), |q| binding.resolve(q));
                let next_writer = snapshot.as_ref().and_then(|s| s.writer_id);
                let failure = if writer_error {
                    Some(DeviceReason::WriterLost)
                } else if let Err(reason) = target {
                    Some(reason)
                } else if uses_writer && (next_writer.is_none() || (offline_reason.is_none() && next_writer != writer_id)) {
                    Some(DeviceReason::WriterLost)
                } else if target.ok().flatten().is_some_and(|mic| {
                    mic_capture.as_ref().and_then(|mic| mic.source.as_ref()).is_some_and(|cap| cap.telemetry().device_uid != mic.uid)
                }) {
                    Some(DeviceReason::DefaultChanged)
                } else {
                    None
                };
                if let (Some(previous), Some(reason)) = (offline_reason, failure) {
                    if previous != reason {
                        offline_reason = Some(reason);
                        on_event(SessionEvent::DeviceStatusChanged { reason, state: sm.state() });
                    }
                } else if let Some(reason) = failure {
                    offline_reason = Some(reason);
                    stale_commands = rx_cmd.len() + pending.len();
                    if input_mode == PttInputMode::Toggle {
                        toggle_quiet_until = Some(Instant::now() + Duration::from_millis(config.hold_timeout_ms));
                    }
                    let mut invalid = pf.clone();
                    invalid.default_mic_loopback = reason == DeviceReason::Loopback;
                    invalid.virtual_mic_ready = reason != DeviceReason::WriterLost;
                    invalid.physical_mic_valid = reason == DeviceReason::WriterLost;
                    sm.handle_event(CoreEvent::DeviceStatusUpdated(invalid), session_start.elapsed());
                    if let Some(cap) = &mic_capture {
                        cap.set_capture_active(false);
                    }
                    if let Some(output) = &playback {
                        output.flush_barge_in();
                    }
                    preroll.reset_idle();
                    playback_queue.clear_all();
                    timings.resolve(None, None, window, &mut on_event);
                    preconnect_rx = None;
                    next_socket_loss = None;
                    final_hw_drain = None;
                    ptt_is_down = false;
                    start_ptt_down = None;
                    trigger_ptt_up = false;
                    if !held {
                        sm.set_physical_hotkey_pressed(false);
                    }
                    for turn in active_turn.take().into_iter().chain(draining_turns.drain(..)) {
                        if let Some(client) = turn.client {
                            client.invalidate_turn(client.conn_gen(), turn.turn_gen);
                            client.close_connection(client.conn_gen());
                            accumulate_conn_usage(&client);
                        }
                    }
                    // A recycled silent tap can still have its receiver attached to the old channel.
                    if let Some((cg, client, _)) = ready_client.take() {
                        client.close_connection(cg);
                        accumulate_conn_usage(&client);
                    }
                    // Detach every old receiver even if a later standby reuses its connection number.
                    (tx_srv, rx_srv) = mpsc::channel(512);
                    if let Some(cap) = mic_capture.take().and_then(|mic| mic.source) {
                        last_capture_report = Some(cap.report(effective_aec_config));
                    }
                    if uses_writer {
                        if let Some(output) = playback.take() {
                            pipeline_stats = output.stats();
                        }
                    }
                    state_transitions.push(sm.state().canonical_label().to_string());
                    on_event(SessionEvent::DeviceStatusChanged { reason, state: sm.state() });
                }
                if observer_closed {
                    return Err(RuntimeError::Audio("device observer stopped".into()));
                }
                if offline_reason.is_none() || (uses_writer && next_writer.is_none()) {
                    continue;
                }
                let Ok(target) = target else { continue; };
                let capture = if let Some(input) = target {
                    let Ok(mic) = open_mic(&devices, input, matches!(binding, InputBinding::Default), &manifest, effective_aec_config).await else { continue; };
                    Some(mic)
                } else {
                    None
                };
                if uses_writer {
                    let Ok(output) = devices.open_output(config.monitor_speakers, false, next_writer) else { continue; };
                    if output.writer_id() != next_writer || output.failed() {
                        continue;
                    }
                    writer_id = next_writer;
                    #[cfg(test)]
                    let output = tests::SessionOutput(output, recording.pending.clone(), None.into());
                    playback = Some(output);
                }
                mic_capture = capture;
                offline_reason = None;
                // Observations take priority over commands. Keep queued releases and controls
                // in order, but never start a new device with an earlier press.
                stale_commands = rx_cmd.len() + pending.len();
                sm.handle_event(CoreEvent::DeviceStatusUpdated(pf.clone()), session_start.elapsed());
                on_event(SessionEvent::DeviceStatusChanged { reason: DeviceReason::Restored, state: sm.state() });
                continue;
            }
            maybe_cmd = async {
                if let Some(command) = pending.pop_front() { Some(command) }
                else { rx_cmd.recv().await }
            } => {
                let Some(cmd) = maybe_cmd else { break; };
                let reject_press = stale_commands > 0 || offline_reason.is_some();
                stale_commands = stale_commands.saturating_sub(1);
                match cmd {
                    SessionCommand::Stop => {
                        break;
                    }
                    SessionCommand::ToggleInputMode => {
                        if blocked && key_zero_deadline.is_none()
                            && !(sm.requires_key_zero_before_rearm() && last_space_key_at.is_none()
                                && (!ptt_is_down || sm.state() == TransportState::OfflineMuted))
                        {
                            continue;
                        }
                        input_mode = match input_mode {
                            PttInputMode::Hold => PttInputMode::Toggle,
                            PttInputMode::Toggle => PttInputMode::Hold,
                        };
                        on_event(SessionEvent::InputModeChanged { mode: input_mode });
                    }
                    SessionCommand::SpaceKeyEvent | SessionCommand::SpaceAt(_) => {
                        terminal_toggle = input_mode == PttInputMode::Toggle;
                        if let Some(deadline) = &mut key_zero_deadline {
                            *deadline = capture_time() + hold_timeout;
                            continue;
                        }
                        if held && last_space_key_at.is_none() { continue; }
                        match input_mode {
                            PttInputMode::Hold => {
                                last_space_key_at = Some(capture_time());
                                if reject_press {
                                    held = true;
                                    on_event(SessionEvent::PttReleaseRequired);
                                    continue;
                                }
                                if !held && !ptt_is_down && !sm.requires_key_zero_before_rearm() {
                                    held = true;
                                    start_ptt_down = Some(cmd);
                                }
                            }
                            PttInputMode::Toggle => {
                                let now = Instant::now();
                                if reject_press || toggle_quiet_until.is_some_and(|deadline| now < deadline) {
                                    toggle_quiet_until = Some(now + hold_timeout);
                                    on_event(SessionEvent::PttReleaseRequired);
                                    continue;
                                }
                                if let Some(cap) = mic_capture.as_mut().and_then(MicInput::health).filter(|cap| cap.recovery.held) {
                                    let cancel = cap.recovery.wants_speech;
                                    cap.release();
                                    if cancel { continue; }
                                }
                                if ptt_is_down { trigger_ptt_up = true; }
                                else if !sm.requires_key_zero_before_rearm() { start_ptt_down = Some(cmd); }
                            }
                        }
                    }
                    SessionCommand::PttDown | SessionCommand::SignalDown(_) | SessionCommand::MacDown(_) => {
                        terminal_toggle = false;
                        last_space_key_at = None;
                        if reject_press || (held && !ptt_is_down) {
                            held = true;
                            on_event(SessionEvent::PttReleaseRequired);
                            continue;
                        }
                        held = true;
                        if !ptt_is_down && !sm.requires_key_zero_before_rearm() {
                            explicit_hotkey_down = true;
                            start_ptt_down = Some(cmd);
                        }
                    }
                    SessionCommand::PttUp => {
                        toggle_quiet_until = None;
                        held = false;
                        explicit_hotkey_down = false;
                        last_space_key_at = None;
                        if let Some(cap) = mic_capture.as_mut().and_then(MicInput::health) { cap.release(); }
                        if ptt_is_down { trigger_ptt_up = true; }
                        else {
                            sm.set_physical_hotkey_pressed(false);
                            key_zero_deadline = None;
                        }
                    }
                    SessionCommand::ScreenLock => {
                        let require_release = explicit_hotkey_down && (config.offline_voice_policy == sonlo_core::OfflineVoicePolicy::AllowOnFreshPress
                            || next_socket_loss.is_some()
                            || sm.active_press_id().is_none()
                            || sm.requires_key_zero_before_rearm()
                            || matches!(sm.state(), TransportState::OfflineMuted | TransportState::PassthroughIdle | TransportState::PassthroughLive));
                        // Screen lock must mute capture synchronously before any asynchronous teardown.
                        let _ = sm.force_release_ptt(ForceReleaseReason::ScreenLock, session_start.elapsed());
                        if let Some(cap) = &mut mic_capture {
                            cap.set_capture_active(false);
                            cap.cancel();
                        }
                        let was_keyboard_hold = key_zero_deadline.is_some()
                            || (blocked && input_mode == PttInputMode::Hold && last_space_key_at.is_some());
                        ptt_is_down = false;
                        last_space_key_at = None;
                        held = false;
                        if was_keyboard_hold {
                            key_zero_deadline = Some(capture_time() + hold_timeout);
                        } else if !require_release {
                            explicit_hotkey_down = false;
                            sm.set_physical_hotkey_pressed(false);
                        }
                        preroll.reset_idle();
                        for turn in active_turn.iter_mut().chain(&mut draining_turns) {
                            turn.voice = None;
                        }
                        playback_queue.clear_all();
                        if let Some(output_pipeline) = &playback {
                            output_pipeline.flush_barge_in();
                        }
                        timings.resolve(None, None, window, &mut on_event);
                        final_hw_drain = None;
                        if let Some(mut t) = active_turn.take() {
                            t.cancel(&mut accumulate_conn_usage);
                        }
                        while let Some(mut t) = draining_turns.pop_front() {
                            t.cancel(&mut accumulate_conn_usage);
                        }
                        apply_next_socket_loss(&mut sm, &mut next_socket_loss, ready_client.is_some(), &mut on_event);
                        state_transitions.push(sm.state().canonical_label().to_string());
                        on_event(SessionEvent::ScreenLockForcedRelease { state: sm.state() });
                    }
                    SessionCommand::SetTargetLanguage(_) | SessionCommand::CycleLanguage => {
                        if offline_reason.is_none() && !blocked && sm.state() == TransportState::Ready && draining_turns.is_empty() && final_hw_drain.is_none() {
                            let requested_lang = if let SessionCommand::SetTargetLanguage(lang) = cmd {
                                lang
                            } else {
                                let next_idx = lang_cycle
                                    .iter()
                                    .position(|&lang| lang == current_lang)
                                    .map_or(0, |i| (i + 1) % lang_cycle.len());
                                lang_cycle[next_idx].to_owned()
                            };
                            match sm.set_target_language(&requested_lang, session_start.elapsed()) {
                                Ok((new_lang_ver, lang_actions)) => {
                                    if lang_actions.is_empty() && new_lang_ver == lang_ver {
                                        on_event(SessionEvent::LanguageReady {
                                            target_lang: current_lang.clone(),
                                            state: sm.state(),
                                        });
                                    } else {
                                        let normalized = sm
                                            .state_snapshot()
                                            .pending_target_language
                                            .unwrap_or(requested_lang);
                                        current_lang = normalized;
                                        lang_ver = new_lang_ver;
                                        if let Some((cg, old_c, _)) = ready_client.take() {
                                            accumulate_conn_usage(&old_c);
                                            old_c.close_connection(cg);
                                        }
                                        preconnect_failures = 0;
                                        next_preconnect_at = None;
                                        let standby_cg = lang_actions
                                            .iter()
                                            .find_map(|a| match a {
                                                CoreAction::PrewarmStandby { conn_gen, .. } => {
                                                    Some(*conn_gen)
                                                }
                                                _ => None,
                                            })
                                            .or_else(|| sm.standby_conn_gen())
                                            .unwrap_or_else(|| {
                                                next_conn_gen += 1;
                                                next_conn_gen
                                            });
                                        next_conn_gen = next_conn_gen.max(standby_cg);
                                        preconnect_rx = Some(preconnect(standby_cg, &current_lang, lang_ver));
                                        on_event(SessionEvent::LanguageSwitching {
                                            target_lang: current_lang.clone(),
                                            lang_ver,
                                        });
                                    }
                                }
                                Err(err) => {
                                    on_event(SessionEvent::LanguageSwitchRejected {
                                        busy: false,
                                        reason: err.to_string(),
                                    });
                                }
                            }
                        } else {
                            on_event(SessionEvent::LanguageSwitchRejected {
                                busy: true,
                                reason: "session is currently translating or draining tail".into(),
                            });
                        }
                    }
                }
            }

            pre_res = async {
                if let Some(ref mut rx) = preconnect_rx {
                    rx.await
                } else {
                    std::future::pending().await
                }
            } => {
                preconnect_rx = None;
                let waiting_active = active_turn.as_ref().is_some_and(|t| t.client.is_none());
                let waiting_tail = draining_turns.iter().position(|t| t.client.is_none());
                let waiting = waiting_active
                    || (sm.state() == TransportState::Ready && ready_client.is_none());
                match pre_res {
                    Ok(Ok(mut ready)) if ready.lang == current_lang && ready.lang_ver == lang_ver => {
                        refresh_input!(ptt_is_down, ready);
                        forward_server_events(&mut ready.client, lang_ver, &tx_srv);
                        next_socket_loss = None;
                        preconnect_failures = 0;
                        next_preconnect_at = None;
                        if sm.standby_conn_gen() == Some(ready.conn_gen) {
                            let recovering = matches!(sm.state(), TransportState::OfflineMuted | TransportState::PassthroughIdle);
                            let promo_actions = sm.handle_event(
                                CoreEvent::StandbySetupComplete {
                                    conn_gen: ready.conn_gen,
                                    lang_ver: ready.lang_ver,
                                },
                                session_start.elapsed(),
                            );
                            if promo_actions.iter().any(|a| matches!(a, CoreAction::DiscardPendingAudio)) {
                                fault = Some(("pending speech cancelled".into(), false));
                                ready.client.close_connection(ready.conn_gen);
                                continue;
                            }
                            if promo_actions.iter().any(|a| matches!(a, CoreAction::StateChanged(_))) {
                                state_transitions.push(sm.state().canonical_label().to_string());
                                if recovering && sm.state() == TransportState::Ready {
                                    on_event(SessionEvent::ConnectionRecovered { state: sm.state() });
                                }
                                on_event(SessionEvent::LanguageReady {
                                    target_lang: current_lang.clone(),
                                    state: sm.state(),
                                });
                            }
                        }
                        if let Some(t) = active_turn.as_mut().filter(|t| t.client.is_none()) {
                            if !t
                                .attach_client(ready.conn_gen, ready.connected_at, ready.client)
                                .await
                            {
                                fault = Some(("initial audio flush failed".into(), true));
                                continue;
                            }
                        } else if let Some((idx, t)) = draining_turns.iter_mut().enumerate().find(|(_, t)| t.client.is_none()) {
                            let ok = t
                                .attach_client(ready.conn_gen, ready.connected_at, ready.client)
                                .await;
                            if !ok {
                                tail_fault = Some((idx, "tail attach failed".into(), true));
                                continue;
                            }
                            if !needs_tail_silence_flush && !t.tail_end_turn_sent {
                                t.tail_silence_chunks_remaining = 0;
                                if !t.end_turn().await {
                                    tail_fault = Some((idx, "tail end failed".into(), true));
                                    continue;
                                }
                            }
                        } else {
                            ready_client = Some((ready.conn_gen, ready.client, ready.connected_at));
                        }
                    }
                    Ok(Ok(obsolete)) => {
                        obsolete.client.close_connection(obsolete.conn_gen);
                    }
                    Ok(Err((failed_cg, err))) => {
                        preconnect_failures = preconnect_failures.saturating_add(1);
                        let shift = preconnect_failures.saturating_sub(1).min(6);
                        let backoff = Duration::from_millis(500u64.saturating_mul(1u64 << shift))
                            .min(Duration::from_secs(30));
                        next_preconnect_at = Some(Instant::now() + backoff);
                        if sm.standby_conn_gen() == Some(failed_cg) {
                            let _ = sm.handle_event(
                                CoreEvent::ConnectionLost {
                                    conn_gen: failed_cg,
                                    reason: err.clone(),
                                },
                                session_start.elapsed(),
                            );
                        }
                        if waiting {
                            fault = Some((err, false));
                            continue;
                        }
                        if let Some(idx) = waiting_tail {
                            tail_fault = Some((idx, err, false));
                            continue;
                        }
                        tracing::warn!(
                            error = %err,
                            backoff_ms = backoff.as_millis() as u64,
                            "background pre-connect failed; backing off"
                        );
                        if ready_client.is_none() && matches!(sm.state(), TransportState::Translating | TransportState::Tail) {
                            next_socket_loss = Some(err);
                        }
                    }
                    Err(_) if waiting => {
                        fault = Some(("connection task stopped".into(), false));
                        continue;
                    }
                    Err(_) => {
                        if let Some(idx) = waiting_tail {
                            tail_fault = Some((idx, "connection task stopped".into(), false));
                            continue;
                        }
                        if ready_client.is_none() && matches!(sm.state(), TransportState::Translating | TransportState::Tail) {
                            next_socket_loss = Some("connection task stopped".into());
                        }
                    }
                }
            }

            maybe_tagged = rx_srv.recv() => {
                let Some(output_pipeline) = &playback else { continue; };
                if let Some(TaggedServerEvent { conn_gen, lang_ver: event_lang, event }) = maybe_tagged {
                    enum TargetTurn {
                        Active,
                        Draining(usize),
                    }
                    if event_lang != lang_ver {
                        continue;
                    }
                    if ready_client.as_ref().is_some_and(|(rcg, _, _)| *rcg == conn_gen) {
                        if let TranslatorEvent::Disconnected { reason, .. } = event {
                            if let Some((rcg, old_c, _)) = ready_client.take() {
                                accumulate_conn_usage(&old_c);
                                old_c.close_connection(rcg);
                            }
                            if sm.state() == TransportState::Ready && active_turn.is_none()
                                && draining_turns.is_empty() && final_hw_drain.is_none()
                            {
                                fault = Some((reason, false));
                            } else if matches!(sm.state(), TransportState::Translating | TransportState::Tail) {
                                next_socket_loss = Some(reason);
                            }
                        }
                        continue;
                    }
                    let target = if active_turn.as_ref().is_some_and(|t| t.conn_gen == Some(conn_gen)) {
                        Some(TargetTurn::Active)
                    } else {
                        draining_turns
                            .iter()
                            .position(|t| t.conn_gen == Some(conn_gen))
                            .map(TargetTurn::Draining)
                    };

                    if let Some(target_loc) = target {
                        let mut disconnected_active_reason: Option<String> = None;

                        let maybe_turn = match target_loc {
                            TargetTurn::Active => active_turn.as_mut(),
                            TargetTurn::Draining(idx) => draining_turns.get_mut(idx),
                        };
                        if let Some(turn) = maybe_turn {
                            let tg = turn.turn_gen;

                            #[cfg(test)]
                            let _release_after_disconnect = if matches!(event, TranslatorEvent::Disconnected { .. }) {
                                recording.release.take()
                            } else {
                                None
                            };

                            if turn.completion.is_some() {
                                continue;
                            }
                            match event {
                                TranslatorEvent::ModelAudioPcm24k { pcm_samples, .. } => {
                                    if stage.is_none() && config.dump_audio_dir.is_some() {
                                        turn.dump_out_24k.extend_from_slice(&pcm_samples);
                                    }
                                    let peak = pcm_samples.iter().map(|s| s.unsigned_abs()).max().unwrap_or(0);
                                    let is_audible = peak > 32;
                                    if is_audible {
                                        if turn.first_audio_latency_ms.is_none() {
                                            let latency_ms = turn.started_at.elapsed().as_millis() as u64;
                                            turn.first_audio_latency_ms = Some(latency_ms);
                                            on_event(SessionEvent::FirstAudioLatency {
                                                turn_gen: tg,
                                                latency_ms,
                                                active_head_turn_gen: playback_queue.head_turn_gen(),
                                                route: output_pipeline.route().to_string(),
                                            });
                                        }
                                        turn.last_audible_audio_at = Some(Instant::now());
                                        turn.non_silent_downlink_frames += 1;
                                        turn.consecutive_silent_samples_24k = 0;
                                    } else if turn.tail_end_turn_sent && turn.non_silent_downlink_frames > 0 {
                                        turn.consecutive_silent_samples_24k += pcm_samples.len();
                                    }

                                    if sm.safety_gate().output_mode() == OutputGateMode::Translated {
                                        if let Some(stage) = &stage {
                                            if let Some(voice) = &mut turn.voice {
                                                let _ = voice.submit(stage, pcm_samples);
                                            }
                                        } else {
                                            for chunk in playback_queue.push_audio(tg, pcm_samples) {
                                                output_pipeline.push_pcm24k_observed(
                                                    &chunk,
                                                    turn.timing.as_ref().map(|t| &t.written),
                                                );
                                            }
                                        }
                                    }
                                }
                                TranslatorEvent::InputTranscription {
                                    text,
                                    language_code,
                                    finished,
                                    ..
                                } => {
                                    let changed = merge_transcription_fragment(
                                        &mut turn.input_buf,
                                        &mut turn.input_finished,
                                        &text,
                                        finished,
                                    );
                                    if changed && !turn.input_buf.is_empty() {
                                        on_event(SessionEvent::TranscriptUpdate {
                                            turn_gen: tg,
                                            is_input: true,
                                            text: turn.input_buf.clone(),
                                            language_code,
                                            finished: turn.input_finished,
                                        });
                                    }
                                }
                                TranslatorEvent::OutputTranscription {
                                    text,
                                    language_code,
                                    finished,
                                    ..
                                } => {
                                    let changed = merge_transcription_fragment(
                                        &mut turn.output_buf,
                                        &mut turn.output_finished,
                                        &text,
                                        finished,
                                    );
                                    if changed && !turn.output_buf.is_empty() {
                                        on_event(SessionEvent::TranscriptUpdate {
                                            turn_gen: tg,
                                            is_input: false,
                                            text: turn.output_buf.clone(),
                                            language_code,
                                            finished: turn.output_finished,
                                        });
                                    }
                                }
                                TranslatorEvent::TurnComplete { .. } => {
                                    if let TargetTurn::Draining(_) = target_loc {
                                        turn.complete("服务端完成", stage.as_ref());
                                    }
                                }
                                TranslatorEvent::Disconnected { reason, .. } => {
                                    match target_loc {
                                        TargetTurn::Draining(idx) => {
                                            tail_fault = Some((idx, reason, false));
                                            continue;
                                        }
                                        TargetTurn::Active => {
                                            disconnected_active_reason = Some(reason);
                                        }
                                    }
                                }
                                _ => {}
                            }
                        }

                        if let Some(reason) = disconnected_active_reason {
                            fault = Some((reason, false));
                            continue;
                        }
                    }
                }
            }

            tick_input = async {
                #[cfg(test)]
                if let Some(f) = &mut fixture {
                    if let Some((now, progress)) = f.ticks.recv().await { return (now, Some(progress)); }
                    return std::future::pending().await;
                }
                tick.tick().await;
                (session_start.elapsed(), None::<sonlo_audio::capture::CaptureProgress>)
            } => {
                refresh_input!(ptt_is_down);
                let (now, injected) = tick_input;
                let hold_elapsed = last_space_key_at
                    .filter(|_| input_mode == PttInputMode::Hold)
                    .map(|last| now.saturating_sub(last));
                #[cfg(test)]
                if let Some(clock) = &test_clock { clock.set(now); }
                if let Some(mic) = &mut mic_capture {
                    let deferred = mic.deferred();
                    if let Some(ActorInput::System(cap)) = &mut mic.source {
                        if ptt_is_down && !deferred && matches!(sm.state(), TransportState::Translating | TransportState::PassthroughLive) {
                            let progress = if cap.waiting { sonlo_audio::capture::CaptureProgress::default() } else { injected.unwrap_or_else(|| cap.control.progress()) };
                            if let Some(fault) = cap.watch.poll(now, progress) {
                                let _ = sm.force_release_ptt(ForceReleaseReason::MicDisconnected, now);
                                cap.set_capture_active(false);
                                if let Some(output) = &playback { output.flush_barge_in(); }
                                playback_queue.clear_all();
                                timings.resolve(None, None, window, &mut on_event);
                                final_hw_drain = None;
                                preroll.reset_idle();
                                ptt_is_down = false;
                                for turn in active_turn.take().into_iter().chain(draining_turns.drain(..)) {
                                    if let Some(client) = turn.client {
                                        let cg = client.conn_gen();
                                        client.invalidate_turn(cg, turn.turn_gen);
                                        accumulate_conn_usage(&client);
                                        client.close_connection(cg);
                                    }
                                }
                                // Retired event forwarders cannot target a reused standby generation.
                                if let Some((cg, client, _)) = ready_client.take() {
                                    accumulate_conn_usage(&client);
                                    client.close_connection(cg);
                                }
                                (tx_srv, rx_srv) = mpsc::channel(512);
                                cap.fault();
                                if terminal_toggle {
                                    cap.release();
                                    sm.set_physical_hotkey_pressed(false);
                                } else if last_space_key_at.take().is_some() {
                                    key_zero_deadline = Some(now + hold_timeout);
                                }
                                state_transitions.push(sm.state().canonical_label().to_string());
                                on_event(SessionEvent::StateChanged { state: sm.state(), turn_gen: None, target_lang: current_lang.clone(), has_background_draining: false });
                                on_event(SessionEvent::PttStartRejected { reason: fault.reason().into() });
                            } else if cap.waiting
                                && can_retry_capture_gate(trigger_ptt_up, hold_elapsed, hold_timeout)
                                && pending.is_empty() && rx_cmd.is_empty() && !rx_cmd.is_closed()
                            {
                                cap.try_open_gate(&mut mic.consumer);
                            }
                        }
                        if !ptt_is_down && last_space_key_at.is_some_and(|t| now.saturating_sub(t) >= hold_timeout) {
                            last_space_key_at = None;
                            held = false;
                            cap.release();
                        }
                        if pending.is_empty() && rx_cmd.is_empty() && !rx_cmd.is_closed() {
                            match cap.poll_open() {
                                Some(Ok((consumer, start))) => {
                                    mic.replace_consumer(consumer);
                                    if start { start_ptt_down = Some(SessionCommand::PttDown); }
                                }
                                Some(Err(())) => {
                                    if terminal_toggle { cap.release(); }
                                    on_event(SessionEvent::PttStartRejected { reason: "原麦克风不可用，请松开后重试".into() });
                                }
                                None => {}
                            }
                        }
                    }
                }
                sm_tick_counter = sm_tick_counter.wrapping_add(1);
                if sm_tick_counter % 5 == 0 {
                    let tick_actions = sm.handle_event(CoreEvent::Tick, session_start.elapsed());
                    if tick_actions.iter().any(|a| matches!(a, CoreAction::DiscardPendingAudio)) {
                        preconnect_rx = None;
                        fault = Some(("pending speech timed out".into(), false));
                        continue;
                    }
                    if tick_actions.iter().any(|a| matches!(a, CoreAction::StateChanged(_))) {
                        state_transitions.push(sm.state().canonical_label().to_string());
                    }
                }
                if let Some(deadline) = key_zero_deadline {
                    if now >= deadline {
                        key_zero_deadline = None;
                        held = false;
                        if let Some(cap) = mic_capture.as_mut().and_then(MicInput::health) { cap.release(); }
                        sm.set_physical_hotkey_pressed(false);
                    }
                }

                if input_mode == PttInputMode::Hold && held {
                    if let Some(last_sp) = last_space_key_at {
                        if now.saturating_sub(last_sp) >= hold_timeout {
                            held = false;
                            trigger_ptt_up = ptt_is_down;
                            sm.set_physical_hotkey_pressed(false);
                            last_space_key_at = None;
                        }
                    }
                }

                let Some(output_pipeline) = &playback else { continue; };
                // Refresh before the server closes idle connections at 120 seconds (code 1008).
                if !config.mock_local
                    && offline_reason.is_none()
                    && sm.state() == TransportState::Ready
                    && draining_turns.is_empty()
                    && active_turn.is_none()
                {
                    let should_refresh = ready_client
                        .as_ref()
                        .is_some_and(|(_, _, ts)| ts.elapsed() >= READY_CLIENT_MAX_AGE);
                    if should_refresh {
                        if let Some((cg, old_c, _)) = ready_client.take() {
                            accumulate_conn_usage(&old_c);
                            old_c.close_connection(cg);
                        }
                        next_conn_gen += 1;
                        preconnect_rx = Some(preconnect(next_conn_gen, &current_lang, lang_ver));
                        on_event(SessionEvent::IdleRefreshStarted);
                    }
                }

                if ptt_is_down
                    && (sm.state() == TransportState::Translating
                        || sm.state() == TransportState::PassthroughLive)
                {
                    let timing = active_turn.as_ref().and_then(|turn| turn.timing.as_ref());
                    let chunk_f32: Vec<f32> = if let Some(wav) = scripted_wavs_16k.get(active_wav_idx) {
                        let take = PTT_TICK_SAMPLES_16K.min(wav.len().saturating_sub(wav_cursor));
                        let slice = wav[wav_cursor..wav_cursor + take].to_vec();
                        wav_cursor += take;
                        slice
                    } else if matches!(config.input_source, SessionInputSource::SyntheticMockVoice) {
                        (0..PTT_TICK_SAMPLES_16K)
                            .map(|i| {
                                0.2 * (2.0 * std::f32::consts::PI * 240.0 * (i as f32 / 16000.0)).sin()
                            })
                            .collect()
                    } else {
                        mic_capture.as_mut().map_or_else(Vec::new, |mic| mic.read_timed(false, timing))
                    };

                    if !chunk_f32.is_empty() {
                        if sm.state() == TransportState::PassthroughLive {
                            if stage.is_none() && config.offline_voice_policy == sonlo_core::OfflineVoicePolicy::AllowOnFreshPress
                                && sm.safety_gate().is_capture_open()
                                && sm.safety_gate().output_mode() == OutputGateMode::Passthrough
                            {
                                let audible = output_pipeline.push_raw(&chunk_f32, 16_000);
                                if !speech_confirmed_notified && audible {
                                    let actions = sm.handle_event(CoreEvent::PassthroughFirstNonZeroSample {
                                        turn_gen: sm.active_turn_gen(),
                                    }, session_start.elapsed());
                                    if actions.iter().any(|a| matches!(a, CoreAction::TranscriptDelta(_))) {
                                        speech_confirmed_notified = true;
                                        on_event(SessionEvent::Notice { message: "原声直通（未翻译）".into() });
                                    }
                                }
                            }
                        } else {
                            if let Some(t) = timing {
                                if mic_capture.is_none() {
                                    t.capture.get_or_init(Instant::now);
                                }
                            }
                            let chunks_to_send = preroll.push_samples(&chunk_f32);
                            if preroll.is_speech_confirmed() {
                                if let Some(t) = timing {
                                    t.confirmed.get_or_init(Instant::now);
                                }
                            }
                            if !chunks_to_send.is_empty() && !speech_confirmed_notified {
                                speech_confirmed_notified = true;
                                let _ = sm.handle_event(
                                    CoreEvent::SpeechConfirmed { press_id: press_seq },
                                    session_start.elapsed(),
                                );
                            }
                            if let Some(ref mut turn) = active_turn {
                                let record_dump = stage.is_none() && config.dump_audio_dir.is_some();
                                let mut send_ok = true;
                                for pcm16 in chunks_to_send {
                                    if !turn.send_or_buffer_pcm16(pcm16, record_dump).await {
                                        send_ok = false;
                                        break;
                                    }
                                }
                                if !send_ok {
                                    fault = Some(("outbound backpressure timeout".into(), true));
                                    continue;
                                }
                            }
                        }
                    }
                }

                for (idx, turn) in draining_turns.iter_mut().enumerate() {
                    if turn.completion.is_some() { continue; }
                    if let Some(ref client) = turn.client {
                        let model_still_speaking = needs_tail_silence_flush
                            && !turn.tail_end_turn_sent
                            && turn.tail_silence_chunks_sent < LIVE_TAIL_MAX_FLUSH_CHUNKS
                            && turn.last_audible_audio_at.is_some_and(|t| {
                                t.elapsed() < Duration::from_millis(LIVE_TAIL_SPEECH_ACTIVE_HOLD_MS)
                            });

                        if turn.tail_silence_chunks_remaining > 0 || model_still_speaking {
                            let flush_chunk = comfort_flush_chunk_20ms(turn.tail_silence_chunks_sent);
                            if !matches!(tokio::time::timeout(
                                OUTBOUND_SEND_TIMEOUT,
                                client.send_pcm16_chunk(turn.turn_gen, &flush_chunk),
                            ).await, Ok(Ok(()))) {
                                tail_fault = Some((idx, "tail audio failed".into(), true));
                                continue 'session;
                            }
                            turn.tail_silence_chunks_remaining =
                                turn.tail_silence_chunks_remaining.saturating_sub(1);
                            turn.tail_silence_chunks_sent += 1;
                        } else if !turn.tail_end_turn_sent && !turn.end_turn().await {
                            tail_fault = Some((idx, "tail end failed".into(), true));
                            continue 'session;
                        }
                    }

                    let silence_converged = !config.mock_local
                        && turn.tail_end_turn_sent
                        && turn
                            .tail_end_turn_sent_at
                            .is_some_and(|t_end| t_end.elapsed() >= Duration::from_millis(800))
                        && turn.non_silent_downlink_frames > 0
                        && turn.consecutive_silent_samples_24k >= LIVE_TAIL_SILENCE_CONVERGE_SAMPLES_24K;
                    let idle_timed_out = !config.mock_local
                        && turn.tail_end_turn_sent
                        && turn.tail_end_turn_sent_at.is_some_and(|t_end| {
                            match turn.last_audible_audio_at {
                                Some(last) => last.max(t_end).elapsed() >= Duration::from_secs(3),
                                None => t_end.elapsed() >= Duration::from_secs(8),
                            }
                        });
                    let absolute_timed_out = turn.tail_entered_at.is_some_and(|t| {
                        t.elapsed() >= Duration::from_secs(if config.mock_local { 3 } else { 15 })
                    });

                    // Mock sessions use the short deadline in place of live idle detection.
                    let local_completion = config.mock_local
                        && absolute_timed_out
                        && turn.tail_end_turn_sent
                        && turn.non_silent_downlink_frames > 0;
                    if absolute_timed_out && !local_completion {
                        tail_fault = Some((idx, "tail timeout".into(), false));
                        continue 'session;
                    }
                    if silence_converged || idle_timed_out || local_completion {
                        turn.complete("已完整排空", stage.as_ref());
                    }
                }

                if let Some((_, started_wait, ref mut drained_at)) = final_hw_drain {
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
                    let _ = f.observed.send((sm.state(), ptt_is_down, output_pipeline.stats().pushed_output_samples));
                }
            }
        }

        if drain_finished || start_ptt_down.is_some() {
            if let Some((done_tg, _, _)) = final_hw_drain.take() {
                let _ = sm.handle_event(
                    CoreEvent::TailRenderConfirmed { turn_gen: done_tg },
                    session_start.elapsed(),
                );
                apply_next_socket_loss(
                    &mut sm,
                    &mut next_socket_loss,
                    ready_client.is_some(),
                    &mut on_event,
                );
                state_transitions.push(sm.state().canonical_label().to_string());
                if drain_finished {
                    on_event(SessionEvent::TurnCompleted {
                        turn_gen: done_tg,
                        turns_completed,
                        state: sm.state(),
                    });
                }
            }
        }

        let Some(output_pipeline) = &playback else { continue; };
        let mut completed = Vec::new();
        let translated = sm.safety_gate().output_mode() == OutputGateMode::Translated;
        if stage.is_some() && !translated {
            // The newest turn can be waiting for language setup with no downlink yet.
            // Clearing its empty slot would permanently reject its future audio.
            let pending = sm.pending_turn().map(|turn| turn.turn_gen);
            let mut keep = None;
            for turn in draining_turns.iter_mut().chain(&mut active_turn) {
                if pending == Some(turn.turn_gen) && turn.conn_gen.is_none() {
                    keep = pending;
                } else {
                    turn.voice = None;
                }
            }
            if playback_queue.head_turn_gen() != keep {
                while let Some(head) = playback_queue.head_turn_gen() {
                    if Some(head) == keep {
                        break;
                    }
                    let _ = playback_queue.cancel_turn(head);
                }
                output_pipeline.flush_barge_in();
            }
        }
        for (idx, turn) in draining_turns
            .iter_mut()
            .chain(&mut active_turn)
            .enumerate()
        {
            if let Some(voice) = turn.voice.as_mut().filter(|_| translated) {
                loop {
                    match voice.poll(Instant::now()) {
                        Ok(Some((pcm, last))) => {
                            if config.dump_audio_dir.is_some() {
                                turn.dump_out_24k.extend_from_slice(&pcm);
                            }
                            for chunk in playback_queue.push_audio(turn.turn_gen, pcm) {
                                output_pipeline.push_pcm24k_observed(&chunk, turn.timing.as_ref().map(|t| &t.written));
                            }
                            if last {
                                break;
                            }
                        }
                        Ok(None) => break,
                        Err(_) => {
                            turn.voice = None;
                            turn.dump_out_24k.clear();
                            // The shared output can still hold valid audio from an earlier turn.
                            flush_turn_to_output(
                                turn.turn_gen,
                                PlaybackEnd::Cancel,
                                &mut timings,
                                window,
                                &mut playback_queue,
                                output_pipeline,
                                &mut on_event,
                            );
                            break;
                        }
                    }
                }
            }
            if let Some(reason) = turn.completion {
                if turn.voice.as_ref().is_none_or(VoiceTurn::is_drained) {
                    completed.push((idx, reason));
                }
            }
        }
        for (idx, reason) in completed.into_iter().rev() {
            let Some(done_turn) = draining_turns.remove(idx) else {
                continue;
            };
            let done_tg = done_turn.turn_gen;
            dump_turn_audio_if_enabled(config.dump_audio_dir.as_deref(), &done_turn);
            if let Some(c) = done_turn.client {
                accumulate_conn_usage(&c);
                c.close_connection(c.conn_gen());
            }
            if !done_turn.input_buf.is_empty() {
                all_input_transcripts.push(done_turn.input_buf);
            }
            if !done_turn.output_buf.is_empty() {
                all_output_transcripts.push(done_turn.output_buf);
            }
            turns_completed += 1;

            let has_follower = active_turn.is_some() || !draining_turns.is_empty();
            flush_turn_to_output(
                done_tg,
                PlaybackEnd::Complete { has_follower },
                &mut timings,
                window,
                &mut playback_queue,
                output_pipeline,
                &mut on_event,
            );

            if has_follower {
                let _ = sm.handle_event(
                    CoreEvent::TailRenderConfirmed { turn_gen: done_tg },
                    session_start.elapsed(),
                );
                on_event(SessionEvent::BackgroundTurnCompleted {
                    turn_gen: done_tg,
                    reason: reason.into(),
                });
            } else {
                final_hw_drain = Some((done_tg, Instant::now(), None));
            }
        }

        if let Some(command) = start_ptt_down.take() {
            refresh_input!(false);
            if let Some(cap) = mic_capture.as_mut().and_then(MicInput::health) {
                if sm.requires_key_zero_before_rearm() || !cap.can_start() { continue; }
            }
            if sm.state() == TransportState::Tail
                && next_socket_loss.is_some()
                && ready_client.is_none()
            {
                // Keep the translated tail open, but consume this hold without starting capture.
                ptt_is_down = true;
                sm.set_physical_hotkey_pressed(true);
                continue;
            }
            let previous_turn = sm.active_turn_gen();
            match sm.on_ptt_down(session_start.elapsed()) {
                Ok(actions) => {
                    if actions.contains(&CoreAction::DiscardPendingAudio) {
                        if let Some(index) = draining_turns.iter().position(|t| t.turn_gen == previous_turn) {
                            if let Some(mut old) = draining_turns.remove(index) {
                                old.cancel(&mut accumulate_conn_usage);
                            }
                        }
                        flush_turn_to_output(previous_turn, PlaybackEnd::Cancel, &mut timings, window, &mut playback_queue, output_pipeline, &mut on_event);
                    }
                    ptt_is_down = true;
                    press_seq = sm.active_press_id().unwrap_or(press_seq + 1);
                    let new_turn_gen = sm.active_turn_gen();
                    speech_confirmed_notified = false;
                    if !scripted_wavs_16k.is_empty() {
                        active_wav_idx = next_wav_idx % scripted_wavs_16k.len();
                        next_wav_idx = next_wav_idx.wrapping_add(1);
                    }
                    wav_cursor = 0;

                    preroll.begin_press(press_seq);
                    if let Some(mic) = &mut mic_capture { mic.begin_press(capture_time()); }

                    if sm.state() == TransportState::Translating {
                        playback_queue.enqueue_turn(new_turn_gen);

                        let timing = enabled.then(|| {
                            let t = Arc::new(TurnTiming::new(
                                new_turn_gen,
                                press_seq,
                                &config.input_source,
                                &command,
                            ));
                            timings.0.insert(new_turn_gen, Arc::clone(&t));
                            t
                        });
                        let mut turn = TurnSession::new(new_turn_gen, timing, stage.as_ref());
                        if let Some((cg, client, connected_at)) = ready_client.take() {
                            if config.mock_local || connected_at.elapsed() < READY_CLIENT_MAX_AGE {
                                if !turn.attach_client(cg, connected_at, client).await {
                                    active_turn = Some(turn);
                                    fault = Some(("initial audio flush failed".into(), true));
                                    continue;
                                }
                            } else {
                                accumulate_conn_usage(&client);
                                client.close_connection(cg);
                            }
                        }
                        active_turn = Some(turn);
                    }

                    if ready_client.is_none()
                        && preconnect_rx.is_none()
                        && next_preconnect_at.is_none_or(|t| Instant::now() >= t)
                    {
                        next_conn_gen += 1;
                        let pre_cg = sm.standby_conn_gen().unwrap_or(next_conn_gen);
                        next_conn_gen = next_conn_gen.max(pre_cg);
                        preconnect_rx = Some(preconnect(pre_cg, &current_lang, lang_ver));
                    }

                    state_transitions.push(sm.state().canonical_label().to_string());
                    on_event(SessionEvent::StateChanged {
                        state: sm.state(),
                        turn_gen: Some(new_turn_gen),
                        target_lang: current_lang.clone(),
                        has_background_draining: !draining_turns.is_empty(),
                    });
                }
                Err(sonlo_core::SonloError::SessionNotReady)
                    if sm.state() == TransportState::OfflineMuted =>
                {
                    ptt_is_down = true;
                }
                Err(err) => {
                    ptt_is_down = true;
                    on_event(SessionEvent::PttStartRejected {
                        reason: err.to_string(),
                    });
                }
            }
        }

        if trigger_ptt_up {
            trigger_ptt_up = false;
            ptt_is_down = false;
            if let Some(mic) = &mut mic_capture {
                mic.set_capture_active(false);
                if let Some(cap) = mic.health() {
                    cap.watch = capture_health::CaptureWatch::default();
                    cap.release();
                }
            }

            if sm.active_press_id().is_none() {
                sm.on_ptt_up(session_start.elapsed());
                continue;
            }

            let discarded = refresh_input!(false);

            // Raw microphone audio has no translated tail and must stop at release.
            if sm.state() == TransportState::PassthroughLive {
                let _ = sm.on_ptt_up(session_start.elapsed());
                output_pipeline.flush_barge_in();
                playback_queue.clear_all();
                final_hw_drain = None;
                preroll.reset_idle();
                if let Some(mic) = &mut mic_capture { mic.reset(); }
                if let Some(mut dead) = active_turn.take() { dead.cancel(&mut accumulate_conn_usage); }
                state_transitions.push(sm.state().canonical_label().to_string());
                on_event(SessionEvent::PassthroughReleased { state: sm.state() });
                continue;
            }

            if discarded {
                let previous = sm.state();
                release_discarded(&mut sm, session_start.elapsed());
                if sm.state() != previous {
                    state_transitions.push(sm.state().canonical_label().to_string());
                    on_event(SessionEvent::SilentDiscard { state: sm.state() });
                }
                continue;
            }
            let timing = active_turn.as_ref().and_then(|turn| turn.timing.clone());
            let rem_16k = mic_capture.as_mut().map_or_else(Vec::new, |mic| mic.read_timed(true, timing.as_ref()));

            let record_dump = stage.is_none() && config.dump_audio_dir.is_some();
            if !rem_16k.is_empty() {
                let chunks = preroll.push_samples(&rem_16k);
                if preroll.is_speech_confirmed() {
                    if let Some(t) = &timing {
                        t.confirmed.get_or_init(Instant::now);
                    }
                }
                if let Some(ref mut turn) = active_turn {
                    for pcm16 in chunks {
                        if !turn.send_or_buffer_pcm16(pcm16, record_dump).await {
                            sm.on_ptt_up(session_start.elapsed());
                            fault = Some(("release audio failed".into(), true));
                            continue 'session;
                        }
                    }
                }
            }
            let finish = preroll.finish_press(preroll.current_cap_seq());
            if finish.decision == SpeechDecision::ConfirmedSpeech {
                if let Some(t) = timing {
                    t.confirmed.get_or_init(Instant::now);
                }
            }
            if let Some(ref mut turn) = active_turn {
                for pcm16 in &finish.trailing_chunks {
                    if !turn.send_or_buffer_pcm16(pcm16.clone(), record_dump).await {
                        sm.on_ptt_up(session_start.elapsed());
                        fault = Some(("release audio failed".into(), true));
                        continue 'session;
                    }
                }
            }

            if finish.decision == SpeechDecision::SilentDiscard {
                if let Some(mut discarded) = active_turn.take() {
                    flush_turn_to_output(
                        discarded.turn_gen,
                        PlaybackEnd::Cancel,
                        &mut timings,
                        window,
                        &mut playback_queue,
                        output_pipeline,
                        &mut on_event,
                    );
                    if !discarded.sent_any_audio && !discarded.turn_started {
                        if let (Some(cg), Some(client)) = (discarded.conn_gen, discarded.client) {
                            let original_ts = discarded.connected_at.unwrap_or_else(Instant::now);
                            if ready_client.is_none()
                                && (config.mock_local
                                    || original_ts.elapsed() < READY_CLIENT_MAX_AGE)
                            {
                                ready_client = Some((cg, client, original_ts));
                                next_socket_loss = None;
                            } else {
                                client.close_connection(cg);
                            }
                        }
                    } else {
                        discarded.cancel(&mut accumulate_conn_usage);
                    }
                }
                let _ = sm.on_ptt_up(session_start.elapsed());
                apply_next_socket_loss(
                    &mut sm,
                    &mut next_socket_loss,
                    ready_client.is_some(),
                    &mut on_event,
                );
                state_transitions.push(sm.state().canonical_label().to_string());
                on_event(SessionEvent::SilentDiscard { state: sm.state() });
            } else {
                if !speech_confirmed_notified {
                    speech_confirmed_notified = true;
                    let _ = sm.handle_event(
                        CoreEvent::SpeechConfirmed {
                            press_id: press_seq,
                        },
                        session_start.elapsed(),
                    );
                }
                let _ = sm.on_ptt_up(session_start.elapsed());
                state_transitions.push(sm.state().canonical_label().to_string());

                if let Some(mut turn) = active_turn.take() {
                    turn.tail_entered_at = Some(Instant::now());
                    if needs_tail_silence_flush {
                        turn.tail_silence_chunks_remaining = LIVE_TAIL_FLUSH_CHUNKS;
                    } else {
                        turn.tail_silence_chunks_remaining = 0;
                        if !turn.end_turn().await {
                            draining_turns.push_back(turn);
                            fault = Some(("tail end failed".into(), true));
                            continue;
                        }
                    }
                    let tg = turn.turn_gen;
                    draining_turns.push_back(turn);
                    on_event(SessionEvent::TurnDraining {
                        turn_gen: tg,
                        state: sm.state(),
                    });
                }
            }
        }
    }

    if let Some(cap) = &mut mic_capture {
        cap.cancel();
    }
    let raw_live = sm.state() == TransportState::PassthroughLive;
    sm.stop_session(session_start.elapsed());
    on_event(SessionEvent::Stopping);
    if let Some(output) = &playback {
        if raw_live || stage.is_some() || audio_error.is_some() {
            for turn in active_turn.iter_mut().chain(&mut draining_turns) { turn.voice = None; }
            output.flush_barge_in();
            playback_queue.clear_all();
        } else {
            output.wait_for_drain(Duration::from_secs(2));
        }
        pipeline_stats = output.stats();
    }
    timings.resolve(None, None, window, &mut on_event);
    if let Some(mut t) = active_turn.take() {
        t.cancel(&mut accumulate_conn_usage);
    }
    while let Some(mut t) = draining_turns.pop_front() {
        t.cancel(&mut accumulate_conn_usage);
    }
    if let Some((cg, c, _)) = ready_client.take() {
        accumulate_conn_usage(&c);
        c.close_connection(cg);
    }
    let aec = mic_capture.as_ref().and_then(|mic| mic.source.as_ref())
        .map(|cap| cap.report(effective_aec_config))
        .or(last_capture_report)
        .unwrap_or_else(|| capture_report(None, effective_aec_config));
    drop(mic_capture);
    state_transitions.push(sm.state().canonical_label().to_string());

    on_event(SessionEvent::SessionStopped {
        turns_completed,
        prompt_audio_tokens: total_prompt_audio_tokens,
        response_audio_tokens: total_response_audio_tokens,
        estimated_audio_cost_usd: total_cost_usd,
    });

    if let Some(error) = audio_error {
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
        target_lang: current_lang,
        input_source: input_source_label,
        turns_completed,
        state_transitions,
        input_transcripts: all_input_transcripts,
        output_transcripts: all_output_transcripts,
        prompt_audio_tokens: total_prompt_audio_tokens,
        response_audio_tokens: total_response_audio_tokens,
        estimated_audio_cost_usd: total_cost_usd,
        driver_tr24_isolation_passed: driver_ready,
        audio_pipeline: pipeline_stats,
        aec,
        passed: turns_completed >= 1 && sm.state() == TransportState::Disconnected,
    })
}

#[cfg(test)]
mod tests;

#[cfg(test)]
mod translator_tests;
