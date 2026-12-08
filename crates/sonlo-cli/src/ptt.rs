//! Phase 0 Interactive & Signal-Driven Full-Chain CLI PTT Simulator (`sonlo-cli ptt`).
//!
//! Exercises the complete real-time Sonlo pipeline end-to-end (Solution A: non-interrupting
//! pipelined dual-connection turns + ordered FIFO playback):
//! - `PhysicalMicCapture` (`VoiceProcessingIO` or `cpal`) or `--input-wav`
//!   -> stateful anti-aliased `StreamingMonoResampler` (`rubato::SincFixedIn` -> 16 kHz)
//!   -> `RollingPreRollEngine` (300 ms pre-roll + onset gate)
//! - `CoreStateMachine` (7 canonical states, non-interrupting `DetachTailForDrain`) + `SafetyGate`
//! - Isolated per-turn `AiLiveClient` connections with zero-cost background pre-warm + proactive
//!   105 s idle refresh (eliminates cross-turn context/tail bleed and `turn_gen` misattribution)
//! - `OrderedTurnAudioQueue` -> `StreamingVirtualMicPipeline` (hidden `Sonlo Virtual Mic Writer`
//!   -> visible `Sonlo Virtual Mic` -> optional live `--monitor-speakers` audible feedback)
//! - Spacebar hold/toggle hotkeys (raw TTY) + Unix signals (`SIGUSR1` PTT Down, `SIGUSR2` PTT Up,
//!   `SIGHUP` Lock Screen forced release, `SIGINT`/`SIGTERM` clean exit).

use std::collections::VecDeque;
use std::io::{self, IsTerminal, Read, Write};
use std::path::PathBuf;
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::Arc;
use std::time::{Duration, Instant};

use anyhow::{Context, Result};
use ringbuf::traits::Consumer;
use serde_json::{json, Value};
use tokio::sync::{mpsc, oneshot};
use zeroize::Zeroizing;

use sonlo_ai::client::{AiClientConfig, AiLiveClient, AiProviderKind, SourceLangDeliveryMode};
use sonlo_ai::protocol::DEFAULT_LIVE_TRANSLATE_MODEL;
use sonlo_audio::capture::{AecConfig, CaptureTelemetry, PhysicalMicCapture};
use sonlo_audio::cutoff::OrderedTurnAudioQueue;
use sonlo_audio::devices::{
    enumerate_cpal_input_devices, inspect_default_output_device, qualify_input_devices,
    OutputRouteKind,
};
use sonlo_audio::manifest::load_device_manifest;
use sonlo_audio::preroll::{PreRollConfig, RollingPreRollEngine, SpeechDecision};
use sonlo_audio::resampler::StreamingMonoResampler;
use sonlo_audio::virtual_mic::{
    inspect_virtual_mic_driver, pcm16_to_f32, StreamingVirtualMicPipeline,
};
use sonlo_audio::wav::{read_pcm16_wav, write_pcm16_wav};
use sonlo_core::state_machine::{
    CoreAction, CoreEvent, CoreStateMachine, ModelConfigInput, PreflightInput,
};
use sonlo_core::traits::{EndpointingMode, RealtimeTranslator, TranslatorEvent};
use sonlo_core::transcript::merge_transcription_fragment;
use sonlo_core::types::{ForceReleaseReason, OutputGateMode, TransportState};

use crate::mock_server::{spawn_local_mock, MockBehavior};
use crate::probes::{load_provider_api_key, resolve_provider_endpoint_url};
use sonlo_ai::credentials::resolve_setting;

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

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum PttInputMode {
    Hold,
    Toggle,
}

impl PttInputMode {
    pub fn label(self) -> &'static str {
        match self {
            Self::Hold => "HOLD (按住空格说话，松开结束)",
            Self::Toggle => "TOGGLE (按一次空格开始，再按一次结束)",
        }
    }
}

#[derive(Debug, Clone)]
pub struct PttCliOptions {
    pub provider: AiProviderKind,
    pub model: Option<String>,
    pub endpoint_url: Option<String>,
    pub target_lang: String,
    pub source_lang: Option<String>,
    pub input_device: Option<String>,
    pub aec_config: AecConfig,
    pub dump_audio_dir: Option<PathBuf>,
    pub api_key_file: Option<PathBuf>,
    pub env_file: Option<PathBuf>,
    pub mock_local: bool,
    pub monitor_speakers: bool,
    pub mode: PttInputMode,
    pub hold_timeout_ms: u64,
    pub input_wav: Vec<PathBuf>,
    pub auto_exit_after_turns: Option<usize>,
}

