use std::time::Duration;

use futures_util::{SinkExt, StreamExt};
use serde_json::json;
use tokio::net::TcpListener;
use tokio_tungstenite::tungstenite::Message;
use zeroize::Zeroizing;

use sonlo_ai::candidate::{CandidateAction, CandidateManager};
use sonlo_ai::client::{AiClientConfig, AiLiveClient};
use sonlo_core::traits::{EndpointingMode, RealtimeTranslator, TranslatorEvent};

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

/// [TC-AI-018] [TR10] [P0-6]
#[tokio::test]
async fn half_open_watchdog_fires_under_saturated_outbound_audio_traffic() {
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
        // Stop reading completely (simulating blackhole with backpressure on client outbound queue).
        tokio::time::sleep(Duration::from_secs(10)).await;
    });

    let cfg = AiClientConfig {
        ping_interval: Duration::from_millis(60),
        pong_timeout: Duration::from_millis(120),
        ..AiClientConfig::local_mock(url, "en", EndpointingMode::AutomaticWithStreamEnd)
    };

    let mut client = AiLiveClient::connect(6, 1, Zeroizing::new("k".into()), cfg)
        .await
        .unwrap();
    let _ = client.recv_event().await.unwrap();

    // Flood outbound queue with large chunks while simultaneously awaiting disconnect.
    let mut rx = client.take_event_receiver().expect("event receiver");
    let flood = tokio::spawn(async move {
        let big_pcm = vec![123_i16; 16_000];
        for _ in 0..400 {
            if client.send_pcm16_chunk(1, &big_pcm).await.is_err() {
                break;
            }
        }
    });

    let ev = tokio::time::timeout(Duration::from_secs(2), rx.recv())
        .await
        .expect("half-open disconnect must fire even under outbound saturation")
        .expect("disconnected event");
    assert!(
        matches!(ev, TranslatorEvent::Disconnected { conn_gen: 6, .. }),
        "expected Disconnected from Pong timeout, got {ev:?}"
    );
    let _ = tokio::time::timeout(Duration::from_secs(3), flood).await;
}

/// [TC-AI-019] [Lifecycle]
#[tokio::test]
async fn dropping_client_or_event_receiver_closes_remote_websocket_promptly() {
    // 1. Dropping AiLiveClient closes remote WebSocket promptly
    let (notify_drop, wait_drop) = tokio::sync::oneshot::channel::<()>();
    let url1 = spawn_mock_ws_server(move |mut ws, _| async move {
        let _setup = ws.next().await;
        let _ = ws
            .send(Message::Text(
                json!({"setupComplete": {}}).to_string().into(),
            ))
            .await;
        while let Some(frame) = ws.next().await {
            if matches!(frame, Ok(Message::Close(_)) | Err(_)) {
                break;
            }
        }
        let _ = notify_drop.send(());
    })
    .await;

    let cfg1 = AiClientConfig::local_mock(url1, "en", EndpointingMode::AutomaticWithStreamEnd);
    let mut client1 = AiLiveClient::connect(30, 1, Zeroizing::new("k".into()), cfg1)
        .await
        .unwrap();
    let _ = client1.recv_event().await.unwrap();
    drop(client1);

    tokio::time::timeout(Duration::from_secs(1), wait_drop)
        .await
        .expect("dropping AiLiveClient must close remote websocket promptly")
        .expect("server observed close");

    // 2. Dropping taken event receiver closes remote WebSocket promptly even while client lives
    let (notify_rx_drop, wait_rx_drop) = tokio::sync::oneshot::channel::<()>();
    let url2 = spawn_mock_ws_server(move |mut ws, _| async move {
        let _setup = ws.next().await;
        let _ = ws
            .send(Message::Text(
                json!({"setupComplete": {}}).to_string().into(),
            ))
            .await;
        while let Some(frame) = ws.next().await {
            if matches!(frame, Ok(Message::Close(_)) | Err(_)) {
                break;
            }
        }
        let _ = notify_rx_drop.send(());
    })
    .await;

    let cfg2 = AiClientConfig::local_mock(url2, "en", EndpointingMode::AutomaticWithStreamEnd);
    let mut client2 = AiLiveClient::connect(31, 1, Zeroizing::new("k".into()), cfg2)
        .await
        .unwrap();
    let _ = client2.recv_event().await.unwrap();
    let rx2 = client2.take_event_receiver().expect("take receiver");
    drop(rx2);

    tokio::time::timeout(Duration::from_secs(1), wait_rx_drop)
        .await
        .expect("dropping event receiver must close remote websocket promptly")
        .expect("server observed close");

    // 3. Explicit close_connection closes remote WebSocket promptly
    let (notify_close, wait_close) = tokio::sync::oneshot::channel::<()>();
    let url3 = spawn_mock_ws_server(move |mut ws, _| async move {
        let _setup = ws.next().await;
        let _ = ws
            .send(Message::Text(
                json!({"setupComplete": {}}).to_string().into(),
            ))
            .await;
        while let Some(frame) = ws.next().await {
            if matches!(frame, Ok(Message::Close(_)) | Err(_)) {
                break;
            }
        }
        let _ = notify_close.send(());
    })
    .await;

    let cfg3 = AiClientConfig::local_mock(url3, "en", EndpointingMode::AutomaticWithStreamEnd);
    let mut client3 = AiLiveClient::connect(32, 1, Zeroizing::new("k".into()), cfg3)
        .await
        .unwrap();
    let _ = client3.recv_event().await.unwrap();
    client3.close_connection(32);

    tokio::time::timeout(Duration::from_secs(1), wait_close)
        .await
        .expect("close_connection must close remote websocket promptly")
        .expect("server observed close");
    drop(client2);
    drop(client3);
}
