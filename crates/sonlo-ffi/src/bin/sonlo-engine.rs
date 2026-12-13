//! Private stdin/stdout UTF-8 JSON-lines helper binary for the Sonlo macOS menubar app.

#![forbid(unsafe_code)]

use std::io::{self, BufRead, Write};
use std::path::{Path, PathBuf};
use std::process::ExitCode;
use std::sync::Arc;

use zeroize::Zeroizing;

use sonlo_ffi::{
    FfiAppEvent, FfiDeviceSnapshot, FfiError, FfiSessionConfig, NativeAppEngine, NativeEventSink,
};

trait EngineFacade {
    fn inspect_devices(&self) -> Result<FfiDeviceSnapshot, FfiError>;
    fn start_session(
        &self,
        config: FfiSessionConfig,
        api_key: Zeroizing<String>,
        sink: Arc<dyn NativeEventSink>,
    ) -> Result<(), FfiError>;
    fn ptt_down(&self) -> Result<(), FfiError>;
    fn ptt_up(&self) -> Result<(), FfiError>;
    fn on_screen_lock(&self) -> Result<(), FfiError>;
    fn stop_session(&self) -> Result<(), FfiError>;
}

impl EngineFacade for NativeAppEngine {
    fn inspect_devices(&self) -> Result<FfiDeviceSnapshot, FfiError> {
        Self::inspect_devices(self)
    }

    fn start_session(
        &self,
        config: FfiSessionConfig,
        api_key: Zeroizing<String>,
        sink: Arc<dyn NativeEventSink>,
    ) -> Result<(), FfiError> {
        Self::start_session(self, config, api_key, sink)
    }

    fn ptt_down(&self) -> Result<(), FfiError> {
        Self::ptt_down(self)
    }

    fn ptt_up(&self) -> Result<(), FfiError> {
        Self::ptt_up(self)
    }

    fn on_screen_lock(&self) -> Result<(), FfiError> {
        Self::on_screen_lock(self)
    }

    fn stop_session(&self) -> Result<(), FfiError> {
        Self::stop_session(self)
    }
}

fn resolve_manifest_path_near_exe(_exe_path: &Path) -> Option<PathBuf> {
    None
}

fn sanitize_event(event: FfiAppEvent) -> FfiAppEvent {
    event
}

fn run_session_loop<E, R, W>(engine: &E, reader: R, writer: W)
where
    E: EngineFacade,
    R: BufRead,
    W: Write + Send + 'static,
{
    let _ = (
        engine,
        reader,
        writer,
        E::inspect_devices,
        E::start_session,
        E::ptt_down,
        E::ptt_up,
        E::on_screen_lock,
        E::stop_session,
    );
}

fn main() -> ExitCode {
    let _ = (resolve_manifest_path_near_exe, sanitize_event);
    let Ok(engine) = NativeAppEngine::new() else {
        return ExitCode::FAILURE;
    };
    run_session_loop(&engine, io::stdin().lock(), io::stdout());
    ExitCode::SUCCESS
}

#[cfg(test)]
mod tests {
    use super::*;

    use std::io::Cursor;
    use std::sync::atomic::{AtomicUsize, Ordering};
    use std::sync::Mutex;

    use serde_json::{json, Value};
    use sonlo_audio::devices::OutputRouteKind;
    use sonlo_audio::platform::PlatformAecCapability;
    use sonlo_core::TransportState;
    use sonlo_ffi::{FfiAudioDevice, FfiPlatform};

    #[derive(Clone)]
    struct SharedBuffer(Arc<Mutex<Vec<u8>>>);

    impl SharedBuffer {
        fn new() -> Self {
            Self(Arc::new(Mutex::new(Vec::new())))
        }

        fn into_string(&self) -> String {
            let bytes = self.0.lock().expect("buffer lock").clone();
            String::from_utf8(bytes).expect("stdout must be valid UTF-8")
        }

