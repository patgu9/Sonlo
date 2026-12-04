use std::time::Duration;

use futures_util::{SinkExt, StreamExt};
use serde_json::json;
use tokio::net::TcpListener;
use tokio_tungstenite::tungstenite::Message;
use zeroize::Zeroizing;

use sonlo_ai::candidate::{CandidateAction, CandidateManager};
use sonlo_ai::client::{AiClientConfig, AiLiveClient};
use sonlo_core::traits::{EndpointingMode, TranslatorEvent};

use crate::common::spawn_mock_ws_server;

/// [TC-AI-005] [TR6] [TR22] [P0-2]
#[tokio::test]
async fn go_away_and_candidate_manager_enforce_immediate_prewarm_and_retry_limit() {
    let url = spawn_mock_ws_server(|mut ws, _| async move {
        let _setup = ws.next().await.unwrap().unwrap();
        ws.send(Message::Text(
            json!({"setupComplete": {}}).to_string().into(),
        ))
        .await
        .unwrap();
        ws.send(Message::Text(
            json!({
                "sessionResumptionUpdate": {
                    "newHandle": "handle_v1",
                    "resumable": true
                }
            })
            .to_string()
            .into(),
        ))
        .await
        .unwrap();
        ws.send(Message::Text(
            json!({ "goAway": { "timeLeft": "8s" } }).to_string().into(),
        ))
        .await
        .unwrap();
    })
    .await;

    let cfg = AiClientConfig::local_mock(url, "en", EndpointingMode::AutomaticWithStreamEnd);
    let mut client = AiLiveClient::connect(4, 1, Zeroizing::new("k".into()), cfg)
        .await
        .unwrap();
    let _ = client.recv_event().await.unwrap();

    assert_eq!(
        client.recv_event().await.unwrap(),
        TranslatorEvent::SessionResumptionUpdate {
            conn_gen: 4,
            new_handle: "handle_v1".into(),
            resumable: true,
        }
    );
    assert_eq!(
        client.recv_event().await.unwrap(),
        TranslatorEvent::GoAway {
            conn_gen: 4,
            time_left: Duration::from_secs(8),
        }
    );

    let mut mgr = CandidateManager::new(4, 1);
    let act = mgr.on_go_away(Duration::from_secs(8), Duration::from_secs(500));
    assert!(matches!(
        act,
        Some(CandidateAction::StartPrewarm { lang_ver: 1, .. })
    ));
    assert!(matches!(
        mgr.on_standby_failed(Duration::from_secs(501)),
        Some(CandidateAction::StartPrewarm { .. })
    ));
    assert!(matches!(
        mgr.on_standby_failed(Duration::from_secs(502)),
        Some(CandidateAction::StartPrewarm { .. })
    ));
    assert_eq!(
        mgr.on_standby_failed(Duration::from_secs(503)),
        Some(CandidateAction::PrewarmRetriesExhaustedKeepPrimary)
    );
}

/// [TC-AI-007] [TR10] [P0-6]
#[tokio::test]
async fn half_open_blackhole_detected_by_heartbeat_pong_timeout() {
    let listener = TcpListener::bind("127.0.0.1:0").await.unwrap();
    let url = format!("ws://{}/ws", listener.local_addr().unwrap());

    let _server = tokio::spawn(async move {
        let (stream, _) = listener.accept().await.unwrap();
        let mut ws = tokio_tungstenite::accept_async(stream).await.unwrap();
        let _setup = ws.next().await;
        let _ = ws
            .send(Message::Text(
                json!({"setupComplete": {}}).to_string().into(),
            ))
            .await;
        tokio::time::sleep(Duration::from_secs(10)).await;
    });

    let cfg = AiClientConfig {
        ping_interval: Duration::from_millis(80),
        pong_timeout: Duration::from_millis(120),
        ..AiClientConfig::local_mock(url, "en", EndpointingMode::AutomaticWithStreamEnd)
    };

    let mut client = AiLiveClient::connect(5, 1, Zeroizing::new("k".into()), cfg)
        .await
        .unwrap();
    let _ = client.recv_event().await.unwrap();

    let ev = tokio::time::timeout(Duration::from_secs(2), client.recv_event())
        .await
        .expect("half-open disconnect must fire promptly")
        .expect("disconnected event");
    assert!(
        matches!(ev, TranslatorEvent::Disconnected { conn_gen: 5, .. }),
        "expected Disconnected from Pong timeout, got {ev:?}"
    );
}
