use std::time::Duration;

use base64::Engine;
use futures_util::{SinkExt, StreamExt};
use serde_json::{json, Value};
use tokio_tungstenite::tungstenite::Message;
use zeroize::Zeroizing;

use sonlo_ai::client::{AiClientConfig, AiLiveClient};
use sonlo_core::traits::{EndpointingMode, RealtimeTranslator, TranslatorEvent};

use crate::common::spawn_mock_ws_server;

/// [TC-AI-002] [TR2] [TR20]
#[tokio::test]
async fn auto_stream_end_and_stale_turn_invalidation_blocks_late_packets() {
    let url = spawn_mock_ws_server(|mut ws, _| async move {
        let _setup = ws.next().await.unwrap().unwrap();
        ws.send(Message::Text(json!({"setupComplete": {}}).to_string().into()))
            .await
            .unwrap();

        let _audio = ws.next().await.unwrap().unwrap();
        let m_end: Value =
            serde_json::from_str(ws.next().await.unwrap().unwrap().to_text().unwrap()).unwrap();
        assert_eq!(m_end["realtimeInput"]["audioStreamEnd"], true);

        tokio::time::sleep(Duration::from_millis(40)).await;
        let b64 = base64::engine::general_purpose::STANDARD.encode(1234_i16.to_le_bytes());
        ws.send(Message::Text(
            json!({
                "serverContent": {
                    "modelTurn": {
                        "parts": [{ "inlineData": { "mimeType": "audio/pcm;rate=24000", "data": b64 } }]
                    },
                    "turnComplete": true
                }
            })
            .to_string()
            .into(),
        ))
        .await
        .unwrap();

        ws.send(Message::Text(
            json!({
                "usageMetadata": {
                    "totalTokenCount": 500,
                    "promptTokensDetails": [{"modality": "AUDIO", "tokenCount": 250}],
                    "responseTokensDetails": [{"modality": "AUDIO", "tokenCount": 250}]
                }
            })
            .to_string()
            .into(),
        ))
        .await
        .unwrap();
    })
    .await;

    let cfg = AiClientConfig::local_mock(url, "en", EndpointingMode::AutomaticWithStreamEnd);
    let mut client = AiLiveClient::connect(2, 1, Zeroizing::new("k".into()), cfg)
        .await
        .unwrap();
    let _ = client.recv_event().await.unwrap();

    client.start_turn(1).await.unwrap();
    client.send_pcm16_chunk(1, &[100_i16; 1600]).await.unwrap();
    client.end_turn(1).await.unwrap();

    // TR20 Step 1: invalidate turn 1 before late packets arrive
    client.invalidate_turn(2, 1);

    let ev = client.recv_event().await.unwrap();
    assert!(
        matches!(
            ev,
            TranslatorEvent::UsageMetadata {
                total_tokens: 500,
                ..
            }
        ),
        "expected stale turn 1 audio/turnComplete to be dropped, got {ev:?}"
    );
}

/// [TC-AI-021] [TR20]
#[tokio::test]
async fn stale_start_turn_and_out_of_order_chunks_do_not_regress_turn_gen() {
    let url = spawn_mock_ws_server(|mut ws, _| async move {
        let _setup = ws.next().await.unwrap().unwrap();
        ws.send(Message::Text(
            json!({"setupComplete": {}}).to_string().into(),
        ))
        .await
        .unwrap();

        // Expect ONLY one activityStart (for turn 2) and one audio chunk (for turn 2),
        // followed by activityEnd (for turn 2). Stale turn 1 calls must not be sent.
        let m1: Value =
            serde_json::from_str(ws.next().await.unwrap().unwrap().to_text().unwrap()).unwrap();
        assert!(m1["realtimeInput"].get("activityStart").is_some());

        let m2: Value =
            serde_json::from_str(ws.next().await.unwrap().unwrap().to_text().unwrap()).unwrap();
        assert!(m2["realtimeInput"].get("audio").is_some());

        let m3: Value =
            serde_json::from_str(ws.next().await.unwrap().unwrap().to_text().unwrap()).unwrap();
        assert!(m3["realtimeInput"].get("activityEnd").is_some());

        ws.send(Message::Text(
            json!({
                "serverContent": {
                    "outputTranscription": { "text": "Turn 2 reply", "finished": true },
                    "turnComplete": true
                }
            })
            .to_string()
            .into(),
        ))
        .await
        .unwrap();
        tokio::time::sleep(Duration::from_millis(40)).await;
    })
    .await;

    let cfg = AiClientConfig::local_mock(url, "en", EndpointingMode::ManualActivity);
    let mut client = AiLiveClient::connect(21, 1, Zeroizing::new("k".into()), cfg)
        .await
        .unwrap();
    let _ = client.recv_event().await.unwrap();

    // Invalidate turn 1, start turn 2, then attempt late turn 1 start/audio/end.
    client.invalidate_turn(21, 1);
    client.start_turn(2).await.unwrap();
    client.start_turn(1).await.unwrap();
    client.send_pcm16_chunk(1, &[50_i16; 320]).await.unwrap();
    client.send_pcm16_chunk(2, &[75_i16; 320]).await.unwrap();
    client.end_turn(1).await.unwrap();
    client.end_turn(2).await.unwrap();

    let ev = client.recv_event().await.unwrap();
    match ev {
        TranslatorEvent::OutputTranscription {
            conn_gen,
            turn_gen,
            text,
            ..
        } => {
            assert_eq!((conn_gen, turn_gen), (21, 2));
            assert_eq!(text, "Turn 2 reply");
        }
        other => panic!("expected turn 2 OutputTranscription, got {other:?}"),
    }
}
