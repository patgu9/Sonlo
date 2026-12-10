//! L1 Integration Tests for `sonlo-ffi`.

use std::sync::{Arc, Condvar, Mutex};
use std::time::{Duration, Instant};

use base64::Engine;
use futures_util::{SinkExt, StreamExt};
use serde_json::{json, Value};
use tokio::net::TcpListener;
use tokio_tungstenite::tungstenite::Message;
use zeroize::Zeroizing;

use sonlo_core::TransportState;
use sonlo_ffi::{
    FfiAppEvent, FfiError, FfiPlatform, FfiPreflightInput, FfiSessionConfig, NativeAppEngine,
    NativeEventSink,
};

struct RecordingSink {
    state: Mutex<Vec<FfiAppEvent>>,
    notify: Condvar,
}

impl RecordingSink {
    fn new() -> Self {
        Self {
            state: Mutex::new(Vec::new()),
            notify: Condvar::new(),
        }
    }

    fn wait_for<F>(&self, timeout: Duration, predicate: F) -> bool
    where
        F: Fn(&[FfiAppEvent]) -> bool,
    {
        let deadline = Instant::now() + timeout;
        let mut guard = self.state.lock().expect("sink mutex");
        loop {
            if predicate(&guard) {
                return true;
            }
            let Some(rem) = deadline.checked_duration_since(Instant::now()) else {
                return false;
            };
            let (next_guard, _) = self.notify.wait_timeout(guard, rem).expect("condvar wait");
            guard = next_guard;
        }
    }

    fn events(&self) -> Vec<FfiAppEvent> {
        self.state.lock().expect("sink mutex").clone()
    }
}

impl NativeEventSink for RecordingSink {
    fn on_event(&self, event: FfiAppEvent) {
        let mut guard = self.state.lock().expect("sink mutex");
        guard.push(event);
        self.notify.notify_all();
    }
}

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
                        if base64::engine::general_purpose::STANDARD
                            .decode(b64)
                            .is_ok()
                        {
                            audio_chunks += 1;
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
                        let _ = ws
                            .send(Message::Text(
                                json!({
                                    "serverContent": {
                                        "inputTranscription": { "text": format!("FFI测试语句 #{audio_chunks}") },
                                        "outputTranscription": { "text": format!("FFI translated #{audio_chunks}") },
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
                    }
                }
            });
        }
    });

    url
}

fn assert_send_sync<T: Send + Sync>() {}

/// [TC-FFI-001] [FFI Boundary] [Preflight & Devices]
#[test]
fn ffi_engine_evaluate_preflight_reports_missing_system_and_model_checks() {
    assert_send_sync::<NativeAppEngine>();

    let engine = NativeAppEngine::new().expect("create NativeAppEngine");
    let expected_platform = if cfg!(target_os = "macos") {
        FfiPlatform::MacOs
    } else if cfg!(target_os = "windows") {
        FfiPlatform::Windows
    } else {
        FfiPlatform::Other
    };
    assert_eq!(engine.current_platform(), expected_platform);

    let devices = engine.inspect_devices().expect("inspect_devices succeeds");
    assert_eq!(devices.platform, expected_platform);

    let report = engine
        .evaluate_preflight(&FfiPreflightInput {
            has_api_key: false,
            target_lang: Some("xx-invalid".into()),
            mic_permission_granted: false,
            input_monitoring_ready: false,
            hotkey_bound: false,
        })
        .expect("evaluate_preflight succeeds");
    assert!(!report.is_ready);
    assert!(
        report.model_missing.len() >= 2,
        "expected missing API key and unsupported language: {report:?}"
    );
    assert!(
        report.system_missing.len() >= 3,
        "expected missing mic permission, input monitoring, and hotkey: {report:?}"
    );
}