        fn json_lines(&self) -> Vec<Value> {
            self.into_string()
                .lines()
                .map(|line| {
                    serde_json::from_str(line).expect("each stdout line must be valid JSON")
                })
                .collect()
        }
    }

    impl Write for SharedBuffer {
        fn write(&mut self, buf: &[u8]) -> io::Result<usize> {
            self.0.lock().expect("buffer lock").extend_from_slice(buf);
            Ok(buf.len())
        }

        fn flush(&mut self) -> io::Result<()> {
            Ok(())
        }
    }

    #[derive(Debug, Clone, PartialEq, Eq)]
    enum EngineCall {
        Devices,
        Start,
        Down,
        Up,
        Lock,
        Stop,
    }

    struct FakeEngine {
        calls: Mutex<Vec<EngineCall>>,
        started_configs: Mutex<Vec<FfiSessionConfig>>,
        started_keys: Mutex<Vec<String>>,
        devices_result: Mutex<Result<FfiDeviceSnapshot, FfiError>>,
        start_events: Mutex<Vec<FfiAppEvent>>,
        down_error: Mutex<Option<FfiError>>,
        up_error: Mutex<Option<FfiError>>,
        emit_stopped_on_stop: bool,
        natural_exit_on_start: bool,
        running: Mutex<bool>,
        sink: Mutex<Option<Arc<dyn NativeEventSink>>>,
    }

    impl FakeEngine {
        fn new() -> Self {
            Self {
                calls: Mutex::new(Vec::new()),
                started_configs: Mutex::new(Vec::new()),
                started_keys: Mutex::new(Vec::new()),
                devices_result: Mutex::new(Ok(FfiDeviceSnapshot {
                    platform: FfiPlatform::MacOs,
                    physical_mics: vec![FfiAudioDevice {
                        uid: "mic-1".into(),
                        name: "Built-in Mic".into(),
                        is_default: true,
                    }],
                    virtual_mic_ready: true,
                    default_mic_loopback: false,
                    output_route: OutputRouteKind::Headphones,
                    aec_capability: PlatformAecCapability::MacOsVoiceProcessingIo,
                })),
                start_events: Mutex::new(Vec::new()),
                down_error: Mutex::new(None),
                up_error: Mutex::new(None),
                emit_stopped_on_stop: true,
                natural_exit_on_start: false,
                running: Mutex::new(false),
                sink: Mutex::new(None),
            }
        }

        fn with_start_events(self, events: Vec<FfiAppEvent>) -> Self {
            *self.start_events.lock().expect("start_events lock") = events;
            self
        }

        fn calls(&self) -> Vec<EngineCall> {
            self.calls.lock().expect("calls lock").clone()
        }

        fn started_configs(&self) -> Vec<FfiSessionConfig> {
            self.started_configs
                .lock()
                .expect("started_configs lock")
                .clone()
        }

        fn started_keys(&self) -> Vec<String> {
            self.started_keys.lock().expect("started_keys lock").clone()
        }
    }

    impl EngineFacade for FakeEngine {
        fn inspect_devices(&self) -> Result<FfiDeviceSnapshot, FfiError> {
            self.calls
                .lock()
                .expect("calls lock")
                .push(EngineCall::Devices);
            self.devices_result.lock().expect("devices lock").clone()
        }

        fn start_session(
            &self,
            config: FfiSessionConfig,
            api_key: Zeroizing<String>,
            sink: Arc<dyn NativeEventSink>,
        ) -> Result<(), FfiError> {
            self.calls
                .lock()
                .expect("calls lock")
                .push(EngineCall::Start);
            let mut running = self.running.lock().expect("running lock");
            if *running {
                return Err(FfiError::AlreadyRunning);
            }
            self.started_configs
                .lock()
                .expect("started_configs lock")
                .push(config);
            self.started_keys
                .lock()
                .expect("started_keys lock")
                .push(api_key.as_str().to_string());
            let events = self.start_events.lock().expect("start_events lock").clone();
            for event in events {
                sink.on_event(event);
            }
            if self.natural_exit_on_start {
                sink.on_event(FfiAppEvent::SessionStopped { turns_completed: 0 });
                *running = false;
            } else {
                *self.sink.lock().expect("sink lock") = Some(sink);
                *running = true;
            }
            Ok(())
        }

