use std::time::Duration;

use base64::Engine;
use futures_util::{SinkExt, StreamExt};
use serde_json::{json, Value};
use tokio::net::TcpListener;
use tokio_tungstenite::tungstenite::protocol::frame::coding::CloseCode;
use tokio_tungstenite::tungstenite::protocol::CloseFrame;
use tokio_tungstenite::tungstenite::Message;
use zeroize::Zeroizing;

use sonlo_ai::client::{
    AiClientConfig, AiError, AiLiveClient, SourceLangDeliveryMode, DEFAULT_LIVE_WS_URL,
};
use sonlo_ai::protocol::{
    build_setup_message_with_options, parse_server_message, SourceLanguageSetupOptions,
    DEFAULT_LIVE_TRANSLATE_MODEL,
};
use sonlo_core::traits::{EndpointingMode, RealtimeTranslator, TranslatorEvent};

use crate::common::spawn_mock_ws_server;

async fn prompt_handshake(
    reject_instruction: bool,
    source: Option<&str>,
) -> (Result<SourceLangDeliveryMode, AiError>, Vec<Value>) {
    let listener = TcpListener::bind("127.0.0.1:0").await.expect("bind");
    let url = format!("ws://{}/ws", listener.local_addr().expect("address"));
    let (tx, rx) = std::sync::mpsc::channel();
    let server = tokio::spawn(async move {
        while let Ok((stream, _)) = listener.accept().await {
            let mut ws = tokio_tungstenite::accept_async(stream)
                .await
                .expect("upgrade");
            let frame = ws.next().await.expect("frame").expect("setup");
            let v: Value = serde_json::from_str(frame.to_text().expect("text")).expect("json");
            let setup = &v["setup"];
            let reject = setup["inputAudioTranscription"]
                .get("languageCodes")
                .is_some()
                || (reject_instruction && setup.get("systemInstruction").is_some());
            tx.send(v).expect("record setup");
            if reject {
                ws.send(Message::Close(Some(CloseFrame {
                    code: CloseCode::Invalid,
                    reason: "unsupported field".into(),
                })))
                .await
                .expect("reject");
            } else {
                ws.send(Message::Text(
                    json!({"setupComplete": {}}).to_string().into(),
                ))
                .await
                .expect("accept");
                break;
            }
        }
    });
    let cfg = AiClientConfig {
        source_language: source.map(str::to_owned),
        model: "   ".into(),
        ..AiClientConfig::local_mock_for_pipeline(
            sonlo_ai::TranslationPipeline::LivePrompt,
            url,
            "en",
            EndpointingMode::ManualActivity,
        )
    };
    let result = AiLiveClient::connect_ready(
        1,
        1,
        Zeroizing::new("k".into()),
        cfg,
        Duration::from_secs(3),
    )
    .await
    .map(|(_, mode)| mode);
    server.abort();
    (result, rx.try_iter().collect())
}

/// [TC-AI-036] A 1007 can remove language codes but must preserve the interpreter.
#[tokio::test]
async fn live_prompt_language_codes_rejected_retries_with_same_instruction() {
    let (result, messages) = prompt_handshake(false, Some("zh")).await;
    assert_eq!(
        result.expect("retry"),
        SourceLangDeliveryMode::SystemInstructionOnly
    );
    assert_eq!(messages.len(), 2);
    let first = &messages[0]["setup"];
    let retry = &messages[1]["setup"];
    assert_eq!(
        first["inputAudioTranscription"]["languageCodes"],
        json!(["zh-CN"])
    );
    assert_eq!(retry["inputAudioTranscription"], json!({}));
    assert_eq!(retry["systemInstruction"], first["systemInstruction"]);
    for msg in &messages {
        let setup = &msg["setup"];
        assert_eq!(setup["model"], "models/gemini-4-live");
        assert_eq!(
            setup["generationConfig"],
            json!({"responseModalities":["AUDIO"]})
        );
        let text = setup["systemInstruction"]["parts"][0]["text"]
            .as_str()
            .expect("prompt");
        assert!(text.contains("zh-CN") && text.contains("English (en)"));
    }
}