/// [TC-FFI-002] [FFI Boundary] [Session Lifecycle]
#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn ffi_engine_session_lifecycle_ptt_screen_lock_and_stop_delivers_events() {
    let url = spawn_mock_ws_server().await;
    let engine = NativeAppEngine::new().expect("create NativeAppEngine");
    assert_eq!(engine.ptt_down(), Err(FfiError::NotRunning));

    let sink = Arc::new(RecordingSink::new());
    let cfg = FfiSessionConfig {
        provider: "custom".into(),
        model: Some("mock-live-model".into()),
        endpoint_url: Some(url),
        target_lang: "en".into(),
        source_lang: Some("zh-CN".into()),
        input_device: None,
        aec_mode: "auto".into(),
        monitor_speakers: false,
        mock_local: true,
    };

    engine
        .start_session(
            cfg.clone(),
            Zeroizing::new("mock-local-key".into()),
            Arc::clone(&sink) as Arc<dyn NativeEventSink>,
        )
        .expect("start_session succeeds");

    // Starting a second session concurrently must be rejected.
    assert_eq!(
        engine.start_session(
            cfg,
            Zeroizing::new("mock-local-key".into()),
            Arc::clone(&sink) as Arc<dyn NativeEventSink>,
        ),
        Err(FfiError::AlreadyRunning)
    );

    assert!(
        sink.wait_for(Duration::from_secs(5), |evs| {
            evs.iter()
                .any(|e| matches!(e, FfiAppEvent::SessionReady { .. }))
        }),
        "timed out waiting for FfiAppEvent::SessionReady"
    );

    // 1. Trigger PTT Down -> ScreenLock mid-speech -> ScreenLockReleased
    engine.ptt_down().expect("ptt_down before lock");
    tokio::time::sleep(Duration::from_millis(200)).await;
    engine.on_screen_lock().expect("on_screen_lock");
    assert!(
        sink.wait_for(Duration::from_secs(5), |evs| {
            evs.iter()
                .any(|e| matches!(e, FfiAppEvent::ScreenLockReleased { .. }))
        }),
        "timed out waiting for ScreenLockReleased"
    );

    // 2. Switch target language to ja
    engine
        .set_target_language("ja")
        .expect("set_target_language");
    assert!(
        sink.wait_for(Duration::from_secs(5), |evs| {
            evs.iter().any(|e| {
                matches!(
                    e,
                    FfiAppEvent::LanguageChanged {
                        target_lang,
                        ready: true
                    } if target_lang == "ja"
                )
            })
        }),
        "timed out waiting for LanguageChanged(ja, ready=true)"
    );

    // 3. Complete a real PTT turn after lock + language switch
    engine.ptt_down().expect("ptt_down after lock");
    tokio::time::sleep(Duration::from_millis(450)).await;
    engine.ptt_up().expect("ptt_up after lock");
    assert!(
        sink.wait_for(Duration::from_secs(8), |evs| {
            evs.iter().any(|e| {
                matches!(
                    e,
                    FfiAppEvent::TurnCompleted {
                        turns_completed: 1,
                        ..
                    }
                )
            })
        }),
        "timed out waiting for TurnCompleted"
    );

    let snap = engine.state_snapshot();
    assert!(snap.is_running);
    assert_eq!(snap.target_lang, "ja");
    assert_eq!(snap.turns_completed, 1);

    // 4. Stop cleanly and verify SessionStopped
    engine.stop_session().expect("stop_session succeeds");
    assert!(
        sink.wait_for(Duration::from_secs(5), |evs| {
            evs.iter()
                .any(|e| matches!(e, FfiAppEvent::SessionStopped { turns_completed: 1 }))
        }),
        "timed out waiting for SessionStopped"
    );

    let stopped = engine.state_snapshot();
    assert!(!stopped.is_running);
    assert_eq!(stopped.state, TransportState::Disconnected);
    assert!(sink
        .events()
        .iter()
        .any(|e| matches!(e, FfiAppEvent::TranscriptUpdate { .. })));
}

/// [TC-FFI-003] [FFI Boundary] [Privacy Redaction]
#[test]
fn ffi_app_event_debug_formatting_redacts_transcript_text() {
    let ev = FfiAppEvent::TranscriptUpdate {
        turn_gen: 1,
        is_input: true,
        text: "confidential-private-speech-content".into(),
        language_code: Some("zh-CN".into()),
        finished: true,
    };
    let rendered = format!("{ev:?}");
    assert!(
        !rendered.contains("confidential-private-speech-content"),
        "FfiAppEvent Debug leaked transcript text: {rendered}"
    );
    assert!(
        rendered.contains("<redacted"),
        "FfiAppEvent Debug should explicitly indicate redaction: {rendered}"
    );
}
