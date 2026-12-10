//! Single-actor real-time push-to-talk translation session orchestrator.
//!
//! Executes the complete Solution A non-interrupting pipelined dual-connection turn architecture:
//! - Physical mic (`PhysicalMicCapture`), WAV playlist, or synthetic mock voice
//!   -> stateful anti-aliased `StreamingMonoResampler` -> `RollingPreRollEngine`
//! - `CoreStateMachine` + `SafetyGate`
//! - Isolated per-turn `AiLiveClient` connections with zero-cost background pre-warm and proactive
//!   105 s idle refresh
//! - `OrderedTurnAudioQueue` -> `StreamingVirtualMicPipeline`

use std::collections::VecDeque;
use std::fmt;
use std::path::{Path, PathBuf};
use std::time::{Duration, Instant};

use ringbuf::traits::Consumer;
use serde::{Deserialize, Serialize};
use serde_json::{json, Value};
use thiserror::Error;
use tokio::sync::{mpsc, oneshot};
use zeroize::Zeroizing;

use sonlo_ai::client::{AiClientConfig, AiLiveClient, AiProviderKind, SourceLangDeliveryMode};
use sonlo_audio::capture::{AecConfig, PhysicalMicCapture};
use sonlo_audio::cutoff::OrderedTurnAudioQueue;
use sonlo_audio::devices::{enumerate_cpal_input_devices, qualify_input_devices};
use sonlo_audio::manifest::load_device_manifest;
use sonlo_audio::preroll::{PreRollConfig, RollingPreRollEngine, SpeechDecision};
use sonlo_audio::resampler::StreamingMonoResampler;
use sonlo_audio::virtual_mic::{
    inspect_virtual_mic_driver, pcm16_to_f32, StreamingPipelineStats, StreamingVirtualMicPipeline,
};
use sonlo_audio::wav::{read_pcm16_wav, write_pcm16_wav};
use sonlo_core::state_machine::{
    CoreAction, CoreEvent, CoreStateMachine, ModelConfigInput, PreflightInput,
};
use sonlo_core::traits::{EndpointingMode, RealtimeTranslator, TranslatorEvent};
use sonlo_core::transcript::merge_transcription_fragment;
use sonlo_core::types::{ForceReleaseReason, OutputGateMode, TransportState};

use crate::diagnostics::{capture_aec_report, format_aec_status_line, speaker_echo_advisory};

/// Main PTT event-loop driver tick interval (ms), aligned with `StreamingMonoResampler` (20 ms)
/// and `PreRollConfig::default_16k().chunk_ms` (40 ms) to minimize uplink packing latency.
const PTT_TICK_MS: u64 = 20;
/// 16 kHz mono samples per driver tick (20 ms = 320 samples).
const PTT_TICK_SAMPLES_16K: usize = (16_000 * PTT_TICK_MS as usize) / 1000;
/// Minimum 20 ms comfort-noise flush chunks appended after PTT Up in live mode (90 * 20 ms = 1.8 s)
/// so the simultaneous translation model's lookahead window always flushes the final words cleanly.
const LIVE_TAIL_FLUSH_CHUNKS: u32 = 90;
/// Upper bound on adaptive comfort-noise flush chunks (350 * 20 ms = 7.0 s) while the model is
/// still actively speaking (prevents premature `audioStreamEnd` truncation on word-order-inverted
/// translations like ZH->EN where modifiers move to the end of the English sentence).
const LIVE_TAIL_MAX_FLUSH_CHUNKS: u32 = 350;
/// Hold `audioStreamEnd` as long as audible translated speech arrived within this window (ms).
const LIVE_TAIL_SPEECH_ACTIVE_HOLD_MS: u64 = 1200;
/// Continuous 24 kHz silence duration required after `audioStreamEnd` before declaring tail converged
/// (1.5 s = 36,000 samples @ 24 kHz; avoids cutting off mid-sentence translation pauses).
const LIVE_TAIL_SILENCE_CONVERGE_SAMPLES_24K: usize = 36_000;
/// Short silence separator (ms) written into the FIFO output ring between consecutive turns.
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

/// Multiplexed inbound event tagged with the connection that emitted it.
#[derive(Debug)]
struct TaggedServerEvent {
    conn_gen: u64,
    event: TranslatorEvent,
}

/// Result of a background pre-connect task for the next clean per-turn session.
struct PreconnectReady {
    conn_gen: u64,
    lang: String,
    lang_ver: u64,
    client: AiLiveClient,
    connected_at: Instant,
}

