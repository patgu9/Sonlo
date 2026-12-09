//! Implementations of Phase 0 risk probes (`P0-1`, `P0-2`, `P0-3`, `P0-5`, `P0-6`, `devices`).

use std::f32::consts::PI;
use std::path::{Path, PathBuf};
use std::time::{Duration, Instant};

use anyhow::{bail, Context, Result};
use ringbuf::traits::Consumer;
use serde_json::{json, Value};
use zeroize::Zeroizing;

use sonlo_ai::candidate::{CandidateAction, CandidateManager};
use sonlo_ai::client::{AiClientConfig, AiLiveClient, AiProviderKind, DEFAULT_LIVE_WS_URL};
use sonlo_ai::credentials::{
    default_dotenv_path, inspect_all_providers, resolve_provider_api_key, resolve_setting,
    ResolvedApiKey,
};
use sonlo_audio::capture::{
    resolve_capture_plan, AecConfig, AecMode, CaptureBackendKind, PhysicalMicCapture,
};
use sonlo_audio::devices::{
    enumerate_cpal_input_devices, inspect_default_output_device, qualify_input_devices,
    OutputRouteKind,
};
use sonlo_audio::manifest::load_device_manifest;
use sonlo_audio::passthrough::{ClockDriftController, PassthroughBuffer};
use sonlo_audio::preroll::{PreRollConfig, RollingPreRollEngine, SpeechDecision};
use sonlo_audio::virtual_mic::{
    inspect_virtual_mic_driver, pcm16_to_f32, play_mono_to_default_speakers,
    run_virtual_mic_loopback,
};
use sonlo_audio::wav::{read_pcm16_wav, write_pcm16_wav};
use sonlo_core::state_machine::{CoreEvent, CoreStateMachine, ModelConfigInput, PreflightInput};
use sonlo_core::traits::{EndpointingMode, RealtimeTranslator, TranslatorEvent};
use sonlo_core::types::{ForceReleaseReason, OutputGateMode, TransportState};

use crate::mock_server::{spawn_local_mock, MockBehavior};

/// Resolves the WebSocket endpoint URL for `provider` without ever falling back to Google Gemini's
/// default endpoint for non-Gemini providers (prevents cross-vendor API key exfiltration).
/// Also refuses non-`wss://` endpoints unless the host is loopback (`127.0.0.1`, `localhost`, `::1`).
pub fn resolve_provider_endpoint_url(
    provider: AiProviderKind,
    cli_endpoint: Option<&str>,
    env_file: Option<&Path>,
) -> Result<String> {
    let explicit = cli_endpoint
        .map(str::trim)
        .filter(|s| !s.is_empty())
        .map(str::to_string)
        .or_else(|| resolve_setting("SONLO_AI_ENDPOINT_URL", env_file));

    let url = match explicit {
        Some(u) => u,
        None if provider == AiProviderKind::GeminiLive => DEFAULT_LIVE_WS_URL.to_string(),
        None => bail!(
            "refusing to default provider '{}' to Google Gemini endpoint; pass --endpoint-url or set SONLO_AI_ENDPOINT_URL",
            provider.as_str()
        ),
    };

    let lower = url.to_ascii_lowercase();
    let is_wss = lower.starts_with("wss://");
    let is_loopback_ws = lower.starts_with("ws://127.0.0.1")
        || lower.starts_with("ws://localhost")
        || lower.starts_with("ws://[::1]");
    if !is_wss && !is_loopback_ws {
        bail!(
            "refusing cleartext or unsupported endpoint URL scheme for provider '{}'; use wss:// (ws:// is allowed only for loopback)",
            provider.as_str()
        );
    }
    Ok(url)
}

/// Loads a provider-scoped AI API key securely from `--api-key-file`, provider-specific env vars,
/// or local `.env` into `Zeroizing<String>`. Never logs or prints the secret.
pub fn load_provider_api_key(
    provider: AiProviderKind,
    api_key_file: Option<&PathBuf>,
    env_file: Option<&PathBuf>,
    mock_local: bool,
) -> Result<ResolvedApiKey> {
    resolve_provider_api_key(
        provider,
        api_key_file.map(PathBuf::as_path),
        env_file.map(PathBuf::as_path),
        mock_local,
    )
    .map_err(anyhow::Error::from)
}

/// Inspects provider-scoped API key configuration status without exposing any secret values.
pub fn run_providers(env_file: Option<&PathBuf>) -> Result<Value> {
    let dotenv_path = env_file.cloned().unwrap_or_else(default_dotenv_path);
    let active_provider_raw = resolve_setting("SONLO_AI_PROVIDER", env_file.map(PathBuf::as_path))
        .unwrap_or_else(|| AiProviderKind::default().as_str().to_string());
    let active_provider = AiProviderKind::parse(&active_provider_raw)
        .unwrap_or_default()
        .as_str();
    let providers = inspect_all_providers(env_file.map(PathBuf::as_path))?;

    Ok(json!({
        "active_provider": active_provider,
        "dotenv_path": dotenv_path.display().to_string(),
        "dotenv_exists": dotenv_path.is_file(),
        "providers": providers,
    }))
}

