//! Local mock Sonlo AI live WebSocket servers for offline Phase 0 probe verification
//! (`--mock-local` mode in `p0-1`, `p0-2`, `p0-3`, `p0-6`).

use std::sync::atomic::{AtomicUsize, Ordering};
use std::sync::Arc;
use std::time::Duration;

use base64::Engine;
use futures_util::{SinkExt, StreamExt};
use serde_json::{json, Value};
use tokio::net::TcpListener;
use tokio_tungstenite::tungstenite::Message;

#[derive(Debug, Clone, Copy)]
pub enum MockBehavior {
    NormalEchoAndTranscribe,
    GoAwayOnFirstConnection,
    UsageBaselineAccounting,
    HalfOpenBlackholeAfterSetup,
}

/// Spawns a local multi-connection mock WebSocket server and returns its `ws://127.0.0.1:<port>/ws` URL.
pub async fn spawn_local_mock(behavior: MockBehavior) -> anyhow::Result<String> {
    let listener = TcpListener::bind("127.0.0.1:0").await?;
    let addr = listener.local_addr()?;
    let url = format!("ws://{addr}/ws");
    let conn_counter = Arc::new(AtomicUsize::new(0));

    tokio::spawn(async move {
        while let Ok((stream, _)) = listener.accept().await {
            let idx = conn_counter.fetch_add(1, Ordering::SeqCst) + 1;
            tokio::spawn(async move {
                let Ok(mut ws) = tokio_tungstenite::accept_async(stream).await else {
                    return;
                };
                // Expect initial setup message
                let Some(Ok(Message::Text(_setup_txt))) = ws.next().await else {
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

                match behavior {
                    MockBehavior::HalfOpenBlackholeAfterSetup => {
                        // Hold TCP socket open without reading or responding to Pings!
                        tokio::time::sleep(Duration::from_secs(30)).await;
                    }
                    MockBehavior::GoAwayOnFirstConnection => {
                        if idx == 1 {
                            let _ = ws
                                .send(Message::Text(
                                    json!({
                                        "sessionResumptionUpdate": {
                                            "newHandle": "mock_handle_1",
                                            "resumable": true
                                        }
                                    })
                                    .to_string()
                                    .into(),
                                ))
                                .await;
                            let _ = ws
                                .send(Message::Text(
                                    json!({ "goAway": { "timeLeft": "6s" } }).to_string().into(),
                                ))
                                .await;
                        }
                        serve_turn_loop(&mut ws).await;
                    }
                    MockBehavior::NormalEchoAndTranscribe
                    | MockBehavior::UsageBaselineAccounting => {
                        serve_turn_loop(&mut ws).await;
                    }
                }
            });
        }
    });

    Ok(url)
}

async fn serve_turn_loop(ws: &mut tokio_tungstenite::WebSocketStream<tokio::net::TcpStream>) {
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

        if let Some(audio) = ri.get("audio") {
            if let Some(b64) = audio.get("data").and_then(Value::as_str) {
                if let Ok(bytes) = base64::engine::general_purpose::STANDARD.decode(b64) {
                    audio_chunks += 1;
                    // 16kHz PCM16 = 32 bytes/ms -> 25 tokens/sec = 0.025 tokens/ms
                    let ms = (bytes.len() as u64) / 32;
                    total_prompt_audio_tokens += ((ms * 25) / 1000).max(1);
                }
            }
        }

        let is_turn_end = ri.get("activityEnd").is_some()
            || ri
                .get("audioStreamEnd")
                .and_then(Value::as_bool)
                .unwrap_or(false);

        if is_turn_end {
            // Synthesize a short 24kHz PCM16 tone (~100ms = 2400 samples)
            let samples: Vec<u8> = (0..2400)
                .flat_map(|i| {
                    let s = ((i as f32 * 0.08).sin() * 8000.0) as i16;
                    s.to_le_bytes()
                })
                .collect();
            let b64 = base64::engine::general_purpose::STANDARD.encode(samples);
            total_resp_audio_tokens += 25; // ~1s equivalent mock response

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
}