        fn ptt_down(&self) -> Result<(), FfiError> {
            self.calls
                .lock()
                .expect("calls lock")
                .push(EngineCall::Down);
            if let Some(err) = self.down_error.lock().expect("down_error lock").clone() {
                return Err(err);
            }
            if !*self.running.lock().expect("running lock") {
                return Err(FfiError::NotRunning);
            }
            Ok(())
        }

        fn ptt_up(&self) -> Result<(), FfiError> {
            self.calls.lock().expect("calls lock").push(EngineCall::Up);
            if let Some(err) = self.up_error.lock().expect("up_error lock").clone() {
                return Err(err);
            }
            if !*self.running.lock().expect("running lock") {
                return Err(FfiError::NotRunning);
            }
            Ok(())
        }

        fn on_screen_lock(&self) -> Result<(), FfiError> {
            self.calls
                .lock()
                .expect("calls lock")
                .push(EngineCall::Lock);
            if !*self.running.lock().expect("running lock") {
                return Err(FfiError::NotRunning);
            }
            if let Some(sink) = self.sink.lock().expect("sink lock").as_ref() {
                sink.on_event(FfiAppEvent::ScreenLockReleased {
                    state: TransportState::Ready,
                });
            }
            Ok(())
        }

        fn stop_session(&self) -> Result<(), FfiError> {
            self.calls
                .lock()
                .expect("calls lock")
                .push(EngineCall::Stop);
            let mut running = self.running.lock().expect("running lock");
            if !*running {
                return Err(FfiError::NotRunning);
            }
            *running = false;
            if let Some(sink) = self.sink.lock().expect("sink lock").take() {
                if self.emit_stopped_on_stop {
                    sink.on_event(FfiAppEvent::SessionStopped { turns_completed: 1 });
                }
            }
            Ok(())
        }
    }

    struct TempDirGuard(PathBuf);

    impl TempDirGuard {
        fn new(label: &str) -> Self {
            static COUNTER: AtomicUsize = AtomicUsize::new(0);
            let n = COUNTER.fetch_add(1, Ordering::Relaxed);
            let path = std::env::temp_dir().join(format!(
                "sonlo_engine_test_{label}_{}_{n}",
                std::process::id()
            ));
            std::fs::create_dir_all(&path).expect("create temp test dir");
            Self(path)
        }
    }

    impl Drop for TempDirGuard {
        fn drop(&mut self) {
            let _ = std::fs::remove_dir_all(&self.0);
        }
    }

    /// [TC-FFI-012]
    #[test]
    fn sonlo_engine_devices_command_returns_device_snapshot_json() {
        let engine = NativeAppEngine::new().expect("create NativeAppEngine");
        let expected = engine.inspect_devices().expect("inspect_devices");
        let out = SharedBuffer::new();

        run_session_loop(
            &engine,
            Cursor::new(b"{\"cmd\":\"devices\"}\n".as_slice()),
            out.clone(),
        );

        let lines = out.json_lines();
        assert_eq!(lines.len(), 1, "expected exactly one JSON response line");
        let devices_value = lines[0]
            .get("devices")
            .expect("response must have top-level `devices` key");
        let parsed: FfiDeviceSnapshot =
            serde_json::from_value(devices_value.clone()).expect("valid FfiDeviceSnapshot JSON");
        assert_eq!(parsed.platform, expected.platform);
        assert_eq!(parsed.aec_capability, expected.aec_capability);
        assert_eq!(parsed.virtual_mic_ready, expected.virtual_mic_ready);
    }

