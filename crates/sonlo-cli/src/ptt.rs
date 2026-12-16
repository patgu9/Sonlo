use std::fmt;
use std::io::{self, Write};
use std::path::PathBuf;
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::Arc;

use anyhow::Result;
use serde_json::Value;
use tokio::sync::mpsc;

use sonlo_ai::client::{resolve_provider_endpoint_url, AiProviderKind};
use sonlo_ai::TranslationPipeline;
use sonlo_audio::capture::{AecConfig, MicSelector};
pub use sonlo_runtime::PttInputMode;
use sonlo_runtime::{
    run_session, run_session_with_voice_stage,
    voice_stage::StepTier,
    xvc::{prepare_voice, Cancellation, VoiceSource},
    SessionCommand, SessionConfig, SessionEvent, SessionInputSource, SessionStartupInfo,
};

use crate::mock_server::{spawn_local_mock, MockBehavior};
use crate::probes::load_provider_api_key;
use crate::terminal::{
    signal_controls_hint, spawn_signal_forwarder, spawn_tty_keyboard_reader, RawTermGuard,
};

#[derive(Clone)]
pub struct PttCliOptions {
    pub personal_voice_reference: Option<PathBuf>,
    pub xvc_runtime: Option<PathBuf>,
    pub tier: StepTier,
    pub voice_name: Option<sonlo_ai::GeminiVoice>,
    pub pipeline: TranslationPipeline,
    pub system_prompt: Option<String>,
    pub terms_prompt: Option<String>,
    pub provider: AiProviderKind,
    pub model: String,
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

impl fmt::Debug for PttCliOptions {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        let redacted_endpoint = self.endpoint_url.as_ref().map(|_| "<redacted>");
        f.debug_struct("PttCliOptions")
            .field(
                "personal_voice_reference",
                &self.personal_voice_reference.is_some(),
            )
            .field("xvc_runtime", &self.xvc_runtime.is_some())
            .field("tier", &self.tier)
            .field("voice_name", &self.voice_name.is_some())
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
            .field("aec_config", &self.aec_config)
            .field("dump_audio_dir", &self.dump_audio_dir)
            .field("api_key_file", &self.api_key_file)
            .field("env_file", &self.env_file)
            .field("mock_local", &self.mock_local)
            .field("monitor_speakers", &self.monitor_speakers)
            .field("mode", &self.mode)
            .field("hold_timeout_ms", &self.hold_timeout_ms)
            .field("input_wav", &self.input_wav)
            .field("auto_exit_after_turns", &self.auto_exit_after_turns)
            .finish()
    }
}

fn hud_log(msg: &str) {
    let mut err = io::stderr().lock();
    let _ = writeln!(err, "{msg}");
    let _ = err.flush();
}