#[derive(Debug)]
enum UserControl {
    PttDown,
    PttUp,
    SpaceKeyEvent,
    ToggleMode,
    CycleLanguage,
    SimulateScreenLock,
    Quit,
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

const MAX_PENDING_UPLINK_CHUNKS: usize = 100;
const OUTBOUND_SEND_TIMEOUT: Duration = Duration::from_millis(250);
const READY_CLIENT_MAX_AGE: Duration = Duration::from_secs(105);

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
    /// freeze the main control loop (`SIGHUP`/`SIGINT`/PTT release). Returns `false` if the client
    /// stalled or errored and should be treated as disconnected.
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

/// RAII raw-terminal guard so stdin/stdout terminal flags are always restored on exit.
struct RawTermGuard {
    fd: libc::c_int,
    orig: libc::termios,
    active: bool,
}

impl RawTermGuard {
    fn enable_if_tty() -> Self {
        let fd = libc::STDIN_FILENO;
        if !io::stdin().is_terminal() {
            return Self {
                fd,
                // SAFETY: `libc::termios` is a plain C struct; zero-initialization is valid
                // and `orig` is never read when `active == false`.
                orig: unsafe { std::mem::zeroed() },
                active: false,
            };
        }
        // SAFETY: `fd` is `STDIN_FILENO` verified to be a TTY; `orig` and `raw` are valid
        // stack-allocated `libc::termios` structs passed by pointer to POSIX `tcgetattr`/`tcsetattr`.
        unsafe {
            let mut orig: libc::termios = std::mem::zeroed();
            if libc::tcgetattr(fd, std::ptr::from_mut(&mut orig)) != 0 {
                return Self {
                    fd,
                    orig,
                    active: false,
                };
            }
            let mut raw = orig;
            raw.c_lflag &= !(libc::ICANON | libc::ECHO);
            raw.c_cc[libc::VMIN] = 0;
            raw.c_cc[libc::VTIME] = 1; // 100 ms read poll timeout
            if libc::tcsetattr(fd, libc::TCSANOW, std::ptr::from_ref(&raw)) != 0 {
                return Self {
                    fd,
                    orig,
                    active: false,
                };
            }
            Self {
                fd,
                orig,
                active: true,
            }
        }
    }
}

impl Drop for RawTermGuard {
    fn drop(&mut self) {
        if self.active {
            // SAFETY: `self.orig` was populated by a successful `tcgetattr` on `self.fd`.
            unsafe {
                let _ = libc::tcsetattr(self.fd, libc::TCSANOW, std::ptr::from_ref(&self.orig));
            }
        }
    }
}

fn hud_log(msg: &str) {
    let mut err = io::stderr().lock();
    let _ = writeln!(err, "{msg}");
    let _ = err.flush();
}

#[expect(
    clippy::trivially_copy_pass_by_ref,
    reason = "The AEC banner helper contract takes a config reference."
)]
fn format_aec_status_line(
    aec_config: &AecConfig,
    telemetry: Option<&CaptureTelemetry>,
    mock_local: bool,
    has_input_wav: bool,
) -> String {
    let Some(telemetry) = telemetry else {
        let source = if has_input_wav {
            "（WAV）"
        } else if mock_local {
            "（mock）"
        } else {
            ""
        };
        return format!(
            "mode={}, ducking={}，未打开物理麦克风{source}",
            aec_config.mode.as_str(),
            aec_config.ducking_level.as_str(),
        );
    };

    if telemetry.aec_enabled {
        let agc = if telemetry.agc_enabled { "on" } else { "off" };
        let ducking = if telemetry.ducking_configured {
            let style = if telemetry.advanced_ducking {
                "advanced"
            } else {
                "standard"
            };
            format!("Ducking {} ({style})", telemetry.ducking_level.as_str())
        } else {
            "Ducking unavailable".into()
        };
        format!("Apple VoiceProcessingIO 硬件 AEC 已开启，AGC {agc}，{ducking}，支持外放免耳机")
    } else if let Some(reason) = &telemetry.fallback_reason {
        format!("VoiceProcessingIO 已回退到 cpal：{reason}")
    } else {
        format!("cpal（{}）", telemetry.plan_reason)
    }
}

fn speaker_echo_advisory(
    telemetry: Option<&CaptureTelemetry>,
    monitor_speakers: bool,
    mock_local: bool,
) -> Option<String> {
    if mock_local || telemetry.is_some_and(|t| t.aec_enabled) {
        return None;
    }
    (monitor_speakers || telemetry.is_some_and(|t| t.output_route.is_speaker_output())).then(|| {
        "⚠️ 扬声器输出时 VoiceProcessingIO AEC 未启用。建议使用 --aec auto 或 --aec on，或佩戴耳机。".into()
    })
}

fn capture_aec_report(capture: Option<&PhysicalMicCapture>, config: AecConfig) -> Value {
    if let Some(capture) = capture {
        let telemetry = capture.telemetry();
        return json!({
            "requested_mode": telemetry.requested_mode,
            "active_backend": telemetry.active_backend,
            "aec_enabled": telemetry.aec_enabled,
            "agc_enabled": telemetry.agc_enabled,
            "ducking_configured": telemetry.ducking_configured,
            "advanced_ducking": telemetry.advanced_ducking,
            "ducking_level": telemetry.ducking_level,
            "output_device_name": telemetry.output_device_name,
            "output_route": telemetry.output_route,
            "plan_reason": telemetry.plan_reason,
            "fallback_reason": telemetry.fallback_reason,
            "runtime_stats": capture.stats(),
        });
    }

    let output = inspect_default_output_device();
    let output_route = output
        .as_ref()
        .map_or(OutputRouteKind::Unknown, |device| device.route_kind);
    json!({
        "requested_mode": config.mode,
        "active_backend": "none",
        "aec_enabled": false,
        "agc_enabled": config.agc_enabled,
        "ducking_configured": false,
        "advanced_ducking": config.advanced_ducking,
        "ducking_level": config.ducking_level,
        "output_device_name": output.map(|device| device.name),
        "output_route": output_route,
        "plan_reason": "no physical mic opened (mock/WAV input)",
        "fallback_reason": null,
        "runtime_stats": null,
    })
}

struct BannerInfo<'a> {
    pid: u32,
    provider: AiProviderKind,
    credential_source: &'a str,
    model_id: &'a str,
    source_lang: Option<&'a str>,
    source_lang_mode: SourceLangDeliveryMode,
    target_lang: &'a str,
    mode: PttInputMode,
    route: &'a str,
    input_source: &'a str,
    aec_status: &'a str,
    echo_advisory: Option<&'a str>,
    bluetooth_mic_warning: bool,
    mock_local: bool,
}