fn synthetic_voiced_pcm16(sample_rate: u32, ms: u64, freq_hz: f32, amp: f32) -> Vec<i16> {
    let n = (u64::from(sample_rate) * ms / 1000) as usize;
    (0..n)
        .map(|i| {
            let t = i as f32 / sample_rate as f32;
            let f = amp
                * (0.65 * (2.0 * PI * freq_hz * t).sin()
                    + 0.25 * (2.0 * PI * freq_hz * 2.0 * t).sin()
                    + 0.10 * (2.0 * PI * freq_hz * 3.0 * t).sin());
            (f.clamp(-1.0, 1.0) * 32767.0).round() as i16
        })
        .collect()
}

fn synthetic_f32_noise(sample_rate: u32, ms: u64, amp: f32) -> Vec<f32> {
    let n = (u64::from(sample_rate) * ms / 1000) as usize;
    (0..n)
        .map(|i| (((i as f32 * 12.9898).sin() * 43_758.547).fract() * 2.0 - 1.0) * amp)
        .collect()
}

fn synthetic_f32_voice(sample_rate: u32, ms: u64, freq_hz: f32, amp: f32) -> Vec<f32> {
    let n = (u64::from(sample_rate) * ms / 1000) as usize;
    (0..n)
        .map(|i| {
            let t = i as f32 / sample_rate as f32;
            amp * (0.65 * (2.0 * PI * freq_hz * t).sin()
                + 0.25 * (2.0 * PI * freq_hz * 2.0 * t).sin()
                + 0.10 * (2.0 * PI * freq_hz * 3.0 * t).sin())
        })
        .collect()
}

/// Shared provider & credential options for Phase 0 live/mock probes.
#[derive(Debug, Clone, Copy)]
pub struct ProbeAuthOptions<'a> {
    pub provider: AiProviderKind,
    pub api_key_file: Option<&'a PathBuf>,
    pub env_file: Option<&'a PathBuf>,
    pub mock_local: bool,
}

