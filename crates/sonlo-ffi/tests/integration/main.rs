use std::sync::atomic::{AtomicBool, AtomicU64, Ordering};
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
use sonlo_ffi::{FfiDiagnostic, RuntimeCategory};

// Default sessions share one per-user operation lease across all engines.
static DEFAULT_SESSION: tokio::sync::Mutex<()> = tokio::sync::Mutex::const_new(());

struct RecordingSink {
    turn: AtomicU64,
    busy: AtomicBool,
    diagnostics: Mutex<Vec<FfiDiagnostic>>,
    state: Mutex<Vec<FfiAppEvent>>,
    notify: Condvar,
}

impl RecordingSink {
    fn new() -> Self {
        Self {
            turn: AtomicU64::new(0),
            busy: AtomicBool::new(false),
            diagnostics: Mutex::default(),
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
    fn on_turn_started(&self, turn_gen: u64) {
        self.turn.store(turn_gen, Ordering::Relaxed);
    }

    fn on_language_rejected(&self, busy: bool, reason: String) {
        self.busy.store(busy, Ordering::Relaxed);
        self.on_event(FfiAppEvent::Error { message: reason });
    }

    fn on_diagnostic(&self, diagnostic: FfiDiagnostic) {
        assert!(!self
            .events()
            .iter()
            .any(|event| matches!(event, FfiAppEvent::SessionStopped { .. })));
        self.diagnostics
            .lock()
            .expect("sink mutex")
            .push(diagnostic);
    }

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
    let _session = DEFAULT_SESSION.lock().await;
    let url = spawn_mock_ws_server().await;
    let engine = NativeAppEngine::new().expect("create NativeAppEngine");
    assert_eq!(engine.ptt_down(), Err(FfiError::NotRunning));

    let sink = Arc::new(RecordingSink::new());
    let cfg = FfiSessionConfig {
        personal_voice: None,
        allow_offline_passthrough: false,
        voice_name: None,
        pipeline: None,
        backup_pipeline: None,
        system_prompt: None,
        terms_prompt: None,
        provider: "custom".into(),
        model: Some("mock-live-model".into()),
        endpoint_url: Some(url),
        target_lang: "en".into(),
        source_lang: Some("zh-CN".into()),
        input_device_uid: None,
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

    assert!(matches!(
        sink.diagnostics.lock().unwrap().as_slice(),
        [FfiDiagnostic::AudioHealth {
            dropped_frames: None,
            render_errors: None,
            ..
        }]
    ));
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
        personal_voice: None,
        allow_offline_passthrough: false,
        voice_name: None,
        pipeline: None,
        backup_pipeline: None,
        system_prompt: None,
        terms_prompt: None,
        provider: "custom".into(),
        model: Some("mock-live-model".into()),
        endpoint_url: Some(url),
        target_lang: "en".into(),
        source_lang: Some("zh-CN".into()),
        input_device_uid: None,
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

/// [TC-FFI-022] Live Translate preserves the voice and reports a busy turn without captions.
#[tokio::test]
async fn ffi_language_switch_preserves_voice_and_reports_busy_turn() {
    let _session = DEFAULT_SESSION.lock().await;
    let listener = TcpListener::bind("127.0.0.1:0").await.expect("listen");
    let mut config = mock_ffi_config(format!(
        "ws://{}/ws",
        listener.local_addr().expect("address")
    ));
    config.pipeline = Some("live-translate".into());
    config.model = None;
    config.voice_name = Some("Novel".into());
    let engine = NativeAppEngine::new().expect("engine");
    let sink = Arc::new(RecordingSink::new());
    engine
        .start_session(config, Zeroizing::new("mock".into()), sink.clone())
        .expect("start");
    let (_first_ws, first) = accept_ffi_setup(&listener).await;
    let timeout = Duration::from_secs(5);
    assert!(sink.wait_for(timeout, |events| events
        .iter()
        .any(|e| matches!(e, FfiAppEvent::SessionReady { .. }))));
    engine.set_target_language("ja").expect("switch");
    let (_second_ws, second) = accept_ffi_setup(&listener).await;
    assert!(sink.wait_for(timeout, |events| events.iter().any(
        |e| matches!(e, FfiAppEvent::LanguageChanged { target_lang, ready: true } if target_lang == "ja")
    )));
    for setup in [&first, &second] {
        assert_eq!(setup["model"], "models/gemini-4-live-translate");
        assert_eq!(
            setup["generationConfig"]["speechConfig"]["voiceConfig"]["prebuiltVoiceConfig"]
                ["voiceName"],
            "Novel"
        );
    }
    assert_eq!(
        second["generationConfig"]["translationConfig"]["targetLanguageCode"],
        "ja"
    );
    engine.ptt_down().expect("down");
    assert!(
        sink.wait_for(timeout, |events| events.iter().any(|e| matches!(
            e,
            FfiAppEvent::StateChanged {
                state: TransportState::Translating,
                ..
            }
        )))
    );
    engine.set_target_language("fr").expect("queue");
    assert!(sink.wait_for(timeout, |events| events
        .iter()
        .any(|e| matches!(e, FfiAppEvent::Error { .. }))));
    engine.stop_session().expect("stop");
    assert!(sink.busy.load(Ordering::Relaxed));
    assert_eq!(sink.turn.load(Ordering::Relaxed), 1);
}

/// [TC-FFI-010] Native language changes render the original custom prompt on a fresh socket.
#[tokio::test]
async fn ffi_live_prompt_language_change_retains_terms_on_wire() {
    let _session = DEFAULT_SESSION.lock().await;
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
    let _session = DEFAULT_SESSION.lock().await;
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
    let _session = DEFAULT_SESSION.lock().await;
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
    let _session = DEFAULT_SESSION.lock().await;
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

/// [TC-FFI-022] Reject ambiguous or cross-provider configurations synchronously.
#[test]
fn ffi_backup_invalid_selection_returns_invalid_config() {
    for (provider, backup) in [
        ("gemini", "live-prompt"),
        ("gemini", ""),
        ("gemini", "unknown"),
        ("custom", "live-translate"),
    ] {
        let engine = NativeAppEngine::new().expect("engine");
        let mut config = mock_ffi_config("ws://127.0.0.1:1/ws".into());
        config.provider = provider.into();
        config.backup_pipeline = Some(backup.into());
        let result = engine.start_session(
            config,
            Zeroizing::new("mock".into()),
            Arc::new(RecordingSink::new()),
        );
        assert!(matches!(result, Err(FfiError::InvalidConfig(_))));
    }
}

/// [TC-FFI-023] Exercise the native thread through both setup requests.
#[tokio::test]
async fn ffi_backup_unavailable_switches_on_wire() {
    let _session = DEFAULT_SESSION.lock().await;
    let listener = TcpListener::bind("127.0.0.1:0").await.expect("listen");
    let mut config = mock_ffi_config(format!("ws://{}/ws", listener.local_addr().expect("addr")));
    config.provider = "gemini".into();
    config.model = None;
    config.voice_name = Some("Novel".into());
    config.backup_pipeline = Some("live-translate".into());
    let engine = NativeAppEngine::new().expect("engine");
    let sink = Arc::new(RecordingSink::new());
    engine
        .start_session(config, Zeroizing::new("mock".into()), sink.clone())
        .expect("start");
    let (stream, _) = tokio::time::timeout(Duration::from_secs(5), listener.accept())
        .await
        .expect("deadline")
        .expect("first");
    let mut ws = tokio_tungstenite::accept_async(stream)
        .await
        .expect("upgrade");
    let msg = ws.next().await.expect("setup").expect("frame");
    let first: Value = serde_json::from_str(msg.to_text().expect("text")).expect("json");
    assert_eq!(first["setup"]["model"], "models/gemini-4-live");
    ws.send(Message::Text(
        json!({"error":{"status":"UNAVAILABLE","code":503}})
            .to_string()
            .into(),
    ))
    .await
    .expect("reject");
    let (_second, setup) = accept_ffi_setup(&listener).await;
    assert_eq!(setup["model"], "models/gemini-4-live-translate");
    assert_eq!(
        setup["generationConfig"]["speechConfig"]["voiceConfig"]["prebuiltVoiceConfig"]
            ["voiceName"],
        "Novel"
    );
    assert!(sink.wait_for(Duration::from_secs(5), |events| events
        .iter()
        .any(|ev| matches!(ev, FfiAppEvent::SessionReady { .. }))));
    engine.stop_session().expect("stop");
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
    fn on_diagnostic(&self, diagnostic: FfiDiagnostic) {
        self.recording.on_diagnostic(diagnostic);
    }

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
    let _session = DEFAULT_SESSION.lock().await;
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

    assert_eq!(
        *err_recording.diagnostics.lock().unwrap(),
        [FfiDiagnostic::RuntimeError(RuntimeCategory::Ai)]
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
    let _session = DEFAULT_SESSION.lock().await;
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
        personal_voice: None,
        allow_offline_passthrough: false,
        voice_name: None,
        pipeline: None,
        backup_pipeline: None,
        system_prompt: None,
        terms_prompt: None,
        provider: "custom".into(),
        model: Some("live-model".into()),
        endpoint_url: Some("wss://proxy.example.invalid/ws?api_key=super-secret-token-9876".into()),
        target_lang: "en".into(),
        source_lang: Some("zh-CN".into()),
        input_device_uid: None,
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
        personal_voice: None,
        endpoint_url: None,
        ..cfg
    };
    let rendered_none = format!("{cfg_none:?}");
    assert!(
        rendered_none.contains("endpoint_url: None"),
        "FfiSessionConfig Debug should show None when endpoint_url is absent: {rendered_none}"
    );
}

/// [TC-FFI-020]
#[test]
fn offline_legacy_config_mutes_and_rejects_coercion() {
    let mut wire = serde_json::to_value(mock_ffi_config("ws://127.0.0.1".into())).unwrap();
    wire.as_object_mut()
        .unwrap()
        .remove("allow_offline_passthrough");
    let cfg: FfiSessionConfig = serde_json::from_value(wire.clone()).unwrap();
    assert_eq!(
        serde_json::to_value(cfg).unwrap()["allow_offline_passthrough"],
        json!(false)
    );
    for value in [
        json!(null),
        json!("true"),
        json!(1),
        json!(true),
        json!(false),
    ] {
        wire["allow_offline_passthrough"] = value.clone();
        assert_eq!(
            serde_json::from_value::<FfiSessionConfig>(wire.clone()).is_ok(),
            value.is_boolean()
        );
    }
}

/// [TC-FFI-019]
#[test]
fn diagnostics_untrusted_report_selects_only_unsigned_counts() {
    use sonlo_runtime::RuntimeError;

    let aec = json!({"runtime_stats":{"dropped_frames":3,"render_errors":0,"text":"CANARY"}});
    assert_eq!(
        serde_json::to_value(FfiDiagnostic::audio_health(&aec, 2)).unwrap(),
        json!({"audio_health":{"dropped_frames":3,"render_errors":0,"output_underruns":2}})
    );
    let invalid = json!({"runtime_stats":{"dropped_frames":-1,"render_errors":"4"}});
    assert_eq!(
        serde_json::to_value(FfiDiagnostic::audio_health(&invalid, 0)).unwrap(),
        json!({"audio_health":{"dropped_frames":null,"render_errors":null,"output_underruns":0}})
    );
    for (err, expected) in [
        (RuntimeError::Audio("CANARY".into()), "audio"),
        (RuntimeError::Io(std::io::Error::other("CANARY")), "io"),
        (RuntimeError::Config("CANARY".into()), "config"),
    ] {
        assert_eq!(
            serde_json::to_value(FfiDiagnostic::RuntimeError((&err).into())).unwrap(),
            json!({"runtime_error":expected})
        );
    }
}

/// [TC-FFI-020]
#[test]
fn diagnostics_debug_omits_untrusted_fields() {
    let mut config = mock_ffi_config("CANARY".into());
    config.input_device = Some("CANARY".into());
    config.voice_name = Some("CANARY".into());
    config.model = Some("CANARY".into());
    let error = FfiError::Audio("CANARY".into());
    let event = FfiAppEvent::ConnectionStatus {
        degraded: true,
        message: "CANARY".into(),
    };
    assert!(!format!("{config:?}{error:?}{event:?}").contains("CANARY"));
}

/// [TC-FFI-025]
#[test]
fn ffi_uid_selection_rejects_conflicting_modes() {
    use sonlo_audio::capture::MicSelector;
    let mut config = mock_ffi_config("ws://localhost".into());
    assert_eq!(
        config.mic_selector().expect("valid microphone fixture"),
        MicSelector::SystemDefault
    );
    config.input_device = Some(" USB ".into());
    assert_eq!(
        config.mic_selector().expect("valid microphone fixture"),
        MicSelector::ExactName(" USB ".into())
    );
    let engine = NativeAppEngine::new().expect("valid microphone fixture");
    for (uid, name) in [("B", Some("USB")), ("  ", None)] {
        config.input_device_uid = Some(uid.into());
        config.input_device = name.map(String::from);
        assert!(matches!(
            engine.start_session(
                config.clone(),
                Zeroizing::new("test".into()),
                Arc::new(RecordingSink::new())
            ),
            Err(FfiError::InvalidConfig(_))
        ));
    }
    config.input_device_uid = Some(" B ".into());
    assert_eq!(
        config.mic_selector().expect("valid microphone fixture"),
        MicSelector::ExactUid(" B ".into())
    );
}

/// [TC-FFI-021] Polling and native events agree across launches and stops.
#[tokio::test]
async fn ffi_session_ready_reports_only_applied_configuration() {
    let _session = DEFAULT_SESSION.lock().await;
    let engine = NativeAppEngine::new().expect("engine");
    for (pipeline, voice, expected_pipeline, model) in [
        (None, None, "live-prompt", "models/gemini-4-live"),
        (
            Some("live-translate"),
            Some("Kore"),
            "live-translate",
            "models/gemini-4-live-translate",
        ),
    ] {
        let listener = TcpListener::bind("127.0.0.1:0").await.expect("listen");
        let mut cfg = mock_ffi_config(format!(
            "ws://{}/ws",
            listener.local_addr().expect("address")
        ));
        cfg.pipeline = pipeline.map(String::from);
        cfg.voice_name = voice.map(String::from);
        cfg.input_device = Some(" ignored selector ".into());
        cfg.model = None;
        let sink = Arc::new(RecordingSink::new());
        engine
            .start_session(cfg, Zeroizing::new("mock".into()), sink.clone())
            .expect("start");
        let (_socket, _) = accept_ffi_setup(&listener).await;
        assert!(sink.wait_for(Duration::from_secs(5), |events| events
            .iter()
            .any(|ev| matches!(ev, FfiAppEvent::SessionReady { .. }))));
        let event = sink
            .events()
            .into_iter()
            .find(|ev| matches!(ev, FfiAppEvent::SessionReady { .. }))
            .expect("ready");
        let expected = json!({"pipeline": expected_pipeline, "model_id":model, "input_device":null, "monitor_speakers":false, "voice_name":voice});
        let snap = engine.state_snapshot();
        assert!(!format!("{event:?}{snap:?}").contains("Kore"));
        assert_eq!(
            serde_json::to_value(event).expect("event")["SessionReady"]["confirmed"],
            expected
        );
        let poll = serde_json::to_value(snap).expect("snapshot");
        assert_eq!(poll["confirmed"], expected);
        assert_eq!(poll["degraded"], false);
        engine.stop_session().expect("stop");
        let stopped = serde_json::to_value(engine.state_snapshot()).expect("stopped");
        assert_eq!(stopped.get("confirmed"), Some(&Value::Null));
        assert_eq!(stopped["degraded"], false);
    }
}

fn device_snapshot_json(platform: &str, aec: &str) -> Value {
    json!({
        "platform": platform,
        "physical_mics": [],
        "virtual_mic_ready": false,
        "default_mic_loopback": false,
        "output_route": "unknown",
        "aec_capability": aec,
    })
}

/// [TC-FFI-021]
#[test]
fn device_snapshot_platform_values_round_trip() {
    use sonlo_audio::platform::PlatformAecCapability;

    for (platform, aec, expected_platform, expected_aec) in [
        (
            "mac_os",
            "mac_os_voice_processing_io",
            FfiPlatform::MacOs,
            PlatformAecCapability::MacOsVoiceProcessingIo,
        ),
        (
            "other",
            "none",
            FfiPlatform::Other,
            PlatformAecCapability::None,
        ),
    ] {
        let value = device_snapshot_json(platform, aec);
        let snapshot: sonlo_ffi::FfiDeviceSnapshot =
            serde_json::from_value(value.clone()).expect("valid snapshot");
        assert_eq!(snapshot.platform, expected_platform);
        assert_eq!(snapshot.aec_capability, expected_aec);
        assert_eq!(
            serde_json::to_value(snapshot).expect("serialize snapshot"),
            value
        );
    }
}

/// [TC-FFI-022]
#[test]
fn device_snapshot_platform_rejects_unknown_host() {
    let value = device_snapshot_json("future_host", "none");
    assert!(serde_json::from_value::<sonlo_ffi::FfiDeviceSnapshot>(value).is_err());
}

/// [TC-FFI-023]
#[test]
fn device_snapshot_platform_rejects_unknown_aec() {
    let value = device_snapshot_json("other", "future_aec");
    assert!(serde_json::from_value::<sonlo_ffi::FfiDeviceSnapshot>(value).is_err());
}

#[cfg(unix)]
mod personal_voice;