fn print_banner(info: &BannerInfo<'_>) {
    hud_log("━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━");
    hud_log("  Sonlo AI — Phase 0 全链路交互式 PTT 模拟测试 (sonlo-cli ptt)");
    hud_log("━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━");
    hud_log(&format!("  PID           : {}", info.pid));
    hud_log(&format!(
        "  AI Provider   : {} ({}) [key: {}]",
        if info.mock_local {
            "local-mock"
        } else {
            info.provider.as_str()
        },
        info.model_id,
        info.credential_source
    ));
    hud_log(&format!(
        "  输入语言提示  : {} ({})",
        info.source_lang.unwrap_or("自动检测"),
        info.source_lang_mode.label()
    ));
    hud_log(&format!("  目标语言      : {}", info.target_lang));
    hud_log(&format!("  音频输入源    : {}", info.input_source));
    hud_log(&format!("  音频输出路由  : {}", info.route));
    hud_log(&format!("  回声消除(AEC) : {}", info.aec_status));
    hud_log(&format!("  交互模式      : {}", info.mode.label()));
    hud_log("  播报策略      : 双连接流水线队列 + 120ms 抗抖动起播缓冲（不打断前段输出）");
    if info.bluetooth_mic_warning && !info.mock_local {
        hud_log("  蓝牙麦提示    : ⚠️ 当前输入为蓝牙 HFP 麦克风（<=24kHz），易导致音质压缩与切 HFP 卡顿；");
        hud_log("                  建议用 --input-device \"MacBook Pro\" 拾音，同时保持耳机 48kHz A2DP 听译音");
    }
    if let Some(advisory) = info.echo_advisory {
        hud_log(&format!("  回声提示      : {advisory}"));
    }
    hud_log("  快捷键 (TTY)  : [Space] 说话  |  [m] 切换 Hold/Toggle  |  [l] 切换语言  |  [x] 模拟锁屏  |  [q] 退出");
    hud_log(&format!(
        "  Unix 信号     : kill -USR1 {} (按下说话) | kill -USR2 {} (松开结束) | kill -HUP {} (模拟锁屏) | Ctrl+C 退出",
        info.pid, info.pid, info.pid
    ));
    hud_log("━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━");
}