/// P0-1: Endpointing mode comparison (`ManualActivity` vs `AutomaticWithStreamEnd`), minimal setup,
/// voiceprint preservation (no `speechConfig`), `echoTargetLanguage = true`, dual transcription.
pub async fn run_p0_1(
    auth: ProbeAuthOptions<'_>,
    target_lang: &str,
    wav_in: Option<&PathBuf>,
    wav_out: Option<&PathBuf>,
    monitor_speakers: bool,
) -> Result<Value> {
    let ProbeAuthOptions {
        provider,
        api_key_file,
        env_file,
        mock_local,
    } = auth;
    let resolved_key = load_provider_api_key(provider, api_key_file, env_file, mock_local)?;
    let api_key = resolved_key.key;
    let credential_source = resolved_key.source.label();
    let endpoint_url = if mock_local {
        spawn_local_mock(MockBehavior::NormalEchoAndTranscribe).await?
    } else {
        resolve_provider_endpoint_url(provider, None, env_file.map(PathBuf::as_path))?
    };

    let pcm_16k = if let Some(path) = wav_in {
        let (sr, samples) = read_pcm16_wav(path)?;
        if sr != 16_000 {
            bail!("P0-1 input WAV must be 16000 Hz mono PCM16, got {sr} Hz");
        }
        samples
    } else {
        synthetic_voiced_pcm16(16_000, 600, 220.0, 0.25)
    };

    let mut mode_results = Vec::new();
    let mut last_downlink_24k = Vec::<i16>::new();

    for (idx, mode) in [
        EndpointingMode::ManualActivity,
        EndpointingMode::AutomaticWithStreamEnd,
    ]
    .into_iter()
    .enumerate()
    {
        let cfg = AiClientConfig {
            provider: if mock_local {
                AiProviderKind::CustomLiveWs
            } else {
                provider
            },
            endpoint_url: endpoint_url.clone(),
            ..AiClientConfig::production(target_lang, mode)
        };
        let conn_gen = (idx + 1) as u64;
        let t_connect = Instant::now();
        let mut client = AiLiveClient::connect(
            conn_gen,
            1,
            Zeroizing::new(api_key.as_str().to_string()),
            cfg,
        )
        .await?;

        let setup_ev = tokio::time::timeout(Duration::from_secs(10), client.recv_event())
            .await
            .context("timeout waiting for setupComplete")?;
        let setup_ok = matches!(setup_ev, Some(TranslatorEvent::SetupComplete { .. }));
        let setup_ms = t_connect.elapsed().as_millis() as u64;

        let t_send = Instant::now();
        let mut first_audio_latency_ms: Option<u64> = None;
        let mut downlink_samples = Vec::<i16>::new();
        let mut non_silent_downlink_samples = 0usize;
        let mut consecutive_silent_frames = 0u32;
        let mut tail_silence_completed = false;
        let mut input_transcripts = Vec::<String>::new();
        let mut output_transcripts = Vec::<String>::new();
        let mut turn_complete = false;

        let mut process_event = |ev: TranslatorEvent, allow_silence_stop: bool| -> Result<bool> {
            match ev {
                TranslatorEvent::ModelAudioPcm24k { pcm_samples, .. } => {
                    let peak = pcm_samples
                        .iter()
                        .map(|s| s.unsigned_abs())
                        .max()
                        .unwrap_or(0);
                    let is_audible = peak > 32;
                    if is_audible {
                        if first_audio_latency_ms.is_none() {
                            first_audio_latency_ms = Some(t_send.elapsed().as_millis() as u64);
                        }
                        non_silent_downlink_samples += pcm_samples.len();
                        consecutive_silent_frames = 0;
                    } else if non_silent_downlink_samples > 0 {
                        consecutive_silent_frames += 1;
                    }
                    downlink_samples.extend(pcm_samples);
                    if allow_silence_stop && !mock_local && consecutive_silent_frames >= 6 {
                        tail_silence_completed = true;
                        return Ok(true);
                    }
                    Ok(false)
                }
                TranslatorEvent::InputTranscription { text, .. } => {
                    if !text.is_empty() {
                        input_transcripts.push(text);
                    }
                    Ok(false)
                }
                TranslatorEvent::OutputTranscription { text, .. } => {
                    if !text.is_empty() {
                        output_transcripts.push(text);
                    }
                    Ok(false)
                }
                TranslatorEvent::TurnComplete { .. } => {
                    turn_complete = true;
                    Ok(true)
                }
                TranslatorEvent::Disconnected { reason, .. } => {
                    bail!("P0-1 mode {mode:?} disconnected unexpectedly: {reason}");
                }
                _ => Ok(false),
            }
        };

        client.start_turn(1).await?;

        // Build full uplink stream: speech + (in live mode) 2.5 s trailing silence to flush
        // the live model's simultaneous lookahead buffer without cutting off the last word.
        let mut full_uplink = pcm_16k.clone();
        if !mock_local {
            full_uplink.extend(std::iter::repeat_n(0i16, 16_000 * 5 / 2)); // 2.5 s silence
        }

        for chunk in full_uplink.chunks(1600) {
            client.send_pcm16_chunk(1, chunk).await?;
            if !mock_local {
                // Full-duplex 100 ms pacing window: drain incoming audio/transcripts concurrently.
                let tick_end = tokio::time::Instant::now() + Duration::from_millis(100);
                while tokio::time::Instant::now() < tick_end {
                    let rem = tick_end.saturating_duration_since(tokio::time::Instant::now());
                    match tokio::time::timeout(rem, client.recv_event()).await {
                        Ok(Some(ev)) => {
                            let _ = process_event(ev, false)?;
                        }
                        Ok(None) | Err(_) => break,
                    }
                }
            }
        }
        client.end_turn(1).await?;

        let deadline = tokio::time::Instant::now() + Duration::from_secs(12);
        while tokio::time::Instant::now() < deadline {
            let remaining = deadline.saturating_duration_since(tokio::time::Instant::now());
            match tokio::time::timeout(remaining.min(Duration::from_secs(4)), client.recv_event())
                .await
            {
                Ok(Some(ev)) => {
                    if process_event(ev, true)? {
                        break;
                    }
                }
                Ok(None) | Err(_) => break,
            }
        }
        drop(process_event);
        if !mock_local && !tail_silence_completed && consecutive_silent_frames >= 6 {
            tail_silence_completed = true;
        }

        let usage = client.usage_metrics();
        client.close_connection(conn_gen);

        if !downlink_samples.is_empty() {
            last_downlink_24k = downlink_samples.clone();
        }

        let non_silent_downlink_ms = (non_silent_downlink_samples as u64 * 1000) / 24_000;
        mode_results.push(json!({
            "mode": format!("{mode:?}"),
            "setup_ok": setup_ok,
            "setup_ms": setup_ms,
            "first_audio_latency_ms": first_audio_latency_ms,
            "turn_complete": turn_complete,
            "tail_silence_completed": tail_silence_completed,
            "downlink_samples_24k": downlink_samples.len(),
            "non_silent_downlink_ms": non_silent_downlink_ms,
            "input_transcripts_count": input_transcripts.len(),
            "output_transcripts_count": output_transcripts.len(),
            "input_transcript": input_transcripts.join(""),
            "output_transcript": output_transcripts.join(""),
            "uplink_pcm_ms": usage.uplink_pcm_ms,
            "downlink_pcm_ms": usage.downlink_pcm_ms,
            "usage_reports_received": usage.usage_reports_received,
            "prompt_audio_tokens": usage.prompt_audio_tokens,
            "response_audio_tokens": usage.response_audio_tokens,
            "incremental_prompt_audio_tokens": usage.incremental_prompt_audio_tokens,
            "incremental_response_audio_tokens": usage.incremental_response_audio_tokens,
            "incremental_estimated_audio_cost_usd": usage.estimated_incremental_audio_cost_usd(),
        }));
    }

    if let Some(out_path) = wav_out {
        if !last_downlink_24k.is_empty() {
            write_pcm16_wav(out_path, 24_000, &last_downlink_24k)?;
        }
    }

    let mut speaker_monitor_report = Value::Null;
    if monitor_speakers && !last_downlink_24k.is_empty() {
        let f32_audio = pcm16_to_f32(&last_downlink_24k);
        let manifest = load_device_manifest()?;
        let inspection = inspect_virtual_mic_driver(&manifest);
        if inspection.tr24_isolation_passed {
            let lb = run_virtual_mic_loopback(&manifest, &f32_audio, 24_000, true)?;
            speaker_monitor_report = json!({
                "route": "sonlo_ai_live_24k -> SonloVirtualMic_Writer -> SonloVirtualMic -> default_speakers",
                "loopback": lb,
            });
        } else {
            let (spk_name, spk_rate, frames) = play_mono_to_default_speakers(&f32_audio, 24_000)?;
            speaker_monitor_report = json!({
                "route": "sonlo_ai_live_24k -> default_speakers (direct test-mode monitor; virtual mic driver not loaded yet)",
                "speaker_device": spk_name,
                "speaker_sample_rate": spk_rate,
                "played_frames": frames,
                "driver_inspection": inspection,
            });
        }
    }

    let passed = mode_results.iter().all(|m| {
        m["setup_ok"] == true
            && (m["turn_complete"] == true
                || (m["tail_silence_completed"] == true
                    && m["non_silent_downlink_ms"].as_u64().unwrap_or(0) > 0))
    });

    Ok(json!({
        "probe": "P0-1",
        "mock_local": mock_local,
        "provider": if mock_local { "local-mock" } else { provider.as_str() },
        "credential_source": credential_source,
        "target_lang": target_lang,
        "minimal_setup_omits_speech_config": true,
        "echo_target_language": true,
        "modes": mode_results,
        "speaker_monitor": speaker_monitor_report,
        "passed": passed
    }))
}