    /// [TC-FFI-013]
    #[test]
    fn sonlo_engine_start_configures_real_gemini_and_streams_externally_tagged_events() {
        let engine = FakeEngine::new().with_start_events(vec![
            FfiAppEvent::SessionReady {
                target_lang: "en".into(),
                route: "virtual_mic".into(),
                aec_status: "VoiceProcessingIO".into(),
            },
            FfiAppEvent::StateChanged {
                state: TransportState::Ready,
                state_label: "READY".into(),
                target_lang: "en".into(),
            },
            FfiAppEvent::TranscriptUpdate {
                turn_gen: 1,
                is_input: false,
                text: "Hello world".into(),
                language_code: Some("en".into()),
                finished: true,
            },
            FfiAppEvent::TurnCompleted {
                turn_gen: 1,
                turns_completed: 1,
            },
        ]);
        let input = concat!(
            "{\"cmd\":\"start\",\"api_key\":\"secret-gemini-key-999\",\"target_lang\":\"en\",\"input_device\":null,\"monitor_speakers\":false}\n",
            "{\"cmd\":\"down\"}\n",
            "{\"cmd\":\"up\"}\n",
            "{\"cmd\":\"stop\"}\n"
        );
        let out = SharedBuffer::new();

        run_session_loop(&engine, Cursor::new(input.as_bytes()), out.clone());

        assert_eq!(
            engine.calls(),
            vec![
                EngineCall::Start,
                EngineCall::Down,
                EngineCall::Up,
                EngineCall::Stop
            ]
        );
        assert_eq!(engine.started_keys(), vec!["secret-gemini-key-999"]);
        let configs = engine.started_configs();
        assert_eq!(configs.len(), 1);
        assert_eq!(
            configs[0],
            FfiSessionConfig {
                pipeline: None,
                system_prompt: None,
                terms_prompt: None,
                provider: "gemini".into(),
                model: None,
                endpoint_url: None,
                target_lang: "en".into(),
                source_lang: None,
                input_device: None,
                aec_mode: "auto".into(),
                monitor_speakers: false,
                mock_local: false,
            }
        );

        let raw_stdout = out.into_string();
        assert!(
            !raw_stdout.contains("secret-gemini-key-999"),
            "stdout must never leak API key: {raw_stdout}"
        );
        let lines = out.json_lines();
        assert_eq!(lines.len(), 5, "expected 4 start events + SessionStopped");
        assert!(lines[0].get("SessionReady").is_some());
        assert!(lines[1].get("StateChanged").is_some());
        assert!(lines[2].get("TranscriptUpdate").is_some());
        assert!(lines[3].get("TurnCompleted").is_some());
        assert_eq!(lines[4], json!({"SessionStopped": {"turns_completed": 1}}));
        for line in lines {
            let _: FfiAppEvent = serde_json::from_value(line)
                .expect("every event line must deserialize as externally tagged FfiAppEvent");
        }

        // Verify optional physical mic name and monitor_speakers=true forwarding.
        let engine_with_mic = FakeEngine::new();
        let input_with_mic = concat!(
            "{\"cmd\":\"start\",\"api_key\":\"k2\",\"target_lang\":\"ja\",\"input_device\":\"USB Studio Mic\",\"monitor_speakers\":true}\n",
            "{\"cmd\":\"stop\"}\n"
        );
        run_session_loop(
            &engine_with_mic,
            Cursor::new(input_with_mic.as_bytes()),
            SharedBuffer::new(),
        );
        let mic_cfg = &engine_with_mic.started_configs()[0];
        assert_eq!(mic_cfg.target_lang, "ja");
        assert_eq!(mic_cfg.input_device.as_deref(), Some("USB Studio Mic"));
        assert!(mic_cfg.monitor_speakers);
        assert_eq!(mic_cfg.provider, "gemini");
        assert_eq!(mic_cfg.aec_mode, "auto");
        assert!(!mic_cfg.mock_local);
    }

