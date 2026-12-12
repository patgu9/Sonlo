use std::time::Duration;

use base64::Engine;
use futures_util::{SinkExt, StreamExt};
use serde_json::{json, Value};
use tokio::net::TcpListener;
use tokio::sync::mpsc;
use tokio_tungstenite::tungstenite::Message;
use zeroize::Zeroizing;

use sonlo_ai::{AiProviderKind, TranslationPipeline};
use sonlo_audio::capture::AecConfig;
use sonlo_core::TransportState;
use sonlo_runtime::{
    run_session, PttInputMode, SessionCommand, SessionConfig, SessionEvent, SessionInputSource,
};

async fn spawn_mock_ws_server() -> String {
    let listener = TcpListener::bind("127.0.0.1:0")
        .await
        .expect("bind loopback mock server");
    let addr = listener.local_addr().expect("mock local_addr");
    let url = format!("ws://{addr}/ws");

    tokio::spawn(async move {
        while let Ok((stream, _)) = listener.accept().await {
            tokio::spawn(async move {
                let Ok(mut ws) = tokio_tungstenite::accept_async(stream).await else {
                    return;
                };
                let Some(Ok(Message::Text(_setup))) = ws.next().await else {
                    return;
                };
                if ws
                    .send(Message::Text(
                        json!({"setupComplete": {}}).to_string().into(),
                    ))
                    .await
                    .is_err()
                {
                    return;
                }

                let mut audio_chunks = 0u64;
                let mut total_prompt_audio_tokens = 0u64;
                let mut total_resp_audio_tokens = 0u64;

                while let Some(Ok(msg)) = ws.next().await {
                    let Message::Text(txt) = msg else {
                        continue;
                    };
                    let Ok(v) = serde_json::from_str::<Value>(txt.as_str()) else {
                        continue;
                    };
                    let Some(ri) = v.get("realtimeInput") else {
                        continue;
                    };
                    if let Some(b64) = ri
                        .get("audio")
                        .and_then(|a| a.get("data"))
                        .and_then(Value::as_str)
                    {
                        if let Ok(bytes) = base64::engine::general_purpose::STANDARD.decode(b64) {
                            audio_chunks += 1;
                            let ms = (bytes.len() as u64) / 32;
                            total_prompt_audio_tokens += ((ms * 25) / 1000).max(1);
                        }
                    }

                    let is_turn_end = ri.get("activityEnd").is_some()
                        || ri
                            .get("audioStreamEnd")
                            .and_then(Value::as_bool)
                            .unwrap_or(false);
                    if is_turn_end {
                        let samples: Vec<u8> = (0..2400)
                            .flat_map(|i| {
                                let s = ((i as f32 * 0.08).sin() * 8000.0) as i16;
                                s.to_le_bytes()
                            })
                            .collect();
                        let b64 = base64::engine::general_purpose::STANDARD.encode(samples);
                        total_resp_audio_tokens += 25;

                        let _ = ws
                            .send(Message::Text(
                                json!({
                                    "serverContent": {
                                        "inputTranscription": { "text": format!("测试语句 #{audio_chunks}") },
                                        "outputTranscription": { "text": format!("Translated utterance #{audio_chunks}") },
                                        "modelTurn": {
                                            "parts": [{
                                                "inlineData": {
                                                    "mimeType": "audio/pcm;rate=24000",
                                                    "data": b64
                                                }
                                            }]
                                        },
                                        "turnComplete": true
                                    }
                                })
                                .to_string()
                                .into(),
                            ))
                            .await;

                        let _ = ws
                            .send(Message::Text(
                                json!({
                                    "usageMetadata": {
                                        "totalTokenCount": total_prompt_audio_tokens + total_resp_audio_tokens,
                                        "promptTokensDetails": [
                                            { "modality": "AUDIO", "tokenCount": total_prompt_audio_tokens }
                                        ],
                                        "responseTokensDetails": [
                                            { "modality": "AUDIO", "tokenCount": total_resp_audio_tokens }
                                        ]
                                    }
                                })
                                .to_string()
                                .into(),
                            ))
                            .await;
                    }
                }
            });
        }
    });

    url
}

