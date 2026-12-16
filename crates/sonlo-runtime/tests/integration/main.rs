use std::time::Duration;

use base64::Engine;
use futures_util::{SinkExt, StreamExt};
use serde_json::{json, Value};
use tokio::net::TcpListener;
use tokio::sync::mpsc;
use tokio_tungstenite::tungstenite::Message;

use sonlo_ai::{AiProviderKind, TranslationPipeline};
use sonlo_audio::capture::AecConfig;
use sonlo_core::TransportState;
use sonlo_runtime::{
    run_session, PttInputMode, SessionCommand, SessionConfig, SessionEvent, SessionInputSource,
};

#[path = "../../src/session/tests/server.rs"]
mod server;
use server::{mock_session_config, spawn_controlled_server};
mod backup;
mod device_events;
mod voice_stage;

async fn spawn_mock_ws_server() -> String {
    spawn_server(None, true).await
}

async fn spawn_server(driver: Option<mpsc::Sender<SessionCommand>>, complete: bool) -> String {
    spawn_controlled_server(driver, complete, true, None, None).await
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

/// [TC-RT-001]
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
    let chunks = report.input_transcripts[0]
        .strip_prefix("测试语句 #")
        .expect("loopback input transcript")
        .parse::<u64>()
        .expect("audio chunk count");
    assert!(chunks > 0);
    assert_eq!(
        report.output_transcripts,
        [format!("Translated utterance #{chunks}")]
    );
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

/// [TC-RT-002]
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

type Socket = tokio_tungstenite::WebSocketStream<tokio::net::TcpStream>;

async fn accept_setup(listener: &TcpListener) -> (Socket, Value) {
    let (stream, _) = listener.accept().await.expect("connect");
    let mut ws = tokio_tungstenite::accept_async(stream)
        .await
        .expect("upgrade");
    let frame = ws.next().await.expect("setup").expect("frame");
    let payload: Value = serde_json::from_str(frame.to_text().expect("text")).expect("json");
    ws.send(Message::Text(
        json!({"setupComplete": {}}).to_string().into(),
    ))
    .await
    .expect("ready");
    (ws, payload)
}

async fn accept_prompt(listener: &TcpListener) -> (Socket, String) {
    let (ws, payload) = accept_setup(listener).await;
    let setup = &payload["setup"];
    assert_eq!(
        setup["inputAudioTranscription"]["languageCodes"],
        json!(["zh-CN"])
    );
    let prompt = setup["systemInstruction"]["parts"][0]["text"]
        .as_str()
        .expect("prompt")
        .to_owned();
    (ws, prompt)
}

async fn check_prompt_switch(start: &str, command: SessionCommand, template: Option<&str>) {
    let listener = TcpListener::bind("127.0.0.1:0").await.expect("listen");
    let url = format!("ws://{}/ws", listener.local_addr().expect("address"));
    let mut config = mock_session_config(url, Some(1));
    config.pipeline = TranslationPipeline::LivePrompt;
    config.model_id = "models/gemini-4-live".into();
    config.target_lang = start.into();
    config.system_prompt = template.map(str::to_owned);
    config.terms_prompt = Some("Keep Sonlo".into());
    let (tx, rx) = mpsc::channel(8);
    let mut switching = Vec::new();
    let session = run_session(config, rx, |event| match event {
        SessionEvent::StartupReady(info) => {
            assert_eq!(info.target_lang, "en");
            tx.try_send(SessionCommand::SetTargetLanguage(" En ".into()))
                .expect("same language");
        }
        SessionEvent::LanguageReady { target_lang, .. } if target_lang == "en" => {
            tx.try_send(command.clone()).expect("switch");
        }
        SessionEvent::LanguageSwitching { target_lang, .. } => switching.push(target_lang),
        SessionEvent::LanguageReady { target_lang, .. } => {
            assert_eq!(target_lang, "ja");
            tx.try_send(SessionCommand::PttDown).expect("speak");
        }
        _ => {}
    });
    let peer = async {
        let (_original, first) = accept_prompt(&listener).await;
        let (mut ws, second) = accept_prompt(&listener).await;
        for (text, name, code) in [(&first, "English", "en"), (&second, "Japanese", "ja")] {
            if template.is_some() {
                assert_eq!(
                    text,
                    &format!("{name} ({code})|{code}|{name}|zh-CN|Keep Sonlo")
                );
            } else {
                assert!(text.contains(&format!("{name} ({code})")));
                assert!(
                    text.contains("Keep Sonlo\nThe speaker is speaking Mandarin Chinese (zh-CN)")
                );
                assert!(text.ends_with(&format!("target language '{code}'.")));
            }
        }
        release_after_audio(&mut ws, &tx).await;
        finish_translation(&mut ws, "hello").await;
    };
    let (report, ()) = Box::pin(tokio::time::timeout(Duration::from_secs(5), async {
        tokio::join!(session, peer)
    }))
    .await
    .expect("switch and speak");
    let report = report.expect("session");
    assert_eq!(switching, ["ja"]);
    assert_eq!(report.target_lang, "ja");
    assert_eq!(report.turns_completed, 1);
    assert!(report.passed);
}

/// [TC-RT-005] Switching patches both the interpreter and its recognition anchor.
#[tokio::test]
async fn live_prompt_set_target_language_reconnects_with_terms_and_asr_anchor() {
    check_prompt_switch("en", SessionCommand::SetTargetLanguage("ja".into()), None).await;
}

/// [TC-RT-006] A padded initial code must still cycle to Japanese on the next connection.
#[tokio::test]
async fn live_prompt_cycle_language_rerenders_custom_terms_after_mixed_case_start() {
    check_prompt_switch(
        " EN ",
        SessionCommand::CycleLanguage,
        Some("{{to}}|{{to_code}}|{{to_name}}|{{from_code}}|{{terms_prompt}}"),
    )
    .await;
}

/// [TC-RT-007] Session diagnostics must keep templates and terminology private.
#[test]
fn live_prompt_session_debug_redacts_terms_and_template() {
    let mut config = mock_session_config("ws://localhost".into(), None);
    config.system_prompt = Some("private-template".into());
    config.terms_prompt = Some("private-terms".into());
    let debug = format!("{config:?}");
    assert!(debug.contains("terms_prompt: Some(\"<redacted>\")"));
    assert!(!debug.contains("private-"));
}

/// [TC-RT-003]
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

async fn offline_case(allow: bool, lock: bool) {
    let listener = TcpListener::bind("127.0.0.1:0")
        .await
        .expect("bind offline test server");
    let mut cfg = mock_session_config(
        format!(
            "ws://{}/ws",
            listener
                .local_addr()
                .expect("read offline test server address")
        ),
        None,
    );
    cfg.pipeline = TranslationPipeline::LivePrompt;
    if allow {
        cfg.offline_voice_policy = sonlo_core::OfflineVoicePolicy::AllowOnFreshPress;
    }
    let (tx, rx) = mpsc::channel(16);
    let (resume, wait) = tokio::sync::oneshot::channel();
    let mut resume = Some(resume);
    let server = async {
        let (mut ws, _) = accept_prompt(&listener).await;
        while let Some(Ok(Message::Text(frame))) = ws.next().await {
            if frame.contains("\"audio\"") {
                break;
            }
        }
        ws.close(None).await.expect("close initial WebSocket");
        drop(ws);
        wait.await.expect("receive server resume signal");
        let (mut next, _) = accept_prompt(&listener).await;
        while let Some(Ok(Message::Text(frame))) = next.next().await {
            assert!(!frame.contains("\"audio\""), "replayed audio");
        }
    };
    let mut fault = false;
    let mut recovered = false;
    let mut raw = false;
    let mut marked = false;
    let mut released = false;
    let session = run_session(cfg, rx, |event| match event {
        SessionEvent::StartupReady(_) => tx
            .try_send(SessionCommand::PttDown)
            .expect("queue initial PTT press"),
        SessionEvent::ConnectionDegraded { state, .. } => {
            assert_eq!(
                state,
                if allow {
                    TransportState::PassthroughIdle
                } else {
                    TransportState::OfflineMuted
                }
            );
            fault = true;
            tx.try_send(SessionCommand::PttDown)
                .expect("queue repeated offline PTT press");
            tx.try_send(SessionCommand::PttUp)
                .expect("queue offline PTT release");
            tx.try_send(SessionCommand::PttDown)
                .expect("queue fresh offline PTT press");
            tx.try_send(SessionCommand::ToggleInputMode)
                .expect("queue offline input mode toggle");
        }
        SessionEvent::PttStartRejected { .. } => panic!("offline mute reported an engine error"),
        SessionEvent::InputModeChanged { .. } if fault => {
            assert_eq!(raw, allow);
            if !allow {
                resume
                    .take()
                    .expect("resume sender available after mode change")
                    .send(())
                    .expect("resume server after mode change");
            }
        }
        SessionEvent::StateChanged {
            state: TransportState::PassthroughLive,
            ..
        } => {
            assert!(allow && fault && !raw);
            raw = true;
        }
        SessionEvent::Notice { .. } => {
            assert!(raw && !marked && !released);
            marked = true;
            tx.try_send(if lock {
                SessionCommand::ScreenLock
            } else {
                SessionCommand::PttUp
            })
            .expect("queue passthrough release");
        }
        SessionEvent::PassthroughReleased { state }
        | SessionEvent::ScreenLockForcedRelease { state } => {
            assert!(marked);
            assert_eq!(state, TransportState::PassthroughIdle);
            released = true;
            resume
                .take()
                .expect("resume sender available after release")
                .send(())
                .expect("resume server after passthrough release");
        }
        SessionEvent::ConnectionRecovered { state } => {
            assert_eq!(state, TransportState::Ready);
            recovered = true;
            if !allow {
                tx.try_send(SessionCommand::PttDown)
                    .expect("queue PTT press after recovery");
            }
            tx.try_send(SessionCommand::Stop)
                .expect("queue stop after recovery");
        }
        SessionEvent::StateChanged {
            state: TransportState::Translating,
            ..
        } => assert!(!fault),
        SessionEvent::SilentDiscard { .. }
        | SessionEvent::TurnDraining { .. }
        | SessionEvent::TranscriptUpdate { .. } => panic!("cancelled turn escaped"),
        _ => {}
    });
    let (result, ()) = tokio::join!(session, server);
    let report = result.expect("offline session completes after recovery");
    assert!(fault && recovered);
    assert_eq!(released, allow);
    assert_eq!(report.audio_pipeline.pushed_output_samples > 0, allow);
    assert_eq!(report.turns_completed, 0);
}

/// [TC-RT-020]
#[tokio::test]
async fn offline_default_denied_hold_never_replays_on_recovery() {
    tokio::time::timeout(Duration::from_secs(6), offline_case(false, false))
        .await
        .unwrap();
}

/// [TC-RT-021]
#[tokio::test]
async fn offline_opt_in_fresh_press_stops_on_release_and_lock() {
    for lock in [false, true] {
        tokio::time::timeout(Duration::from_secs(6), offline_case(true, lock))
            .await
            .unwrap();
    }
}

/// [TC-RT-022]
#[tokio::test]
async fn offline_tail_or_pending_failure_cancels_instead_of_completing() {
    for pending in [false, true] {
        tokio::time::timeout(Duration::from_secs(6), async {
            let listener = TcpListener::bind("127.0.0.1:0").await.unwrap();
            let mut cfg =
                mock_session_config(format!("ws://{}/ws", listener.local_addr().unwrap()), None);
            cfg.pipeline = TranslationPipeline::LivePrompt;
            let (tx, rx) = mpsc::channel(16);
            let (trigger, wait) = tokio::sync::oneshot::channel();
            let mut trigger = Some(trigger);
            let server = async {
                let (mut ws, _) = accept_prompt(&listener).await;
                if pending {
                    let (stream, _) = listener.accept().await.unwrap();
                    wait.await.unwrap();
                    drop(stream);
                } else {
                    while let Some(Ok(Message::Text(frame))) = ws.next().await {
                        if frame.contains("\"audio\"") {
                            tx.try_send(SessionCommand::PttUp).unwrap();
                            break;
                        }
                    }
                    wait.await.unwrap();
                    ws.close(None).await.unwrap();
                }
            };
            let mut failed = false;
            let session = run_session(cfg, rx, |event| match event {
                SessionEvent::StartupReady(_) => {
                    if pending {
                        tx.try_send(SessionCommand::SetTargetLanguage("ja".into()))
                            .unwrap();
                    }
                    tx.try_send(SessionCommand::PttDown).unwrap();
                }
                SessionEvent::StateChanged {
                    state: TransportState::Translating,
                    ..
                } if pending => trigger.take().unwrap().send(()).unwrap(),
                SessionEvent::TurnDraining { .. } if !pending => {
                    trigger.take().unwrap().send(()).unwrap();
                }
                SessionEvent::TurnCompleted { .. } => panic!("failed tail counted as completed"),
                SessionEvent::ConnectionDegraded { state, .. } => {
                    assert_eq!(state, TransportState::OfflineMuted);
                    failed = true;
                    tx.try_send(SessionCommand::Stop).unwrap();
                }
                _ => {}
            });
            let (result, ()) = tokio::join!(session, server);
            assert!(failed);
            let report = result.unwrap();
            assert_eq!(report.audio_pipeline.pushed_output_samples, 0);
            assert_eq!(report.turns_completed, 0);
        })
        .await
        .unwrap();
    }
}

/// [TC-RT-023]
#[tokio::test]
async fn offline_failed_language_setup_without_primary_reports_mute_and_recovers() {
    tokio::time::timeout(Duration::from_secs(6), async {
        let listener = TcpListener::bind("127.0.0.1:0").await.unwrap();
        let mut cfg =
            mock_session_config(format!("ws://{}/ws", listener.local_addr().unwrap()), None);
        cfg.pipeline = TranslationPipeline::LivePrompt;
        let (tx, rx) = mpsc::channel(16);
        let server = async {
            let (_ws, _) = accept_prompt(&listener).await;
            let (stream, _) = listener.accept().await.unwrap();
            drop(stream);
            let (mut next, _) = accept_prompt(&listener).await;
            while let Some(Ok(Message::Text(frame))) = next.next().await {
                assert!(!frame.contains("\"audio\""));
            }
        };
        let mut muted = false;
        let mut recovered = false;
        let session = run_session(cfg, rx, |event| match event {
            SessionEvent::StartupReady(_) => tx
                .try_send(SessionCommand::SetTargetLanguage("ja".into()))
                .unwrap(),
            SessionEvent::ConnectionDegraded { state, .. } => {
                assert_eq!(state, TransportState::OfflineMuted);
                muted = true;
                tx.try_send(SessionCommand::PttDown).unwrap();
            }
            SessionEvent::ConnectionRecovered { state } => {
                assert!(muted);
                assert_eq!(state, TransportState::Ready);
                recovered = true;
                tx.try_send(SessionCommand::PttDown).unwrap();
                tx.try_send(SessionCommand::PttUp).unwrap();
                tx.try_send(SessionCommand::Stop).unwrap();
            }
            SessionEvent::StateChanged {
                state: TransportState::Translating,
                ..
            } => panic!("held key rearmed"),
            _ => {}
        });
        let (result, ()) = tokio::join!(session, server);
        assert!(muted && recovered);
        assert_eq!(result.unwrap().audio_pipeline.pushed_output_samples, 0);
    })
    .await
    .unwrap();
}

/// [TC-RT-024] Lock cannot synthesize a release for a held offline hotkey.
#[tokio::test]
async fn offline_repeated_lock_requires_real_up_even_after_reconnect() {
    for (allow, fresh) in [(true, true), (true, false), (false, true)] {
        tokio::time::timeout(Duration::from_secs(6), async {
            let listener = TcpListener::bind("127.0.0.1:0").await.unwrap();
            let mut cfg =
                mock_session_config(format!("ws://{}/ws", listener.local_addr().unwrap()), None);
            cfg.pipeline = TranslationPipeline::LivePrompt;
            if allow {
                cfg.offline_voice_policy = sonlo_core::OfflineVoicePolicy::AllowOnFreshPress;
            }
            let (tx, rx) = mpsc::channel(16);
            let (resume, wait) = tokio::sync::oneshot::channel();
            let mut resume = Some(resume);
            let server = async {
                let (mut ws, _) = accept_prompt(&listener).await;
                while let Some(Ok(Message::Text(frame))) = ws.next().await {
                    if frame.contains("\"audio\"") {
                        break;
                    }
                }
                ws.close(None).await.unwrap();
                drop(ws);
                wait.await.unwrap();
                let (mut next, _) = accept_prompt(&listener).await;
                while let Some(Ok(Message::Text(frame))) = next.next().await {
                    if frame.contains("\"audio\"") {
                        tx.try_send(SessionCommand::Stop).unwrap();
                        return;
                    }
                }
                panic!("fresh press did not transmit");
            };
            let mut locks = 0;
            let mut raw = false;
            let mut recovered = false;
            let mut released = false;
            let mut starts = 0;
            let session = run_session(cfg, rx, |event| match event {
                SessionEvent::StartupReady(_) => tx.try_send(SessionCommand::PttDown).unwrap(),
                SessionEvent::ConnectionDegraded { .. } => {
                    if fresh {
                        tx.try_send(SessionCommand::PttUp).unwrap();
                        tx.try_send(SessionCommand::PttDown).unwrap();
                    }
                    tx.try_send(SessionCommand::ScreenLock).unwrap();
                    tx.try_send(SessionCommand::ScreenLock).unwrap();
                    tx.try_send(SessionCommand::PttDown).unwrap();
                    tx.try_send(SessionCommand::ToggleInputMode).unwrap();
                }
                SessionEvent::ScreenLockForcedRelease { .. } => locks += 1,
                SessionEvent::StateChanged {
                    state: TransportState::PassthroughLive,
                    ..
                } => {
                    assert_eq!(locks, 0, "held key reopened raw audio after lock");
                    raw = true;
                }
                SessionEvent::InputModeChanged { .. } if !recovered => {
                    assert_eq!(locks, 2);
                    assert_eq!(raw, allow && fresh);
                    resume.take().unwrap().send(()).unwrap();
                }
                SessionEvent::ConnectionRecovered { .. } => {
                    recovered = true;
                    tx.try_send(SessionCommand::ScreenLock).unwrap();
                    tx.try_send(SessionCommand::PttDown).unwrap();
                    tx.try_send(SessionCommand::ToggleInputMode).unwrap();
                }
                SessionEvent::InputModeChanged { .. } => {
                    tx.try_send(SessionCommand::PttUp).unwrap();
                    released = true;
                    tx.try_send(SessionCommand::PttDown).unwrap();
                }
                SessionEvent::StateChanged {
                    state: TransportState::Translating,
                    ..
                } => {
                    assert!(starts == 0 || released, "held key restarted translation");
                    starts += 1;
                }
                SessionEvent::PttStartRejected { .. } => {
                    panic!("expected held key reported as error")
                }
                _ => {}
            });
            let (report, ()) = tokio::join!(session, server);
            report.unwrap();
            assert_eq!(starts, 2);
            assert_eq!(locks, 3);
        })
        .await
        .unwrap();
    }
}

/// [TC-RT-025] A failed queue head must release the healthy follower exactly once.
#[tokio::test]
async fn offline_old_tail_failure_unblocks_only_healthy_translation() {
    for disconnect in [false, true] {
        tokio::time::timeout(Duration::from_secs(7), async {
            let listener = TcpListener::bind("127.0.0.1:0").await.unwrap();
            let mut cfg = mock_session_config(
                format!("ws://{}/ws", listener.local_addr().unwrap()),
                Some(1),
            );
            cfg.pipeline = TranslationPipeline::LivePrompt;
            let (tx, rx) = mpsc::channel(16);
            let (queued, wait) = tokio::sync::oneshot::channel();
            let mut queued = Some(queued);
            let server = async {
                let (mut old, _) = accept_prompt(&listener).await;
                while let Some(Ok(Message::Text(frame))) = old.next().await {
                    if frame.contains("\"audio\"") {
                        tx.try_send(SessionCommand::PttUp).unwrap();
                        break;
                    }
                }
                let (mut new, _) = accept_prompt(&listener).await;
                while let Some(Ok(Message::Text(frame))) = new.next().await {
                    if frame.contains("\"audio\"") {
                        let data = base64::engine::general_purpose::STANDARD.encode([42u8; 4800]);
                        new.send(Message::Text(
                            json!({"serverContent":{"modelTurn":{"parts":[{"inlineData":{
                                "mimeType":"audio/pcm;rate=24000","data":data
                            }}]}}})
                            .to_string()
                            .into(),
                        ))
                        .await
                        .unwrap();
                        break;
                    }
                }
                wait.await.unwrap();
                if disconnect {
                    old.close(None).await.unwrap();
                }
                while let Some(Ok(Message::Text(frame))) = new.next().await {
                    if frame.contains("activityEnd") {
                        new.send(Message::Text(
                            json!({"serverContent":{"turnComplete":true}})
                                .to_string()
                                .into(),
                        ))
                        .await
                        .unwrap();
                        break;
                    }
                }
                while new.next().await.is_some() {}
            };
            let mut old_gen = None;
            let mut healthy = None;
            let mut cancelled = false;
            let mut unblocked = false;
            let session = run_session(cfg, rx, |event| match event {
                SessionEvent::StartupReady(_) => tx.try_send(SessionCommand::PttDown).unwrap(),
                SessionEvent::TurnDraining { turn_gen, .. } if old_gen.is_none() => {
                    old_gen = Some(turn_gen);
                    tx.try_send(SessionCommand::PttDown).unwrap();
                }
                SessionEvent::FirstAudioLatency {
                    turn_gen,
                    active_head_turn_gen,
                    ..
                } => {
                    assert_eq!(active_head_turn_gen, old_gen);
                    assert_ne!(Some(turn_gen), old_gen);
                    healthy = Some(turn_gen);
                    queued.take().unwrap().send(()).unwrap();
                }
                SessionEvent::DrainingTurnDisconnected { turn_gen, .. } => {
                    assert_eq!(Some(turn_gen), old_gen);
                    assert!(!cancelled);
                    cancelled = true;
                }
                SessionEvent::QueuedTurnUnblocked {
                    done_turn_gen,
                    next_turn_gen,
                    buffered_chunks,
                } => {
                    assert_eq!(Some(done_turn_gen), old_gen);
                    assert_eq!(Some(next_turn_gen), healthy);
                    assert_eq!(buffered_chunks, 1);
                    assert!(!unblocked);
                    unblocked = true;
                    tx.try_send(SessionCommand::PttUp).unwrap();
                }
                SessionEvent::BackgroundTurnCompleted { .. } => {
                    panic!("failed tail counted as complete")
                }
                SessionEvent::ConnectionDegraded { .. } => panic!("healthy turn lost"),
                SessionEvent::TurnCompleted { turn_gen, .. } => assert_eq!(Some(turn_gen), healthy),
                _ => {}
            });
            let (report, ()) = tokio::join!(session, server);
            let report = report.unwrap();
            assert!(cancelled && unblocked);
            assert_eq!(report.turns_completed, 1);
            assert!(report.audio_pipeline.pushed_output_samples > 0);
        })
        .await
        .unwrap();
    }
}

async fn next_audio(ws: &mut tokio_tungstenite::WebSocketStream<tokio::net::TcpStream>) {
    loop {
        let frame = ws
            .next()
            .await
            .expect("socket open")
            .expect("read WebSocket frame while waiting for audio");
        if let Message::Text(text) = frame {
            let msg: Value =
                serde_json::from_str(&text).expect("parse WebSocket text frame as JSON");
            if msg["realtimeInput"]["audio"]["data"].is_string() {
                return;
            }
        }
    }
}

/// [TC-RT-026] A recycled socket loss must not buffer the next hold for a delayed setup.
#[tokio::test]
async fn offline_recycled_ready_loss_never_uploads_until_fresh_press() {
    for release_before_setup in [true, false] {
        tokio::time::timeout(Duration::from_secs(6), async {
            let listener = TcpListener::bind("127.0.0.1:0").await.unwrap();
            let mut cfg =
                mock_session_config(format!("ws://{}/ws", listener.local_addr().unwrap()), None);
            cfg.pipeline = TranslationPipeline::LivePrompt;
            let (tx, rx) = mpsc::channel(16);
            let (signal, mut events) = mpsc::channel(16);
            let session = run_session(cfg, rx, |event| match event {
                SessionEvent::StartupReady(_) => {
                    tx.try_send(SessionCommand::PttDown).unwrap();
                    tx.try_send(SessionCommand::PttUp).unwrap();
                }
                SessionEvent::SilentDiscard { .. } => signal.try_send("tap").unwrap(),
                SessionEvent::ConnectionDegraded { state, .. } => {
                    assert_eq!(state, TransportState::OfflineMuted);
                    signal.try_send("muted").unwrap();
                }
                SessionEvent::ConnectionRecovered { .. } => signal.try_send("ready").unwrap(),
                SessionEvent::InputModeChanged { .. } => signal.try_send("processed").unwrap(),
                SessionEvent::PttStartRejected { .. } | SessionEvent::Notice { .. } => {
                    panic!("unexpected hold event")
                }
                _ => {}
            });
            let peer = async {
                let (mut first, _) = accept_prompt(&listener).await;
                assert_eq!(events.recv().await, Some("tap"));
                let (stream, _) = listener.accept().await.unwrap();
                let mut next = tokio_tungstenite::accept_async(stream).await.unwrap();
                let setup = next.next().await.unwrap().unwrap();
                assert!(setup.to_text().unwrap().contains("setup"));
                first.close(None).await.unwrap();
                let muted = tokio::time::timeout(Duration::from_secs(1), events.recv()).await;
                tx.send(SessionCommand::PttDown).await.unwrap();
                assert!(
                    tokio::time::timeout(Duration::from_millis(300), next_audio(&mut next))
                        .await
                        .is_err()
                );
                if release_before_setup {
                    tx.send(SessionCommand::PttUp).await.unwrap();
                }
                tx.send(SessionCommand::ToggleInputMode).await.unwrap();
                assert_eq!(events.recv().await, Some("processed"));
                next.send(Message::Text(
                    json!({"setupComplete": {}}).to_string().into(),
                ))
                .await
                .unwrap();
                assert!(
                    tokio::time::timeout(Duration::from_millis(300), next_audio(&mut next))
                        .await
                        .is_err(),
                    "uploaded muted speech after setup"
                );
                assert_eq!(muted.unwrap(), Some("muted"));
                assert_eq!(events.recv().await, Some("ready"));
                if !release_before_setup {
                    tx.send(SessionCommand::PttDown).await.unwrap();
                    tx.send(SessionCommand::PttUp).await.unwrap();
                }
                tx.send(SessionCommand::ToggleInputMode).await.unwrap();
                assert_eq!(events.recv().await, Some("processed"));
                assert!(
                    tokio::time::timeout(Duration::from_millis(150), next_audio(&mut next))
                        .await
                        .is_err()
                );
                tx.send(SessionCommand::PttDown).await.unwrap();
                next_audio(&mut next).await;
                tx.send(SessionCommand::Stop).await.unwrap();
            };
            let (result, ()) = tokio::join!(session, peer);
            result.unwrap();
        })
        .await
        .unwrap();
    }
}

/// [TC-RT-027] A lock before the standby failure cannot authorize a repeated Down.
#[tokio::test]
async fn offline_online_lock_then_loss_requires_explicit_release() {
    tokio::time::timeout(Duration::from_secs(5), async {
        let listener = TcpListener::bind("127.0.0.1:0").await.unwrap();
        let mut cfg =
            mock_session_config(format!("ws://{}/ws", listener.local_addr().unwrap()), None);
        cfg.pipeline = TranslationPipeline::LivePrompt;
        cfg.offline_voice_policy = sonlo_core::OfflineVoicePolicy::AllowOnFreshPress;
        let (tx, rx) = mpsc::channel(16);
        let (locked, mut wait) = mpsc::channel(1);
        let peer = async {
            let (_first, _) = accept_prompt(&listener).await;
            wait.recv().await.unwrap();
            let (stream, _) = listener.accept().await.unwrap();
            drop(stream);
        };
        let mut released = false;
        let mut audible = false;
        let session = run_session(cfg, rx, |event| match event {
            SessionEvent::StartupReady(_) => {
                tx.try_send(SessionCommand::PttDown).unwrap();
                tx.try_send(SessionCommand::ScreenLock).unwrap();
            }
            SessionEvent::ScreenLockForcedRelease { .. } => locked.try_send(()).unwrap(),
            SessionEvent::ConnectionDegraded { .. } => {
                tx.try_send(SessionCommand::PttDown).unwrap();
                tx.try_send(SessionCommand::ToggleInputMode).unwrap();
            }
            SessionEvent::InputModeChanged { .. } => {
                released = true;
                tx.try_send(SessionCommand::PttUp).unwrap();
                tx.try_send(SessionCommand::PttDown).unwrap();
            }
            SessionEvent::StateChanged {
                state: TransportState::PassthroughLive,
                ..
            } => assert!(released, "duplicate Down opened raw audio"),
            SessionEvent::Notice { .. } => {
                audible = true;
                tx.try_send(SessionCommand::Stop).unwrap();
            }
            _ => {}
        });
        let (result, ()) = tokio::join!(session, peer);
        result.unwrap();
        assert!(audible);
    })
    .await
    .unwrap();
}

/// [TC-RT-028] Repeats extend the terminal hold timeout without an error or a new turn.
#[tokio::test]
async fn offline_space_repeat_after_lock_waits_for_inactivity() {
    let mut cfg = mock_session_config(spawn_mock_ws_server().await, None);
    cfg.hold_timeout_ms = 100;
    let (tx, rx) = mpsc::channel(16);
    let mut starts = 0;
    let session = run_session(cfg, rx, |event| match event {
        SessionEvent::StartupReady(_) => {
            tx.try_send(SessionCommand::SpaceKeyEvent).unwrap();
            tx.try_send(SessionCommand::ScreenLock).unwrap();
            tx.try_send(SessionCommand::SpaceKeyEvent).unwrap();
            tx.try_send(SessionCommand::ToggleInputMode).unwrap();
        }
        SessionEvent::PttStartRejected { .. } => panic!("repeat reported as error"),
        SessionEvent::InputModeChanged { .. } => {
            assert_eq!(starts, 1);
            let tx = tx.clone();
            tokio::spawn(async move {
                tokio::time::sleep(Duration::from_millis(250)).await;
                tx.send(SessionCommand::SpaceKeyEvent).await.unwrap();
            });
        }
        SessionEvent::StateChanged {
            state: TransportState::Translating,
            ..
        } => {
            starts += 1;
            if starts == 2 {
                tx.try_send(SessionCommand::Stop).unwrap();
            }
        }
        _ => {}
    });
    tokio::time::timeout(Duration::from_secs(4), session)
        .await
        .unwrap()
        .unwrap();
    assert_eq!(starts, 2);
}

/// [TC-RT-029] A never-used ready socket must report loss before the next press.
#[tokio::test]
async fn offline_unused_ready_socket_loss_mutes_without_a_press() {
    let listener = TcpListener::bind("127.0.0.1:0").await.unwrap();
    let mut cfg = mock_session_config(format!("ws://{}/ws", listener.local_addr().unwrap()), None);
    cfg.pipeline = TranslationPipeline::LivePrompt;
    let (tx, rx) = mpsc::channel(4);
    let (started, mut wait) = mpsc::channel(1);
    let peer = async {
        let (mut first, _) = accept_prompt(&listener).await;
        wait.recv().await.unwrap();
        first.close(None).await.unwrap();
    };
    let mut muted = false;
    let session = run_session(cfg, rx, |event| match event {
        SessionEvent::StartupReady(_) => started.try_send(()).unwrap(),
        SessionEvent::ConnectionDegraded { state, .. } => {
            assert_eq!(state, TransportState::OfflineMuted);
            muted = true;
            tx.try_send(SessionCommand::Stop).unwrap();
        }
        _ => {}
    });
    Box::pin(tokio::time::timeout(Duration::from_secs(3), async {
        let (result, ()) = tokio::join!(session, peer);
        result.unwrap();
    }))
    .await
    .expect("idle loss must be observed without Down");
    assert!(muted);
}

async fn pending_prompt(
    listener: &TcpListener,
) -> tokio_tungstenite::WebSocketStream<tokio::net::TcpStream> {
    let (stream, _) = listener.accept().await.expect("accept socket");
    let mut ws = tokio_tungstenite::accept_async(stream)
        .await
        .expect("upgrade socket");
    assert!(ws
        .next()
        .await
        .expect("setup frame")
        .expect("read setup")
        .to_text()
        .expect("setup text")
        .contains("setup"));
    ws
}

#[derive(Clone, Copy, PartialEq)]
enum NextSocket {
    Lock,
    Detached,
    ShortTail,
    HeldTail,
    Silent,

    Disconnect,
    LostBeforeDrain,
    SetupFailure,
    Replaced,
    Pending,
}

async fn offline_drain_case(case: NextSocket, early: bool) {
    let listener = TcpListener::bind("127.0.0.1:0")
        .await
        .expect("bind loopback");
    let mut cfg = mock_session_config(
        format!(
            "ws://{}/ws",
            listener.local_addr().expect("loopback address")
        ),
        None,
    );
    cfg.pipeline = TranslationPipeline::LivePrompt;
    let (tx, rx) = mpsc::channel(16);
    let (done, mut completed) = mpsc::channel(1);
    let (changed, mut events) = mpsc::channel(8);
    let (signal, mut observed) = mpsc::channel(4);
    let (notify, mut processed) = mpsc::channel(1);
    let mut presses = 0;
    let session = run_session(cfg, rx, |event| match event {
        SessionEvent::StartupReady(_) => tx.try_send(SessionCommand::PttDown).expect("start turn"),
        SessionEvent::TurnCompleted { state, .. } => {
            done.try_send(state).expect("signal completion");
        }
        SessionEvent::ConnectionDegraded { state, .. }
        | SessionEvent::ConnectionRecovered { state } => {
            changed.try_send(state).expect("signal connection change");
        }
        SessionEvent::ScreenLockForcedRelease { state } | SessionEvent::SilentDiscard { state } => {
            signal.try_send(state).expect("signal exit state");
        }
        SessionEvent::InputModeChanged { .. } => {
            notify.try_send(()).expect("signal command barrier");
        }
        SessionEvent::StateChanged {
            state: TransportState::Translating,
            ..
        } => presses += 1,
        SessionEvent::FirstAudioLatency {
            turn_gen,
            active_head_turn_gen,
            ..
        } => {
            assert_eq!(Some(turn_gen), active_head_turn_gen);
            notify.try_send(()).expect("signal healthy tail");
        }
        SessionEvent::DrainingTurnDisconnected { .. }
            if matches!(case, NextSocket::Detached | NextSocket::ShortTail) => {}
        SessionEvent::PttStartRejected { .. } | SessionEvent::DrainingTurnDisconnected { .. } => {
            panic!("unexpected interruption")
        }
        _ => {}
    });
    let peer = async {
        let (mut first, _) = accept_prompt(&listener).await;
        next_audio(&mut first).await;
        let mut next = pending_prompt(&listener).await;
        let ready = Message::Text(json!({"setupComplete": {}}).to_string().into());
        if !matches!(
            case,
            NextSocket::Pending | NextSocket::SetupFailure | NextSocket::Detached
        ) {
            next.send(ready.clone()).await.expect("complete setup");
        }
        tx.send(SessionCommand::PttUp)
            .await
            .expect("release first press");
        while let Some(Ok(Message::Text(frame))) = first.next().await {
            if frame.contains("activityEnd") {
                break;
            }
        }
        let disconnected_tail = matches!(case, NextSocket::Detached | NextSocket::ShortTail);
        let before_drain = matches!(
            case,
            NextSocket::Replaced | NextSocket::LostBeforeDrain | NextSocket::HeldTail
        ) || disconnected_tail;
        if case == NextSocket::Detached {
            tx.try_send(SessionCommand::PttDown).expect("press PTT");
            tx.try_send(SessionCommand::PttUp).expect("release PTT");
            assert_eq!(observed.recv().await, Some(TransportState::Tail));
        }
        if before_drain {
            next.close(None).await.expect("lose next socket");
            next = pending_prompt(&listener).await;
            assert!(events.is_empty());
            if case == NextSocket::Replaced {
                next.send(ready.clone())
                    .await
                    .expect("complete replacement");
            }
        }
        if case == NextSocket::ShortTail {
            tx.try_send(SessionCommand::PttDown).expect("press PTT");
            tx.try_send(SessionCommand::PttUp).expect("release PTT");
            tx.try_send(SessionCommand::ToggleInputMode)
                .expect("queue barrier");
            processed.recv().await.expect("short press processed");
        }
        if case == NextSocket::HeldTail {
            tx.try_send(SessionCommand::PttDown).expect("press PTT");
            let data = base64::engine::general_purpose::STANDARD.encode([42u8; 4800]);
            first
                .send(Message::Text(
                    json!({"serverContent":{"modelTurn":{"parts":[{"inlineData":{
                        "mimeType":"audio/pcm;rate=24000","data":data
                    }}]}}})
                    .to_string()
                    .into(),
                ))
                .await
                .expect("send translated tail");
            processed.recv().await.expect("healthy tail audio");
            assert!(
                tokio::time::timeout(Duration::from_millis(200), next_audio(&mut next))
                    .await
                    .is_err()
            );
        }
        let lost = !matches!(case, NextSocket::Replaced | NextSocket::Pending);
        if disconnected_tail {
            first.close(None).await.expect("disconnect tail");
            assert_eq!(
                tokio::time::timeout(Duration::from_secs(1), events.recv())
                    .await
                    .ok()
                    .flatten(),
                Some(TransportState::OfflineMuted),
                "tail disconnect must report loss"
            );
        } else {
            first
                .send(Message::Text(
                    json!({"serverContent":{"turnComplete":true}})
                        .to_string()
                        .into(),
                ))
                .await
                .expect("complete first turn");
            while first.next().await.is_some() {}
            if lost && !before_drain {
                next.close(None).await.expect("fail next socket");
                if early {
                    next = pending_prompt(&listener).await;
                    assert!(completed.is_empty(), "missed hardware drain");
                }
            }
            if matches!(case, NextSocket::Lock | NextSocket::Silent) {
                tx.try_send(SessionCommand::ScreenLock)
                    .expect("lock session");
                if case == NextSocket::Lock {
                    assert_eq!(observed.recv().await, Some(TransportState::OfflineMuted));
                } else {
                    observed.recv().await.expect("lock processed");
                }
                assert!(completed.is_empty());
            }
            if !early {
                let idle = tokio::time::timeout(Duration::from_secs(2), completed.recv())
                    .await
                    .expect("healthy tail must finish");
                if lost && !before_drain {
                    next = pending_prompt(&listener).await;
                }
                assert_eq!(
                    idle,
                    Some(if lost {
                        TransportState::OfflineMuted
                    } else {
                        TransportState::Ready
                    })
                );
            }
        }
        if case == NextSocket::Silent {
            tx.try_send(SessionCommand::PttDown).expect("press PTT");
            tx.try_send(SessionCommand::PttUp).expect("release PTT");
        }
        tx.send(SessionCommand::PttDown)
            .await
            .expect("press after loss or warmup");
        if case != NextSocket::Replaced {
            assert!(
                tokio::time::timeout(Duration::from_millis(250), next_audio(&mut next))
                    .await
                    .is_err()
            );
            assert!(
                !matches!(observed.try_recv(), Ok(TransportState::Ready)),
                "clientless discard reported Ready"
            );
            next.send(ready).await.expect("complete delayed setup");
        }
        if lost {
            assert!(
                tokio::time::timeout(Duration::from_millis(300), next_audio(&mut next))
                    .await
                    .is_err(),
                "uploaded interrupted hold after drain"
            );
            if !disconnected_tail {
                assert_eq!(events.recv().await, Some(TransportState::OfflineMuted));
            }

            assert_eq!(events.recv().await, Some(TransportState::Ready));
            tx.send(SessionCommand::PttDown)
                .await
                .expect("repeat held press");
            assert!(
                tokio::time::timeout(Duration::from_millis(150), next_audio(&mut next))
                    .await
                    .is_err()
            );
            tx.send(SessionCommand::PttUp)
                .await
                .expect("release muted hold");
            tx.send(SessionCommand::PttDown)
                .await
                .expect("start fresh press");
        }
        next_audio(&mut next).await;
        assert!(events.is_empty());
        tx.send(SessionCommand::Stop).await.expect("stop session");
    };
    let (result, ()) = tokio::join!(session, peer);
    assert_eq!(
        presses,
        if case == NextSocket::Detached { 3 } else { 2 },
        "unexpected translating press"
    );
    let completed = result.expect("drain session").turns_completed;
    assert_eq!(
        completed,
        usize::from(!matches!(
            case,
            NextSocket::Detached | NextSocket::ShortTail
        ))
    );
}

/// [TC-RT-030] A press that ends hardware drain cannot reuse a lost ready socket.
#[tokio::test]
async fn offline_drain_ready_loss_blocks_early_hold_until_release() {
    tokio::time::timeout(
        Duration::from_secs(6),
        offline_drain_case(NextSocket::Disconnect, true),
    )
    .await
    .unwrap();
}

/// [TC-RT-031] Failed setup during drain must survive the transition to idle.
#[tokio::test]
async fn offline_drain_setup_failure_blocks_late_hold_until_release() {
    tokio::time::timeout(
        Duration::from_secs(6),
        offline_drain_case(NextSocket::SetupFailure, false),
    )
    .await
    .unwrap();
}

/// [TC-RT-032] A healthy replacement or ordinary pending setup still serves the next press.
#[tokio::test]
async fn offline_drain_healthy_or_pending_setup_allows_next_hold() {
    for case in [NextSocket::Replaced, NextSocket::Pending] {
        tokio::time::timeout(Duration::from_secs(6), offline_drain_case(case, false))
            .await
            .unwrap();
    }
}

/// [TC-RT-033] Loss before `TurnComplete` must spare the current tail and block replay.
#[tokio::test]
async fn offline_tail_ready_loss_survives_hardware_drain() {
    tokio::time::timeout(
        Duration::from_secs(6),
        offline_drain_case(NextSocket::LostBeforeDrain, false),
    )
    .await
    .unwrap();
}

/// [TC-RT-034] Observed loss must block replay until a new press after recovery.
#[tokio::test]
async fn offline_loss_lock_reports_mute() {
    tokio::time::timeout(
        Duration::from_secs(6),
        offline_drain_case(NextSocket::Lock, true),
    )
    .await
    .unwrap();
}

/// [TC-RT-035] Observed loss must block replay until a new press after recovery.
#[tokio::test]
async fn offline_loss_detached_failure_after_clientless_discard_mutes() {
    tokio::time::timeout(
        Duration::from_secs(6),
        offline_drain_case(NextSocket::Detached, false),
    )
    .await
    .unwrap();
}

/// [TC-RT-036] Observed loss must block replay until a new press after recovery.
#[tokio::test]
async fn offline_loss_short_press_before_tail_failure_mutes() {
    tokio::time::timeout(
        Duration::from_secs(6),
        offline_drain_case(NextSocket::ShortTail, false),
    )
    .await
    .unwrap();
}

/// [TC-RT-037] Observed loss must block replay until a new press after recovery.
#[tokio::test]
async fn offline_loss_held_press_preserves_tail_without_replay() {
    tokio::time::timeout(
        Duration::from_secs(6),
        offline_drain_case(NextSocket::HeldTail, false),
    )
    .await
    .unwrap();
}

/// [TC-RT-038] Observed loss must block replay until a new press after recovery.
#[tokio::test]
async fn offline_loss_clientless_short_press_cannot_report_ready() {
    tokio::time::timeout(
        Duration::from_secs(6),
        offline_drain_case(NextSocket::Silent, true),
    )
    .await
    .unwrap();
}

/// [TC-RT-014]
#[tokio::test]
async fn ptt_timing_mock_socket_reports_speech_and_preserves_sink_only_gaps() {
    let url = spawn_mock_ws_server().await;
    let (tx, rx) = mpsc::channel(8);
    let mut rows = Vec::new();
    let mut audible = false;
    let mut config = mock_session_config(url, Some(1));
    config.pipeline = TranslationPipeline::LivePrompt;
    config.model_id = "models/gemini-4-live".into();
    let session = run_session(config, rx, |event| match event {
        SessionEvent::StartupReady(_) => {
            tx.try_send(SessionCommand::SpaceAt(std::time::Instant::now()))
                .expect("press");
            tx.try_send(SessionCommand::SpaceKeyEvent).expect("repeat");
        }
        SessionEvent::FirstAudioLatency { .. } => audible = true,
        SessionEvent::PttTiming(row) => rows.push(row),
        _ => {}
    });
    let report = Box::pin(tokio::time::timeout(Duration::from_secs(8), session))
        .await
        .expect("session timeout")
        .expect("mock session");
    assert!(audible);
    assert_eq!(
        report
            .to_ptt_e2e_json()
            .as_object()
            .expect("report object")
            .len(),
        21
    );
    if std::env::var("SONLO_PTT_TIMING").as_deref() != Ok("1") {
        assert!(rows.is_empty());
        return;
    }
    assert_eq!(rows.len(), 1);
    let row = &rows[0];
    assert_eq!(row["source"], "terminal");
    assert_eq!(row["input"], "synthetic");
    assert!(row["conn_gen"].is_u64());
    let times = row["offsets_us"].as_array().expect("timing offsets");
    assert_eq!(times.len(), 7);
    assert_eq!(times[0], 0);
    assert!(times[1..5].iter().all(Value::is_u64));
    assert!(times[5..].iter().all(Value::is_null));
    assert!(row["t3_t4_us"].is_u64());
    for private in ["mock-local-key", "测试语句", "Translated", "ws://"] {
        assert!(!row.to_string().contains(private));
    }
}

async fn wait_for_input(ws: &mut Socket, key: &str) {
    loop {
        let frame = ws.next().await.expect("turn").expect("frame");
        let msg: Value = serde_json::from_str(frame.to_text().expect("text")).expect("input");
        let input = &msg["realtimeInput"];
        if key == "audio" && input["audio"]["data"].is_string() {
            return;
        }
        if input.get("activityEnd").is_some() {
            assert_eq!(key, "activityEnd", "turn ended before speech");
            return;
        }
    }
}

async fn release_after_audio(ws: &mut Socket, tx: &mpsc::Sender<SessionCommand>) {
    wait_for_input(ws, "audio").await;
    tx.try_send(SessionCommand::PttUp).expect("release");
    wait_for_input(ws, "activityEnd").await;
}

async fn send_json(ws: &mut Socket, message: Value) {
    ws.send(Message::Text(message.to_string().into()))
        .await
        .expect("server frame");
}

async fn finish_translation(ws: &mut Socket, text: &str) {
    send_json(
        ws,
        json!({"serverContent":{
            "outputTranscription":{"text":text}, "turnComplete":true
        }}),
    )
    .await;
}

/// [TC-RT-008] Speech on a second connection queues behind the first translation.
#[tokio::test]
async fn runtime_session_ptt_overlap_unblocks_audio_in_press_order() {
    let listener = TcpListener::bind("127.0.0.1:0").await.expect("listen");
    let url = format!("ws://{}/ws", listener.local_addr().expect("address"));
    let mut config = mock_session_config(url, Some(2));
    config.pipeline = TranslationPipeline::LivePrompt;
    let (tx, rx) = mpsc::channel(8);
    let (queued, mut signal) = mpsc::channel(1);
    let mut presses = Vec::new();
    let mut unblocked = None;
    let mut completed = Vec::new();
    let session = run_session(config, rx, |event| match event {
        SessionEvent::StartupReady(_) => tx.try_send(SessionCommand::PttDown).expect("press"),
        SessionEvent::StateChanged {
            turn_gen: Some(id),
            has_background_draining,
            ..
        } => {
            assert_eq!(has_background_draining, !presses.is_empty());
            presses.push(id);
        }
        SessionEvent::TurnDraining { .. } if presses.len() == 1 => {
            tx.try_send(SessionCommand::PttDown).expect("second press");
        }
        SessionEvent::FirstAudioLatency {
            turn_gen,
            active_head_turn_gen,
            ..
        } => {
            assert_eq!(active_head_turn_gen, Some(presses[0]));
            assert_eq!(turn_gen, presses[1]);
            queued.try_send(()).expect("queued");
        }
        SessionEvent::QueuedTurnUnblocked {
            done_turn_gen,
            next_turn_gen,
            buffered_chunks,
        } => unblocked = Some((done_turn_gen, next_turn_gen, buffered_chunks)),
        SessionEvent::BackgroundTurnCompleted { turn_gen, .. } => {
            completed.push(turn_gen);
            tx.try_send(SessionCommand::PttUp).expect("release");
        }
        SessionEvent::TurnCompleted {
            turn_gen, state, ..
        } => {
            assert_eq!(state, TransportState::Ready);
            completed.push(turn_gen);
        }
        _ => {}
    });
    let peer = async {
        let (mut first, _) = accept_prompt(&listener).await;
        release_after_audio(&mut first, &tx).await;
        let (mut second, _) = accept_prompt(&listener).await;
        wait_for_input(&mut second, "audio").await;
        let data = base64::engine::general_purpose::STANDARD.encode([42u8; 4800]);
        send_json(
            &mut second,
            json!({"serverContent":{"modelTurn":{"parts":[
                {"inlineData":{"mimeType":"audio/pcm;rate=24000","data":data}}
            ]}}}),
        )
        .await;
        signal.recv().await.expect("second audio queued");
        finish_translation(&mut first, "first").await;
        wait_for_input(&mut second, "activityEnd").await;
        finish_translation(&mut second, "second").await;
    };
    let (report, ()) = Box::pin(tokio::time::timeout(Duration::from_secs(5), async {
        tokio::join!(session, peer)
    }))
    .await
    .expect("overlap");
    let report = report.expect("session");
    assert_ne!(presses[0], presses[1]);
    assert_eq!(unblocked, Some((presses[0], presses[1], 1)));
    assert_eq!(completed, presses);
    assert_eq!(report.turns_completed, 2);
    assert_eq!(report.output_transcripts, ["first", "second"]);
    let pause_samples = report.audio_pipeline.output_sample_rate as usize * 150 / 1000;
    assert!(report.audio_pipeline.pushed_output_samples > pause_samples);
}

/// [TC-RT-009] A fresh offline press enables passthrough and recovery preserves the voice.
#[tokio::test]
async fn runtime_session_ptt_disconnect_recovers_with_original_language_and_voice() {
    let listener = TcpListener::bind("127.0.0.1:0").await.expect("listen");
    let url = format!("ws://{}/ws", listener.local_addr().expect("address"));
    let mut config = mock_session_config(url, Some(1));
    config.pipeline = TranslationPipeline::LivePrompt;
    config.offline_voice_policy = sonlo_core::OfflineVoicePolicy::AllowOnFreshPress;
    config.voice_name = sonlo_ai::GeminiVoice::new("Kore");
    let (tx, rx) = mpsc::channel(8);
    let (resume, wait) = tokio::sync::oneshot::channel();
    let mut resume = Some(resume);
    let mut states = Vec::new();
    let mut rejected = None;
    let session = run_session(config, rx, |event| match event {
        SessionEvent::StartupReady(_) => {
            tx.try_send(SessionCommand::PttDown).expect("press");
            tx.try_send(SessionCommand::SetTargetLanguage("ja".into()))
                .expect("switch");
        }
        SessionEvent::LanguageSwitchRejected { busy, .. } => rejected = Some(busy),
        SessionEvent::StateChanged { state, .. } => states.push(state),
        SessionEvent::PassthroughReleased { state } => {
            states.push(state);
            resume
                .take()
                .expect("single release")
                .send(())
                .expect("resume");
        }
        SessionEvent::Notice { .. } => {
            tx.try_send(SessionCommand::PttUp).expect("end passthrough");
        }
        SessionEvent::ConnectionDegraded {
            state,
            backpressure_timeout,
            ..
        } => {
            assert!(!backpressure_timeout);
            states.push(state);
            tx.try_send(SessionCommand::PttUp).expect("release");
            tx.try_send(SessionCommand::PttDown).expect("fresh press");
        }
        SessionEvent::ConnectionRecovered { state } => {
            states.push(state);
            tx.try_send(SessionCommand::PttDown).expect("press");
        }
        _ => {}
    });
    let peer = async {
        let (mut first, original) = accept_setup(&listener).await;
        wait_for_input(&mut first, "audio").await;
        first.close(None).await.expect("disconnect");
        wait.await.expect("offline release");
        let (mut second, recovered) = accept_setup(&listener).await;
        for setup in [original, recovered] {
            assert_eq!(
                setup["setup"]["generationConfig"]["speechConfig"]["voiceConfig"]
                    ["prebuiltVoiceConfig"]["voiceName"],
                "Kore"
            );
        }
        release_after_audio(&mut second, &tx).await;
        send_json(
            &mut second,
            json!({"usageMetadata":{
                "totalTokenCount":12,
                "promptTokensDetails":[{"modality":"AUDIO","tokenCount":5}],
                "responseTokensDetails":[{"modality":"AUDIO","tokenCount":7}]
            }}),
        )
        .await;
        finish_translation(&mut second, "recovered").await;
    };
    let (report, ()) = Box::pin(tokio::time::timeout(Duration::from_secs(5), async {
        tokio::join!(session, peer)
    }))
    .await
    .expect("recovery");
    let report = report.expect("session");
    assert_eq!(rejected, Some(true));
    assert_eq!(
        states,
        [
            TransportState::Translating,
            TransportState::PassthroughIdle,
            TransportState::PassthroughLive,
            TransportState::PassthroughIdle,
            TransportState::Ready,
            TransportState::Translating
        ]
    );
    assert_eq!(report.target_lang, "en");
    assert_eq!(report.turns_completed, 1);
    assert_eq!(report.output_transcripts, ["recovered"]);
    assert_eq!(
        (report.prompt_audio_tokens, report.response_audio_tokens),
        (5, 7)
    );
    assert!(report.estimated_audio_cost_usd > 0.0);
}

async fn accept_language_setup(
    listener: &TcpListener,
    expected: &str,
) -> tokio_tungstenite::WebSocketStream<tokio::net::TcpStream> {
    let (stream, _) = listener.accept().await.expect("connect");
    let mut ws = tokio_tungstenite::accept_async(stream)
        .await
        .expect("upgrade");
    let frame = ws.next().await.expect("setup").expect("frame");
    let payload: Value = serde_json::from_str(frame.to_text().expect("text")).expect("json");
    assert_eq!(
        payload["setup"]["generationConfig"]["translationConfig"]["targetLanguageCode"],
        expected
    );
    ws
}

/// [TC-RT-002] A failed language setup must not orphan the successful retry.
#[tokio::test]
async fn language_retry_first_setup_fails_emits_ready_once_after_reconnect() {
    let listener = TcpListener::bind("127.0.0.1:0").await.expect("listen");
    let url = format!("ws://{}/ws", listener.local_addr().expect("address"));
    let (tx, rx) = mpsc::channel(8);
    let (ready_tx, mut ready_rx) = mpsc::unbounded_channel();
    let mut switching = Vec::new();
    let session = run_session(mock_session_config(url, None), rx, |event| match event {
        SessionEvent::StartupReady(info) => {
            assert_eq!(info.target_lang, "en");
            tx.try_send(SessionCommand::SetTargetLanguage("ja".into()))
                .expect("switch");
        }
        SessionEvent::LanguageSwitching { target_lang, .. } => switching.push(target_lang),
        SessionEvent::LanguageReady { target_lang, state } => {
            ready_tx.send((target_lang, state)).expect("record ready");
        }
        _ => {}
    });
    let peer = async {
        let complete = Message::Text(json!({"setupComplete": {}}).to_string().into());
        let mut original = accept_language_setup(&listener, "en").await;
        original
            .send(complete.clone())
            .await
            .expect("English ready");
        let mut failed = accept_language_setup(&listener, "ja").await;
        failed.close(None).await.expect("reject Japanese setup");
        let mut retry = accept_language_setup(&listener, "ja").await;
        assert!(ready_rx.is_empty(), "premature LanguageReady");
        retry
            .send(complete)
            .await
            .expect("Japanese retry setupComplete");
        let event = tokio::time::timeout(Duration::from_secs(3), async {
            tokio::select! {
                event = ready_rx.recv() => event,
                frame = retry.next() => panic!("unexpected retry socket event: {frame:?}"),
            }
        })
        .await
        .expect("no LanguageReady after successful Japanese retry setupComplete");
        assert_eq!(event, Some(("ja".into(), TransportState::Ready)));
        tx.try_send(SessionCommand::Stop).expect("stop");
        retry
    };
    let (result, _retry) = Box::pin(tokio::time::timeout(Duration::from_secs(8), async {
        tokio::join!(session, peer)
    }))
    .await
    .expect("bounded language retry and shutdown");
    result.expect("session");
    assert_eq!(switching, ["ja"]);
    assert!(ready_rx.is_empty(), "duplicate LanguageReady");
}
#[cfg(unix)]
mod xvc;
mod profile;