    /// [TC-FFI-014]
    #[test]
    fn sonlo_engine_command_failures_and_invalid_input_emit_safe_codes_without_secrets() {
        let engine = NativeAppEngine::new().expect("create NativeAppEngine");
        let mut raw_input = Vec::new();
        raw_input.extend_from_slice(b"{\"cmd\":\"start\",\"api_key\":\"LEAK_ME_MALFORMED\"\n");
        raw_input.extend_from_slice(b"{\"cmd\":\"unknown_op\"}\n");
        raw_input.extend_from_slice(
            b"{\"cmd\":\"start\",\"api_key\":\"LEAK_ME_EXTRA\",\"target_lang\":\"en\",\"endpoint_url\":\"ws://evil\"}\n",
        );
        raw_input.extend_from_slice(b"\xff\xfeLEAK_ME_UTF8\n");
        raw_input.extend_from_slice(b"{\"cmd\":\"down\"}\n");
        raw_input.extend_from_slice(b"{\"cmd\":\"up\"}\n");
        raw_input.extend_from_slice(
            b"{\"cmd\":\"start\",\"api_key\":\"   \",\"target_lang\":\"en\",\"input_device\":null,\"monitor_speakers\":false}\n",
        );
        raw_input.extend_from_slice(
            b"{\"cmd\":\"start\",\"api_key\":\"LEAK_ME_LANG\",\"target_lang\":\"xx-invalid\",\"input_device\":null,\"monitor_speakers\":false}\n",
        );

        let out = SharedBuffer::new();
        run_session_loop(&engine, Cursor::new(raw_input.as_slice()), out.clone());

        let raw_stdout = out.into_string();
        for forbidden in ["LEAK_ME_", "ws://evil", "xx-invalid"] {
            assert!(
                !raw_stdout.contains(forbidden),
                "stdout leaked `{forbidden}`: {raw_stdout}"
            );
        }
        let lines = out.json_lines();
        assert_eq!(
            lines,
            vec![
                json!({"failure": "invalid_command"}),
                json!({"failure": "invalid_command"}),
                json!({"failure": "invalid_command"}),
                json!({"failure": "invalid_command"}),
                json!({"failure": "not_running"}),
                json!({"failure": "not_running"}),
                json!({"failure": "invalid_config"}),
                json!({"failure": "invalid_config"}),
            ]
        );

        let fake = FakeEngine::new();
        *fake.devices_result.lock().expect("devices lock") =
            Err(FfiError::Audio("device error secret_token_555".into()));
        *fake.down_error.lock().expect("down lock") =
            Some(FfiError::Runtime("runtime secret_token_666".into()));
        let fake_out = SharedBuffer::new();
        run_session_loop(
            &fake,
            Cursor::new(b"{\"cmd\":\"devices\"}\n{\"cmd\":\"down\"}\n".as_slice()),
            fake_out.clone(),
        );
        let fake_raw = fake_out.into_string();
        assert!(!fake_raw.contains("secret_token_"));
        assert_eq!(
            fake_out.json_lines(),
            vec![
                json!({"failure": "audio_error"}),
                json!({"failure": "runtime_error"}),
            ]
        );
    }