fn dump_turn_audio_if_enabled(dir: Option<&PathBuf>, turn: &TurnSession) {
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
/// Turn N's live resampler mid-sentence!
fn flush_completed_turn_to_output(
    done_tg: u64,
    has_follower: bool,
    playback_queue: &mut OrderedTurnAudioQueue,
    output_pipeline: &StreamingVirtualMicPipeline,
) {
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
            hud_log(&format!(
                "[译音] ▶️ 前段 turn={done_tg} 播报完成，无缝衔接播放 turn={next_tg}（{} 个缓冲分片）",
                chunks.len()
            ));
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

pub async fn run_ptt_simulation(opts: PttCliOptions) -> Result<Value> {
    // Register control channel & Unix signal handlers IMMEDIATELY so early SIGUSR1/SIGUSR2
    // signals never terminate the process with default Unix signal disposition.
    let (tx_ctrl, mut rx_ctrl) = mpsc::channel::<UserControl>(64);
    {
        let tx_sig = tx_ctrl.clone();
        let mut s_usr1 =
            tokio::signal::unix::signal(tokio::signal::unix::SignalKind::user_defined1()).ok();
        let mut s_usr2 =
            tokio::signal::unix::signal(tokio::signal::unix::SignalKind::user_defined2()).ok();
        let mut s_hup = tokio::signal::unix::signal(tokio::signal::unix::SignalKind::hangup()).ok();
        let mut s_alrm = tokio::signal::unix::signal(tokio::signal::unix::SignalKind::alarm()).ok();
        let mut s_term =
            tokio::signal::unix::signal(tokio::signal::unix::SignalKind::terminate()).ok();
        let mut s_int =
            tokio::signal::unix::signal(tokio::signal::unix::SignalKind::interrupt()).ok();

        tokio::spawn(async move {
            loop {
                tokio::select! {
                    _ = async { if let Some(ref mut s) = s_usr1 { s.recv().await } else { std::future::pending().await } } => {
                        let _ = tx_sig.send(UserControl::PttDown).await;
                    }
                    _ = async { if let Some(ref mut s) = s_usr2 { s.recv().await } else { std::future::pending().await } } => {
                        let _ = tx_sig.send(UserControl::PttUp).await;
                    }
                    _ = async { if let Some(ref mut s) = s_hup { s.recv().await } else { std::future::pending().await } } => {
                        let _ = tx_sig.send(UserControl::SimulateScreenLock).await;
                    }
                    _ = async { if let Some(ref mut s) = s_alrm { s.recv().await } else { std::future::pending().await } } => {
                        let _ = tx_sig.send(UserControl::CycleLanguage).await;
                    }
                    _ = async { if let Some(ref mut s) = s_term { s.recv().await } else { std::future::pending().await } } => {
                        let _ = tx_sig.send(UserControl::Quit).await;
                        break;
                    }
                    _ = async { if let Some(ref mut s) = s_int { s.recv().await } else { std::future::pending().await } } => {
                        let _ = tx_sig.send(UserControl::Quit).await;
                        break;
                    }
                }
            }
        });
    }

    let resolved_key = load_provider_api_key(
        opts.provider,
        opts.api_key_file.as_ref(),
        opts.env_file.as_ref(),
        opts.mock_local,
    )?;
    let api_key = resolved_key.key;
    let credential_source = resolved_key.source.label();
    let model_id = opts
        .model
        .clone()
        .or_else(|| resolve_setting("SONLO_AI_MODEL", opts.env_file.as_deref()))
        .unwrap_or_else(|| DEFAULT_LIVE_TRANSLATE_MODEL.to_string());
    let endpoint_url = if opts.mock_local {
        spawn_local_mock(MockBehavior::NormalEchoAndTranscribe).await?
    } else {
        resolve_provider_endpoint_url(
            opts.provider,
            opts.endpoint_url.as_deref(),
            opts.env_file.as_deref(),
        )?
    };

    let manifest = load_device_manifest()?;
    let driver_inspection = inspect_virtual_mic_driver(&manifest);
    let raw_inputs = enumerate_cpal_input_devices();
    let qualified = qualify_input_devices(&raw_inputs, &manifest);

    if let Some(ref dir) = opts.dump_audio_dir {
        std::fs::create_dir_all(dir)
            .with_context(|| format!("failed to create --dump-audio-dir {}", dir.display()))?;
    }

    // Prepare audio input source FIRST (before opening output monitor stream!) so that if the
    // selected physical mic is a Bluetooth HFP device (e.g. AirPods Max), macOS CoreAudio settles
    // its HFP/A2DP output sample rate BEFORE StreamingVirtualMicPipeline queries default_output_config().
    let mut scripted_wavs_16k = Vec::<Vec<f32>>::with_capacity(opts.input_wav.len());
    for wav_path in &opts.input_wav {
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

    let mut mic_capture = None;
    let mut mic_cons = None;
    let mut uplink_resampler = None;
    let input_source_label = if !opts.input_wav.is_empty() {
        if opts.input_wav.len() == 1 {
            format!("WAV file ({})", opts.input_wav[0].display())
        } else {
            format!("WAV playlist ({} files)", opts.input_wav.len())
        }
    } else if !opts.mock_local {
        let (cap, cons) =
            PhysicalMicCapture::start(opts.input_device.as_deref(), &manifest, opts.aec_config)?;
        let telemetry = cap.telemetry();
        if telemetry.bluetooth_mic_warning {
            // Let macOS settle the Bluetooth HFP profile before opening the speaker monitor.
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
    } else {
        "mock synthetic voice (16 kHz)".into()
    };

    // Start continuous real-time virtual mic + optional speaker monitor output pipeline AFTER
    // physical mic initialization so output stream sample rates match settled CoreAudio state.
    let output_pipeline = StreamingVirtualMicPipeline::start(
        &manifest,
        opts.monitor_speakers,
        opts.mock_local && !opts.monitor_speakers,
    )?;

    // Initialize CoreStateMachine with real preflight state.
    let mut sm = CoreStateMachine::new();
    let pf = PreflightInput {
        mic_permission_granted: true,
        input_monitoring_ready: true,
        virtual_mic_ready: driver_inspection.tr24_isolation_passed
            || opts.mock_local
            || opts.monitor_speakers,
        physical_mic_valid: !qualified.physical_mics.is_empty()
            || !opts.input_wav.is_empty()
            || opts.mock_local,
        physical_mic_count: qualified.physical_mics.len().max(1),
        default_mic_loopback: qualified.default_input_error.is_some(),
        hotkey_bound: true,
    };

    let session_start = Instant::now();
    let mut current_lang = opts.target_lang.clone();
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
        provider: opts.provider,
        model: model_id.clone(),
        endpoint_url: endpoint_url.clone(),
        source_language: opts.source_lang.clone(),
        ..AiClientConfig::production(lang, EndpointingMode::AutomaticWithStreamEnd)
    };

    let mut next_conn_gen = sm.active_conn_gen().unwrap_or(1);
    let mut lang_ver = 1u64;

    // Connect initial clean ready session (with automatic 1007 downgrade fallback for source_lang hints).
    let initial_conn_gen = next_conn_gen;
    let (initial_client, source_lang_mode) = AiLiveClient::connect_ready(
        initial_conn_gen,
        lang_ver,
        Zeroizing::new(api_key.as_str().to_string()),
        make_client_cfg(&current_lang),
        Duration::from_secs(10),
    )
    .await
    .context("failed to connect to Sonlo AI live endpoint")?;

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

    let mut input_mode = opts.mode;
    let pid = std::process::id();
    let telemetry = mic_capture.as_ref().map(PhysicalMicCapture::telemetry);
    print_banner(&BannerInfo {
        pid,
        provider: opts.provider,
        credential_source: &credential_source,
        model_id: &model_id,
        source_lang: opts.source_lang.as_deref(),
        source_lang_mode,
        target_lang: &current_lang,
        mode: input_mode,
        route: output_pipeline.route(),
        input_source: &input_source_label,
        aec_status: &format_aec_status_line(
            &opts.aec_config,
            telemetry,
            opts.mock_local,
            !opts.input_wav.is_empty(),
        ),
        echo_advisory: speaker_echo_advisory(telemetry, opts.monitor_speakers, opts.mock_local)
            .as_deref(),
        bluetooth_mic_warning: telemetry.is_some_and(|t| t.bluetooth_mic_warning),
        mock_local: opts.mock_local,
    });
    hud_log(&format!(
        "[状态] 🟢 {} — 等待按下空格或发送 SIGUSR1 开始说话",
        sm.state().canonical_label()
    ));

    // Enable raw TTY keyboard reader when stdin is a terminal.
    let stop_reader = Arc::new(AtomicBool::new(false));
    let _raw_guard = RawTermGuard::enable_if_tty();

    if io::stdin().is_terminal() {
        let tx_kb = tx_ctrl.clone();
        let stop_kb = Arc::clone(&stop_reader);
        std::thread::spawn(move || {
            let mut stdin = io::stdin();
            let mut byte = [0u8; 1];
            while !stop_kb.load(Ordering::Relaxed) {
                match stdin.read(&mut byte) {
                    Ok(1) => match byte[0] {
                        b' ' => {
                            let _ = tx_kb.blocking_send(UserControl::SpaceKeyEvent);
                        }
                        b'm' | b'M' => {
                            let _ = tx_kb.blocking_send(UserControl::ToggleMode);
                        }
                        b'l' | b'L' => {
                            let _ = tx_kb.blocking_send(UserControl::CycleLanguage);
                        }
                        b'x' | b'X' => {
                            let _ = tx_kb.blocking_send(UserControl::SimulateScreenLock);
                        }
                        b'q' | b'Q' | 0x03 | 0x04 => {
                            let _ = tx_kb.blocking_send(UserControl::Quit);
                            break;
                        }
                        _ => {}
                    },
                    Ok(_) => {}
                    Err(_) => std::thread::sleep(Duration::from_millis(20)),
                }
            }
        });
    }

    // Core interactive loop state
    let mut preroll = RollingPreRollEngine::new(PreRollConfig::default_16k());
    let mut playback_queue = OrderedTurnAudioQueue::new();
    let mut active_turn: Option<TurnSession> = None;
    let mut draining_turns: VecDeque<TurnSession> = VecDeque::new();
    // Set when the final turn finished server generation and we are waiting non-blockingly for
    // CoreAudio output buffers to drain before closing output gate to Silence & returning Ready.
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
        if opts.mock_local {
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
        if let Some(limit) = opts.auto_exit_after_turns {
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
                api_key.clone(),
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
                        hud_log(&format!(
                            "[恢复] 🟢 预热连接就绪，已从直通待机恢复至 {}",
                            sm.state().canonical_label()
                        ));
                    }
                }
            }
        }

        tokio::select! {
            maybe_ctrl = rx_ctrl.recv() => {
                let Some(ctrl) = maybe_ctrl else { break; };
                match ctrl {
                    UserControl::Quit => {
                        hud_log("[控制] 收到退出指令，正在安全关闭会话...");
                        break;
                    }
                    UserControl::ToggleMode => {
                        input_mode = match input_mode {
                            PttInputMode::Hold => PttInputMode::Toggle,
                            PttInputMode::Toggle => PttInputMode::Hold,
                        };
                        hud_log(&format!("[模式] 已切换为: {}", input_mode.label()));
                    }
                    UserControl::SpaceKeyEvent => {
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
                    UserControl::PttDown => {
                        last_space_key_at = None;
                        if !ptt_is_down {
                            start_ptt_down = true;
                        }
                    }
                    UserControl::PttUp => {
                        last_space_key_at = None;
                        if ptt_is_down {
                            trigger_ptt_up = true;
                        } else if sm.requires_key_zero_before_rearm() {
                            // Physical key-up after screen lock re-arms PTT cleanly.
                            sm.set_physical_hotkey_pressed(false);
                            screen_lock_key_zero_deadline = None;
                        }
                    }
                    UserControl::SimulateScreenLock => {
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
                                Some(Instant::now() + Duration::from_millis(opts.hold_timeout_ms));
                        } else {
                            // Signal/Toggle mode or idle lock: re-arm cleanly once key-zero is known.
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
                        hud_log(&format!(
                            "[安全] 🔒 模拟锁屏强制松键 -> {}（已瞬时静音截断全部轮次）",
                            sm.state().canonical_label()
                        ));
                    }
                    UserControl::CycleLanguage => {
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
                                        api_key.clone(),
                                        make_client_cfg(&current_lang),
                                    ));
                                    hud_log(&format!(
                                        "[语言] 正在异步切换目标语言 -> {current_lang} (ver={lang_ver}) ..."
                                    ));
                                }
                                Err(err) => {
                                    hud_log(&format!("[语言] ⚠️ 切换目标语言失败: {err}"));
                                }
                            }
                        } else {
                            hud_log("[语言] 当前正在通话/尾音播报阶段，请待播报完成后再切换语言");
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
                        // Notify CoreStateMachine if this preconnect corresponds to its pending standby!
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
                                hud_log(&format!(
                                    "[语言] 🟢 目标语言 {current_lang} 已就绪，可立即按住空格说话"
                                ));
                            }
                        }
                        // Attach immediately if an active capture or draining turn is waiting for a connection!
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
                            if ok && opts.mock_local && !t.tail_end_turn_sent {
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

            // Receive multiplexed events from ALL active + draining turn WebSocket connections!
            maybe_tagged = rx_srv.recv() => {
                if let Some(TaggedServerEvent { conn_gen, event }) = maybe_tagged {
                    // Locate which turn owns `conn_gen` (either a draining turn or the active turn).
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
                                    if opts.dump_audio_dir.is_some() {
                                        turn.dump_out_24k.extend_from_slice(&pcm_samples);
                                    }
                                    let peak = pcm_samples.iter().map(|s| s.unsigned_abs()).max().unwrap_or(0);
                                    let is_audible = peak > 32;
                                    if is_audible {
                                        if turn.first_audio_latency_ms.is_none() {
                                            turn.first_audio_latency_ms =
                                                Some(turn.started_at.elapsed().as_millis() as u64);
                                            let queued_note = if playback_queue.head_turn_gen() == Some(tg) {
                                                format!("正在写入 {}", output_pipeline.route())
                                            } else {
                                                format!(
                                                    "前段 turn={} 仍在播报，已进入有序队列等待衔接",
                                                    playback_queue.head_turn_gen().unwrap_or(0)
                                                )
                                            };
                                            hud_log(&format!(
                                                "[译音] 🔊 turn={} 首包实时译音到达 (latency={} ms) -> {}",
                                                tg,
                                                turn.first_audio_latency_ms.unwrap_or(0),
                                                queued_note
                                            ));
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
                                        let lang_tag = language_code
                                            .as_deref()
                                            .map(|l| format!(" lang={l}"))
                                            .unwrap_or_default();
                                        let done_tag = if turn.input_finished { " [完成]" } else { "" };
                                        hud_log(&format!(
                                            "  [原文 turn={tg}{lang_tag}] {}{done_tag}",
                                            turn.input_buf
                                        ));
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
                                        let lang_tag = language_code
                                            .as_deref()
                                            .map(|l| format!(" lang={l}"))
                                            .unwrap_or_default();
                                        let done_tag = if turn.output_finished { " [完成]" } else { "" };
                                        hud_log(&format!(
                                            "  [译文 turn={tg}{lang_tag}] {}{done_tag}",
                                            turn.output_buf
                                        ));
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
                                            hud_log(&format!(
                                                "[连接] ⚠️ 后台尾音轮次 turn={tg} 连接结束: {reason}"
                                            ));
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
                                dump_turn_audio_if_enabled(opts.dump_audio_dir.as_ref(), &done_turn);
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
                                );

                                if has_follower {
                                    let _ = sm.handle_event(
                                        CoreEvent::TailRenderConfirmed { turn_gen: done_tg },
                                        session_start.elapsed(),
                                    );
                                    hud_log(&format!(
                                        "[状态] ✅ 第 {done_tg} 轮后台尾音收尾完成（{reason_label}），不打断当前轮次"
                                    ));
                                } else {
                                    final_hw_drain = Some((done_tg, Instant::now(), None));
                                }
                            }
                        } else if let Some(reason) = disconnected_active_reason {
                            hud_log(&format!("[连接] ⚠️ 当前轮次 Sonlo AI 连接断开: {reason}"));
                            // Tear down dead active turn & cancel its playback queue slot so it cannot
                            // stall draining_turns for 15s on subsequent PTT release.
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
                                    reason,
                                },
                                session_start.elapsed(),
                            );
                            state_transitions.push(sm.state().canonical_label().to_string());
                            hud_log(&format!(
                                "[降级] 🔀 已自动切换至 {}",
                                sm.state().canonical_label()
                            ));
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
                        if last_sp.elapsed() >= Duration::from_millis(opts.hold_timeout_ms) {
                            trigger_ptt_up = true;
                            last_space_key_at = None;
                        }
                    }
                }

                // 2. Proactive zero-cost idle refresh at 105 s (before server's 120 s 1008 close).
                if !opts.mock_local
                    && sm.state() == TransportState::Ready
                    && draining_turns.is_empty()
                    && active_turn.is_none()
                {
                    let should_refresh = ready_client
                        .as_ref()
                        .is_some_and(|(_, _, ts)| ts.elapsed() >= Duration::from_secs(105));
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
                            api_key.clone(),
                            make_client_cfg(&current_lang),
                        ));
                        hud_log("[连接] ↻ 105s 零成本预防性后台换连启动（规避 120s 空闲超时）");
                    }
                }

                // 3. Stream active capture chunks while PTT is down (anti-aliased 16 kHz PCM).
                if ptt_is_down
                    && (sm.state() == TransportState::Translating
                        || sm.state() == TransportState::PassthroughLive)
                {
                    let chunk_f32: Vec<f32> = if let Some(wav) = scripted_wavs_16k.get(active_wav_idx) {
                        let take = PTT_TICK_SAMPLES_16K.min(wav.len().saturating_sub(wav_cursor)); // 20 ms @ 16 kHz
                        let slice = wav[wav_cursor..wav_cursor + take].to_vec();
                        wav_cursor += take;
                        slice
                    } else if opts.mock_local {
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
                                let record_dump = opts.dump_audio_dir.is_some();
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
                                    hud_log(&format!(
                                        "[降级] 🔀 上行背压超时，已自动切换至 {}",
                                        sm.state().canonical_label()
                                    ));
                                }
                            }
                        }
                    }
                }

                // 4. Advance ALL background draining turns independently (never interrupted by Turn N+1!).
                let mut completed_indices: Vec<usize> = Vec::new();
                for (idx, turn) in draining_turns.iter_mut().enumerate() {
                    if let Some(ref client) = turn.client {
                        let model_still_speaking = !opts.mock_local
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

                    // Duration-based silence convergence (1.5 s continuous 24 kHz silence AFTER
                    // audioStreamEnd, plus a minimum 800 ms RTT grace window so in-flight silent
                    // frames cannot close the turn before the server flushes final words) + TR20
                    // dual timeouts (3.0 s idle since last audible chunk, 15.0 s absolute deadline).
                    let silence_converged = !opts.mock_local
                        && turn.tail_end_turn_sent
                        && turn
                            .tail_end_turn_sent_at
                            .is_some_and(|t_end| t_end.elapsed() >= Duration::from_millis(800))
                        && turn.non_silent_downlink_frames > 0
                        && turn.consecutive_silent_samples_24k >= LIVE_TAIL_SILENCE_CONVERGE_SAMPLES_24K;
                    let idle_timed_out = !opts.mock_local
                        && turn.tail_end_turn_sent
                        && turn.tail_end_turn_sent_at.is_some_and(|t_end| {
                            let anchor = turn
                                .last_audible_audio_at
                                .map_or(t_end, |t_aud| t_aud.max(t_end));
                            anchor.elapsed() >= Duration::from_secs(3)
                        });
                    let absolute_timed_out = turn.tail_entered_at.is_some_and(|t| {
                        t.elapsed() >= Duration::from_secs(if opts.mock_local { 3 } else { 15 })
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
                    dump_turn_audio_if_enabled(opts.dump_audio_dir.as_ref(), &done_turn);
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
                    );

                    if has_follower {
                        let _ = sm.handle_event(
                            CoreEvent::TailRenderConfirmed { turn_gen: done_tg },
                            session_start.elapsed(),
                        );
                        hud_log(&format!(
                            "[状态] ✅ 第 {done_tg} 轮后台尾音已完整排空，继续当前轮次"
                        ));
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
                        hud_log(&format!(
                            "[状态] 🟢 {} — 第 {} 轮翻译完成（尾音已完整排空）",
                            sm.state().canonical_label(),
                            turns_completed
                        ));
                    }
                }
            }
        }

        // Execute deferred PTT Down transition (Solution A: NEVER interrupts earlier draining turn!)
        if start_ptt_down {
            start_ptt_down = false;

            // If the previous turn already finished server generation and was only waiting on final
            // hardware drain, confirm its logical completion without flushing hardware audio so its
            // last syllables still finish playing smoothly ahead of the new turn!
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

                    // Strictly isolate physical mic capture & resampler state from any previous turn.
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
                        // Register this turn in strict FIFO playback order behind any draining turn.
                        playback_queue.enqueue_turn(new_turn_gen);

                        let mut turn = TurnSession::new(new_turn_gen);
                        if let Some((cg, client, connected_at)) = ready_client.take() {
                            if opts.mock_local || connected_at.elapsed() < READY_CLIENT_MAX_AGE {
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
                            api_key.clone(),
                            make_client_cfg(&current_lang),
                        ));
                    }

                    state_transitions.push(sm.state().canonical_label().to_string());
                    if draining_turns.is_empty() {
                        hud_log(&format!(
                            "[状态] 🎙️ {} (turn={new_turn_gen}, lang={current_lang}) — 请说话...",
                            sm.state().canonical_label()
                        ));
                    } else {
                        hud_log(&format!(
                            "[状态] 🎙️ {} (turn={new_turn_gen}, lang={current_lang}) — 请说话（前段仍在后台继续播报，不打断）...",
                            sm.state().canonical_label()
                        ));
                    }
                }
                Err(err) => {
                    hud_log(&format!("[控制] ⚠️ 无法开始发言: {err}"));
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

            // TR19/F4-AC3: PassthroughLive release must stop raw mic audio immediately with zero tail!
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
                hud_log(&format!(
                    "[状态] 🔇 {} — 原声直通已瞬时静音截断",
                    sm.state().canonical_label()
                ));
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

            let record_dump = opts.dump_audio_dir.is_some();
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
                    // Recycle untouched connection cleanly if no audio was sent (preserving original connected_at TTL)!
                    if !discarded.sent_any_audio {
                        if let (Some(cg), Some(client)) = (discarded.conn_gen, discarded.client) {
                            let original_ts = discarded.connected_at.unwrap_or_else(Instant::now);
                            if ready_client.is_none()
                                && (opts.mock_local || original_ts.elapsed() < READY_CLIENT_MAX_AGE)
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
                hud_log(&format!(
                    "[状态] 🟢 {} — 未检测到有效人声（300ms 前导门控静音丢弃，0 上行计费）",
                    sm.state().canonical_label()
                ));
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
                    if opts.mock_local {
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
                        // 90 x 20 ms = 1.8 s comfort-noise flush to preserve last words without
                        // pure-zero ASR hallucination.
                        turn.tail_silence_chunks_remaining = LIVE_TAIL_FLUSH_CHUNKS;
                        turn.tail_end_turn_sent = false;
                    }
                    let tg = turn.turn_gen;
                    draining_turns.push_back(turn);
                    hud_log(&format!(
                        "[状态] 🔊 {} (turn={tg}) — 松键收尾中（独立连接后台冲刷并播完尾音，此时按空格说下一段不会打断本段）...",
                        sm.state().canonical_label()
                    ));
                }
            }
        }
    }

    stop_reader.store(true, Ordering::Release);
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
    let aec = capture_aec_report(mic_capture.as_ref(), opts.aec_config);
    drop(mic_capture);
    state_transitions.push(sm.state().canonical_label().to_string());

    let pipeline_stats = output_pipeline.stats();
    hud_log(&format!(
        "[结束] 会话已安全停止 | 完成轮次: {turns_completed} | 音频 token: {total_prompt_audio_tokens}+{total_response_audio_tokens} | 预估费用: ${total_cost_usd:.6}"
    ));

    Ok(json!({
        "probe": "P0-PTT-E2E",
        "mock_local": opts.mock_local,
        "provider": if opts.mock_local { "local-mock" } else { opts.provider.as_str() },
        "credential_source": credential_source,
        "model": model_id,
        "source_lang": opts.source_lang,
        "source_lang_mode": source_lang_mode.label(),
        "target_lang": current_lang,
        "input_source": input_source_label,
        "turns_completed": turns_completed,
        "state_transitions": state_transitions,
        "input_transcripts": all_input_transcripts,
        "output_transcripts": all_output_transcripts,
        "prompt_audio_tokens": total_prompt_audio_tokens,
        "response_audio_tokens": total_response_audio_tokens,
        "estimated_audio_cost_usd": total_cost_usd,
        "driver_tr24_isolation_passed": driver_inspection.tr24_isolation_passed,
        "audio_pipeline": pipeline_stats,
        "aec": aec,
        "passed": turns_completed >= 1 && sm.state() == TransportState::Disconnected
    }))
}