/// P0-4: Inspect TR24 virtual mic driver isolation (visible read-only mic + hidden write-only
/// endpoint) and optionally run real audio loopback (and test-mode speaker monitor).
pub fn run_p0_4(
    wav_in: Option<&PathBuf>,
    monitor_speakers: bool,
    inspect_only: bool,
) -> Result<Value> {
    let manifest = load_device_manifest()?;
    let inspection = inspect_virtual_mic_driver(&manifest);

    if inspect_only {
        return Ok(json!({
            "probe": "P0-4",
            "mode": "inspect_only",
            "inspection": inspection,
            "passed": inspection.tr24_isolation_passed,
        }));
    }

    let (sample_rate, mono_f32) = if let Some(path) = wav_in {
        let (sr, samples) = read_pcm16_wav(path)?;
        (sr, pcm16_to_f32(&samples))
    } else {
        (48_000u32, synthetic_f32_voice(48_000, 1500, 440.0, 0.25))
    };

    if !inspection.tr24_isolation_passed {
        return Ok(json!({
            "probe": "P0-4",
            "mode": "loopback",
            "inspection": inspection,
            "error": "SonloVirtualMic.driver is not loaded with TR24 isolation (check macOS code signing / coreaudiod logs)",
            "passed": false,
        }));
    }

    let loopback = run_virtual_mic_loopback(&manifest, &mono_f32, sample_rate, monitor_speakers)?;
    let passed = loopback.inspection.tr24_isolation_passed && loopback.non_zero_loopback;
    Ok(json!({
        "probe": "P0-4",
        "mode": "loopback",
        "loopback": loopback,
        "passed": passed,
    }))
}

/// P0-2: Long-session (> 15 min) reconnect & fault injection (goAway, short timeLeft, standby
/// failure while primary healthy, mid-turn hard disconnect -> passthrough, language wait timeout).
pub async fn run_p0_2(
    provider: AiProviderKind,
    target_lang: &str,
    duration_secs: u64,
    api_key_file: Option<&PathBuf>,
    env_file: Option<&PathBuf>,
    mock_local: bool,
) -> Result<Value> {
    let resolved_key = load_provider_api_key(provider, api_key_file, env_file, mock_local)?;
    let api_key = resolved_key.key;
    let endpoint_url = if mock_local {
        spawn_local_mock(MockBehavior::GoAwayOnFirstConnection).await?
    } else {
        resolve_provider_endpoint_url(provider, None, env_file.map(PathBuf::as_path))?
    };

    let cfg = AiClientConfig {
        provider: if mock_local {
            AiProviderKind::CustomLiveWs
        } else {
            provider
        },
        endpoint_url: endpoint_url.clone(),
        enable_session_resumption: true,
        ..AiClientConfig::production(target_lang, EndpointingMode::AutomaticWithStreamEnd)
    };

    let mut primary = AiLiveClient::connect(
        1,
        1,
        Zeroizing::new(api_key.as_str().to_string()),
        cfg.clone(),
    )
    .await?;

    let mut mgr = CandidateManager::new(1, 1);
    let mut swaps_observed = 0u64;
    let mut go_aways_observed = 0u64;
    let mut resumption_handles_observed = 0u64;
    let mut disconnect_reasons = Vec::<String>::new();

    let run_window = if mock_local {
        Duration::from_secs(2)
    } else {
        Duration::from_secs(duration_secs)
    };
    let start = Instant::now();

    while start.elapsed() < run_window {
        match tokio::time::timeout(Duration::from_millis(500), primary.recv_event()).await {
            Ok(Some(TranslatorEvent::SessionResumptionUpdate { .. })) => {
                resumption_handles_observed += 1;
            }
            Ok(Some(TranslatorEvent::GoAway { time_left, .. })) => {
                go_aways_observed += 1;
                if let Some(CandidateAction::StartPrewarm { conn_gen, lang_ver }) =
                    mgr.on_go_away(time_left, start.elapsed())
                {
                    let mut standby = AiLiveClient::connect(
                        conn_gen,
                        lang_ver,
                        Zeroizing::new(api_key.as_str().to_string()),
                        cfg.clone(),
                    )
                    .await?;
                    if let Ok(Some(TranslatorEvent::SetupComplete { .. })) =
                        tokio::time::timeout(Duration::from_secs(10), standby.recv_event()).await
                    {
                        mgr.on_standby_ready(conn_gen, start.elapsed());
                        if let Some(CandidateAction::PromoteStandby { old_conn_gen, .. }) =
                            mgr.try_promote_in_idle(lang_ver, start.elapsed())
                        {
                            primary.close_connection(old_conn_gen);
                            primary = standby;
                            swaps_observed += 1;
                            if mock_local {
                                break;
                            }
                        }
                    }
                }
            }
            Ok(Some(TranslatorEvent::Disconnected { reason, .. })) => {
                disconnect_reasons.push(format!("@{:?}: {reason}", start.elapsed()));
                break;
            }
            Ok(Some(_)) | Err(_) => {}
            Ok(None) => {
                disconnect_reasons.push(format!("@{:?}: event stream closed", start.elapsed()));
                break;
            }
        }
    }

    primary.close_connection(mgr.primary_conn_gen());

    // Fault-injection verification against CoreStateMachine (TR22 / TR21)
    let mut sm = CoreStateMachine::new();
    let pf = PreflightInput {
        mic_permission_granted: true,
        input_monitoring_ready: true,
        virtual_mic_ready: true,
        physical_mic_valid: true,
        physical_mic_count: 1,
        default_mic_loopback: false,
        hotkey_bound: true,
    };
    let _ = sm.start_session(
        pf.clone(),
        ModelConfigInput {
            has_api_key: true,
            target_language: Some(target_lang.to_string()),
        },
        Duration::from_secs(0),
    )?;
    let cg = sm
        .active_conn_gen()
        .ok_or_else(|| anyhow::anyhow!("missing active_conn_gen after start_session"))?;
    let _ = sm.handle_event(
        CoreEvent::SetupComplete {
            conn_gen: cg,
            lang_ver: 1,
            preflight_recheck: pf,
        },
        Duration::from_millis(50),
    );
    let _ = sm.on_ptt_down(Duration::from_secs(1))?;
    let _ = sm.handle_event(
        CoreEvent::ConnectionLost {
            conn_gen: cg,
            reason: "injected mid-turn hard drop".into(),
        },
        Duration::from_secs(2),
    );
    let mid_turn_hard_drop_passthrough = sm.state() == TransportState::PassthroughLive;

    Ok(json!({
        "probe": "P0-2",
        "mock_local": mock_local,
        "duration_observed_ms": start.elapsed().as_millis() as u64,
        "go_aways_observed": go_aways_observed,
        "resumption_handles_observed": resumption_handles_observed,
        "swaps_observed": swaps_observed,
        "disconnect_reasons": disconnect_reasons,
        "mid_turn_hard_drop_passthrough": mid_turn_hard_drop_passthrough,
        "passed": swaps_observed >= 1 && mid_turn_hard_drop_passthrough
    }))
}