fn mock_session_config(
    endpoint_url: String,
    auto_exit_after_turns: Option<usize>,
) -> SessionConfig {
    SessionConfig {
        provider: AiProviderKind::CustomLiveWs,
        pipeline: TranslationPipeline::LiveTranslate,
        system_prompt: None,
        model_id: "mock-live-model".into(),
        endpoint_url,
        api_key: Zeroizing::new("mock-local-key".into()),
        credential_source: "mock-local".into(),
        target_lang: "en".into(),
        source_lang: Some("zh-CN".into()),
        input_source: SessionInputSource::SyntheticMockVoice,
        aec_config: AecConfig::default(),
        dump_audio_dir: None,
        mock_local: true,
        monitor_speakers: false,
        mode: PttInputMode::Hold,
        hold_timeout_ms: 550,
        auto_exit_after_turns,
    }
}

/// [TC-RT-004] A silent tap must leave the first socket ready for real speech.
#[tokio::test]
async fn live_prompt_silent_tap_reuses_socket_and_ends_next_speech_immediately() {
    let listener = TcpListener::bind("127.0.0.1:0").await.expect("listen");
    let url = format!("ws://{}/ws", listener.local_addr().expect("address"));
    let mut config = mock_session_config(url, Some(1));
    config.pipeline = TranslationPipeline::LivePrompt;
    config.model_id = "models/gemini-4-live".into();
    let fixtures =
        std::path::Path::new(env!("CARGO_MANIFEST_DIR")).join("../../tests/fixtures/tts");
    config.input_source = SessionInputSource::WavPlaylist(vec![
        fixtures.join("12_edge_keyclick_and_quiet_tap.wav"),
        fixtures.join("02_zh_short_confirm_hao.wav"),
    ]);
    let (tx, rx) = mpsc::channel(8);
    let mut discarded = false;
    let mut startup_pipeline = None;
    let session = run_session(config, rx, |event| match event {
        SessionEvent::StartupReady(info) => {
            startup_pipeline = Some(info.pipeline);
            tx.try_send(SessionCommand::PttDown).expect("tap");
            tx.try_send(SessionCommand::PttUp).expect("release tap");
        }
        SessionEvent::SilentDiscard { .. } => {
            discarded = true;
            tx.try_send(SessionCommand::PttDown).expect("speak");
        }
        _ => {}
    });
    // Only complete the original handshake. A replacement cannot carry the second press.
    let peer = async {
        let (stream, _) = listener.accept().await.expect("first socket");
        let mut ws = tokio_tungstenite::accept_async(stream)
            .await
            .expect("upgrade");
        let frame = ws.next().await.expect("setup").expect("frame");
        let setup: Value = serde_json::from_str(frame.to_text().expect("text")).expect("json");
        ws.send(Message::Text(
            json!({"setupComplete":{}}).to_string().into(),
        ))
        .await
        .expect("ready");
        let mut frames = Vec::new();
        let mut released_at = None;
        while let Some(Ok(Message::Text(text))) = ws.next().await {
            let msg: Value = serde_json::from_str(&text).expect("input");
            let ri = &msg["realtimeInput"];
            if ri.get("audio").is_some() && released_at.is_none() {
                tx.try_send(SessionCommand::PttUp).expect("release speech");
                released_at = Some(std::time::Instant::now());
            }
            let ended = ri.get("activityEnd").is_some() || ri.get("audioStreamEnd").is_some();
            frames.push(ri.clone());
            if ended {
                assert!(released_at.expect("speech before end").elapsed() < Duration::from_secs(1));
                ws.send(Message::Text(
                    json!({"serverContent":{"turnComplete":true}})
                        .to_string()
                        .into(),
                ))
                .await
                .expect("finish");
                break;
            }
        }
        (setup, frames)
    };
    let (report, (payload, frames)) =
        Box::pin(tokio::time::timeout(Duration::from_secs(5), async {
            tokio::join!(session, peer)
        }))
        .await
        .expect("speech on original socket");
    let report = report.expect("session");
    assert!(discarded);
    assert_eq!(frames.first(), Some(&json!({"activityStart":{}})));
    assert_eq!(frames.last(), Some(&json!({"activityEnd":{}})));
    assert!(frames.len() >= 3);
    assert!(frames[1..frames.len() - 1]
        .iter()
        .all(|ri| ri["audio"]["data"].is_string()));
    let setup = &payload["setup"];
    assert_eq!(
        setup["generationConfig"],
        json!({"responseModalities":["AUDIO"]})
    );
    assert!(setup["systemInstruction"]["parts"][0]["text"].is_string());
    assert_eq!(
        setup["realtimeInputConfig"]["automaticActivityDetection"]["disabled"],
        true
    );
    assert_eq!(startup_pipeline, Some(TranslationPipeline::LivePrompt));
    assert_eq!(report.turns_completed, 1);
    assert_eq!(report.pipeline, "live-prompt");
    assert_eq!(report.to_ptt_e2e_json()["pipeline"], "live-prompt");
}

