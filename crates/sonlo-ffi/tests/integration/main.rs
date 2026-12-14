use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{Arc, Condvar, Mutex, Weak};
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

/// [TC-FFI-001]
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

/// [TC-FFI-002]
#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn ffi_engine_session_lifecycle_ptt_screen_lock_and_stop_delivers_events() {
    let url = spawn_mock_ws_server().await;
    let engine = NativeAppEngine::new().expect("create NativeAppEngine");
    assert_eq!(engine.ptt_down(), Err(FfiError::NotRunning));

    let sink = Arc::new(RecordingSink::new());
    let cfg = FfiSessionConfig {
        voice_name: None,
        pipeline: None,
        system_prompt: None,
        terms_prompt: None,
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

/// [TC-FFI-003]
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

async fn spawn_rejecting_ws_server() -> String {
    let listener = TcpListener::bind("127.0.0.1:0")
        .await
        .expect("bind rejecting loopback server");
    let addr = listener.local_addr().expect("rejecting local_addr");
    let url = format!("ws://{addr}/ws");

    tokio::spawn(async move {
        while let Ok((stream, _)) = listener.accept().await {
            drop(stream);
        }
    });

    url
}

fn mock_ffi_config(url: String) -> FfiSessionConfig {
    FfiSessionConfig {
        voice_name: None,
        pipeline: None,
        system_prompt: None,
        terms_prompt: None,
        provider: "custom".into(),
        model: Some("mock-live-model".into()),
        endpoint_url: Some(url),
        target_lang: "en".into(),
        source_lang: Some("zh-CN".into()),
        input_device: None,
        aec_mode: "auto".into(),
        monitor_speakers: false,
        mock_local: true,
    }
}

async fn capture_ffi_setup(options: Value) -> Value {
    let listener = TcpListener::bind("127.0.0.1:0").await.expect("listen");
    let url = format!("ws://{}/ws", listener.local_addr().expect("address"));
    let mut raw = json!({
        "provider":"custom", "endpoint_url":url, "target_lang":"en",
        "aec_mode":"auto", "mock_local":true, "monitor_speakers":false
    });
    for (name, value) in options.as_object().expect("options") {
        raw[name] = value.clone();
    }
    let engine = NativeAppEngine::new().expect("engine");
    let sink = Arc::new(RecordingSink::new());
    engine
        .start_session(
            serde_json::from_value(raw).expect("session config"),
            Zeroizing::new("mock".into()),
            sink.clone(),
        )
        .expect("start");
    let (_ws, setup) = accept_ffi_setup(&listener).await;
    assert!(sink.wait_for(Duration::from_secs(5), |events| events
        .iter()
        .any(|ev| matches!(ev, FfiAppEvent::SessionReady { .. }))));
    engine.stop_session().expect("stop");
    setup
}

async fn accept_ffi_setup(
    listener: &TcpListener,
) -> (
    tokio_tungstenite::WebSocketStream<tokio::net::TcpStream>,
    Value,
) {
    let (stream, _) = tokio::time::timeout(Duration::from_secs(5), listener.accept())
        .await
        .expect("connection deadline")
        .expect("connect");
    let mut ws = tokio_tungstenite::accept_async(stream)
        .await
        .expect("upgrade");
    let frame = ws.next().await.expect("frame").expect("setup");
    let payload: Value = serde_json::from_str(frame.to_text().expect("text")).expect("json");
    ws.send(Message::Text(
        json!({"setupComplete":{}}).to_string().into(),
    ))
    .await
    .expect("ready");
    (ws, payload["setup"].clone())
}

/// [TC-FFI-010] Native language changes render the original custom prompt on a fresh socket.
#[tokio::test]
async fn ffi_live_prompt_language_change_retains_terms_on_wire() {
    let listener = TcpListener::bind("127.0.0.1:0").await.expect("listen");
    let config = serde_json::from_value(json!({
        "provider":"custom", "endpoint_url":format!("ws://{}/ws", listener.local_addr().expect("address")),
        "pipeline":"live-prompt", "target_lang":"EN", "system_prompt":"Into {{to}}. {{terms_prompt}}",
        "terms_prompt":"Keep Sonlo", "aec_mode":"auto", "mock_local":true, "monitor_speakers":false
    })).expect("config");
    let engine = NativeAppEngine::new().expect("engine");
    let sink = Arc::new(RecordingSink::new());
    engine
        .start_session(config, Zeroizing::new("mock".into()), sink.clone())
        .expect("start");
    let (_first_ws, first) = accept_ffi_setup(&listener).await;
    assert!(
        sink.wait_for(Duration::from_secs(5), |events| events.iter().any(
            |ev| matches!(ev, FfiAppEvent::SessionReady { target_lang, .. } if target_lang == "en")
        ))
    );
    engine.set_target_language("ja").expect("switch");
    let (_second_ws, second) = accept_ffi_setup(&listener).await;
    assert!(sink.wait_for(Duration::from_secs(5), |events| events.iter().any(
        |ev| matches!(ev, FfiAppEvent::LanguageChanged { target_lang, ready: true } if target_lang == "ja")
    )));
    engine.stop_session().expect("stop");
    assert_eq!(
        first["systemInstruction"]["parts"][0]["text"],
        "Into English (en). Keep Sonlo"
    );
    assert_eq!(
        second["systemInstruction"]["parts"][0]["text"],
        "Into Japanese (ja). Keep Sonlo"
    );
}

/// [TC-FFI-011] Native launch diagnostics reveal only whether a prompt was configured.
#[test]
fn ffi_live_prompt_debug_redacts_terms_and_template() {
    let mut config = mock_ffi_config("ws://localhost".into());
    config.endpoint_url = None;
    assert!(!format!("{config:?}").contains("<redacted>"));
    config.system_prompt = Some("private-template".into());
    config.terms_prompt = Some("private-terms".into());
    let debug = format!("{config:?}");
    assert!(debug.contains("terms_prompt: Some(\"<redacted>\")"));
    assert!(!debug.contains("private-"));
}

/// [TC-FFI-007] Missing or blank pipeline names select the interpreter.
#[tokio::test]
async fn ffi_pipeline_missing_or_blank_defaults_to_live_prompt() {
    for options in [json!({}), json!({"pipeline":"  ", "model":"  "})] {
        let setup = capture_ffi_setup(options).await;
        assert_eq!(setup["model"], "models/gemini-4-live");
        assert_eq!(
            setup["generationConfig"],
            json!({"responseModalities":["AUDIO"]})
        );
        assert!(setup["systemInstruction"]["parts"][0]["text"]
            .as_str()
            .is_some_and(|s| s.contains("English (en)")));
    }
}

/// [TC-FFI-008] Native callers can select the translation model or supply a custom prompt.
#[tokio::test]
async fn ffi_pipeline_explicit_options_reach_wire_setup() {
    let translate = capture_ffi_setup(json!({"pipeline":"live-translate","model":""})).await;
    assert_eq!(translate["model"], "models/gemini-4-live-translate");
    assert_eq!(
        translate["generationConfig"]["translationConfig"],
        json!({"targetLanguageCode":"en","echoTargetLanguage":true})
    );
    assert!(translate.get("realtimeInputConfig").is_none());
    assert!(translate.get("systemInstruction").is_none());
    let prompt = capture_ffi_setup(json!({"pipeline":"live-prompt","model":"custom-model","system_prompt":" Interpret literally. "})).await;
    assert_eq!(prompt["model"], "custom-model");
    assert_eq!(
        prompt["systemInstruction"]["parts"][0]["text"],
        "Interpret literally."
    );
}

/// [TC-FFI-019] Both model paths forward an explicit voice to the socket.
#[tokio::test]
async fn ffi_voice_selection_reaches_both_setups() {
    for pipeline in ["live-prompt", "live-translate"] {
        let mut expected = capture_ffi_setup(json!({"pipeline":pipeline})).await;
        let generation = &mut expected["generationConfig"];
        assert!(generation.get("speechConfig").is_none());
        generation["speechConfig"] =
            json!({"voiceConfig":{"prebuiltVoiceConfig":{"voiceName":"Novel"}}});
        let actual = capture_ffi_setup(json!({"pipeline":pipeline,"voice_name":"Novel"})).await;
        assert_eq!(actual, expected);
    }
}

/// [TC-FFI-020] Invalid voice names are rejected before creating a session.
#[test]
fn ffi_voice_invalid_selection_returns_invalid_config() {
    let engine = NativeAppEngine::new().expect("engine");
    for invalid in ["custom/token", "en-US-Kore", "", "kore"] {
        let mut config = mock_ffi_config("ws://127.0.0.1:1/ws".into());
        config.voice_name = Some(invalid.into());
        let result = engine.start_session(
            config,
            Zeroizing::new("mock".into()),
            Arc::new(RecordingSink::new()),
        );
        assert!(matches!(result, Err(FfiError::InvalidConfig(_))));
    }
}

/// [TC-FFI-009] Reject invalid pipeline names before starting a session thread.
#[test]
fn ffi_pipeline_invalid_name_returns_invalid_config() {
    let engine = NativeAppEngine::new().expect("engine");
    let mut config = mock_ffi_config("ws://127.0.0.1:1/ws".into());
    config.pipeline = Some("not-a-pipeline".into());
    let result = engine.start_session(
        config,
        Zeroizing::new("mock".into()),
        Arc::new(RecordingSink::new()),
    );
    assert!(matches!(result, Err(FfiError::InvalidConfig(_))));
}

struct RestartOnErrorStopSink {
    engine: Weak<NativeAppEngine>,
    restart_cfg: FfiSessionConfig,
    restart_sink: Arc<RecordingSink>,
    recording: Arc<RecordingSink>,
    restarted: AtomicBool,
    restart_result: Mutex<Option<Result<(), FfiError>>>,
    snapshot_on_stop: Mutex<Option<sonlo_ffi::FfiStateSnapshot>>,
}

impl NativeEventSink for RestartOnErrorStopSink {
    fn on_event(&self, event: FfiAppEvent) {
        let is_stopped = matches!(event, FfiAppEvent::SessionStopped { .. });
        if is_stopped && !self.restarted.swap(true, Ordering::AcqRel) {
            if let Some(engine) = self.engine.upgrade() {
                let snap = engine.state_snapshot();
                *self.snapshot_on_stop.lock().expect("snapshot_on_stop lock") = Some(snap);
                let res = engine.start_session(
                    self.restart_cfg.clone(),
                    Zeroizing::new("mock-local-key".into()),
                    Arc::clone(&self.restart_sink) as Arc<dyn NativeEventSink>,
                );
                *self.restart_result.lock().expect("restart_result lock") = Some(res);
            }
        }
        self.recording.on_event(event);
    }
}

struct ReentrantStopSink {
    engine: Weak<NativeAppEngine>,
    recording: Arc<RecordingSink>,
    triggered: AtomicBool,
    stop_result: Mutex<Option<Result<(), FfiError>>>,
}

impl NativeEventSink for ReentrantStopSink {
    fn on_event(&self, event: FfiAppEvent) {
        let should_stop = matches!(
            event,
            FfiAppEvent::SessionReady { .. } | FfiAppEvent::StateChanged { .. }
        );
        if should_stop && !self.triggered.swap(true, Ordering::AcqRel) {
            if let Some(engine) = self.engine.upgrade() {
                let res = engine.stop_session();
                *self.stop_result.lock().expect("stop_result lock") = Some(res);
            }
        }
        self.recording.on_event(event);
    }
}

/// [TC-FFI-004]
#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn ffi_engine_restarts_cleanly_after_stop_and_natural_error_exit() {
    let good_url = spawn_mock_ws_server().await;
    let bad_url = spawn_rejecting_ws_server().await;
    let engine = Arc::new(NativeAppEngine::new().expect("create NativeAppEngine"));

    for _ in 0..2 {
        let sink = Arc::new(RecordingSink::new());
        engine
            .start_session(
                mock_ffi_config(good_url.clone()),
                Zeroizing::new("mock-local-key".into()),
                Arc::clone(&sink) as Arc<dyn NativeEventSink>,
            )
            .expect("start_session succeeds");
        assert!(
            sink.wait_for(Duration::from_secs(5), |evs| {
                evs.iter()
                    .any(|e| matches!(e, FfiAppEvent::SessionReady { .. }))
            }),
            "timed out waiting for SessionReady"
        );
        assert!(engine.state_snapshot().is_running);

        engine.stop_session().expect("stop_session succeeds");
        let stopped = engine.state_snapshot();
        assert!(!stopped.is_running);
        assert_eq!(stopped.state, TransportState::Disconnected);
    }

    let err_recording = Arc::new(RecordingSink::new());
    let restart_sink = Arc::new(RecordingSink::new());
    let err_sink = Arc::new(RestartOnErrorStopSink {
        engine: Arc::downgrade(&engine),
        restart_cfg: mock_ffi_config(good_url),
        restart_sink: Arc::clone(&restart_sink),
        recording: Arc::clone(&err_recording),
        restarted: AtomicBool::new(false),
        restart_result: Mutex::new(None),
        snapshot_on_stop: Mutex::new(None),
    });

    engine
        .start_session(
            mock_ffi_config(bad_url),
            Zeroizing::new("mock-local-key".into()),
            Arc::clone(&err_sink) as Arc<dyn NativeEventSink>,
        )
        .expect("start_session with failing endpoint succeeds to spawn");

    assert!(
        err_recording.wait_for(Duration::from_secs(5), |evs| {
            evs.iter().any(|e| matches!(e, FfiAppEvent::Error { .. }))
                && evs
                    .iter()
                    .any(|e| matches!(e, FfiAppEvent::SessionStopped { .. }))
        }),
        "timed out waiting for natural error exit events"
    );

    let snap_on_stop = err_sink
        .snapshot_on_stop
        .lock()
        .expect("snapshot_on_stop lock")
        .clone()
        .expect("expected snapshot captured in SessionStopped callback");
    assert!(
        !snap_on_stop.is_running,
        "snapshot must already report is_running == false when SessionStopped fires: {snap_on_stop:?}"
    );
    assert_eq!(snap_on_stop.state, TransportState::Disconnected);

    let restart_res = err_sink
        .restart_result
        .lock()
        .expect("restart_result lock")
        .clone()
        .expect("expected restart result from SessionStopped callback");
    assert_eq!(
        restart_res,
        Ok(()),
        "restarting inside SessionStopped after natural error exit must succeed: {restart_res:?}"
    );

    assert!(
        restart_sink.wait_for(Duration::from_secs(5), |evs| {
            evs.iter()
                .any(|e| matches!(e, FfiAppEvent::SessionReady { .. }))
        }),
        "timed out waiting for restarted session to become ready"
    );
    assert!(engine.state_snapshot().is_running);

    engine
        .stop_session()
        .expect("stop restarted session succeeds");
    let final_snap = engine.state_snapshot();
    assert!(!final_snap.is_running);
    assert_eq!(final_snap.state, TransportState::Disconnected);
}

