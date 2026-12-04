use futures_util::{SinkExt, StreamExt};
use serde_json::json;
use tokio_tungstenite::tungstenite::Message;
use zeroize::Zeroizing;

use sonlo_ai::client::{AiClientConfig, AiLiveClient};
use sonlo_core::traits::EndpointingMode;

use crate::common::spawn_mock_ws_server;

/// [TC-AI-004] [TR1] [P0-3]
#[tokio::test]
async fn usage_metadata_tracks_per_modality_tokens_and_deduplicates_reports() {
    let url = spawn_mock_ws_server(|mut ws, _| async move {
        let _setup = ws.next().await.unwrap().unwrap();
        ws.send(Message::Text(
            json!({"setupComplete": {}}).to_string().into(),
        ))
        .await
        .unwrap();

        let report = json!({
            "usageMetadata": {
                "totalTokenCount": 770,
                "promptTokensDetails": [
                    {"modality": "AUDIO", "tokenCount": 500},
                    {"modality": "TEXT", "tokenCount": 20}
                ],
                "responseTokensDetails": [
                    {"modality": "AUDIO", "tokenCount": 250}
                ]
            }
        })
        .to_string();
        ws.send(Message::Text(report.clone().into())).await.unwrap();
        ws.send(Message::Text(report.into())).await.unwrap();
    })
    .await;

    let cfg = AiClientConfig::local_mock(url, "en", EndpointingMode::AutomaticWithStreamEnd);
    let mut client = AiLiveClient::connect(3, 1, Zeroizing::new("k".into()), cfg)
        .await
        .unwrap();
    let _ = client.recv_event().await.unwrap();
    let _ = client.recv_event().await.unwrap();
    let _ = client.recv_event().await.unwrap();

    let m = client.usage_metrics();
    assert_eq!(m.prompt_audio_tokens, 500);
    assert_eq!(m.prompt_text_tokens, 20);
    assert_eq!(m.response_audio_tokens, 250);
    assert_eq!(m.usage_reports_received, 2);
    assert_eq!(m.duplicate_reports_ignored, 1);
}