/// [TC-AI-037] Refuse a source-hint downgrade that would drop the interpreter.
#[tokio::test]
async fn live_prompt_instruction_rejected_fails_closed() {
    let (result, messages) = prompt_handshake(true, Some("zh")).await;
    assert!(matches!(result, Err(AiError::SetupRejected(_))));
    assert_eq!(messages.len(), 2);
    assert!(messages
        .iter()
        .all(|v| v["setup"]["systemInstruction"].is_object()));
}

/// [TC-AI-038] Auto detection still needs interpreter instructions.
#[tokio::test]
async fn live_prompt_auto_detect_always_sends_instruction() {
    let (result, messages) = prompt_handshake(false, None).await;
    assert_eq!(result.expect("setup"), SourceLangDeliveryMode::AutoDetect);
    assert_eq!(messages.len(), 1);
    let setup = &messages[0]["setup"];
    assert_eq!(setup["inputAudioTranscription"], json!({}));
    assert!(setup["systemInstruction"]["parts"][0]["text"]
        .as_str()
        .is_some_and(|s| s.contains("English (en)")));
    let (rejected, messages) = prompt_handshake(true, None).await;
    assert!(matches!(rejected, Err(AiError::SetupRejected(_))));
    assert_eq!(messages.len(), 1);
}

/// [TC-AI-044] The server receives the custom template rendered with the actual setup options.
#[tokio::test]
async fn live_prompt_handshake_renders_custom_template_with_terms() {
    let (tx, rx) = tokio::sync::oneshot::channel();
    let url = spawn_mock_ws_server(|mut ws, _| async move {
        let frame = ws.next().await.expect("setup").expect("frame");
        let payload: Value = serde_json::from_str(frame.to_text().expect("text")).expect("json");
        tx.send(payload).expect("capture setup");
        ws.send(Message::Text(
            json!({"setupComplete":{}}).to_string().into(),
        ))
        .await
        .expect("acknowledge setup");
    })
    .await;
    let mut cfg = AiClientConfig::local_mock_for_pipeline(
        sonlo_ai::TranslationPipeline::LivePrompt,
        url,
        " EN ",
        EndpointingMode::ManualActivity,
    );
    cfg.source_language = Some("cmn".into());
    cfg.system_prompt = Some("{{from_code}} → {{to}}: {{terms_prompt}}".into());
    cfg.terms_prompt = Some(" Keep Sonlo {{to}} ".into());
    let (_client, _) = AiLiveClient::connect_ready(
        1,
        1,
        Zeroizing::new("mock".into()),
        cfg,
        Duration::from_secs(3),
    )
    .await
    .expect("handshake");
    let payload = rx.await.expect("setup");
    assert_eq!(
        payload["setup"]["systemInstruction"]["parts"][0]["text"],
        "zh-CN → English (en): Keep Sonlo {{to}}"
    );
}