    /// [TC-FFI-015]
    #[test]
    fn sonlo_engine_event_sanitization_genericizes_error_and_connection_messages() {
        let engine = FakeEngine::new().with_start_events(vec![
            FfiAppEvent::Error {
                message: "wss://api.example.com?key=TOP_SECRET_ABC failed".into(),
            },
            FfiAppEvent::ConnectionStatus {
                degraded: true,
                message: "HTTP 401 Bearer TOP_SECRET_DEF".into(),
            },
            FfiAppEvent::ConnectionStatus {
                degraded: false,
                message: "internal detail TOP_SECRET_GHI".into(),
            },
            FfiAppEvent::TranscriptUpdate {
                turn_gen: 2,
                is_input: true,
                text: "preserved transcript".into(),
                language_code: Some("zh-CN".into()),
                finished: false,
            },
        ]);
        let input = concat!(
            "{\"cmd\":\"start\",\"api_key\":\"TOP_SECRET_KEY\",\"target_lang\":\"en\",\"input_device\":null,\"monitor_speakers\":false}\n",
            "{\"cmd\":\"stop\"}\n"
        );
        let out = SharedBuffer::new();

        run_session_loop(&engine, Cursor::new(input.as_bytes()), out.clone());

        let raw = out.into_string();
        for forbidden in [
            "TOP_SECRET_",
            "api.example.com",
            "HTTP 401",
            "internal detail",
        ] {
            assert!(
                !raw.contains(forbidden),
                "sanitized event stdout leaked `{forbidden}`: {raw}"
            );
        }
        let lines = out.json_lines();
        assert_eq!(lines[0], json!({"Error": {"message": "session_error"}}));
        assert_eq!(
            lines[1],
            json!({"ConnectionStatus": {"degraded": true, "message": "connection_degraded"}})
        );
        assert_eq!(
            lines[2],
            json!({"ConnectionStatus": {"degraded": false, "message": "reconnected"}})
        );
        assert_eq!(
            lines[3],
            json!({
                "TranscriptUpdate": {
                    "turn_gen": 2,
                    "is_input": true,
                    "text": "preserved transcript",
                    "language_code": "zh-CN",
                    "finished": false
                }
            })
        );
        assert_eq!(
            sanitize_event(FfiAppEvent::Error {
                message: "secret".into()
            }),
            FfiAppEvent::Error {
                message: "session_error".into()
            }
        );
    }

    /// [TC-FFI-016]
    #[test]
    fn sonlo_engine_enforces_single_session_and_terminates_on_lock_stop_and_eof() {
        // 1. One session per process even after natural exit of the first session.
        let mut natural_engine = FakeEngine::new();
        natural_engine.natural_exit_on_start = true;
        let double_start = concat!(
            "{\"cmd\":\"start\",\"api_key\":\"k1\",\"target_lang\":\"en\",\"input_device\":null,\"monitor_speakers\":false}\n",
            "{\"cmd\":\"start\",\"api_key\":\"k2\",\"target_lang\":\"en\",\"input_device\":null,\"monitor_speakers\":false}\n"
        );
        let double_out = SharedBuffer::new();
        run_session_loop(
            &natural_engine,
            Cursor::new(double_start.as_bytes()),
            double_out.clone(),
        );
        assert_eq!(
            natural_engine.started_configs().len(),
            1,
            "second start in same process must not invoke start_session again"
        );
        assert_eq!(
            double_out.json_lines(),
            vec![
                json!({"SessionStopped": {"turns_completed": 0}}),
                json!({"failure": "already_running"}),
            ]
        );

        // 2. Lock runs on_screen_lock strictly before stop_session and terminates immediately.
        let lock_engine = FakeEngine::new();
        let lock_input = concat!(
            "{\"cmd\":\"start\",\"api_key\":\"k1\",\"target_lang\":\"en\",\"input_device\":null,\"monitor_speakers\":false}\n",
            "{\"cmd\":\"down\"}\n",
            "{\"cmd\":\"lock\"}\n",
            "{\"cmd\":\"down\"}\n"
        );
        let lock_out = SharedBuffer::new();
        run_session_loop(
            &lock_engine,
            Cursor::new(lock_input.as_bytes()),
            lock_out.clone(),
        );
        assert_eq!(
            lock_engine.calls(),
            vec![
                EngineCall::Start,
                EngineCall::Down,
                EngineCall::Lock,
                EngineCall::Stop
            ]
        );
        let lock_events = lock_out.json_lines();
        assert_eq!(
            lock_events,
            vec![
                json!({"ScreenLockReleased": {"state": "Ready"}}),
                json!({"SessionStopped": {"turns_completed": 1}}),
            ]
        );

        // 3. Stop stops session without lock and ignores trailing commands.
        let stop_engine = FakeEngine::new();
        let stop_input = concat!(
            "{\"cmd\":\"start\",\"api_key\":\"k1\",\"target_lang\":\"en\",\"input_device\":null,\"monitor_speakers\":false}\n",
            "{\"cmd\":\"stop\"}\n",
            "{\"cmd\":\"down\"}\n"
        );
        let stop_out = SharedBuffer::new();
        run_session_loop(
            &stop_engine,
            Cursor::new(stop_input.as_bytes()),
            stop_out.clone(),
        );
        assert_eq!(
            stop_engine.calls(),
            vec![EngineCall::Start, EngineCall::Stop]
        );
        assert_eq!(
            stop_out.json_lines(),
            vec![json!({"SessionStopped": {"turns_completed": 1}})]
        );

        // 4. EOF while running cleans up via stop_session.
        let eof_engine = FakeEngine::new();
        let eof_input = "{\"cmd\":\"start\",\"api_key\":\"k1\",\"target_lang\":\"en\",\"input_device\":null,\"monitor_speakers\":false}\n";
        let eof_out = SharedBuffer::new();
        run_session_loop(
            &eof_engine,
            Cursor::new(eof_input.as_bytes()),
            eof_out.clone(),
        );
        assert_eq!(
            eof_engine.calls(),
            vec![EngineCall::Start, EngineCall::Stop]
        );
        assert_eq!(
            eof_out.json_lines(),
            vec![json!({"SessionStopped": {"turns_completed": 1}})]
        );

        // 5. Stop/Lock when idle terminates cleanly without spurious failure.
        for idle_cmd in ["{\"cmd\":\"stop\"}\n", "{\"cmd\":\"lock\"}\n"] {
            let idle_engine = FakeEngine::new();
            let idle_out = SharedBuffer::new();
            run_session_loop(
                &idle_engine,
                Cursor::new(idle_cmd.as_bytes()),
                idle_out.clone(),
            );
            assert!(
                idle_out.into_string().is_empty(),
                "idle shutdown command `{idle_cmd}` should not emit failure"
            );
        }
    }