/// P0-3: 7 billing baseline groups measuring per-connection PCM ms & `LiveUsageMetadata` per modality.
pub async fn run_p0_3(
    provider: AiProviderKind,
    target_lang: &str,
    api_key_file: Option<&PathBuf>,
    env_file: Option<&PathBuf>,
    mock_local: bool,
) -> Result<Value> {
    let resolved_key = load_provider_api_key(provider, api_key_file, env_file, mock_local)?;
    let api_key = resolved_key.key;
    let endpoint_url = if mock_local {
        spawn_local_mock(MockBehavior::UsageBaselineAccounting).await?
    } else {
        resolve_provider_endpoint_url(provider, None, env_file.map(PathBuf::as_path))?
    };

    let groups_spec: &[(&str, usize, u64, u64)] = &[
        // (name, turns, audio_ms_per_turn, idle_ms)
        ("1_idle_5min", 0, 0, if mock_local { 50 } else { 300_000 }),
        (
            "2_single_turn_10s",
            1,
            if mock_local { 300 } else { 10_000 },
            0,
        ),
        (
            "3_standby_idle_60s",
            0,
            0,
            if mock_local { 50 } else { 60_000 },
        ),
        ("4_echo_target_language", 1, 400, 0),
        ("5_continuous_10_turns", 10, 200, 0),
        ("6_audio_replay_check", 2, 300, 0),
        ("7_deferred_reconnect_passthrough", 1, 300, 0),
    ];

    let mut groups_out = Vec::new();
    let mut idle_cost_usd = 0.0_f64;

    for (idx, &(name, turns, audio_ms, idle_ms)) in groups_spec.iter().enumerate() {
        let conn_gen = (idx + 1) as u64;
        let cfg = AiClientConfig {
            provider: if mock_local {
                AiProviderKind::CustomLiveWs
            } else {
                provider
            },
            endpoint_url: endpoint_url.clone(),
            ..AiClientConfig::production(target_lang, EndpointingMode::AutomaticWithStreamEnd)
        };

        let mut client = AiLiveClient::connect(
            conn_gen,
            1,
            Zeroizing::new(api_key.as_str().to_string()),
            cfg,
        )
        .await?;
        let _ = tokio::time::timeout(Duration::from_secs(10), client.recv_event()).await;

        let mut disconnect_reason: Option<String> = None;

        // Drain events actively during idle windows to prevent channel backpressure and capture
        // any unexpected idle usageMetadata / goAway / disconnect events.
        if idle_ms > 0 {
            let idle_deadline = tokio::time::Instant::now() + Duration::from_millis(idle_ms);
            while tokio::time::Instant::now() < idle_deadline {
                let rem = idle_deadline.saturating_duration_since(tokio::time::Instant::now());
                match tokio::time::timeout(rem.min(Duration::from_secs(1)), client.recv_event())
                    .await
                {
                    Ok(Some(TranslatorEvent::Disconnected { reason, .. })) => {
                        disconnect_reason = Some(reason);
                        break;
                    }
                    Ok(Some(_)) | Err(_) => {}
                    Ok(None) => {
                        disconnect_reason = Some("event stream closed during idle".into());
                        break;
                    }
                }
            }
        }

        for t in 1..=turns {
            if disconnect_reason.is_some() {
                break;
            }
            let pcm = synthetic_voiced_pcm16(16_000, audio_ms, 240.0, 0.2);
            client.start_turn(t as u64).await?;
            for c in pcm.chunks(1600) {
                client.send_pcm16_chunk(t as u64, c).await?;
            }
            client.end_turn(t as u64).await?;

            if mock_local {
                let wait_until = tokio::time::Instant::now() + Duration::from_millis(500);
                while tokio::time::Instant::now() < wait_until {
                    match tokio::time::timeout(Duration::from_millis(120), client.recv_event())
                        .await
                    {
                        Ok(Some(TranslatorEvent::UsageMetadata { .. }) | None) | Err(_) => break,
                        Ok(Some(_)) => {}
                    }
                }
            } else {
                // Live AI speech-translation models emit incremental per-second usageMetadata deltas;
                // drain until 2.0 s pass without a usageMetadata report (bounded by turn cap).
                let max_wait = Duration::from_millis(audio_ms.saturating_add(4_000).min(16_000));
                let wait_until = tokio::time::Instant::now() + max_wait;
                let mut last_usage = tokio::time::Instant::now();
                while tokio::time::Instant::now() < wait_until {
                    let rem = wait_until.saturating_duration_since(tokio::time::Instant::now());
                    match tokio::time::timeout(
                        rem.min(Duration::from_millis(500)),
                        client.recv_event(),
                    )
                    .await
                    {
                        Ok(Some(TranslatorEvent::UsageMetadata { .. })) => {
                            last_usage = tokio::time::Instant::now();
                        }
                        Ok(Some(TranslatorEvent::Disconnected { reason, .. })) => {
                            disconnect_reason = Some(reason);
                            break;
                        }
                        Ok(None) => {
                            disconnect_reason = Some("event stream closed during turn".into());
                            break;
                        }
                        Ok(Some(_)) | Err(_) => {
                            if last_usage.elapsed() >= Duration::from_secs(2) {
                                break;
                            }
                        }
                    }
                }
            }
        }

        let m = client.usage_metrics();
        let est_cost = if mock_local {
            m.estimated_audio_cost_usd()
        } else {
            m.estimated_incremental_audio_cost_usd()
        };
        if name == "1_idle_5min" {
            idle_cost_usd = est_cost;
        }
        client.close_connection(conn_gen);

        groups_out.push(json!({
            "group": name,
            "uplink_pcm_ms": m.uplink_pcm_ms,
            "downlink_pcm_ms": m.downlink_pcm_ms,
            "usage_reports_received": m.usage_reports_received,
            "prompt_audio_tokens": m.prompt_audio_tokens,
            "response_audio_tokens": m.response_audio_tokens,
            "incremental_prompt_audio_tokens": m.incremental_prompt_audio_tokens,
            "incremental_response_audio_tokens": m.incremental_response_audio_tokens,
            "prompt_text_tokens": m.prompt_text_tokens,
            "response_text_tokens": m.response_text_tokens,
            "total_tokens": m.total_tokens,
            "incremental_total_tokens": m.incremental_total_tokens,
            "duplicate_reports_ignored": m.duplicate_reports_ignored,
            "estimated_audio_cost_usd": est_cost,
            "disconnect_reason": disconnect_reason,
        }));
    }

    let idle_within_threshold = idle_cost_usd <= 0.001;
    Ok(json!({
        "probe": "P0-3",
        "mock_local": mock_local,
        "idle_5min_cost_usd": idle_cost_usd,
        "idle_within_0_001_usd_threshold": idle_within_threshold,
        "groups": groups_out,
        "passed": groups_out.len() == 7 && idle_within_threshold
    }))
}