/// [TC-AI-001]
#[tokio::test]
async fn minimal_setup_header_and_manual_activity_roundtrip() {
    assert_eq!(
        DEFAULT_LIVE_WS_URL,
        "wss://generativelanguage.googleapis.com/ws/google.ai.generativelanguage.v1beta.GenerativeService.BidiGenerateContent"
    );

    let url = spawn_mock_ws_server(|mut ws, api_key| async move {
        assert_eq!(api_key.as_deref(), Some("test-secret-key-123"));

        let first = ws.next().await.unwrap().unwrap();
        let setup_val: Value = serde_json::from_str(first.to_text().unwrap()).unwrap();
        assert_eq!(setup_val["setup"]["model"], DEFAULT_LIVE_TRANSLATE_MODEL);
        assert!(setup_val["setup"]["generationConfig"]
            .get("speechConfig")
            .is_none());
        assert_eq!(
            setup_val["setup"]["realtimeInputConfig"]["automaticActivityDetection"]["disabled"],
            true
        );

        ws.send(Message::Text(
            json!({"setupComplete": {}}).to_string().into(),
        ))
        .await
        .unwrap();

        let m_start: Value =
            serde_json::from_str(ws.next().await.unwrap().unwrap().to_text().unwrap()).unwrap();
        assert!(m_start["realtimeInput"].get("activityStart").is_some());

        let m_audio: Value =
            serde_json::from_str(ws.next().await.unwrap().unwrap().to_text().unwrap()).unwrap();
        assert_eq!(
            m_audio["realtimeInput"]["audio"]["mimeType"],
            "audio/pcm;rate=16000"
        );

        let m_end: Value =
            serde_json::from_str(ws.next().await.unwrap().unwrap().to_text().unwrap()).unwrap();
        assert!(m_end["realtimeInput"].get("activityEnd").is_some());

        let sample_bytes: Vec<u8> = [1000_i16, -1000_i16]
            .iter()
            .flat_map(|s| s.to_le_bytes())
            .collect();
        let b64 = base64::engine::general_purpose::STANDARD.encode(sample_bytes);
        ws.send(Message::Text(
            json!({
                "serverContent": {
                    "inputTranscription": { "text": "你好" },
                    "outputTranscription": { "text": "Hello" },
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
        .await
        .unwrap();

        tokio::time::sleep(Duration::from_millis(50)).await;
    })
    .await;

    let cfg = AiClientConfig::local_mock(url, "en", EndpointingMode::ManualActivity);
    let mut client = AiLiveClient::connect(1, 1, Zeroizing::new("test-secret-key-123".into()), cfg)
        .await
        .expect("connect mock ws");

    assert_eq!(
        client.recv_event().await.expect("setupComplete"),
        TranslatorEvent::SetupComplete {
            conn_gen: 1,
            lang_ver: 1,
        }
    );

    client.start_turn(1).await.unwrap();
    client.send_pcm16_chunk(1, &[500_i16; 1600]).await.unwrap();
    client.end_turn(1).await.unwrap();

    let mut got = (false, false, false, false);
    for _ in 0..4 {
        match client.recv_event().await.unwrap() {
            TranslatorEvent::InputTranscription {
                text,
                conn_gen,
                turn_gen,
                ..
            } => {
                assert_eq!((conn_gen, turn_gen), (1, 1));
                assert_eq!(text, "你好");
                got.0 = true;
            }
            TranslatorEvent::OutputTranscription {
                text,
                conn_gen,
                turn_gen,
                ..
            } => {
                assert_eq!((conn_gen, turn_gen), (1, 1));
                assert_eq!(text, "Hello");
                got.1 = true;
            }
            TranslatorEvent::ModelAudioPcm24k {
                pcm_samples,
                conn_gen,
                turn_gen,
            } => {
                assert_eq!((conn_gen, turn_gen), (1, 1));
                assert_eq!(pcm_samples, vec![1000_i16, -1000_i16]);
                got.2 = true;
            }
            TranslatorEvent::TurnComplete { conn_gen, turn_gen } => {
                assert_eq!((conn_gen, turn_gen), (1, 1));
                got.3 = true;
            }
            other => panic!("unexpected event: {other:?}"),
        }
    }
    assert_eq!(got, (true, true, true, true));
    assert_eq!(client.usage_metrics().uplink_pcm_ms, 100);
}

/// [TC-AI-003]
#[tokio::test]
async fn source_language_1007_automatic_downgrade_and_setup_timeout() {
    let full = build_setup_message_with_options(
        DEFAULT_LIVE_TRANSLATE_MODEL,
        "en",
        EndpointingMode::AutomaticWithStreamEnd,
        false,
        None,
        SourceLanguageSetupOptions::full(Some("zh")),
    );
    assert_eq!(
        full["setup"]["inputAudioTranscription"]["languageCodes"],
        json!(["zh-CN"])
    );
    let instr = full["setup"]["systemInstruction"]["parts"][0]["text"]
        .as_str()
        .expect("systemInstruction text");
    assert!(instr.contains("Mandarin Chinese (zh-CN)"));

    let listener = TcpListener::bind("127.0.0.1:0").await.unwrap();
    let url = format!("ws://{}/ws", listener.local_addr().unwrap());
    tokio::spawn(async move {
        for _ in 0..2 {
            let (stream, _) = listener.accept().await.unwrap();
            let mut ws = tokio_tungstenite::accept_async(stream).await.unwrap();
            let v: Value =
                serde_json::from_str(ws.next().await.unwrap().unwrap().to_text().unwrap()).unwrap();
            if v["setup"]["inputAudioTranscription"]
                .get("languageCodes")
                .is_some()
            {
                let _ = ws
                    .send(Message::Close(Some(CloseFrame {
                        code: CloseCode::Invalid,
                        reason: "Invalid JSON payload: Unknown name \"languageCodes\"".into(),
                    })))
                    .await;
            } else {
                assert!(v["setup"].get("systemInstruction").is_some());
                let _ = ws
                    .send(Message::Text(
                        json!({"setupComplete": {}}).to_string().into(),
                    ))
                    .await;
                tokio::time::sleep(Duration::from_millis(50)).await;
            }
        }
    });

    let cfg = AiClientConfig {
        source_language: Some("zh-CN".into()),
        ..AiClientConfig::local_mock(url, "en", EndpointingMode::AutomaticWithStreamEnd)
    };
    let (client, mode) = AiLiveClient::connect_ready(
        10,
        1,
        Zeroizing::new("k".into()),
        cfg,
        Duration::from_secs(5),
    )
    .await
    .expect("must transparently downgrade from 1007 languageCodes rejection");
    assert_eq!(mode, SourceLangDeliveryMode::SystemInstructionOnly);
    client.close_connection(10);

    let listener2 = TcpListener::bind("127.0.0.1:0").await.unwrap();
    let url2 = format!("ws://{}/ws", listener2.local_addr().unwrap());
    tokio::spawn(async move {
        for _ in 0..3 {
            let (stream, _) = listener2.accept().await.unwrap();
            let mut ws = tokio_tungstenite::accept_async(stream).await.unwrap();
            let v: Value =
                serde_json::from_str(ws.next().await.unwrap().unwrap().to_text().unwrap()).unwrap();
            if v["setup"]["inputAudioTranscription"]
                .get("languageCodes")
                .is_some()
                || v["setup"].get("systemInstruction").is_some()
            {
                let _ = ws
                    .send(Message::Close(Some(CloseFrame {
                        code: CloseCode::Invalid,
                        reason: "1007 invalid field".into(),
                    })))
                    .await;
            } else {
                let _ = ws
                    .send(Message::Text(
                        json!({"setupComplete": {}}).to_string().into(),
                    ))
                    .await;
                tokio::time::sleep(Duration::from_millis(50)).await;
            }
        }
    });

    let cfg2 = AiClientConfig {
        source_language: Some("zh-CN".into()),
        ..AiClientConfig::local_mock(url2, "en", EndpointingMode::AutomaticWithStreamEnd)
    };
    let (client2, mode2) = AiLiveClient::connect_ready(
        11,
        1,
        Zeroizing::new("k".into()),
        cfg2,
        Duration::from_secs(5),
    )
    .await
    .expect("must fall back to minimal setup");
    assert_eq!(mode2, SourceLangDeliveryMode::MinimalAutoFallback);
    client2.close_connection(11);

    let listener3 = TcpListener::bind("127.0.0.1:0").await.unwrap();
    let url3 = format!("ws://{}/ws", listener3.local_addr().unwrap());
    tokio::spawn(async move {
        let (stream, _) = listener3.accept().await.unwrap();
        let mut ws = tokio_tungstenite::accept_async(stream).await.unwrap();
        let _ = ws.next().await;
        tokio::time::sleep(Duration::from_secs(5)).await;
    });
    let cfg3 = AiClientConfig::local_mock(url3, "en", EndpointingMode::AutomaticWithStreamEnd);
    let err = AiLiveClient::connect_ready(
        12,
        1,
        Zeroizing::new("k".into()),
        cfg3,
        Duration::from_millis(120),
    )
    .await
    .err()
    .expect("stalled setup handshake must time out");
    assert!(matches!(err, AiError::SetupTimeout));
}

/// [TC-AI-009]
#[test]
fn protocol_parses_transcription_language_code_and_finished_flags() {
    let full_msg = json!({
        "serverContent": {
            "inputTranscription": {
                "text": "你好世界",
                "languageCode": "zh-CN",
                "finished": true,
                "audioOffsetMs": 420
            },
            "outputTranscription": {
                "text": "Hello world",
                "languageCode": "en-US",
                "finished": false,
                "audioOffsetMs": 510
            }
        }
    })
    .to_string();
    let events = parse_server_message(&full_msg, 7, 2, 3).expect("parse full transcription");
    assert_eq!(
        events,
        vec![
            TranslatorEvent::InputTranscription {
                conn_gen: 7,
                turn_gen: 3,
                audio_offset_ms: Some(420),
                text: "你好世界".into(),
                language_code: Some("zh-CN".into()),
                finished: true,
            },
            TranslatorEvent::OutputTranscription {
                conn_gen: 7,
                turn_gen: 3,
                audio_offset_ms: Some(510),
                text: "Hello world".into(),
                language_code: Some("en-US".into()),
                finished: false,
            },
        ]
    );

    let finish_only = json!({
        "serverContent": {
            "inputTranscription": { "finished": true },
            "outputTranscription": { "text": "", "languageCode": "ja-JP", "finished": true }
        }
    })
    .to_string();
    let events = parse_server_message(&finish_only, 8, 1, 4).expect("parse finish-only marker");
    assert_eq!(
        events,
        vec![
            TranslatorEvent::InputTranscription {
                conn_gen: 8,
                turn_gen: 4,
                audio_offset_ms: None,
                text: String::new(),
                language_code: None,
                finished: true,
            },
            TranslatorEvent::OutputTranscription {
                conn_gen: 8,
                turn_gen: 4,
                audio_offset_ms: None,
                text: String::new(),
                language_code: Some("ja-JP".into()),
                finished: true,
            },
        ]
    );

    let empty = json!({
        "serverContent": {
            "inputTranscription": { "text": "", "languageCode": "  " },
            "outputTranscription": {}
        }
    })
    .to_string();
    assert!(parse_server_message(&empty, 9, 1, 5).unwrap().is_empty());
}

/// [TC-AI-020] [Timeout]
#[tokio::test]
async fn connect_ready_enforces_setup_timeout_during_stalled_ws_upgrade() {
    let listener = TcpListener::bind("127.0.0.1:0").await.unwrap();
    let url = format!("ws://{}/ws", listener.local_addr().unwrap());

    let _stalled_tcp = tokio::spawn(async move {
        let (_stream, _) = listener.accept().await.unwrap();
        tokio::time::sleep(Duration::from_secs(10)).await;
    });

    let cfg = AiClientConfig::local_mock(url, "en", EndpointingMode::AutomaticWithStreamEnd);
    let started = tokio::time::Instant::now();
    let err = AiLiveClient::connect_ready(
        40,
        1,
        Zeroizing::new("k".into()),
        cfg,
        Duration::from_millis(120),
    )
    .await
    .err()
    .expect("stalled WS upgrade must honor setup_timeout");
    assert!(matches!(err, AiError::SetupTimeout));
    assert!(
        started.elapsed() < Duration::from_secs(1),
        "setup_timeout took too long: {:?}",
        started.elapsed()
    );
}

/// [TC-AI-048] Unknown errors and EOF must not authorize a second model.
#[test]
fn initial_backup_typed_failures_allow_only_transient_errors() {
    use std::io::ErrorKind;
    use tokio_tungstenite::tungstenite::Error;
    assert!(AiError::SetupTimeout.allows_initial_backup());
    for kind in [
        ErrorKind::ConnectionRefused,
        ErrorKind::TimedOut,
        ErrorKind::ConnectionReset,
    ] {
        assert!(AiError::WebSocket(Error::Io(kind.into())).allows_initial_backup());
    }
    for error in [
        AiError::WebSocket(Error::Io(ErrorKind::UnexpectedEof.into())),
        AiError::WebSocket(Error::Io(ErrorKind::InvalidData.into())),
        AiError::WebSocket(Error::ConnectionClosed),
        AiError::Closed,
        AiError::OutboundTimeout,
        AiError::InvalidConfig("503".into()),
        AiError::SetupRejected("UNAVAILABLE".into()),
    ] {
        assert!(!error.allows_initial_backup());
    }
}

/// [TC-AI-049] A JSON rejection ends setup even if the peer keeps the socket open.
#[tokio::test]
async fn initial_backup_json_rejections_fail_closed() {
    for (error, allowed) in [
        (json!({"code":401}), false),
        (json!({"code":403,"status":"UNAVAILABLE"}), false),
        (json!({"code":429,"status":"UNAVAILABLE"}), false),
        (json!({"code":503,"status":"RESOURCE_EXHAUSTED"}), false),
        (json!({"status":"UNAUTHENTICATED"}), false),
        (
            json!({"status":"UNKNOWN","message":"503 UNAVAILABLE private-data"}),
            false,
        ),
        (
            json!({"status":"UNAVAILABLE","details":[{"reason":"QUOTA_EXCEEDED"}]}),
            false,
        ),
        (json!({"status":"UNAVAILABLE"}), true),
        (json!({"status":"UNAVAILABLE","code":503}), true),
    ] {
        let listener = TcpListener::bind("127.0.0.1:0").await.expect("bind");
        let cfg = AiClientConfig::local_mock_for_pipeline(
            sonlo_ai::TranslationPipeline::LivePrompt,
            format!("ws://{}", listener.local_addr().expect("addr")),
            "en",
            EndpointingMode::ManualActivity,
        );
        let peer = async {
            let (stream, _) = listener.accept().await.expect("connect");
            let mut ws = tokio_tungstenite::accept_async(stream)
                .await
                .expect("upgrade");
            ws.next().await.expect("setup").expect("frame");
            ws.send(Message::Binary(
                json!({"error":error}).to_string().into_bytes().into(),
            ))
            .await
            .expect("send");
            std::future::pending::<()>().await;
        };
        let result = tokio::select! {
            ()=peer=>unreachable!(),
            r=AiLiveClient::connect_ready(1,1,Zeroizing::new("fixture".into()),cfg,Duration::from_secs(2))=>r,
        };
        let err = result.err().expect("rejection");
        assert!(!matches!(err, AiError::SetupTimeout));
        assert_eq!(err.allows_initial_backup(), allowed);
        assert!(!format!("{err:?}").contains("private-data"));
    }
}

/// [TC-AI-050] Refusals and incomplete HTTP bodies veto transient upgrade statuses.
#[test]
fn backup_http_refusals_override_gateway_status() {
    use tokio_tungstenite::tungstenite::{http::Response, Error};

    for status in 502..=504 {
        for (body, allowed) in [
            ("", true),
            ("Bad Gateway", true),
            (r#"{"error":{"code":503,"status":"UNAVAILABLE"}}"#, true),
            (r#"{"error":{"status":"UNAVAILABLE"}}"#, true),
            (r#"{"error":{"code":504}}"#, true),
            (
                r#"{"error":{"code":400,"status":"INVALID_ARGUMENT","details":[{"reason":"API_KEY_EXPIRED"}]}}"#,
                false,
            ),
            (
                r#"{"error":{"status":"FAILED_PRECONDITION","message":"Billing disabled"}}"#,
                false,
            ),
            (r#"{"error":{"code":404,"status":"NOT_FOUND"}}"#, false),
            (r#"{"error":{"code":500,"status":"INTERNAL"}}"#, false),
            (r#"{"error":{"status":"UNKNOWN"}}"#, false),
            (r#"{"error":{"message":"unclassified"}}"#, false),
            (
                r#"{"error":"access_denied","error_description":"Denied"}"#,
                false,
            ),
            (r#"{"error_description":"Invalid credentials"}"#, false),
            (
                r#"{"title":"Unauthorized","detail":"Invalid API key"}"#,
                false,
            ),
            (r#"{"error":{"status":"UNAVAILABLE","code":400}}"#, false),
            (
                r#"{"error":{"status":"UNAVAILABLE","details":[{"reason":"API_KEY_EXPIRED"}]}}"#,
                false,
            ),
            (
                r#"{"error":{"status":"UNAVAILABLE","errors":[{"status":"UNKNOWN"}]}}"#,
                false,
            ),
            (
                r#"{"error":{"status":"UNAVAILABLE","message":"Billing disabled"}}"#,
                false,
            ),
            ("Access denied", false),
            ("Invalid credentials", false),
            ("Insufficient quota", false),
            (r#"{"error":"#, false),
            (
                r#"{"code":1429,"request":403,"message":"node 4012"}"#,
                false,
            ),
            (r#"{"code":40101,"message":"OAuth token expired"}"#, false),
            (r#"{"code":1001}"#, false),
            (
                r#"{"code":42901,"message":"Credit balance too low"}"#,
                false,
            ),
            (r#"{"status":"UNAVAILABLE","statusCode":401}"#, false),
            (
                r#"{"error":{"status":"UNAVAILABLE"},"upstream_status":429}"#,
                false,
            ),
            (r#"{"code":503,"error_type":"billing_error"}"#, false),
            (r#"{"code":401,"code":503}"#, false),
            (r#"{"error":{"code":429,"code":502}}"#, false),
            (r#"{"status":"UNAVAILABLE","code":null}"#, false),
            (r#"{"code":503,"message":null}"#, false),
            (r#"{"code":503,"details":null}"#, false),
            (r#"{"code":503,"error":null}"#, false),
            (r#"{"code":503,"error":{"code":504}}"#, false),
            (r#"{"error":[503]}"#, false),
            ("[503]", false),
            (r#"{"code":502}"#, true),
            (r#"{"code":503,"details":[],"errors":[]}"#, true),
            (r#"{"code":504}"#, true),
            ("The service is currently unavailable.", true),
            (
                r#"{"error":{"message":"The service is currently unavailable."}}"#,
                true,
            ),
            (r#"{"error":{"code":401,"status":"UNAVAILABLE"}}"#, false),
            (r#"{"code":"403"}"#, false),
            (r#"{"error":{"code":429}}"#, false),
            (r#"{"status":"UNAUTHENTICATED"}"#, false),
            (r#"{"error":{"status":"PERMISSION_DENIED"}}"#, false),
            (r#"{"error":{"status":"RESOURCE_EXHAUSTED"}}"#, false),
            (r#"{"details":[{"reason":"API_KEY_INVALID"}]}"#, false),
            (
                r#"{"error":{"details":[{"reason":"QUOTA_EXCEEDED"}]}}"#,
                false,
            ),
            (
                r#"{"error":{"errors":[{"reason":"userRateLimitExceeded"}]}}"#,
                false,
            ),
            (
                r#"{"message":"API key not valid. Please pass a valid API key."}"#,
                false,
            ),
            ("You exceeded your current quota", false),
            ("Too many requests", false),
            ("Rate limit exceeded", false),
            ("Unauthorized", false),
            ("HTTP 429", false),
            ("Invalid API key", false),
            ("Forbidden", false),
            ("Authentication failed", false),
            ("upstream 1403 timed out", true),
            ("upstream 401 timed out", false),
            ("upstream 403 timed out", false),
            ("upstream 429 timed out", false),
            ("upstream 0401 timed out", false),
            ("upstream OAuth token expired timed out", false),
            ("upstream 1403 credentials timed out", false),
            ("upstream  timed out", false),
        ] {
            let response = Response::builder()
                .status(status)
                .header("content-length", body.len())
                .body(Some(body.as_bytes().to_vec()))
                .unwrap();
            let error = AiError::WebSocket(Error::Http(response));
            assert_eq!(error.allows_initial_backup(), allowed, "{status} {body}");
        }
    }
}

/// [TC-AI-051] Upgrade tails need an exact length and readable identity bytes.
#[test]
fn backup_http_uncertain_bodies_prevent_backup() {
    use tokio_tungstenite::tungstenite::{http::Response, Error};

    for tail in [None, Some(Vec::new()), Some(b"Bad Gateway".to_vec())] {
        let unknown = Response::builder()
            .status(503)
            .header("connection", "close")
            .body(tail.clone())
            .unwrap();
        assert!(!AiError::WebSocket(Error::Http(unknown)).allows_initial_backup());
        let response = Response::builder()
            .status(503)
            .header("content-length", "64")
            .body(tail)
            .unwrap();
        assert!(!AiError::WebSocket(Error::Http(response)).allows_initial_backup());
    }

    let chunked = Response::builder()
        .status(502)
        .header("content-length", 0)
        .header("transfer-encoding", "chunked")
        .body(None)
        .unwrap();
    assert!(!AiError::WebSocket(Error::Http(chunked)).allows_initial_backup());
    for (encoding, body, allowed) in [
        ("identity", b"Bad Gateway".as_slice(), true),
        ("gzip", b"Bad Gateway", false),
        ("identity", b"\xff", false),
    ] {
        let response = Response::builder()
            .status(504)
            .header("content-length", body.len())
            .header("content-encoding", encoding)
            .body(Some(body.to_vec()))
            .unwrap();
        assert_eq!(
            AiError::WebSocket(Error::Http(response)).allows_initial_backup(),
            allowed
        );
    }
}
