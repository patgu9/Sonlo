use super::*;
use tokio::io::{AsyncReadExt, AsyncWriteExt};
use tokio::time::timeout;

const LIMIT: Duration = Duration::from_secs(4);
const PROMPT: &str = "models/gemini-4-live";
const TRANSLATE: &str = "models/gemini-4-live-translate";

async fn fixture() -> (TcpListener, SessionConfig) {
    let listener = TcpListener::bind("127.0.0.1:0").await.expect("listen");
    let mut cfg = mock_session_config(
        format!("ws://{}", listener.local_addr().expect("addr")),
        None,
    );
    cfg.provider = AiProviderKind::GeminiLive;
    cfg.model_id = TRANSLATE.into();
    cfg.voice_name = sonlo_ai::GeminiVoice::new("Novel");
    cfg.backup_pipeline = Some(TranslationPipeline::LivePrompt);
    (listener, cfg)
}

async fn reject(listener: &TcpListener, code: u16) {
    reject_with_body(listener, code, "").await;
}

async fn reject_with_body(listener: &TcpListener, code: u16, body: &str) {
    let (mut stream, _) = listener.accept().await.expect("attempt");
    let mut request = Vec::new();
    while !request.ends_with(b"\r\n\r\n") {
        request.push(stream.read_u8().await.expect("request"));
    }
    assert!(String::from_utf8_lossy(&request)
        .to_ascii_lowercase()
        .contains("x-goog-api-key: mock-local-key"));
    let response = format!(
        "HTTP/1.1 {code} Failure\r\nContent-Length: {}\r\n\r\n{body}",
        body.len()
    );
    stream.write_all(response.as_bytes()).await.expect("reject");
}

type Socket = tokio_tungstenite::WebSocketStream<tokio::net::TcpStream>;

async fn setup(listener: &TcpListener, model: &str) -> Socket {
    let (stream, _) = listener.accept().await.expect("attempt");
    let mut ws = tokio_tungstenite::accept_async(stream)
        .await
        .expect("upgrade");
    let frame = ws.next().await.expect("setup").expect("frame");
    let value: Value = serde_json::from_str(frame.to_text().expect("text")).expect("json");
    let setup = &value["setup"];
    assert_eq!(setup["model"], model);
    assert_eq!(
        setup["generationConfig"]["speechConfig"]["voiceConfig"]["prebuiltVoiceConfig"]
            ["voiceName"],
        "Novel"
    );
    if model == PROMPT {
        assert!(setup["systemInstruction"]["parts"][0]["text"]
            .as_str()
            .expect("prompt")
            .contains("English (en)"));
        assert!(setup.get("realtimeInputConfig").is_some());
    } else {
        assert_eq!(
            setup["generationConfig"]["translationConfig"]["targetLanguageCode"],
            "en"
        );
    }
    ws
}

async fn ready(ws: &mut Socket) {
    ws.send(Message::Text(
        json!({"setupComplete":{}}).to_string().into(),
    ))
    .await
    .expect("ready");
}