/// [TC-FFI-005]
#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn ffi_engine_reentrant_sink_stop_does_not_panic_or_poison_lock() {
    let url = spawn_mock_ws_server().await;
    let engine = Arc::new(NativeAppEngine::new().expect("create NativeAppEngine"));
    let recording = Arc::new(RecordingSink::new());
    let sink = Arc::new(ReentrantStopSink {
        engine: Arc::downgrade(&engine),
        recording: Arc::clone(&recording),
        triggered: AtomicBool::new(false),
        stop_result: Mutex::new(None),
    });

    engine
        .start_session(
            mock_ffi_config(url.clone()),
            Zeroizing::new("mock-local-key".into()),
            Arc::clone(&sink) as Arc<dyn NativeEventSink>,
        )
        .expect("start_session succeeds");

    assert!(
        recording.wait_for(Duration::from_secs(5), |evs| {
            evs.iter()
                .any(|e| matches!(e, FfiAppEvent::SessionStopped { .. }))
        }),
        "timed out waiting for SessionStopped after re-entrant stop_session"
    );

    let reentrant_res = sink
        .stop_result
        .lock()
        .expect("stop_result lock")
        .clone()
        .expect("re-entrant stop_session should have completed without panicking");
    assert_eq!(
        reentrant_res,
        Ok(()),
        "re-entrant stop_session must succeed without panic or lock poisoning: {reentrant_res:?}"
    );

    let snap = engine.state_snapshot();
    assert!(!snap.is_running);
    assert_eq!(snap.state, TransportState::Disconnected);

    let second_sink = Arc::new(RecordingSink::new());
    engine
        .start_session(
            mock_ffi_config(url),
            Zeroizing::new("mock-local-key".into()),
            Arc::clone(&second_sink) as Arc<dyn NativeEventSink>,
        )
        .expect("engine remains startable after re-entrant stop");
    assert!(
        second_sink.wait_for(Duration::from_secs(5), |evs| {
            evs.iter()
                .any(|e| matches!(e, FfiAppEvent::SessionReady { .. }))
        }),
        "timed out waiting for second SessionReady"
    );
    engine
        .stop_session()
        .expect("external stop_session succeeds after re-entrant stop");
}