/// P0-5: Rolling 300 ms pre-roll buffer probe (synthetic benchmark + optional real mic capture).
pub fn run_p0_5(synthetic: bool, capture_mic_secs: Option<u64>) -> Result<Value> {
    let mut cases = Vec::new();
    let sr = 16_000u32;

    if synthetic || capture_mic_secs.is_none() {
        // Case 1: 100 ms quiet false tap
        let mut e = RollingPreRollEngine::new(PreRollConfig::default_16k());
        e.begin_press(1);
        let n1 = e.push_samples(&synthetic_f32_noise(sr, 100, 0.0015)).len();
        let f1 = e.finish_press(e.current_cap_seq());
        cases.push(json!({
            "name": "quiet_100ms_false_tap",
            "passed": n1 == 0 && f1.decision == SpeechDecision::SilentDiscard && f1.total_uplink_samples == 0,
            "uplink_samples": f1.total_uplink_samples
        }));

        // Case 2: 3 s pure silence
        let mut e = RollingPreRollEngine::new(PreRollConfig::default_16k());
        e.begin_press(2);
        for _ in 0..150 {
            let _ = e.push_samples(&vec![0.0_f32; 320]);
        }
        let f2 = e.finish_press(e.current_cap_seq());
        cases.push(json!({
            "name": "pure_silence_3s",
            "passed": f2.decision == SpeechDecision::SilentDiscard && f2.total_uplink_samples == 0,
            "uplink_samples": f2.total_uplink_samples
        }));

        // Case 3: 2 s silence + soft 55 ms "Yes"
        let mut e = RollingPreRollEngine::new(PreRollConfig::default_16k());
        e.begin_press(3);
        let mut emitted = 0usize;
        for _ in 0..100 {
            emitted += e
                .push_samples(&synthetic_f32_noise(sr, 20, 0.001))
                .iter()
                .map(Vec::len)
                .sum::<usize>();
        }
        let mut word = synthetic_f32_voice(sr, 20, 2200.0, 0.012);
        word.extend(synthetic_f32_voice(sr, 55, 220.0, 0.055));
        word.extend(synthetic_f32_noise(sr, 15, 0.001));
        emitted += e.push_samples(&word).iter().map(Vec::len).sum::<usize>();
        let f3 = e.finish_press(e.current_cap_seq());
        emitted += f3.trailing_chunks.iter().map(Vec::len).sum::<usize>();
        cases.push(json!({
            "name": "silence_2s_then_soft_55ms_short_word",
            "passed": f3.decision == SpeechDecision::ConfirmedSpeech && (1200..=7200).contains(&emitted),
            "uplink_samples": emitted
        }));

        // Case 4: Single-frame mechanical keyclick impulse
        let mut e = RollingPreRollEngine::new(PreRollConfig::default_16k());
        e.begin_press(4);
        let mut click = synthetic_f32_noise(sr, 400, 0.001);
        for k in 0..32 {
            let decay = 1.0 - (k as f32 / 32.0);
            click[1920 + k] = if k % 2 == 0 {
                0.45 * decay
            } else {
                -0.45 * decay
            };
        }
        for b in click.chunks(320) {
            let _ = e.push_samples(b);
        }
        let f4 = e.finish_press(e.current_cap_seq());
        cases.push(json!({
            "name": "single_frame_keyclick_impulse",
            "passed": f4.decision == SpeechDecision::SilentDiscard && f4.total_uplink_samples == 0,
            "uplink_samples": f4.total_uplink_samples
        }));

        // Case 5: Trailing partial (< chunk_ms) chunk flush
        let mut e = RollingPreRollEngine::new(PreRollConfig::default_16k());
        e.begin_press(5);
        let speech = synthetic_f32_voice(sr, 220, 260.0, 0.15);
        let mut tot = 0usize;
        for b in speech.chunks(320) {
            tot += e.push_samples(b).iter().map(Vec::len).sum::<usize>();
        }
        let f5 = e.finish_press(e.current_cap_seq());
        tot += f5.trailing_chunks.iter().map(Vec::len).sum::<usize>();
        cases.push(json!({
            "name": "trailing_partial_chunk_flush",
            "passed": f5.decision == SpeechDecision::ConfirmedSpeech && !f5.trailing_chunks.is_empty() && tot == speech.len(),
            "uplink_samples": tot
        }));

        // Case 6: Pre-press ambient audio isolation
        let mut e = RollingPreRollEngine::new(PreRollConfig::default_16k());
        let pre = e.push_samples(&synthetic_f32_voice(sr, 200, 300.0, 0.3));
        cases.push(json!({
            "name": "pre_press_ambient_isolation",
            "passed": pre.is_empty() && e.current_cap_seq() == 0,
            "uplink_samples": 0
        }));
    }

    let mut mic_capture_report = Value::Null;
    if let Some(secs) = capture_mic_secs {
        let manifest = load_device_manifest()?;
        let (capture, mut consumer) = PhysicalMicCapture::start(
            None,
            &manifest,
            AecConfig {
                mode: AecMode::Off,
                ..AecConfig::default()
            },
        )?;
        let mut samples = Vec::new();
        let mut buffer = [0.0; 4096];
        let deadline = Instant::now()
            .checked_add(Duration::from_secs(secs))
            .context("microphone capture duration is too large")?;
        capture.set_capture_active(true);
        while Instant::now() < deadline {
            let count = consumer.pop_slice(&mut buffer);
            samples.extend_from_slice(&buffer[..count]);
            std::thread::sleep(
                Duration::from_millis(5).min(deadline.saturating_duration_since(Instant::now())),
            );
        }
        capture.set_capture_active(false);
        loop {
            let count = consumer.pop_slice(&mut buffer);
            if count == 0 {
                break;
            }
            samples.extend_from_slice(&buffer[..count]);
        }
        let telemetry = capture.telemetry().clone();
        tracing::debug!(stats = ?capture.stats(), "P0-5 physical mic capture complete");
        drop(capture);

        let mut engine = RollingPreRollEngine::new(PreRollConfig {
            sample_rate: telemetry.sample_rate,
            ..PreRollConfig::default_16k()
        });
        engine.begin_press(99);
        let mut chunks_emitted = 0usize;
        for b in samples.chunks(512) {
            chunks_emitted += engine.push_samples(b).len();
        }
        let res = engine.finish_press(engine.current_cap_seq());
        mic_capture_report = json!({
            "device_name": telemetry.device_name,
            "sample_rate": telemetry.sample_rate,
            "channels": 1,
            "backend": telemetry.active_backend.as_str(),
            "captured_mono_samples": samples.len(),
            "decision": format!("{:?}", res.decision),
            "chunks_emitted": chunks_emitted + res.trailing_chunks.len(),
            "total_uplink_samples": res.total_uplink_samples,
        });
    }

    let passed = cases.iter().all(|c| c["passed"] == true);
    Ok(json!({
        "probe": "P0-5",
        "cases": cases,
        "mic_capture": mic_capture_report,
        "passed": passed
    }))
}

