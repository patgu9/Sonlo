use super::{PttInputMode, SessionCommand, SessionConfig, SessionInputSource};
use base64::Engine;
use futures_util::{SinkExt, StreamExt};
use serde_json::{json, Value};
use sonlo_ai::{AiProviderKind, TranslationPipeline};
use sonlo_audio::capture::AecConfig;
use tokio::net::TcpListener;
use tokio::sync::mpsc;
use tokio_tungstenite::tungstenite::Message;
use zeroize::Zeroizing;

pub(super) async fn spawn_controlled_server(
    driver: Option<mpsc::Sender<SessionCommand>>,
    complete: bool,
    audio: bool,
    close_on_finish: Option<std::sync::Arc<tokio::sync::Notify>>,
    japanese_setup: Option<std::sync::Arc<tokio::sync::Notify>>,
) -> String {
    let listener = TcpListener::bind("127.0.0.1:0")
        .await
        .expect("bind loopback mock server");
    let addr = listener.local_addr().expect("mock local_addr");
    let url = format!("ws://{addr}/ws");

    tokio::spawn(async move {
        while let Ok((stream, _)) = listener.accept().await {
            let driver = driver.clone();
            let close_on_finish = close_on_finish.clone();
            let japanese_setup = japanese_setup.clone();
            tokio::spawn(async move {
                let Ok(mut ws) = tokio_tungstenite::accept_async(stream).await else {
                    return;
                };
                let Some(Ok(Message::Text(setup))) = ws.next().await else {
                    return;
                };
                let japanese = if let Some(gate) = japanese_setup.as_ref() {
                    let payload: Value = serde_json::from_str(&setup).expect("setup");
                    let translation = &payload["setup"]["generationConfig"]["translationConfig"];
                    if translation["targetLanguageCode"] == "ja" {
                        gate.notified().await;
                        true
                    } else {
                        false
                    }
                } else {
                    false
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
                            if audio_chunks == 5 {
                                if let Some(tx) = &driver {
                                    tx.try_send(SessionCommand::PttUp)
                                        .expect("release synthetic speech");
                                }
                            }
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
                        assert!(japanese_setup.is_none() || japanese);
                        if !audio {
                            ws.send(Message::Text(
                                json!({"serverContent":{"turnComplete":true}})
                                    .to_string()
                                    .into(),
                            ))
                            .await
                            .expect("empty turn");
                            continue;
                        }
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
                                        "turnComplete": complete
                                    }
                                })
                                .to_string()
                                .into(),
                            ))
                            .await;

                        if let Some(started) = &close_on_finish {
                            started.notified().await;
                            ws.close(None).await.expect("normal close");
                            return;
                        }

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

pub(super) fn mock_session_config(
    endpoint_url: String,
    auto_exit_after_turns: Option<usize>,
) -> SessionConfig {
    SessionConfig {
        backup_pipeline: None,
        offline_voice_policy: sonlo_core::OfflineVoicePolicy::Mute,
        provider: AiProviderKind::CustomLiveWs,
        voice_name: None,
        pipeline: TranslationPipeline::LiveTranslate,
        system_prompt: None,
        terms_prompt: None,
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