    /// [TC-FFI-017]
    #[test]
    fn sonlo_engine_manifest_resolution_supports_bundle_sibling_and_repo_ancestors() {
        let bundle_dir = TempDirGuard::new("bundle");
        let bundle_exe = bundle_dir.0.join("Sonlo.app/Contents/MacOS/sonlo-engine");
        let bundle_manifest = bundle_dir
            .0
            .join("Sonlo.app/Contents/Resources/device-manifest.json");
        std::fs::create_dir_all(bundle_exe.parent().expect("bundle macos dir"))
            .expect("create macos dir");
        std::fs::create_dir_all(bundle_manifest.parent().expect("bundle resources dir"))
            .expect("create resources dir");
        std::fs::write(&bundle_manifest, "{}").expect("write bundle manifest");
        assert_eq!(
            resolve_manifest_path_near_exe(&bundle_exe).as_deref(),
            Some(bundle_manifest.as_path())
        );

        let sibling_dir = TempDirGuard::new("sibling");
        let sibling_exe = sibling_dir.0.join("sonlo-engine");
        let sibling_manifest = sibling_dir.0.join("device-manifest.json");
        std::fs::write(&sibling_manifest, "{}").expect("write sibling manifest");
        assert_eq!(
            resolve_manifest_path_near_exe(&sibling_exe).as_deref(),
            Some(sibling_manifest.as_path())
        );

        let repo_dir = TempDirGuard::new("repo");
        let repo_exe = repo_dir.0.join("target/debug/sonlo-engine");
        let repo_manifest = repo_dir
            .0
            .join("drivers/macos-blackhole/generated/device-manifest.json");
        std::fs::create_dir_all(repo_exe.parent().expect("target dir")).expect("create target dir");
        std::fs::create_dir_all(repo_manifest.parent().expect("manifest dir"))
            .expect("create manifest dir");
        std::fs::write(&repo_manifest, "{}").expect("write repo manifest");
        assert_eq!(
            resolve_manifest_path_near_exe(&repo_exe).as_deref(),
            Some(repo_manifest.as_path())
        );

        let empty_dir = TempDirGuard::new("empty");
        let empty_exe = empty_dir.0.join("sonlo-engine");
        assert_eq!(resolve_manifest_path_near_exe(&empty_exe), None);
    }
}