/// [TC-RT-011] Only an explicitly configured transient failure can reach a second setup.
#[tokio::test]
async fn backup_http_status_limits_attempts() {
    for (code, enabled, second, body) in [
        (401, true, false, ""),
        (403, true, false, ""),
        (429, true, false, ""),
        (500, true, false, ""),
        (503, false, false, ""),
        (502, true, true, ""),
        (503, true, true, ""),
        (504, true, true, ""),
        (502, true, true, "Bad Gateway"),
        (503, true, true, r#"{"error":{"status":"UNAVAILABLE"}}"#),
        (502, true, false, r#"{"error":{"code":429}}"#),
        (
            503,
            true,
            false,
            r#"{"error":{"status":"UNAUTHENTICATED"}}"#,
        ),
        (504, true, false, "Quota exceeded"),
        (
            503,
            true,
            false,
            r#"{"error":{"code":400,"status":"INVALID_ARGUMENT","details":[{"reason":"API_KEY_EXPIRED"}]}}"#,
        ),
        (502, true, false, "Access denied"),
        (504, true, false, r#"{"error":{"status":"UNKNOWN"}}"#),
        (
            503,
            true,
            false,
            r#"{"status":"UNAVAILABLE","statusCode":401}"#,
        ),
        (
            502,
            true,
            false,
            r#"{"code":40101,"message":"OAuth token expired"}"#,
        ),
        (504, true, false, r#"{"code":429,"code":503}"#),
    ] {
        let (listener, mut cfg) = fixture().await;
        if !enabled {
            cfg.backup_pipeline = None;
        }
        let (tx, rx) = mpsc::channel(8);
        let mut attempts = 0;
        let session = run_session(cfg, rx, |ev| {
            if let SessionEvent::StartupReady(info) = ev {
                assert_eq!(info.pipeline, TranslationPipeline::LivePrompt);
                assert_eq!(info.model_id, PROMPT);
                tx.try_send(SessionCommand::Stop).expect("stop");
            }
        });
        let peer = async {
            reject_with_body(&listener, code, body).await;
            attempts += 1;
            if second {
                let mut ws = setup(&listener, PROMPT).await;
                attempts += 1;
                ready(&mut ws).await;
                assert!(!matches!(ws.next().await, Some(Ok(Message::Text(_)))));
            }
            listener.accept().await.expect("unexpected attempt");
            panic!("unexpected extra attempt");
        };
        let session = Box::pin(session);
        let result = timeout(LIMIT, async {
            tokio::select! {biased; ()=peer=>unreachable!(), r=session=>r}
        })
        .await
        .expect("deadline");
        assert_eq!(attempts, if second { 2 } else { 1 });
        if second {
            let report = result.expect("backup ready");
            assert_eq!(report.pipeline, "live-prompt");
            assert_eq!(report.model, PROMPT);
        } else {
            assert!(result.is_err());
        }
    }
}

/// [TC-RT-012] Two failed upgrades exhaust the selected models.
#[tokio::test]
async fn backup_exhaustion_stops_after_two_attempts() {
    let (listener, cfg) = fixture().await;
    let (_tx, rx) = mpsc::channel(8);
    let mut attempts = 0;
    let peer = async {
        loop {
            reject(&listener, 503).await;
            attempts += 1;
            assert!(attempts <= 2);
        }
    };
    let session = run_session(cfg, rx, |ev| {
        assert!(!matches!(ev, SessionEvent::StartupReady(_)));
    });
    let session = Box::pin(session);
    let result = timeout(LIMIT, async {
        tokio::select! {()=peer=>unreachable!(), r=session=>r}
    })
    .await
    .expect("deadline");
    assert!(result.is_err());
    assert_eq!(attempts, 2);
}

/// [TC-RT-013] Commands queued at the setup barrier win over failure or success.
#[tokio::test]
async fn backup_pending_commands_prevent_switch_or_ready() {
    for backup in [false, true] {
        for cmd in [
            None,
            Some(SessionCommand::Stop),
            Some(SessionCommand::ScreenLock),
            Some(SessionCommand::SpaceKeyEvent),
            Some(SessionCommand::PttDown),
        ] {
            let (listener, cfg) = fixture().await;
            let (tx, rx) = mpsc::channel(8);
            let lock = cmd == Some(SessionCommand::ScreenLock);
            let press = matches!(
                cmd,
                Some(SessionCommand::SpaceKeyEvent | SessionCommand::PttDown)
            );
            let mut locked = false;
            let mut stopped = false;
            let session = run_session(cfg, rx, |ev| match ev {
                SessionEvent::StartupReady(_) => panic!("unexpected ready"),
                SessionEvent::ScreenLockForcedRelease { .. } => locked = true,
                SessionEvent::SessionStopped { .. } => stopped = true,
                _ => {}
            });
            let peer = async {
                if backup {
                    reject(&listener, 503).await;
                }
                let mut ws = setup(&listener, if backup { PROMPT } else { TRANSLATE }).await;
                if let Some(command) = cmd {
                    tx.try_send(command).expect("command");
                    if press {
                        tx.try_send(SessionCommand::PttUp).expect("release");
                    }
                } else {
                    drop(tx);
                }
                let response = if backup {
                    json!({"setupComplete":{}})
                } else {
                    json!({"error":{"status":"UNAVAILABLE"}})
                };
                let _ = ws.send(Message::Text(response.to_string().into())).await;
                assert!(!matches!(
                    ws.next().await,
                    Some(Ok(Message::Text(_) | Message::Binary(_)))
                ));
                listener.accept().await.expect("extra");
                panic!("unexpected attempt");
            };
            let session = Box::pin(session);
            let result = timeout(LIMIT, async {
                tokio::select! {biased; ()=peer=>unreachable!(),r=session=>r}
            })
            .await
            .expect("deadline");
            assert_eq!(locked, lock);
            assert_eq!(result.is_err(), press && !backup);
            assert_eq!(stopped, backup || !press);
        }
    }
}

/// [TC-RT-014] A pending press is delivered on primary success. A standby never replays PCM.
#[tokio::test]
async fn backup_ready_disconnect_preserves_primary_and_never_replays() {
    use tokio_tungstenite::tungstenite::error::{Error, ProtocolError};

    for audio in [false, true] {
        let (listener, cfg) = fixture().await;
        let (tx, rx) = mpsc::channel(8);
        let mut events = Vec::new();
        let (audio_tx, mut audio_rx) = mpsc::channel(1);
        let (lost_tx, mut lost_rx) = mpsc::channel(1);
        let session = run_session(cfg, rx, |ev| match ev {
            SessionEvent::StartupReady(info) => {
                assert_eq!(info.model_id, TRANSLATE);
                events.push("ready");
            }
            SessionEvent::InputModeChanged {
                mode: PttInputMode::Toggle,
            } => events.push("mode"),
            SessionEvent::LanguageReady { .. } => events.push("language"),
            SessionEvent::FirstAudioLatency { .. } => {
                events.push("audio");
                audio_tx.try_send(()).expect("first audio");
            }
            SessionEvent::ConnectionDegraded { .. } => {
                events.push("lost");
                lost_tx.try_send(()).expect("signal");
            }
            _ => {}
        });
        let mut received = false;
        let peer = async {
            let mut ws = setup(&listener, TRANSLATE).await;
            tx.try_send(SessionCommand::SetTargetLanguage("en".into()))
                .expect("language");
            tx.try_send(SessionCommand::ToggleInputMode).expect("mode");
            tx.try_send(SessionCommand::PttDown).expect("down");
            ready(&mut ws).await;
            if audio {
                while let Some(Ok(Message::Text(txt))) = ws.next().await {
                    let frame: Value = serde_json::from_str(&txt).expect("json");
                    if let Some(data) = frame["realtimeInput"]["audio"]["data"].as_str() {
                        let pcm = base64::engine::general_purpose::STANDARD
                            .decode(data)
                            .expect("pcm");
                        if pcm.iter().any(|b| *b != 0) {
                            received = true;
                            break;
                        }
                    }
                }
                let samples: Vec<u8> = (0..2400)
                    .flat_map(|i| (((i as f32 * 0.08).sin() * 8000.0) as i16).to_le_bytes())
                    .collect();
                let data = base64::engine::general_purpose::STANDARD.encode(samples);
                let response = json!({
                    "serverContent": {"modelTurn": {"parts": [{"inlineData": {
                        "mimeType": "audio/pcm;rate=24000",
                        "data": data
                    }}]}}
                });
                ws.send(Message::Text(response.to_string().into()))
                    .await
                    .expect("translated audio");
                audio_rx.recv().await.expect("first audio observed");
            }
            ws.close(None).await.expect("close");
            let mut standby = setup(&listener, TRANSLATE).await;
            ready(&mut standby).await;
            lost_rx.recv().await.expect("disconnect observed");
            tx.try_send(SessionCommand::Stop).expect("stop");
            while let Some(frame) = standby.next().await {
                match frame {
                    Ok(Message::Close(_))
                    | Err(Error::Protocol(ProtocolError::ResetWithoutClosingHandshake)) => break,
                    Err(err) => panic!("standby read failed: {err}"),
                    Ok(Message::Text(_) | Message::Binary(_)) => panic!("replay on standby"),
                    _ => {}
                }
            }
        };
        let session = Box::pin(session);
        let (result, ()) = timeout(LIMIT, async { tokio::join!(session, peer) })
            .await
            .expect("deadline");
        let report = result.expect("stop");
        assert_eq!(received, audio);
        if audio {
            assert_eq!(events, ["ready", "language", "mode", "audio", "lost"]);
        } else {
            assert_eq!(events, ["ready", "language", "mode", "lost"]);
        }
        assert_eq!(report.model, TRANSLATE);
    }
}