fn print_banner(pid: u32, info: &SessionStartupInfo) {
    hud_log("━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━");
    hud_log("  Sonlo AI — Phase 0 全链路交互式 PTT 模拟测试 (sonlo-cli ptt)");
    hud_log("━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━");
    hud_log(&format!("  PID           : {pid}"));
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
        "  翻译链路      : {} ({})",
        info.pipeline.display_name(),
        info.pipeline.as_str()
    ));
    hud_log(&format!(
        "  输入语言提示  : {} ({})",
        info.source_lang.as_deref().unwrap_or("自动检测"),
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
    if let Some(ref advisory) = info.echo_advisory {
        hud_log(&format!("  回声提示      : {advisory}"));
    }
    hud_log("  快捷键 (TTY)  : [Space] 说话  |  [m] 切换 Hold/Toggle  |  [l] 切换语言  |  [x] 模拟锁屏  |  [q] 退出");
    hud_log(&signal_controls_hint(pid));
    hud_log("━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━");
}

fn render_session_event(
    event: &SessionEvent,
    pid: u32,
    raw_guard: &mut Option<RawTermGuard>,
    tx_cmd: &mpsc::Sender<SessionCommand>,
    stop_reader: &Arc<AtomicBool>,
) {
    match event {
        SessionEvent::PreparingVoice { step_ms } => {
            hud_log(&format!("正在准备个人音色（{step_ms} ms）…"));
        }
        SessionEvent::VoicePreparationFailed { code, message } => {
            hud_log(&format!("个人音色准备失败（{code}）：{message}"));
        }
        SessionEvent::VoiceTurnFaulted { turn_gen, reason } => hud_log(&format!(
            "第 {turn_gen} 轮音色转换失败（{reason}），请尝试 200 ms 或默认音色。"
        )),
        SessionEvent::VoiceWorkerFailed { reason } => {
            hud_log(&format!("本地音色引擎停止（{reason}），请重新启动会话。"));
        }
        SessionEvent::PttTiming(row) => eprintln!("SONLO_PTT_TIMING {row}"),
        SessionEvent::StartupReady(info) => {
            print_banner(pid, info);
            hud_log(&format!(
                "[状态] 🟢 {} — 等待按下空格或发送 SIGUSR1 开始说话",
                info.initial_state.canonical_label()
            ));
            *raw_guard = Some(RawTermGuard::enable_if_tty());
            spawn_tty_keyboard_reader(tx_cmd.clone(), Arc::clone(stop_reader));
        }
        SessionEvent::Stopping => {
            hud_log("[控制] 收到退出指令，正在安全关闭会话...");
        }
        SessionEvent::InputModeChanged { mode } => {
            hud_log(&format!("[模式] 已切换为: {}", mode.label()));
        }
        SessionEvent::DeviceStatusChanged { reason, state } => {
            use sonlo_runtime::devices::DeviceReason;
            let message = match reason {
                DeviceReason::InputLost => "输入设备不可用，已静音",
                DeviceReason::DefaultChanged => "默认输入已变更，已静音",
                DeviceReason::Loopback => "检测到回环输入，已静音",
                DeviceReason::WriterLost => "虚拟麦克风不可用，已静音",
                DeviceReason::Restored => "音频设备已恢复，请松开后重新按键",
            };
            hud_log(&format!("[设备] {message}（{}）", state.canonical_label()));
        }
        SessionEvent::ScreenLockForcedRelease { state } => {
            hud_log(&format!(
                "[安全] 🔒 模拟锁屏强制松键 -> {}（已瞬时静音截断全部轮次）",
                state.canonical_label()
            ));
        }
        SessionEvent::LanguageSwitching {
            target_lang,
            lang_ver,
        } => {
            hud_log(&format!(
                "[语言] 正在异步切换目标语言 -> {target_lang} (ver={lang_ver}) ..."
            ));
        }
        SessionEvent::LanguageReady { target_lang, .. } => {
            hud_log(&format!(
                "[语言] 🟢 目标语言 {target_lang} 已就绪，可立即按住空格说话"
            ));
        }
        SessionEvent::LanguageSwitchRejected { busy, reason } => {
            if *busy {
                hud_log("[语言] 当前正在通话/尾音播报阶段，请待播报完成后再切换语言");
            } else {
                hud_log(&format!("[语言] ⚠️ 切换目标语言失败: {reason}"));
            }
        }
        SessionEvent::ConnectionRecovered { state } => {
            hud_log(&format!(
                "[恢复] 🟢 预热连接就绪，已恢复至 {}",
                state.canonical_label()
            ));
        }
        SessionEvent::FirstAudioLatency {
            turn_gen,
            latency_ms,
            active_head_turn_gen,
            route,
        } => {
            let queued_note = if *active_head_turn_gen == Some(*turn_gen) {
                format!("正在写入 {route}")
            } else {
                format!(
                    "前段 turn={} 仍在播报，已进入有序队列等待衔接",
                    active_head_turn_gen.unwrap_or(0)
                )
            };
            hud_log(&format!(
                "[译音] 🔊 turn={turn_gen} 首包实时译音到达 (latency={latency_ms} ms) -> {queued_note}"
            ));
        }
        SessionEvent::QueuedTurnUnblocked {
            done_turn_gen,
            next_turn_gen,
            buffered_chunks,
        } => {
            hud_log(&format!(
                "[译音] ▶️ 前段 turn={done_turn_gen} 播报完成，无缝衔接播放 turn={next_turn_gen}（{buffered_chunks} 个缓冲分片）"
            ));
        }
        SessionEvent::TranscriptUpdate {
            turn_gen,
            is_input,
            text,
            language_code,
            finished,
        } => {
            let lang_tag = language_code
                .as_deref()
                .map(|l| format!(" lang={l}"))
                .unwrap_or_default();
            let done_tag = if *finished { " [完成]" } else { "" };
            let prefix = if *is_input { "原文" } else { "译文" };
            hud_log(&format!(
                "  [{prefix} turn={turn_gen}{lang_tag}] {text}{done_tag}"
            ));
        }
        SessionEvent::DrainingTurnDisconnected { turn_gen, reason } => {
            hud_log(&format!(
                "[连接] ⚠️ 后台尾音轮次 turn={turn_gen} 连接结束: {reason}"
            ));
        }
        SessionEvent::ConnectionDegraded {
            state,
            reason,
            backpressure_timeout,
        } => {
            if *backpressure_timeout {
                hud_log(&format!(
                    "[降级] 🔀 上行背压超时，已自动切换至 {}",
                    state.canonical_label()
                ));
            } else {
                hud_log(&format!("[连接] ⚠️ 当前轮次 Sonlo AI 连接断开: {reason}"));
                hud_log(&format!(
                    "[降级] 🔀 已自动切换至 {}",
                    state.canonical_label()
                ));
            }
        }
        SessionEvent::BackgroundTurnCompleted { turn_gen, reason } => {
            hud_log(&format!(
                "[状态] ✅ 第 {turn_gen} 轮后台尾音收尾完成（{reason}），不打断当前轮次"
            ));
        }
        SessionEvent::TurnCompleted {
            turns_completed,
            state,
            ..
        } => {
            hud_log(&format!(
                "[状态] 🟢 {} — 第 {turns_completed} 轮翻译完成（尾音已完整排空）",
                state.canonical_label()
            ));
        }
        SessionEvent::IdleRefreshStarted => {
            hud_log("[连接] ↻ 105s 零成本预防性后台换连启动（规避 120s 空闲超时）");
        }
        SessionEvent::StateChanged {
            state,
            turn_gen,
            target_lang,
            has_background_draining,
        } => {
            if let Some(tg) = turn_gen {
                if *has_background_draining {
                    hud_log(&format!(
                        "[状态] 🎙️ {} (turn={tg}, lang={target_lang}) — 请说话（前段仍在后台继续播报，不打断）...",
                        state.canonical_label()
                    ));
                } else {
                    hud_log(&format!(
                        "[状态] 🎙️ {} (turn={tg}, lang={target_lang}) — 请说话...",
                        state.canonical_label()
                    ));
                }
            }
        }
        SessionEvent::PttReleaseRequired => {
            hud_log("[控制] 请松开发言键，再重新按下。");
        }
        SessionEvent::PttStartRejected { reason } => {
            hud_log(&format!("[控制] ⚠️ 无法开始发言: {reason}"));
        }
        SessionEvent::PassthroughReleased { state } => {
            hud_log(&format!(
                "[状态] 🔇 {} — 原声直通已瞬时静音截断",
                state.canonical_label()
            ));
        }
        SessionEvent::SilentDiscard { state } => {
            hud_log(&format!(
                "[状态] 🟢 {} — 未检测到有效人声（300ms 前导门控静音丢弃，0 上行计费）",
                state.canonical_label()
            ));
        }
        SessionEvent::TurnDraining { turn_gen, state } => {
            hud_log(&format!(
                "[状态] 🔊 {} (turn={turn_gen}) — 松键收尾中（独立连接后台冲刷并播完尾音，此时按空格说下一段不会打断本段）...",
                state.canonical_label()
            ));
        }
        SessionEvent::Notice { message } => {
            hud_log(message);
        }
        SessionEvent::SessionStopped {
            turns_completed,
            prompt_audio_tokens,
            response_audio_tokens,
            estimated_audio_cost_usd,
        } => {
            hud_log(&format!(
                "[结束] 会话已安全停止 | 完成轮次: {turns_completed} | 音频 token: {prompt_audio_tokens}+{response_audio_tokens} | 预估费用: ${estimated_audio_cost_usd:.6}"
            ));
        }
    }
}

fn reference_pcm(path: &std::path::Path) -> Result<Vec<i16>> {
    let (rate, pcm) = sonlo_audio::wav::read_pcm16_wav(path)?;
    anyhow::ensure!(
        !pcm.is_empty() && (750..=768_000).contains(&rate),
        "invalid voice reference"
    );
    if rate == 24000 {
        return Ok(pcm);
    }
    let mut filter = sonlo_audio::resampler::StreamingMonoResampler::new(rate, 24000);
    let mut converted = filter.push(&sonlo_audio::playback::pcm16_to_f32(&pcm));
    converted.extend(filter.flush());
    Ok(converted
        .into_iter()
        .map(|v| (v * 32768.0).round() as i16)
        .collect())
}

pub async fn run_ptt_simulation(opts: PttCliOptions) -> Result<Value> {
    // Register handlers before startup work. An early SIGUSR1 or SIGUSR2 would
    // otherwise terminate the process under the default Unix signal disposition.
    let (tx_cmd, mut rx_cmd) = mpsc::channel::<SessionCommand>(64);
    spawn_signal_forwarder(tx_cmd.clone());

    let resolved_key = load_provider_api_key(
        opts.provider,
        opts.api_key_file.as_ref(),
        opts.env_file.as_ref(),
        opts.mock_local,
    )?;
    let endpoint_url = if opts.mock_local {
        spawn_local_mock(MockBehavior::NormalEchoAndTranscribe).await?
    } else {
        resolve_provider_endpoint_url(
            opts.provider,
            opts.endpoint_url.as_deref(),
            opts.env_file.as_deref(),
        )?
    };

    let input_source = if !opts.input_wav.is_empty() {
        SessionInputSource::WavPlaylist(opts.input_wav)
    } else if opts.mock_local {
        SessionInputSource::SyntheticMockVoice
    } else {
        SessionInputSource::PhysicalMic {
            selector: opts.input_device.map(MicSelector::NameContains),
            aec_config: opts.aec_config,
        }
    };

    let session_cfg = SessionConfig {
        offline_voice_policy: sonlo_core::OfflineVoicePolicy::Mute,
        voice_name: opts.voice_name,
        pipeline: opts.pipeline,
        backup_pipeline: None,
        system_prompt: opts.system_prompt,
        terms_prompt: opts.terms_prompt,
        provider: opts.provider,
        model_id: opts.model,
        endpoint_url,
        api_key: resolved_key.key,
        credential_source: resolved_key.source.label(),
        target_lang: opts.target_lang,
        source_lang: opts.source_lang,
        input_source,
        aec_config: opts.aec_config,
        dump_audio_dir: opts.dump_audio_dir,
        mock_local: opts.mock_local,
        monitor_speakers: opts.monitor_speakers,
        mode: opts.mode,
        hold_timeout_ms: opts.hold_timeout_ms,
        auto_exit_after_turns: opts.auto_exit_after_turns,
    };

    let pid = std::process::id();
    let stop_reader = Arc::new(AtomicBool::new(false));
    let mut raw_guard: Option<RawTermGuard> = None;

    let mut faults = 0;
    let on_event = |ev| {
        if matches!(
            ev,
            SessionEvent::VoiceTurnFaulted { .. } | SessionEvent::VoiceWorkerFailed { .. }
        ) {
            faults += 1;
        }
        render_session_event(&ev, pid, &mut raw_guard, &tx_cmd, &stop_reader);
    };
    let mut metrics = None;
    let report = if let Some(path) = opts.personal_voice_reference {
        let cancel = Cancellation::default();
        let prep = prepare_voice(
            opts.xvc_runtime.as_deref(),
            opts.tier,
            VoiceSource::Reference(reference_pcm(&path)?),
            &[],
            &cancel,
        );
        tokio::pin!(prep);
        let (stage, warmup) = loop {
            tokio::select! {
                biased;
                cmd=rx_cmd.recv()=>if matches!(cmd,None|Some(SessionCommand::ScreenLock|SessionCommand::Stop)){
                    cancel.cancel();
                    let _=prep.await;
                    anyhow::bail!("voice preparation cancelled");
                },
                result=&mut prep=>break result?,
            }
        };
        metrics = stage.telemetry().map(|t| (t, warmup));
        Box::pin(run_session_with_voice_stage(
            session_cfg,
            rx_cmd,
            on_event,
            stage,
        ))
        .await?
    } else {
        Box::pin(run_session(session_cfg, rx_cmd, on_event)).await?
    };

    stop_reader.store(true, Ordering::Release);
    if let Some(guard) = raw_guard {
        RawTermGuard::restore(guard);
    }

    let mut summary = report.to_ptt_e2e_json();
    if let Some((telemetry, warmup)) = metrics {
        let mut times = telemetry.step_times();
        times.sort_unstable();
        let p95 = times
            .get((times.len() * 95).div_ceil(100).saturating_sub(1))
            .map(|t| t.as_secs_f64() * 1000.);
        summary["personal_voice"] = serde_json::json!({"step_ms":opts.tier.ms(),"warmup_ms":warmup.elapsed.as_millis(),"warmup_steps":warmup.steps,"measured_steps":times.len(),"step_p95_ms":p95,"faults":faults});
    }
    Ok(summary)
}

#[cfg(test)]
mod tests {
    use super::*;

    /// [TC-CLI-022] `PttCliOptions` `Debug` output must redact `endpoint_url` credentials and query tokens.
    #[test]
    fn ptt_cli_options_debug_redacts_endpoint_url() {
        let opts = PttCliOptions {
            personal_voice_reference: None,
            xvc_runtime: None,
            tier: StepTier::default(),
            voice_name: None,
            pipeline: TranslationPipeline::LiveTranslate,
            system_prompt: None,
            terms_prompt: None,
            provider: AiProviderKind::CustomLiveWs,
            model: "live-model".into(),
            endpoint_url: Some(
                "wss://user:secret-pass@example.com/ws?key=AIzaSecretToken123".into(),
            ),
            target_lang: "en".into(),
            source_lang: Some("zh-CN".into()),
            input_device: None,
            aec_config: AecConfig::default(),
            dump_audio_dir: None,
            api_key_file: None,
            env_file: None,
            mock_local: false,
            monitor_speakers: false,
            mode: PttInputMode::Hold,
            hold_timeout_ms: 15_000,
            input_wav: Vec::new(),
            auto_exit_after_turns: None,
        };

        let dbg = format!("{opts:?}");
        assert!(
            !dbg.contains("secret-pass"),
            "PttCliOptions Debug leaked endpoint_url password: {dbg}"
        );
        assert!(
            !dbg.contains("AIzaSecretToken123"),
            "PttCliOptions Debug leaked endpoint_url query token: {dbg}"
        );
        assert!(
            !dbg.contains("example.com"),
            "PttCliOptions Debug leaked endpoint_url host: {dbg}"
        );
        assert!(
            dbg.contains("<redacted>"),
            "PttCliOptions Debug must redact endpoint_url as <redacted>: {dbg}"
        );

        let opts_none = PttCliOptions {
            endpoint_url: None,
            ..opts
        };
        let dbg_none = format!("{opts_none:?}");
        assert!(
            !dbg_none.contains("<redacted>"),
            "PttCliOptions Debug should not show <redacted> when endpoint_url is None: {dbg_none}"
        );
        assert!(
            dbg_none.contains("endpoint_url: None"),
            "PttCliOptions Debug should show None when endpoint_url is absent: {dbg_none}"
        );

        let prompts = PttCliOptions {
            system_prompt: Some("private-template".into()),
            terms_prompt: Some("private-terms".into()),
            ..opts_none
        };
        let debug = format!("{prompts:?}");
        assert!(debug.contains("terms_prompt: Some(\"<redacted>\")"));
        assert!(!debug.contains("private-"));
    }
}