#[cfg(test)]
mod tests {
    use super::*;
    use sonlo_audio::capture::{AecDuckingLevel, AecMode, CaptureBackendKind};

    fn vpio_telemetry(output_route: OutputRouteKind) -> CaptureTelemetry {
        CaptureTelemetry {
            requested_mode: AecMode::Auto,
            active_backend: CaptureBackendKind::VoiceProcessingIo,
            device_name: "Test mic".into(),
            device_uid: "test-mic".into(),
            sample_rate: 48_000,
            aec_enabled: true,
            agc_enabled: true,
            ducking_configured: true,
            advanced_ducking: true,
            ducking_level: AecDuckingLevel::Mid,
            output_device_name: Some("Test output".into()),
            output_route,
            plan_reason: "AEC enabled".into(),
            fallback_reason: None,
            bluetooth_mic_warning: false,
        }
    }

    /// [TC-CLI-L0-002] [Speaker AEC]
    #[test]
    fn speaker_echo_advisory_lifts_headphone_warning_when_vpio_aec_is_active() {
        for route in [
            OutputRouteKind::BuiltInSpeaker,
            OutputRouteKind::ExternalSpeaker,
        ] {
            let active = vpio_telemetry(route);
            assert!(speaker_echo_advisory(Some(&active), true, false).is_none());
            assert!(speaker_echo_advisory(Some(&active), false, false).is_none());

            let fallback = CaptureTelemetry {
                active_backend: CaptureBackendKind::Cpal,
                aec_enabled: false,
                fallback_reason: Some("unit unavailable".into()),
                ..active
            };
            assert!(speaker_echo_advisory(Some(&fallback), true, false).is_some());
        }
    }