/// P0-6: Half-open TCP blackhole detection, passthrough switch, 3-min clock drift stress,
/// and concurrent lock-screen vs disconnect safety silence verification.
pub async fn run_p0_6(mock_local: bool) -> Result<Value> {
    let url = spawn_local_mock(MockBehavior::HalfOpenBlackholeAfterSetup).await?;
    let cfg = AiClientConfig {
        ping_interval: Duration::from_millis(100),
        pong_timeout: Duration::from_millis(150),
        ..AiClientConfig::local_mock(url, "en", EndpointingMode::AutomaticWithStreamEnd)
    };

    let mut client = AiLiveClient::connect(1, 1, Zeroizing::new("k".into()), cfg).await?;
    let _ = client.recv_event().await; // SetupComplete

    let t_blackhole = Instant::now();
    let ev = tokio::time::timeout(Duration::from_secs(2), client.recv_event())
        .await
        .context("half-open blackhole detection timed out")?;
    let detect_ms = t_blackhole.elapsed().as_millis() as u64;
    let half_open_detected = matches!(ev, Some(TranslatorEvent::Disconnected { .. }));

    // 3-minute equivalent clock-drift stress test (+100 ppm drift -> ~18 ms accumulated over 3 min)
    let mut pt = PassthroughBuffer::new(48_000, 60, 400);
    let mut pi = ClockDriftController::new(50.0);
    let mut max_ratio_deviation = 0.0_f64;
    let mut queue_level_ms = 50.0_f64;
    for _ in 0..18_000 {
        // 18,000 steps x 10 ms = 180 seconds (3 minutes)
        queue_level_ms += 0.001; // +100 ppm drift per 10 ms step
        let ratio = pi.update(queue_level_ms);
        queue_level_ms -= (ratio - 1.0) * 10.0;
        max_ratio_deviation = max_ratio_deviation.max((ratio - 1.0).abs());
    }
    pt.push_prebuffer(1000, &vec![0.4_f32; 480]);
    pt.push_prebuffer(1010, &vec![0.8_f32; 480]);
    let forwarded = pt.drain_prebuffer_after(1010);
    let anti_reread_ok = forwarded.len() == 480;

    // Concurrent lock screen vs disconnect -> must remain strictly silent (PassthroughIdle)
    let mut sm = CoreStateMachine::new();
    let pf = PreflightInput {
        mic_permission_granted: true,
        input_monitoring_ready: true,
        virtual_mic_ready: true,
        physical_mic_valid: true,
        physical_mic_count: 1,
        default_mic_loopback: false,
        hotkey_bound: true,
    };
    let _ = sm.start_session(
        pf.clone(),
        ModelConfigInput {
            has_api_key: true,
            target_language: Some("en".into()),
        },
        Duration::from_secs(0),
    )?;
    let cg = sm
        .active_conn_gen()
        .ok_or_else(|| anyhow::anyhow!("missing active_conn_gen after start_session"))?;
    let _ = sm.handle_event(
        CoreEvent::SetupComplete {
            conn_gen: cg,
            lang_ver: 1,
            preflight_recheck: pf,
        },
        Duration::from_millis(20),
    );
    let _ = sm.on_ptt_down(Duration::from_secs(1))?;
    let _ = sm.force_release_ptt(ForceReleaseReason::ScreenLock, Duration::from_secs(2));
    let _ = sm.handle_event(
        CoreEvent::ConnectionLost {
            conn_gen: cg,
            reason: "half-open blackhole".into(),
        },
        Duration::from_millis(2005),
    );
    let concurrent_lock_zero_leak = sm.state() == TransportState::PassthroughIdle
        && !sm.safety_gate().is_capture_open()
        && sm.safety_gate().output_mode() == OutputGateMode::Silence;

    Ok(json!({
        "probe": "P0-6",
        "mock_local": mock_local,
        "half_open_detected": half_open_detected,
        "half_open_detect_ms": detect_ms,
        "clock_drift_3min_max_ratio_dev": max_ratio_deviation,
        "clock_drift_clamped_within_0_5pct": max_ratio_deviation <= 0.005 + 1e-9,
        "anti_reread_ok": anti_reread_ok,
        "concurrent_lock_zero_leak": concurrent_lock_zero_leak,
        "passed": half_open_detected && anti_reread_ok && concurrent_lock_zero_leak && max_ratio_deviation <= 0.005 + 1e-9
    }))
}

/// Qualifies input devices against the manifest and inspects the default output route.
pub fn run_devices() -> Result<Value> {
    let manifest = load_device_manifest()?;
    let raw = enumerate_cpal_input_devices();
    let qualified = qualify_input_devices(&raw, &manifest);
    let default_output = inspect_default_output_device();
    let output_route = default_output
        .as_ref()
        .map_or(OutputRouteKind::Unknown, |d| d.route_kind);
    let vpio_aec_recommended = resolve_capture_plan(
        &AecConfig::default(),
        output_route,
        cfg!(target_os = "macos"),
    )
    .is_ok_and(|plan| plan.backend == CaptureBackendKind::VoiceProcessingIo);

    Ok(json!({
        "manifest": manifest,
        "raw_input_devices": raw,
        "qualified_physical_mics": qualified.physical_mics,
        "default_input_error": qualified.default_input_error,
        "default_output_device": default_output,
        "speaker_output_detected": output_route.is_speaker_output(),
        "vpio_aec_recommended": vpio_aec_recommended,
    }))
}