/// [TC-RT-001] [Session Runtime] [Single Turn]
#[tokio::test]
async fn runtime_session_single_turn_completes_with_transcripts_and_report() {
    let url = spawn_mock_ws_server().await;
    let (tx_cmd, rx_cmd) = mpsc::channel(32);
    let (tx_ready, mut rx_ready) = mpsc::channel(4);

    let tx_driver = tx_cmd.clone();
    let driver = tokio::spawn(async move {
        rx_ready.recv().await.expect("StartupReady signal");
        tx_driver
            .send(SessionCommand::PttDown)
            .await
            .expect("send PttDown");
        tokio::time::sleep(Duration::from_millis(450)).await;
        tx_driver
            .send(SessionCommand::PttUp)
            .await
            .expect("send PttUp");
    });

    let mut events = Vec::new();
    let report = run_session(mock_session_config(url, Some(1)), rx_cmd, |ev| {
        if matches!(ev, SessionEvent::StartupReady(_)) {
            let _ = tx_ready.try_send(());
        }
        events.push(ev);
    })
    .await
    .expect("run_session single turn succeeds");
    driver.await.expect("driver task finishes");

    assert!(report.passed);
    assert_eq!(report.turns_completed, 1);
    assert_eq!(report.target_lang, "en");
    assert_eq!(report.input_transcripts.len(), 1);
    assert_eq!(report.output_transcripts.len(), 1);
    assert!(events
        .iter()
        .any(|e| matches!(e, SessionEvent::StartupReady(_))));
    assert!(events.iter().any(|e| matches!(
        e,
        SessionEvent::TurnCompleted {
            turns_completed: 1,
            ..
        }
    )));
    assert!(events.iter().any(|e| matches!(
        e,
        SessionEvent::SessionStopped {
            turns_completed: 1,
            ..
        }
    )));

    let json_report = report.to_ptt_e2e_json();
    assert_eq!(json_report["probe"], "P0-PTT-E2E");
    assert_eq!(json_report["passed"], true);
    assert_eq!(json_report.as_object().expect("json object").len(), 21);
    assert_eq!(json_report["pipeline"], "live-translate");
}