/// Independent per-turn state for both active capture and background draining turns (Solution A).
struct TurnSession {
    turn_gen: u64,
    conn_gen: Option<u64>,
    connected_at: Option<Instant>,
    client: Option<AiLiveClient>,
    pending_uplink: VecDeque<Vec<i16>>,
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

impl TurnSession {
    fn new(turn_gen: u64) -> Self {
        Self {
            turn_gen,
            conn_gen: None,
            connected_at: None,
            client: None,
            pending_uplink: VecDeque::new(),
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

    async fn attach_client(
        &mut self,
        conn_gen: u64,
        connected_at: Instant,
        mut client: AiLiveClient,
        tx_events: &mpsc::Sender<TaggedServerEvent>,
    ) -> bool {
        if let Some(mut rx) = client.take_event_receiver() {
            let tx = tx_events.clone();
            tokio::spawn(async move {
                while let Some(ev) = rx.recv().await {
                    if tx
                        .send(TaggedServerEvent {
                            conn_gen,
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
        let mut healthy =
            tokio::time::timeout(OUTBOUND_SEND_TIMEOUT, client.start_turn(self.turn_gen))
                .await
                .is_ok_and(|res| res.is_ok());
        while healthy {
            let Some(chunk) = self.pending_uplink.pop_front() else {
                break;
            };
            match tokio::time::timeout(
                OUTBOUND_SEND_TIMEOUT,
                client.send_pcm16_chunk(self.turn_gen, &chunk),
            )
            .await
            {
                Ok(Ok(())) => self.sent_any_audio = true,
                _ => healthy = false,
            }
        }
        self.conn_gen = Some(conn_gen);
        self.connected_at = Some(connected_at);
        self.client = Some(client);
        healthy
    }

    /// Sends a PCM16 chunk with a tight bounded timeout so a blackholed outbound queue can never
    /// freeze the main control loop (`ScreenLock` / `Stop` / PTT release). Returns `false` if the
    /// client stalled or errored and should be treated as disconnected.
    async fn send_or_buffer_pcm16(&mut self, pcm16: Vec<i16>, record_dump: bool) -> bool {
        if pcm16.is_empty() {
            return true;
        }
        if record_dump {
            self.dump_in_16k.extend_from_slice(&pcm16);
        }
        if let Some(ref client) = self.client {
            match tokio::time::timeout(
                OUTBOUND_SEND_TIMEOUT,
                client.send_pcm16_chunk(self.turn_gen, &pcm16),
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

/// Generates a 20 ms (320 samples @ 16 kHz) ultra-quiet deterministic comfort-noise chunk
/// (~-84 dBFS, peak ±2 LSB) to flush the model's lookahead window without digital-zero step
/// discontinuities that can trigger trailing ASR hallucinations.
fn comfort_flush_chunk_20ms(chunk_idx: u32) -> [i16; PTT_TICK_SAMPLES_16K] {
    let mut buf = [0i16; PTT_TICK_SAMPLES_16K];
    let mut state = chunk_idx.wrapping_mul(0x9E37_79B9) ^ 0xA5A5_1234;
    for s in &mut buf {
        state = state.wrapping_mul(1_664_525).wrapping_add(1_013_904_223);
        let r = ((state >> 29) & 0b11) as i16; // 0..=3
        *s = r - 1; // -1..=+2 LSB (~-84 dBFS, inaudible comfort floor)
    }
    buf
}

fn dump_turn_audio_if_enabled(dir: Option<&Path>, turn: &TurnSession) {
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

/// Completes `done_tg` in `playback_queue` and flushes turn boundaries on `output_pipeline`
/// ONLY when `done_tg` (or any newly-unblocked already-completed follower) was the active head
/// streaming into `output_pipeline`. Prevents an early-completing Turn N+1 from flushing/resetting
/// Turn N's live resampler mid-sentence.
fn flush_completed_turn_to_output<F>(
    done_tg: u64,
    has_follower: bool,
    playback_queue: &mut OrderedTurnAudioQueue,
    output_pipeline: &StreamingVirtualMicPipeline,
    on_event: &mut F,
) where
    F: FnMut(SessionEvent),
{
    let was_head = playback_queue.head_turn_gen() == Some(done_tg);
    let unblocked = playback_queue.mark_turn_complete(done_tg);

    if was_head {
        let followed_by_audio = !unblocked.is_empty() || has_follower;
        output_pipeline.finish_turn_boundary(if followed_by_audio {
            INTER_TURN_PAUSE_MS
        } else {
            0
        });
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
                output_pipeline.push_pcm24k_mono(&ch);
            }
        }
        // If `next_tg` had ALREADY completed while queued (so it was popped and is no longer head),
        // flush its resampler boundary cleanly before the next turn (or final drain).
        let next_already_completed = current_head != Some(next_tg);
        if next_already_completed {
            let more_follow = idx + 1 < total_unblocked || current_head.is_some() || has_follower;
            output_pipeline.finish_turn_boundary(if more_follow { INTER_TURN_PAUSE_MS } else { 0 });
        }
    }

    if !has_follower && playback_queue.is_empty() {
        output_pipeline.mark_turn_draining();
    }
}

fn spawn_preconnect_task(
    conn_gen: u64,
    lang: String,
    lang_ver: u64,
    api_key: Zeroizing<String>,
    cfg: AiClientConfig,
) -> oneshot::Receiver<Result<PreconnectReady, (u64, String)>> {
    let (tx, rx) = oneshot::channel();
    tokio::spawn(async move {
        let res =
            AiLiveClient::connect_ready(conn_gen, lang_ver, api_key, cfg, Duration::from_secs(10))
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

/// Runs the single-actor real-time translation session until stopped or `auto_exit_after_turns` is reached.
pub async fn run_session<F>(
    config: SessionConfig,
    mut rx_cmd: mpsc::Receiver<SessionCommand>,
    mut on_event: F,
) -> Result<SessionReport, RuntimeError>
where
    F: FnMut(SessionEvent),
{
    let manifest = load_device_manifest().map_err(|e| RuntimeError::Audio(e.to_string()))?;
    let driver_inspection = inspect_virtual_mic_driver(&manifest);
    let raw_inputs = enumerate_cpal_input_devices();
    let qualified = qualify_input_devices(&raw_inputs, &manifest);

    if let Some(ref dir) = config.dump_audio_dir {
        std::fs::create_dir_all(dir)?;
    }

    // Prepare audio input source FIRST (before opening output monitor stream) so Bluetooth HFP
    // profiles settle their output sample rate before StreamingVirtualMicPipeline queries output config.
    let mut scripted_wavs_16k = Vec::<Vec<f32>>::new();
    let mut mic_capture = None;
    let mut mic_cons = None;
    let mut uplink_resampler = None;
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
            device_filter,
            aec_config,
        } => {
            effective_aec_config = *aec_config;
            let (cap, cons) =
                PhysicalMicCapture::start(device_filter.as_deref(), &manifest, *aec_config)?;
            let telemetry = cap.telemetry();
            if telemetry.bluetooth_mic_warning {
                tokio::time::sleep(Duration::from_millis(180)).await;
            }
            let sample_rate = telemetry.sample_rate;
            let label = format!(
                "{} ({sample_rate} Hz -> 16 kHz rubato SincFixedIn, backend={})",
                telemetry.device_name,
                telemetry.active_backend.as_str(),
            );
            mic_cons = Some(cons);
            uplink_resampler = Some(StreamingMonoResampler::new(sample_rate, 16_000));
            mic_capture = Some(cap);
            label
        }
        SessionInputSource::SyntheticMockVoice => "mock synthetic voice (16 kHz)".into(),
    };

    // Start continuous real-time virtual mic + optional speaker monitor output pipeline AFTER
    // physical mic initialization so output stream sample rates match settled OS audio state.
    let output_pipeline = StreamingVirtualMicPipeline::start(
        &manifest,
        config.monitor_speakers,
        config.mock_local && !config.monitor_speakers,
    )?;

    // Initialize CoreStateMachine with real preflight state.
    let mut sm = CoreStateMachine::new();
    let pf = PreflightInput {
        mic_permission_granted: true,
        input_monitoring_ready: true,
        virtual_mic_ready: driver_inspection.tr24_isolation_passed
            || config.mock_local
            || config.monitor_speakers,
        physical_mic_valid: !qualified.physical_mics.is_empty()
            || has_input_wav
            || config.mock_local,
        physical_mic_count: qualified.physical_mics.len().max(1),
        default_mic_loopback: qualified.default_input_error.is_some(),
        hotkey_bound: true,
    };

    let session_start = Instant::now();
    let mut current_lang = config.target_lang.clone();
    let mut state_transitions = vec![sm.state().canonical_label().to_string()];

    let _ = sm.start_session(
        pf.clone(),
        ModelConfigInput {
            has_api_key: true,
            target_language: Some(current_lang.clone()),
        },
        session_start.elapsed(),
    )?;
    state_transitions.push(sm.state().canonical_label().to_string());

    let make_client_cfg = |lang: &str| AiClientConfig {
        provider: config.provider,
        model: config.model_id.clone(),
        endpoint_url: config.endpoint_url.clone(),
        source_language: config.source_lang.clone(),
        ..AiClientConfig::production(lang, EndpointingMode::AutomaticWithStreamEnd)
    };

    let mut next_conn_gen = sm.active_conn_gen().unwrap_or(1);
    let mut lang_ver = 1u64;

    // Connect initial clean ready session (with automatic 1007 downgrade fallback for source_lang hints).
    let initial_conn_gen = next_conn_gen;
    let (initial_client, source_lang_mode) = AiLiveClient::connect_ready(
        initial_conn_gen,
        lang_ver,
        Zeroizing::new(config.api_key.as_str().to_string()),
        make_client_cfg(&current_lang),
        Duration::from_secs(10),
    )
    .await?;

    let _ = sm.handle_event(
        CoreEvent::SetupComplete {
            conn_gen: initial_conn_gen,
            lang_ver,
            preflight_recheck: pf.clone(),
        },
        session_start.elapsed(),
    );
    state_transitions.push(sm.state().canonical_label().to_string());

    let mut ready_client: Option<(u64, AiLiveClient, Instant)> =
        Some((initial_conn_gen, initial_client, Instant::now()));
    let mut preconnect_rx: Option<oneshot::Receiver<Result<PreconnectReady, (u64, String)>>> = None;
    let mut preconnect_failures: u32 = 0;
    let mut next_preconnect_at: Option<Instant> = None;
    let mut screen_lock_key_zero_deadline: Option<Instant> = None;
    let mut sm_tick_counter: u32 = 0;

    // Unified event channel multiplexing all active + draining turn connections.
    let (tx_srv, mut rx_srv) = mpsc::channel::<TaggedServerEvent>(512);

    let mut input_mode = config.mode;
    let telemetry = mic_capture.as_ref().map(PhysicalMicCapture::telemetry);
    on_event(SessionEvent::StartupReady(SessionStartupInfo {
        provider: config.provider,
        credential_source: config.credential_source.clone(),
        model_id: config.model_id.clone(),
        source_lang: config.source_lang.clone(),
        source_lang_mode,
        target_lang: current_lang.clone(),
        mode: input_mode,
        route: output_pipeline.route().to_string(),
        input_source: input_source_label.clone(),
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

    // Core interactive loop state
    let mut preroll = RollingPreRollEngine::new(PreRollConfig::default_16k());
    let mut playback_queue = OrderedTurnAudioQueue::new();
    let mut active_turn: Option<TurnSession> = None;
    let mut draining_turns: VecDeque<TurnSession> = VecDeque::new();
    // Set when the final turn finished server generation and we are waiting non-blockingly for
    // output buffers to drain before closing output gate to Silence & returning Ready.
    let mut final_hw_drain: Option<(u64, Instant, Option<Instant>)> = None;

    let mut press_seq = 0u64;
    let mut speech_confirmed_notified = false;
    let mut turns_completed = 0usize;
    let mut ptt_is_down = false;
    let mut last_space_key_at: Option<Instant> = None;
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

    let mut accumulate_conn_usage = |c: &AiLiveClient| {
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

    let mut start_ptt_down = false;
    let mut trigger_ptt_up = false;

    loop {
        if let Some(limit) = config.auto_exit_after_turns {
            if turns_completed >= limit
                && sm.state() == TransportState::Ready
                && draining_turns.is_empty()
                && final_hw_drain.is_none()
            {
                break;
            }
        }

        // Ensure a fresh 0-cost standby connection is pre-warming whenever we don't hold a ready one
        // (with capped exponential backoff on failures to prevent tight retry storms).
        if ready_client.is_none()
            && preconnect_rx.is_none()
            && next_preconnect_at.is_none_or(|t| Instant::now() >= t)
        {
            next_conn_gen += 1;
            let pre_cg = sm.standby_conn_gen().unwrap_or(next_conn_gen);
            next_conn_gen = next_conn_gen.max(pre_cg);
            preconnect_rx = Some(spawn_preconnect_task(
                pre_cg,
                current_lang.clone(),
                lang_ver,
                config.api_key.clone(),
                make_client_cfg(&current_lang),
            ));
        }

        // If core degraded to PassthroughIdle while a fresh pre-warmed standby is ready, recover to Ready.
        if sm.state() == TransportState::PassthroughIdle && draining_turns.is_empty() {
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
            }
        }

        tokio::select! {
            maybe_cmd = rx_cmd.recv() => {
                let Some(cmd) = maybe_cmd else { break; };
                match cmd {
                    SessionCommand::Stop => {
                        on_event(SessionEvent::Stopping);
                        break;
                    }
                    SessionCommand::ToggleInputMode => {
                        input_mode = match input_mode {
                            PttInputMode::Hold => PttInputMode::Toggle,
                            PttInputMode::Toggle => PttInputMode::Hold,
                        };
                        on_event(SessionEvent::InputModeChanged { mode: input_mode });
                    }
                    SessionCommand::SpaceKeyEvent => {
                        match input_mode {
                            PttInputMode::Hold => {
                                last_space_key_at = Some(Instant::now());
                                if !ptt_is_down {
                                    start_ptt_down = true;
                                }
                            }
                            PttInputMode::Toggle => {
                                if ptt_is_down {
                                    trigger_ptt_up = true;
                                } else {
                                    start_ptt_down = true;
                                }
                            }
                        }
                    }
                    SessionCommand::PttDown => {
                        last_space_key_at = None;
                        if !ptt_is_down {
                            start_ptt_down = true;
                        }
                    }
                    SessionCommand::PttUp => {
                        last_space_key_at = None;
                        if ptt_is_down {
                            trigger_ptt_up = true;
                        } else if sm.requires_key_zero_before_rearm() {
                            // Physical key-up after screen lock re-arms PTT cleanly.
                            sm.set_physical_hotkey_pressed(false);
                            screen_lock_key_zero_deadline = None;
                        }
                    }
                    SessionCommand::ScreenLock => {
                        // TR19 safety override: synchronously close SafetyGate BEFORE async/buffer teardown!
                        let _ = sm.force_release_ptt(ForceReleaseReason::ScreenLock, session_start.elapsed());
                        if let Some(ref cap) = mic_capture {
                            cap.set_capture_active(false);
                        }
                        let was_keyboard_hold = ptt_is_down
                            && input_mode == PttInputMode::Hold
                            && last_space_key_at.is_some();
                        ptt_is_down = false;
                        last_space_key_at = None;
                        if was_keyboard_hold {
                            // Raw TTY receives no OS key-up event; re-arm after hold-inactivity window.
                            screen_lock_key_zero_deadline =
                                Some(Instant::now() + Duration::from_millis(config.hold_timeout_ms));
                        } else {
                            // Signal/Toggle/FFI mode or idle lock: re-arm cleanly once key-zero is known.
                            sm.set_physical_hotkey_pressed(false);
                            screen_lock_key_zero_deadline = None;
                        }
                        preroll.reset_idle();
                        if let Some(ref mut rs) = uplink_resampler {
                            rs.reset();
                        }
                        playback_queue.clear_all();
                        output_pipeline.flush_barge_in();
                        final_hw_drain = None;
                        if let Some(t) = active_turn.take() {
                            if let Some(c) = t.client {
                                accumulate_conn_usage(&c);
                                c.close_connection(c.conn_gen());
                            }
                        }
                        while let Some(t) = draining_turns.pop_front() {
                            if let Some(c) = t.client {
                                accumulate_conn_usage(&c);
                                c.close_connection(c.conn_gen());
                            }
                        }
                        state_transitions.push(sm.state().canonical_label().to_string());
                        on_event(SessionEvent::ScreenLockForcedRelease { state: sm.state() });
                    }
                    SessionCommand::SetTargetLanguage(requested_lang) => {
                        if sm.state() == TransportState::Ready && draining_turns.is_empty() && final_hw_drain.is_none() {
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
                                        preconnect_rx = Some(spawn_preconnect_task(
                                            standby_cg,
                                            current_lang.clone(),
                                            lang_ver,
                                            config.api_key.clone(),
                                            make_client_cfg(&current_lang),
                                        ));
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
                    SessionCommand::CycleLanguage => {
                        if sm.state() == TransportState::Ready && draining_turns.is_empty() && final_hw_drain.is_none() {
                            let next_idx = lang_cycle
                                .iter()
                                .position(|&l| l == current_lang)
                                .map_or(0, |i| (i + 1) % lang_cycle.len());
                            let next_lang = lang_cycle[next_idx].to_string();
                            match sm.set_target_language(&next_lang, session_start.elapsed()) {
                                Ok((new_lang_ver, lang_actions)) => {
                                    current_lang = next_lang;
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
                                    preconnect_rx = Some(spawn_preconnect_task(
                                        standby_cg,
                                        current_lang.clone(),
                                        lang_ver,
                                        config.api_key.clone(),
                                        make_client_cfg(&current_lang),
                                    ));
                                    on_event(SessionEvent::LanguageSwitching {
                                        target_lang: current_lang.clone(),
                                        lang_ver,
                                    });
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

            // Receive background pre-connect completion for the next turn or language switch
            pre_res = async {
                if let Some(ref mut rx) = preconnect_rx {
                    rx.await
                } else {
                    std::future::pending().await
                }
            } => {
                preconnect_rx = None;
                match pre_res {
                    Ok(Ok(ready)) if ready.lang == current_lang && ready.lang_ver == lang_ver => {
                        preconnect_failures = 0;
                        next_preconnect_at = None;
                        // Notify CoreStateMachine if this preconnect corresponds to its pending standby.
                        if sm.standby_conn_gen() == Some(ready.conn_gen) {
                            let promo_actions = sm.handle_event(
                                CoreEvent::StandbySetupComplete {
                                    conn_gen: ready.conn_gen,
                                    lang_ver: ready.lang_ver,
                                },
                                session_start.elapsed(),
                            );
                            if promo_actions.iter().any(|a| matches!(a, CoreAction::StateChanged(_))) {
                                state_transitions.push(sm.state().canonical_label().to_string());
                                on_event(SessionEvent::LanguageReady {
                                    target_lang: current_lang.clone(),
                                    state: sm.state(),
                                });
                            }
                        }
                        // Attach immediately if an active capture or draining turn is waiting for a connection.
                        if let Some(t) = active_turn.as_mut().filter(|t| t.client.is_none()) {
                            if !t
                                .attach_client(ready.conn_gen, ready.connected_at, ready.client, &tx_srv)
                                .await
                            {
                                tracing::warn!(conn_gen = ready.conn_gen, "attached active turn failed initial flush");
                            }
                        } else if let Some(t) = draining_turns.iter_mut().find(|t| t.client.is_none()) {
                            let ok = t
                                .attach_client(ready.conn_gen, ready.connected_at, ready.client, &tx_srv)
                                .await;
                            if ok && config.mock_local && !t.tail_end_turn_sent {
                                t.tail_end_turn_sent = true;
                                t.tail_end_turn_sent_at = Some(Instant::now());
                                if let Some(ref c) = t.client {
                                    let _ = tokio::time::timeout(
                                        OUTBOUND_SEND_TIMEOUT,
                                        c.end_turn(t.turn_gen),
                                    )
                                    .await;
                                }
                            }
                        } else {
                            ready_client = Some((ready.conn_gen, ready.client, ready.connected_at));
                        }
                    }
                    Ok(Ok(stale)) => {
                        stale.client.close_connection(stale.conn_gen);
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
                        tracing::warn!(
                            error = %err,
                            backoff_ms = backoff.as_millis() as u64,
                            "background pre-connect failed; backing off"
                        );
                    }
                    Err(_) => {}
                }
            }

            // Receive multiplexed events from ALL active + draining turn WebSocket connections.
            maybe_tagged = rx_srv.recv() => {
                if let Some(TaggedServerEvent { conn_gen, event }) = maybe_tagged {
                    enum TargetTurn {
                        Active,
                        Draining(usize),
                    }
                    // Evict recycled standby `ready_client` immediately if it disconnected while idle.
                    if ready_client.as_ref().is_some_and(|(rcg, _, _)| *rcg == conn_gen)
                        && matches!(event, TranslatorEvent::Disconnected { .. })
                    {
                        if let Some((rcg, old_c, _)) = ready_client.take() {
                            accumulate_conn_usage(&old_c);
                            old_c.close_connection(rcg);
                            tracing::info!(conn_gen = rcg, "evicted disconnected recycled standby client");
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
                        let mut finished_draining_idx: Option<(usize, &'static str)> = None;
                        let mut disconnected_active_reason: Option<String> = None;

                        let maybe_turn = match target_loc {
                            TargetTurn::Active => active_turn.as_mut(),
                            TargetTurn::Draining(idx) => draining_turns.get_mut(idx),
                        };
                        if let Some(turn) = maybe_turn {
                            let tg = turn.turn_gen;

                            match event {
                                TranslatorEvent::ModelAudioPcm24k { pcm_samples, .. } => {
                                    if config.dump_audio_dir.is_some() {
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
                                        let ready_chunks = playback_queue.push_audio(tg, pcm_samples);
                                        for chunk in ready_chunks {
                                            output_pipeline.push_pcm24k_mono(&chunk);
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
                                    if let TargetTurn::Draining(idx) = target_loc {
                                        finished_draining_idx = Some((idx, "服务端完成"));
                                    }
                                }
                                TranslatorEvent::Disconnected { reason, .. } => {
                                    match target_loc {
                                        TargetTurn::Draining(idx) => {
                                            on_event(SessionEvent::DrainingTurnDisconnected {
                                                turn_gen: tg,
                                                reason,
                                            });
                                            finished_draining_idx = Some((idx, "连接断开"));
                                        }
                                        TargetTurn::Active => {
                                            disconnected_active_reason = Some(reason);
                                        }
                                    }
                                }
                                _ => {}
                            }
                        }

                        if let Some((idx, reason_label)) = finished_draining_idx {
                            if let Some(done_turn) = draining_turns.remove(idx) {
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
                                flush_completed_turn_to_output(
                                    done_tg,
                                    has_follower,
                                    &mut playback_queue,
                                    &output_pipeline,
                                    &mut on_event,
                                );

                                if has_follower {
                                    let _ = sm.handle_event(
                                        CoreEvent::TailRenderConfirmed { turn_gen: done_tg },
                                        session_start.elapsed(),
                                    );
                                    on_event(SessionEvent::BackgroundTurnCompleted {
                                        turn_gen: done_tg,
                                        reason: reason_label.to_string(),
                                    });
                                } else {
                                    final_hw_drain = Some((done_tg, Instant::now(), None));
                                }
                            }
                        } else if let Some(reason) = disconnected_active_reason {
                            if let Some(dead_turn) = active_turn.take() {
                                let _ = playback_queue.cancel_turn(dead_turn.turn_gen);
                                if let Some(c) = dead_turn.client {
                                    accumulate_conn_usage(&c);
                                    c.close_connection(c.conn_gen());
                                }
                            }
                            output_pipeline.flush_barge_in();
                            let sm_cg = sm.active_conn_gen().unwrap_or(conn_gen);
                            let _ = sm.handle_event(
                                CoreEvent::ConnectionLost {
                                    conn_gen: sm_cg,
                                    reason: reason.clone(),
                                },
                                session_start.elapsed(),
                            );
                            state_transitions.push(sm.state().canonical_label().to_string());
                            on_event(SessionEvent::ConnectionDegraded {
                                state: sm.state(),
                                reason,
                                backpressure_timeout: false,
                            });
                        }
                    }
                }
            }

            _ = tick.tick() => {
                // 0. Periodic CoreStateMachine tick (every 100ms) for PendingTurn/TTL/GoAway timers
                //    and Hold-mode key-zero re-arm after screen lock.
                sm_tick_counter = sm_tick_counter.wrapping_add(1);
                if sm_tick_counter % 5 == 0 {
                    let tick_actions = sm.handle_event(CoreEvent::Tick, session_start.elapsed());
                    if tick_actions.iter().any(|a| matches!(a, CoreAction::StateChanged(_))) {
                        state_transitions.push(sm.state().canonical_label().to_string());
                    }
                }
                if let Some(deadline) = screen_lock_key_zero_deadline {
                    if Instant::now() >= deadline {
                        screen_lock_key_zero_deadline = None;
                        sm.set_physical_hotkey_pressed(false);
                    }
                }

                // 1. In HOLD mode, detect Spacebar release via key-repeat inactivity window.
                if input_mode == PttInputMode::Hold && ptt_is_down {
                    if let Some(last_sp) = last_space_key_at {
                        if last_sp.elapsed() >= Duration::from_millis(config.hold_timeout_ms) {
                            trigger_ptt_up = true;
                            last_space_key_at = None;
                        }
                    }
                }

                // 2. Proactive zero-cost idle refresh at 105 s (before server's 120 s 1008 close).
                if !config.mock_local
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
                        preconnect_rx = Some(spawn_preconnect_task(
                            next_conn_gen,
                            current_lang.clone(),
                            lang_ver,
                            config.api_key.clone(),
                            make_client_cfg(&current_lang),
                        ));
                        on_event(SessionEvent::IdleRefreshStarted);
                    }
                }

                // 3. Stream active capture chunks while PTT is down (anti-aliased 16 kHz PCM).
                if ptt_is_down
                    && (sm.state() == TransportState::Translating
                        || sm.state() == TransportState::PassthroughLive)
                {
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
                    } else if let Some(ref mut cons) = mic_cons {
                        let mut raw = Vec::new();
                        while let Some(s) = cons.try_pop() {
                            raw.push(s);
                        }
                        if raw.is_empty() {
                            Vec::new()
                        } else if let Some(ref mut rs) = uplink_resampler {
                            rs.push(&raw)
                        } else {
                            raw
                        }
                    } else {
                        Vec::new()
                    };

                    if !chunk_f32.is_empty() {
                        if sm.state() == TransportState::PassthroughLive {
                            output_pipeline.push_f32_mono(&chunk_f32, 16_000);
                        } else {
                            let chunks_to_send = preroll.push_samples(&chunk_f32);
                            if !chunks_to_send.is_empty() && !speech_confirmed_notified {
                                speech_confirmed_notified = true;
                                let _ = sm.handle_event(
                                    CoreEvent::SpeechConfirmed { press_id: press_seq },
                                    session_start.elapsed(),
                                );
                            }
                            if let Some(ref mut turn) = active_turn {
                                let record_dump = config.dump_audio_dir.is_some();
                                let mut send_ok = true;
                                for pcm16 in chunks_to_send {
                                    if !turn.send_or_buffer_pcm16(pcm16, record_dump).await {
                                        send_ok = false;
                                        break;
                                    }
                                }
                                if !send_ok {
                                    let stalled_cg = turn.conn_gen.unwrap_or(0);
                                    if let Some(dead_turn) = active_turn.take() {
                                        let _ = playback_queue.cancel_turn(dead_turn.turn_gen);
                                        if let Some(c) = dead_turn.client {
                                            accumulate_conn_usage(&c);
                                            c.close_connection(c.conn_gen());
                                        }
                                    }
                                    output_pipeline.flush_barge_in();
                                    let sm_cg = sm.active_conn_gen().unwrap_or(stalled_cg);
                                    let _ = sm.handle_event(
                                        CoreEvent::ConnectionLost {
                                            conn_gen: sm_cg,
                                            reason: "outbound backpressure timeout".into(),
                                        },
                                        session_start.elapsed(),
                                    );
                                    state_transitions.push(sm.state().canonical_label().to_string());
                                    on_event(SessionEvent::ConnectionDegraded {
                                        state: sm.state(),
                                        reason: "outbound backpressure timeout".into(),
                                        backpressure_timeout: true,
                                    });
                                }
                            }
                        }
                    }
                }

                // 4. Advance ALL background draining turns independently (never interrupted by Turn N+1).
                let mut completed_indices: Vec<usize> = Vec::new();
                for (idx, turn) in draining_turns.iter_mut().enumerate() {
                    if let Some(ref client) = turn.client {
                        let model_still_speaking = !config.mock_local
                            && !turn.tail_end_turn_sent
                            && turn.tail_silence_chunks_sent < LIVE_TAIL_MAX_FLUSH_CHUNKS
                            && turn.last_audible_audio_at.is_some_and(|t| {
                                t.elapsed() < Duration::from_millis(LIVE_TAIL_SPEECH_ACTIVE_HOLD_MS)
                            });

                        if turn.tail_silence_chunks_remaining > 0 || model_still_speaking {
                            let flush_chunk = comfort_flush_chunk_20ms(turn.tail_silence_chunks_sent);
                            let _ = tokio::time::timeout(
                                OUTBOUND_SEND_TIMEOUT,
                                client.send_pcm16_chunk(turn.turn_gen, &flush_chunk),
                            )
                            .await;
                            turn.tail_silence_chunks_remaining =
                                turn.tail_silence_chunks_remaining.saturating_sub(1);
                            turn.tail_silence_chunks_sent += 1;
                        } else if !turn.tail_end_turn_sent {
                            turn.tail_end_turn_sent = true;
                            turn.tail_end_turn_sent_at = Some(Instant::now());
                            turn.consecutive_silent_samples_24k = 0;
                            let _ = tokio::time::timeout(
                                OUTBOUND_SEND_TIMEOUT,
                                client.end_turn(turn.turn_gen),
                            )
                            .await;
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
                            let anchor = turn
                                .last_audible_audio_at
                                .map_or(t_end, |t_aud| t_aud.max(t_end));
                            anchor.elapsed() >= Duration::from_secs(3)
                        });
                    let absolute_timed_out = turn.tail_entered_at.is_some_and(|t| {
                        t.elapsed() >= Duration::from_secs(if config.mock_local { 3 } else { 15 })
                    });

                    if silence_converged || idle_timed_out || absolute_timed_out {
                        completed_indices.push(idx);
                    }
                }

                // Finalize completed draining turns from back to front so indices remain valid.
                for idx in completed_indices.into_iter().rev() {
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
                    flush_completed_turn_to_output(
                        done_tg,
                        has_follower,
                        &mut playback_queue,
                        &output_pipeline,
                        &mut on_event,
                    );

                    if has_follower {
                        let _ = sm.handle_event(
                            CoreEvent::TailRenderConfirmed { turn_gen: done_tg },
                            session_start.elapsed(),
                        );
                        on_event(SessionEvent::BackgroundTurnCompleted {
                            turn_gen: done_tg,
                            reason: "已完整排空".into(),
                        });
                    } else {
                        final_hw_drain = Some((done_tg, Instant::now(), None));
                    }
                }

                // 5. Non-blocking hardware ring drain check before returning Tail -> Ready (Silence).
                if let Some((done_tg, started_wait, ref mut drained_at)) = final_hw_drain {
                    let ring_empty = output_pipeline.is_drained();
                    let timed_out = started_wait.elapsed() >= Duration::from_secs(4);
                    if ring_empty && drained_at.is_none() {
                        *drained_at = Some(Instant::now());
                    }
                    // 350 ms hardware margin covers Bluetooth A2DP/HFP output buffers cleanly.
                    let hw_margin_ok =
                        drained_at.is_some_and(|t| t.elapsed() >= Duration::from_millis(350));

                    if (ring_empty && hw_margin_ok) || timed_out {
                        final_hw_drain = None;
                        let _ = sm.handle_event(
                            CoreEvent::TailRenderConfirmed { turn_gen: done_tg },
                            session_start.elapsed(),
                        );
                        state_transitions.push(sm.state().canonical_label().to_string());
                        on_event(SessionEvent::TurnCompleted {
                            turn_gen: done_tg,
                            turns_completed,
                            state: sm.state(),
                        });
                    }
                }
            }
        }

        // Execute deferred PTT Down transition (Solution A: NEVER interrupts earlier draining turn).
        if start_ptt_down {
            start_ptt_down = false;

            if let Some((done_tg, _, _)) = final_hw_drain.take() {
                let _ = sm.handle_event(
                    CoreEvent::TailRenderConfirmed { turn_gen: done_tg },
                    session_start.elapsed(),
                );
                state_transitions.push(sm.state().canonical_label().to_string());
            }

            match sm.on_ptt_down(session_start.elapsed()) {
                Ok(_) => {
                    ptt_is_down = true;
                    press_seq = sm.active_press_id().unwrap_or(press_seq + 1);
                    let new_turn_gen = sm.active_turn_gen();
                    speech_confirmed_notified = false;
                    if !scripted_wavs_16k.is_empty() {
                        active_wav_idx = next_wav_idx % scripted_wavs_16k.len();
                        next_wav_idx = next_wav_idx.wrapping_add(1);
                    }
                    wav_cursor = 0;

                    if let Some(ref mut cons) = mic_cons {
                        while cons.try_pop().is_some() {}
                    }
                    if let Some(ref mut rs) = uplink_resampler {
                        rs.reset();
                    }
                    preroll.begin_press(press_seq);
                    if let Some(ref cap) = mic_capture {
                        cap.set_capture_active(true);
                    }

                    if sm.state() == TransportState::Translating {
                        playback_queue.enqueue_turn(new_turn_gen);

                        let mut turn = TurnSession::new(new_turn_gen);
                        if let Some((cg, client, connected_at)) = ready_client.take() {
                            if config.mock_local || connected_at.elapsed() < READY_CLIENT_MAX_AGE {
                                let _ = turn.attach_client(cg, connected_at, client, &tx_srv).await;
                            } else {
                                accumulate_conn_usage(&client);
                                client.close_connection(cg);
                            }
                        }
                        active_turn = Some(turn);
                    }

                    // Immediately kick off background pre-warm for the NEXT turn (0 cost while idle).
                    if preconnect_rx.is_none()
                        && next_preconnect_at.is_none_or(|t| Instant::now() >= t)
                    {
                        next_conn_gen += 1;
                        let pre_cg = sm.standby_conn_gen().unwrap_or(next_conn_gen);
                        next_conn_gen = next_conn_gen.max(pre_cg);
                        preconnect_rx = Some(spawn_preconnect_task(
                            pre_cg,
                            current_lang.clone(),
                            lang_ver,
                            config.api_key.clone(),
                            make_client_cfg(&current_lang),
                        ));
                    }

                    state_transitions.push(sm.state().canonical_label().to_string());
                    on_event(SessionEvent::StateChanged {
                        state: sm.state(),
                        turn_gen: Some(new_turn_gen),
                        target_lang: current_lang.clone(),
                        has_background_draining: !draining_turns.is_empty(),
                    });
                }
                Err(err) => {
                    on_event(SessionEvent::PttStartRejected {
                        reason: err.to_string(),
                    });
                }
            }
        }

        // Execute deferred PTT Up transition
        if trigger_ptt_up {
            trigger_ptt_up = false;
            ptt_is_down = false;
            if let Some(ref cap) = mic_capture {
                cap.set_capture_active(false);
            }

            // TR19/F4-AC3: PassthroughLive release must stop raw mic audio immediately with zero tail.
            if sm.state() == TransportState::PassthroughLive {
                let _ = sm.on_ptt_up(session_start.elapsed());
                output_pipeline.flush_barge_in();
                preroll.reset_idle();
                if let Some(ref mut rs) = uplink_resampler {
                    rs.reset();
                }
                if let Some(dead) = active_turn.take() {
                    let _ = playback_queue.cancel_turn(dead.turn_gen);
                    if let Some(c) = dead.client {
                        accumulate_conn_usage(&c);
                        c.close_connection(c.conn_gen());
                    }
                }
                state_transitions.push(sm.state().canonical_label().to_string());
                on_event(SessionEvent::PassthroughReleased { state: sm.state() });
                continue;
            }

            // Drain any remaining raw mic samples & flush anti-aliased resampler tail before finish_press.
            let rem_16k: Vec<f32> = if let Some(ref mut cons) = mic_cons {
                let mut raw = Vec::new();
                while let Some(s) = cons.try_pop() {
                    raw.push(s);
                }
                if let Some(ref mut rs) = uplink_resampler {
                    let mut out = rs.push(&raw);
                    out.extend(rs.flush());
                    out
                } else {
                    raw
                }
            } else {
                Vec::new()
            };

            let record_dump = config.dump_audio_dir.is_some();
            if !rem_16k.is_empty() {
                let chunks = preroll.push_samples(&rem_16k);
                if let Some(ref mut turn) = active_turn {
                    for pcm16 in chunks {
                        turn.send_or_buffer_pcm16(pcm16, record_dump).await;
                    }
                }
            }
            let finish = preroll.finish_press(preroll.current_cap_seq());
            if let Some(ref mut turn) = active_turn {
                for pcm16 in &finish.trailing_chunks {
                    turn.send_or_buffer_pcm16(pcm16.clone(), record_dump).await;
                }
            }

            if finish.decision == SpeechDecision::SilentDiscard {
                if let Some(discarded) = active_turn.take() {
                    let unblocked = playback_queue.cancel_turn(discarded.turn_gen);
                    for (_, chunks) in unblocked {
                        for ch in chunks {
                            output_pipeline.push_pcm24k_mono(&ch);
                        }
                    }
                    // Recycle untouched connection cleanly if no audio was sent (preserving original connected_at TTL).
                    if !discarded.sent_any_audio {
                        if let (Some(cg), Some(client)) = (discarded.conn_gen, discarded.client) {
                            let original_ts = discarded.connected_at.unwrap_or_else(Instant::now);
                            if ready_client.is_none()
                                && (config.mock_local
                                    || original_ts.elapsed() < READY_CLIENT_MAX_AGE)
                            {
                                ready_client = Some((cg, client, original_ts));
                            } else {
                                client.close_connection(cg);
                            }
                        }
                    } else if let Some(c) = discarded.client {
                        accumulate_conn_usage(&c);
                        c.close_connection(c.conn_gen());
                    }
                }
                let _ = sm.on_ptt_up(session_start.elapsed());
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
                    if config.mock_local {
                        turn.tail_silence_chunks_remaining = 0;
                        if let Some(ref c) = turn.client {
                            turn.tail_end_turn_sent = true;
                            turn.tail_end_turn_sent_at = Some(Instant::now());
                            let _ = tokio::time::timeout(
                                OUTBOUND_SEND_TIMEOUT,
                                c.end_turn(turn.turn_gen),
                            )
                            .await;
                        } else {
                            turn.tail_end_turn_sent = false;
                        }
                    } else {
                        turn.tail_silence_chunks_remaining = LIVE_TAIL_FLUSH_CHUNKS;
                        turn.tail_end_turn_sent = false;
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

    if let Some(ref cap) = mic_capture {
        cap.set_capture_active(false);
    }
    output_pipeline.wait_for_drain(Duration::from_secs(2));
    if let Some(t) = active_turn.take() {
        if let Some(c) = t.client {
            accumulate_conn_usage(&c);
            c.close_connection(c.conn_gen());
        }
    }
    while let Some(t) = draining_turns.pop_front() {
        if let Some(c) = t.client {
            accumulate_conn_usage(&c);
            c.close_connection(c.conn_gen());
        }
    }
    if let Some((cg, c, _)) = ready_client.take() {
        accumulate_conn_usage(&c);
        c.close_connection(cg);
    }
    let _ = sm.stop_session(session_start.elapsed());
    let aec = capture_aec_report(mic_capture.as_ref(), effective_aec_config);
    drop(mic_capture);
    state_transitions.push(sm.state().canonical_label().to_string());

    let pipeline_stats = output_pipeline.stats();
    on_event(SessionEvent::SessionStopped {
        turns_completed,
        prompt_audio_tokens: total_prompt_audio_tokens,
        response_audio_tokens: total_response_audio_tokens,
        estimated_audio_cost_usd: total_cost_usd,
    });

    Ok(SessionReport {
        mock_local: config.mock_local,
        provider: if config.mock_local {
            "local-mock".into()
        } else {
            config.provider.as_str().into()
        },
        credential_source: config.credential_source,
        model: config.model_id,
        source_lang: config.source_lang,
        source_lang_mode: source_lang_mode.label().into(),
        target_lang: current_lang,
        input_source: input_source_label,
        turns_completed,
        state_transitions,
        input_transcripts: all_input_transcripts,
        output_transcripts: all_output_transcripts,
        prompt_audio_tokens: total_prompt_audio_tokens,
        response_audio_tokens: total_response_audio_tokens,
        estimated_audio_cost_usd: total_cost_usd,
        driver_tr24_isolation_passed: driver_inspection.tr24_isolation_passed,
        audio_pipeline: pipeline_stats,
        aec,
        passed: turns_completed >= 1 && sm.state() == TransportState::Disconnected,
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    /// [TC-RT-L0-001] [P0-A] [Comfort Noise]
    #[test]
    fn comfort_flush_chunk_is_deterministic_inaudible_and_exact_20ms_frame() {
        let a = comfort_flush_chunk_20ms(0);
        let b = comfort_flush_chunk_20ms(0);
        let c = comfort_flush_chunk_20ms(1);
        assert_eq!(a.len(), PTT_TICK_SAMPLES_16K);
        assert_eq!(a, b);
        assert_ne!(a, c);
        assert!(a.iter().all(|&s| (-1..=2).contains(&s)));
        assert!(PttInputMode::Hold.label().contains("HOLD"));
        assert!(PttInputMode::Toggle.label().contains("TOGGLE"));
    }
}