/// [TC-FFI-006]
#[test]
fn ffi_session_config_debug_redacts_endpoint_url_secret() {
    let cfg = FfiSessionConfig {
        voice_name: None,
        pipeline: None,
        system_prompt: None,
        terms_prompt: None,
        provider: "custom".into(),
        model: Some("live-model".into()),
        endpoint_url: Some("wss://proxy.example.invalid/ws?api_key=super-secret-token-9876".into()),
        target_lang: "en".into(),
        source_lang: Some("zh-CN".into()),
        input_device: None,
        aec_mode: "auto".into(),
        monitor_speakers: false,
        mock_local: false,
    };
    let rendered = format!("{cfg:?}");
    assert!(
        !rendered.contains("super-secret-token-9876"),
        "FfiSessionConfig Debug leaked endpoint_url secret: {rendered}"
    );
    assert!(
        !rendered.contains("proxy.example.invalid"),
        "FfiSessionConfig Debug leaked endpoint_url host: {rendered}"
    );
    assert!(
        rendered.contains("<redacted>"),
        "FfiSessionConfig Debug should explicitly show <redacted>: {rendered}"
    );

    let cfg_none = FfiSessionConfig {
        endpoint_url: None,
        ..cfg
    };
    let rendered_none = format!("{cfg_none:?}");
    assert!(
        rendered_none.contains("endpoint_url: None"),
        "FfiSessionConfig Debug should show None when endpoint_url is absent: {rendered_none}"
    );
}