/// [TC-RT-002] [Session Runtime] [Language Switch]
#[tokio::test]
async fn runtime_session_set_target_language_switches_and_emits_ready_event() {
    let url = spawn_mock_ws_server().await;
    let (tx_cmd, rx_cmd) = mpsc::channel(32);
    let (tx_ready, mut rx_ready) = mpsc::channel(4);
    let (tx_lang_ready, mut rx_lang_ready) = mpsc::channel(4);

    let tx_driver = tx_cmd.clone();
    let driver = tokio::spawn(async move {
        rx_ready.recv().await.expect("StartupReady signal");
        tx_driver
            .send(SessionCommand::SetTargetLanguage("ja".into()))
            .await
            .expect("send SetTargetLanguage");
        let switched = tokio::time::timeout(Duration::from_secs(5), rx_lang_ready.recv())
            .await
            .expect("timed out waiting for LanguageReady")
            .expect("LanguageReady channel open");
        assert_eq!(switched, "ja");

        tx_driver
            .send(SessionCommand::PttDown)
            .await
            .expect("send PttDown");
        tokio::time::sleep(Duration::from_millis(450)).await;
        tx_driver
            .send(SessionCommand::PttUp)
            .await
            .expect("send PttUp");
    });

    let mut saw_switching = false;
    let mut saw_ready = false;
    let report = run_session(mock_session_config(url, Some(1)), rx_cmd, |ev| match ev {
        SessionEvent::StartupReady(_) => {
            let _ = tx_ready.try_send(());
        }
        SessionEvent::LanguageSwitching { target_lang, .. } if target_lang == "ja" => {
            saw_switching = true;
        }
        SessionEvent::LanguageReady { target_lang, .. } if target_lang == "ja" => {
            saw_ready = true;
            let _ = tx_lang_ready.try_send(target_lang);
        }
        _ => {}
    })
    .await
    .expect("run_session language switch succeeds");
    driver.await.expect("driver task finishes");

    assert!(saw_switching, "expected LanguageSwitching event");
    assert!(saw_ready, "expected LanguageReady event");
    assert_eq!(report.target_lang, "ja");
    assert_eq!(report.turns_completed, 1);
    assert!(report.passed);
}

/// [TC-RT-003] [Session Runtime] [TR19 Screen Lock]
#[tokio::test]
async fn runtime_session_screen_lock_forces_release_and_rearms_cleanly() {
    let url = spawn_mock_ws_server().await;
    let (tx_cmd, rx_cmd) = mpsc::channel(32);
    let (tx_ready, mut rx_ready) = mpsc::channel(4);
    let (tx_locked, mut rx_locked) = mpsc::channel(4);

    let tx_driver = tx_cmd.clone();
    let driver = tokio::spawn(async move {
        rx_ready.recv().await.expect("StartupReady signal");
        tx_driver
            .send(SessionCommand::PttDown)
            .await
            .expect("send PttDown before lock");
        tokio::time::sleep(Duration::from_millis(200)).await;
        tx_driver
            .send(SessionCommand::ScreenLock)
            .await
            .expect("send ScreenLock");
        tokio::time::timeout(Duration::from_secs(5), rx_locked.recv())
            .await
            .expect("timed out waiting for ScreenLockForcedRelease")
            .expect("ScreenLock channel open");

        tx_driver
            .send(SessionCommand::PttDown)
            .await
            .expect("send PttDown after lock");
        tokio::time::sleep(Duration::from_millis(450)).await;
        tx_driver
            .send(SessionCommand::PttUp)
            .await
            .expect("send PttUp after lock");
    });

    let mut lock_state: Option<TransportState> = None;
    let report = run_session(mock_session_config(url, Some(1)), rx_cmd, |ev| match ev {
        SessionEvent::StartupReady(_) => {
            let _ = tx_ready.try_send(());
        }
        SessionEvent::ScreenLockForcedRelease { state } => {
            lock_state = Some(state);
            let _ = tx_locked.try_send(());
        }
        _ => {}
    })
    .await
    .expect("run_session screen lock recovery succeeds");
    driver.await.expect("driver task finishes");

    assert_eq!(lock_state, Some(TransportState::Ready));
    assert_eq!(report.turns_completed, 1);
    assert!(report.passed);
}