    /// [TC-CLI-L0-003] [Speaker AEC]
    #[test]
    fn speaker_echo_advisory_warns_when_speakers_used_without_aec() {
        let mut inactive = CaptureTelemetry {
            active_backend: CaptureBackendKind::Cpal,
            aec_enabled: false,
            ..vpio_telemetry(OutputRouteKind::BuiltInSpeaker)
        };
        let advisory = speaker_echo_advisory(Some(&inactive), false, false)
            .expect("built-in speaker without AEC requires an advisory");
        for term in ["VoiceProcessingIO", "--aec auto", "--aec on", "耳机"] {
            assert!(advisory.contains(term), "{advisory}");
        }

        inactive.output_route = OutputRouteKind::Headphones;
        assert!(speaker_echo_advisory(Some(&inactive), false, false).is_none());
        assert!(speaker_echo_advisory(Some(&inactive), true, false).is_some());
        assert!(speaker_echo_advisory(None, true, false).is_some());
        assert!(speaker_echo_advisory(Some(&inactive), true, true).is_none());
    }

    /// [TC-CLI-L0-004] [AEC HUD]
    #[test]
    fn aec_status_line_formats_vpio_fallback_bypass_and_mock_states() {
        let config = AecConfig {
            mode: AecMode::On,
            ducking_level: AecDuckingLevel::Max,
            ..AecConfig::default()
        };
        let mut telemetry = vpio_telemetry(OutputRouteKind::ExternalSpeaker);
        let active = format_aec_status_line(&config, Some(&telemetry), false, false);
        for term in [
            "Apple VoiceProcessingIO",
            "AEC",
            "AGC on",
            "mid",
            "advanced",
            "外放免耳机",
        ] {
            assert!(active.contains(term), "{active} is missing {term}");
        }
        telemetry.agc_enabled = false;
        telemetry.advanced_ducking = false;
        let standard = format_aec_status_line(&config, Some(&telemetry), false, false);
        assert!(standard.contains("AGC off"), "{standard}");
        assert!(
            standard.contains("mid") && standard.contains("standard"),
            "{standard}"
        );
        telemetry.ducking_configured = false;
        let unavailable = format_aec_status_line(&config, Some(&telemetry), false, false);
        assert!(unavailable.contains("Ducking unavailable"), "{unavailable}");

        telemetry.active_backend = CaptureBackendKind::Cpal;
        telemetry.aec_enabled = false;
        telemetry.fallback_reason = Some("unit unavailable".into());
        let fallback = format_aec_status_line(&config, Some(&telemetry), false, false);
        assert!(
            fallback.contains("cpal") && fallback.contains("unit unavailable"),
            "{fallback}"
        );
        assert!(!fallback.contains("外放免耳机"), "{fallback}");

        telemetry.fallback_reason = None;
        telemetry.plan_reason = "AEC bypassed for headphones output".into();
        let bypass = format_aec_status_line(&config, Some(&telemetry), false, false);
        assert!(
            bypass.contains("cpal") && bypass.contains(&telemetry.plan_reason),
            "{bypass}"
        );

        for (mock_local, has_input_wav, source) in [(true, false, "mock"), (false, true, "WAV")] {
            let no_mic = format_aec_status_line(&config, None, mock_local, has_input_wav);
            for term in ["mode=on", "ducking=max", source, "未打开物理麦克风"] {
                assert!(no_mic.contains(term), "{no_mic} is missing {term}");
            }
        }
    }

    /// [TC-CLI-L0-001] [P0-A] [Comfort Noise]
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
