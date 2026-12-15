use super::{
    mock_session_config, AecConfig, Duration, SessionCommand, SessionEvent, SessionInputSource,
    TransportState,
};
use futures_util::{SinkExt, StreamExt};
use ringbuf::traits::{Producer, Split};
use serde_json::{json, Value};
use sonlo_audio::capture::{CaptureBackendKind, CaptureTelemetry, MicSelector};
use sonlo_audio::devices::{AudioDeviceInfo, OutputRouteKind};
use sonlo_audio::manifest::load_device_manifest;
use sonlo_audio::virtual_mic::StreamingPipelineStats;
use sonlo_runtime::devices::{Capture, DeviceReason, DeviceSnapshot, DeviceSource, Output};
use sonlo_runtime::{run_session_with_devices, RuntimeError};
use std::cell::{Cell, RefCell};
use std::rc::Rc;
use tokio::net::TcpListener;
use tokio::sync::mpsc;
use tokio_tungstenite::tungstenite::Message;

#[derive(Default)]
struct Hardware {
    gate: Cell<bool>,
    mic: RefCell<Option<ringbuf::HeapProd<f32>>>,
    opened: RefCell<Vec<String>>,
    queued: RefCell<Vec<i16>>,
    fail_open: Cell<bool>,
    stream_error: Cell<bool>,
    writer: Cell<u32>,
    writer_error: Cell<bool>,
    rate: Cell<u32>,
}

struct Source {
    hw: Rc<Hardware>,
    rx: mpsc::Receiver<DeviceSnapshot>,
}

struct Input(Rc<Hardware>, CaptureTelemetry);

impl Capture for Input {
    fn set_capture_active(&self, active: bool) {
        self.0.gate.set(active);
    }
    fn telemetry(&self) -> &CaptureTelemetry {
        &self.1
    }
    fn failed(&self) -> bool {
        self.0.stream_error.get()
    }
    fn report(&self, _: AecConfig) -> Value {
        Value::Null
    }
}

struct Writer(Rc<Hardware>, u32);

impl Output for Writer {
    fn writer_id(&self) -> Option<u32> {
        Some(self.1)
    }
    fn failed(&self) -> bool {
        self.0.writer_error.get()
    }
    fn route(&self) -> &'static str {
        "writer"
    }
    fn push_pcm24k_mono(&self, samples: &[i16]) {
        self.0.queued.borrow_mut().extend_from_slice(samples);
    }
    fn push_f32_mono(&self, _: &[f32], _: u32) {
        panic!("unexpected passthrough")
    }
    fn finish_turn_boundary(&self, _: u32) {}
    fn mark_turn_draining(&self) {}
    fn flush_barge_in(&self) {
        self.0.queued.borrow_mut().clear();
    }
    fn is_drained(&self) -> bool {
        self.0.queued.borrow().is_empty()
    }
    fn wait_for_drain(&self, _: Duration) {}
    fn stats(&self) -> StreamingPipelineStats {
        StreamingPipelineStats {
            route: "writer".into(),
            output_sample_rate: 24000,
            pushed_output_samples: 0,
            output_underruns: 0,
            loopback_captured_samples: 0,
            loopback_peak: 0.0,
        }
    }
}

impl DeviceSource for Source {
    type Input = Input;
    type Playback = Writer;

    fn observations(&mut self) -> &mut mpsc::Receiver<DeviceSnapshot> {
        &mut self.rx
    }

    fn open_input(
        &self,
        device: &AudioDeviceInfo,
        follow_default: bool,
        config: AecConfig,
    ) -> Result<(Input, ringbuf::HeapCons<f32>), RuntimeError> {
        assert!(!follow_default || device.is_default_input);
        self.hw.opened.borrow_mut().push(device.uid.clone());
        if self.hw.fail_open.get() {
            return Err(RuntimeError::Audio("busy".into()));
        }
        let (prod, cons) = ringbuf::HeapRb::<f32>::new(32000).split();
        self.hw.mic.replace(Some(prod));
        let telemetry = CaptureTelemetry {
            requested_mode: config.mode,
            active_backend: CaptureBackendKind::Cpal,
            device_name: device.name.clone(),
            device_uid: device.uid.clone(),
            sample_rate: self.hw.rate.get(),
            aec_enabled: false,
            agc_enabled: false,
            ducking_configured: false,
            advanced_ducking: false,
            ducking_level: config.ducking_level,
            output_device_name: None,
            output_route: OutputRouteKind::Unknown,
            plan_reason: String::new(),
            fallback_reason: None,
            bluetooth_mic_warning: false,
        };
        Ok((Input(self.hw.clone(), telemetry), cons))
    }

    fn open_output(
        &self,
        monitor: bool,
        _: bool,
        required: Option<u32>,
    ) -> Result<Writer, RuntimeError> {
        assert!(monitor);
        let id = self.hw.writer.get();
        assert_eq!(required, Some(id));
        Ok(Writer(self.hw.clone(), id))
    }
}

fn snapshot(first: &str, default: &str, writer_id: Option<u32>) -> DeviceSnapshot {
    let inputs = [first, "B", "C"]
        .into_iter()
        .enumerate()
        .map(|(index, uid)| AudioDeviceInfo {
            uid: uid.into(),
            name: if index == 0 {
                "Studio".into()
            } else {
                uid.into()
            },
            is_default_input: uid == default,
            is_aggregate: false,
            sub_device_uids: vec![],
        })
        .collect();
    DeviceSnapshot { inputs, writer_id }
}

async fn echo_peer() -> String {
    let listener = TcpListener::bind("127.0.0.1:0")
        .await
        .expect("local test transport");
    let url = format!(
        "ws://{}/ws",
        listener.local_addr().expect("listener address")
    );
    tokio::spawn(async move {
        while let Ok((stream, _)) = listener.accept().await {
            tokio::spawn(async move {
                let mut ws = tokio_tungstenite::accept_async(stream)
                    .await
                    .expect("local test transport");
                if ws.next().await.is_none() {
                    return;
                }
                ws.send(Message::Text(r#"{"setupComplete":{}}"#.into()))
                    .await
                    .expect("local test transport");
                while let Some(Ok(Message::Text(text))) = ws.next().await {
                    let v: Value = serde_json::from_str(&text).expect("JSON frame");
                    if let Some(data) = v["realtimeInput"]["audio"]["data"].as_str() {
                        let frame = json!({"serverContent":{"modelTurn":{"parts":[{
                            "inlineData":{"mimeType":"audio/pcm;rate=24000","data":data}
                        }]}}});
                        if ws
                            .send(Message::Text(frame.to_string().into()))
                            .await
                            .is_err()
                        {
                            break;
                        }
                    }
                }
            });
        }
    });
    url
}

#[derive(Clone, Copy, PartialEq)]
enum Scenario {
    Fixed,
    Default,
    ObserverClosed,
    Toggle,
    OfflineToggle,
    QueuedDown,
    QueuedSpace,
    Startup,
    Reasons,
    WriterError,
}

async fn exercise(scenario: Scenario) {
    let fixed = scenario == Scenario::Fixed;
    let toggle = matches!(scenario, Scenario::Toggle | Scenario::OfflineToggle);
    let mut config = mock_session_config(echo_peer().await, None);
    config.monitor_speakers = true;
    if toggle {
        config.mode = super::PttInputMode::Toggle;
        config.hold_timeout_ms = 400;
    }
    config.input_source = SessionInputSource::PhysicalMic {
        selector: fixed.then(|| MicSelector::ExactName("Studio".into())),
        aec_config: AecConfig::default(),
    };
    let hw = Rc::new(Hardware::default());
    hw.writer.set(7);
    hw.rate.set(if fixed { 48000 } else { 16000 });
    let (snap, rx) = mpsc::channel(8);
    snap.send(snapshot("A", "A", Some(7)))
        .await
        .expect("local test transport");
    if scenario == Scenario::Startup {
        snap.try_send(snapshot("A", "B", Some(7))).expect("old");
        snap.try_send(snapshot("A", "", Some(7))).expect("latest");
    }
    let source = Source { hw: hw.clone(), rx };
    let (cmd, commands) = mpsc::channel(16);
    let (tx, mut events) = mpsc::unbounded_channel();
    let actor = run_session_with_devices(config, commands, source, |event| {
        if matches!(event, SessionEvent::DeviceStatusChanged { .. }) {
            assert!(!hw.gate.get());
            assert!(hw.queued.borrow().is_empty());
        }
        tx.send(event).expect("event channel");
    });
    let drive = async {
        macro_rules! next {
            ($pat:pat) => {{
                let event = events.recv().await.expect("actor event");
                assert!(matches!(event, $pat), "unexpected {event:?}");
            }};
        }
        macro_rules! status {
            ($reason:ident) => {
                next!(SessionEvent::DeviceStatusChanged {
                    reason: DeviceReason::$reason,
                    state: TransportState::Ready
                })
            };
        }
        next!(SessionEvent::StartupReady(_));
        if scenario == Scenario::Startup {
            status!(InputLost);
            assert_eq!(*hw.opened.borrow(), ["A"]);
            cmd.try_send(SessionCommand::PttDown).expect("offline");
            next!(SessionEvent::PttReleaseRequired);
            cmd.try_send(SessionCommand::PttUp).expect("release");
            snap.try_send(snapshot("A", "A", Some(7))).expect("return");
            status!(Restored);
        }
        if matches!(scenario, Scenario::QueuedDown | Scenario::QueuedSpace) {
            let old = if scenario == Scenario::QueuedDown {
                SessionCommand::PttDown
            } else {
                SessionCommand::SpaceKeyEvent
            };
            cmd.try_send(old).expect("queued press");
            snap.try_send(snapshot("A", "B", Some(7))).expect("switch");
            status!(DefaultChanged);
            status!(Restored);
            next!(SessionEvent::PttReleaseRequired);
            assert!(!hw.gate.get());
            cmd.try_send(SessionCommand::PttDown).expect("repeat");
            next!(SessionEvent::PttReleaseRequired);
            cmd.try_send(SessionCommand::PttUp).expect("release");
        }
        cmd.send(if toggle {
            SessionCommand::SpaceKeyEvent
        } else {
            SessionCommand::PttDown
        })
        .await
        .expect("local test transport");
        next!(SessionEvent::StateChanged { .. });
        assert!(hw.gate.get());
        hw.mic
            .borrow_mut()
            .as_mut()
            .expect("open microphone")
            .push_slice(&vec![0.3; if fixed { 24479 } else { 8000 }]);
        next!(SessionEvent::FirstAudioLatency { .. });
        assert!(hw.queued.borrow().iter().any(|&v| v > 5000));
        if scenario == Scenario::WriterError {
            hw.writer_error.set(true);
            status!(WriterLost);
            hw.writer_error.set(false);
            snap.try_send(snapshot("A", "A", Some(7))).expect("return");
            status!(Restored);
            cmd.try_send(SessionCommand::Stop).expect("stop");
            next!(SessionEvent::Stopping);
            next!(SessionEvent::SessionStopped { .. });
            return;
        }
        if scenario == Scenario::Reasons {
            let uid = load_device_manifest().expect("manifest").main_device_uid;
            for _ in 0..2 {
                snap.try_send(snapshot("A", "", Some(7))).expect("loss");
                snap.try_send(snapshot("A", "", Some(7))).expect("repeat");
                status!(InputLost);
                snap.try_send(snapshot(&uid, &uid, Some(7))).expect("loop");
                status!(Loopback);
                snap.try_send(snapshot("A", "A", None)).expect("writer");
                status!(WriterLost);
            }
            assert_eq!(*hw.opened.borrow(), ["A"]);
            snap.try_send(snapshot("A", "A", Some(7))).expect("return");
            status!(Restored);
            cmd.try_send(SessionCommand::Stop).expect("stop");
            next!(SessionEvent::Stopping);
            next!(SessionEvent::SessionStopped { .. });
            return;
        }
        if scenario == Scenario::ObserverClosed {
            drop(snap);
            status!(InputLost);
            return;
        }
        if toggle {
            if scenario == Scenario::OfflineToggle {
                snap.send(snapshot("A", "", Some(7))).await.expect("loss");
                status!(InputLost);
                tokio::time::sleep(Duration::from_millis(450)).await;
                cmd.send(SessionCommand::SpaceKeyEvent)
                    .await
                    .expect("space");
                next!(SessionEvent::PttReleaseRequired);
                snap.send(snapshot("A", "A", Some(7)))
                    .await
                    .expect("return");
            } else {
                snap.send(snapshot("A", "B", Some(7)))
                    .await
                    .expect("change");
                status!(DefaultChanged);
            }
            status!(Restored);
            for _ in 0..3 {
                tokio::time::sleep(Duration::from_millis(180)).await;
                cmd.send(SessionCommand::SpaceKeyEvent)
                    .await
                    .expect("repeat");
                next!(SessionEvent::PttReleaseRequired);
                assert!(!hw.gate.get());
            }
            tokio::time::sleep(Duration::from_millis(450)).await;
            cmd.send(SessionCommand::SpaceKeyEvent)
                .await
                .expect("fresh");
            next!(SessionEvent::StateChanged { .. });
            assert!(hw.gate.get());
            cmd.send(SessionCommand::SpaceKeyEvent).await.expect("end");
            next!(SessionEvent::SilentDiscard { .. });
            assert!(!hw.gate.get());
            cmd.send(SessionCommand::Stop).await.expect("stop");
            next!(SessionEvent::Stopping);
            next!(SessionEvent::SessionStopped { .. });
            return;
        }
        if fixed {
            snap.send(snapshot("A", "C", Some(7)))
                .await
                .expect("local test transport");
            cmd.send(SessionCommand::CycleLanguage)
                .await
                .expect("local test transport");
            next!(SessionEvent::LanguageSwitchRejected { busy: true, .. });
            assert!(hw.gate.get());
            snap.send(snapshot("replacement", "B", Some(7)))
                .await
                .expect("local test transport");
            status!(InputLost);
            assert_eq!(*hw.opened.borrow(), ["A"]);
            cmd.send(SessionCommand::PttUp)
                .await
                .expect("local test transport");
            cmd.send(SessionCommand::PttDown)
                .await
                .expect("local test transport");
            next!(SessionEvent::PttReleaseRequired);
            hw.fail_open.set(true);
            snap.send(snapshot("A", "C", Some(7)))
                .await
                .expect("local test transport");
            cmd.send(SessionCommand::PttDown)
                .await
                .expect("local test transport");
            next!(SessionEvent::PttReleaseRequired);
            assert_eq!(*hw.opened.borrow(), ["A", "A"]);
            hw.fail_open.set(false);
            snap.send(snapshot("A", "C", Some(7)))
                .await
                .expect("local test transport");
        } else {
            let next = if matches!(scenario, Scenario::QueuedDown | Scenario::QueuedSpace) {
                "C"
            } else {
                "B"
            };
            snap.send(snapshot("A", next, Some(7)))
                .await
                .expect("local test transport");
            status!(DefaultChanged);
        }
        status!(Restored);
        assert_eq!(
            hw.opened.borrow().last().expect("reopened microphone"),
            match scenario {
                Scenario::Fixed => "A",
                Scenario::QueuedDown | Scenario::QueuedSpace => "C",
                _ => "B",
            }
        );
        cmd.send(SessionCommand::PttDown)
            .await
            .expect("local test transport");
        next!(SessionEvent::PttReleaseRequired);
        assert!(!hw.gate.get());
        cmd.send(SessionCommand::PttUp)
            .await
            .expect("local test transport");
        cmd.send(SessionCommand::PttDown)
            .await
            .expect("local test transport");
        next!(SessionEvent::StateChanged { .. });
        assert!(hw.gate.get());
        hw.mic
            .borrow_mut()
            .as_mut()
            .expect("open microphone")
            .push_slice(&vec![-0.3; if fixed { 24479 } else { 8000 }]);
        next!(SessionEvent::FirstAudioLatency { .. });
        assert!(hw.queued.borrow().iter().any(|&v| v < -5000));
        assert!(hw.queued.borrow().iter().all(|&v| v < 5000));
        if fixed {
            cmd.send(SessionCommand::PttUp)
                .await
                .expect("local test transport");
            next!(SessionEvent::TurnDraining { .. });
            snap.send(snapshot("A", "C", None))
                .await
                .expect("local test transport");
            status!(WriterLost);
            hw.writer.set(8);
            snap.send(snapshot("A", "C", Some(8)))
                .await
                .expect("local test transport");
            status!(Restored);
            hw.writer.set(9);
            snap.send(snapshot("A", "C", Some(9)))
                .await
                .expect("local test transport");
            status!(WriterLost);
        } else {
            let uid = load_device_manifest().expect("manifest").main_device_uid;
            snap.send(snapshot(&uid, &uid, Some(7)))
                .await
                .expect("local test transport");
            status!(Loopback);
            snap.send(snapshot("A", "", Some(7)))
                .await
                .expect("local test transport");
            status!(InputLost);
            cmd.send(SessionCommand::PttDown)
                .await
                .expect("local test transport");
            next!(SessionEvent::PttReleaseRequired);
            snap.send(snapshot("A", "B", Some(7)))
                .await
                .expect("local test transport");
            status!(Restored);
            hw.stream_error.set(true);
            status!(InputLost);
            hw.stream_error.set(false);
            snap.send(snapshot("A", "B", Some(7)))
                .await
                .expect("local test transport");
        }
        status!(Restored);
        cmd.send(SessionCommand::PttUp)
            .await
            .expect("release before lock");
        cmd.send(SessionCommand::PttDown)
            .await
            .expect("fresh press");
        next!(SessionEvent::StateChanged { .. });
        assert!(hw.gate.get());
        cmd.send(SessionCommand::ScreenLock)
            .await
            .expect("screen lock");
        next!(SessionEvent::ScreenLockForcedRelease { .. });
        assert!(!hw.gate.get());
        assert!(hw.queued.borrow().is_empty());
        cmd.send(SessionCommand::Stop)
            .await
            .expect("local test transport");
        next!(SessionEvent::Stopping);
        next!(SessionEvent::SessionStopped { .. });
    };
    Box::pin(tokio::time::timeout(Duration::from_secs(5), async {
        let (result, ()) = tokio::join!(
            async {
                let result = actor.await;
                if scenario == Scenario::ObserverClosed {
                    assert!(!hw.gate.get());
                    assert!(hw.queued.borrow().is_empty());
                }
                result
            },
            drive
        );
        if scenario == Scenario::ObserverClosed {
            assert!(matches!(result, Err(RuntimeError::Audio(_))));
        } else {
            assert_eq!(result.expect("session actor").turns_completed, 0);
        }
    }))
    .await
    .expect("device transition timed out");
}

/// [TC-RT-020]
#[tokio::test]
async fn device_events_fixed_loss_reopens_only_original_and_discards_writer_audio() {
    exercise(Scenario::Fixed).await;
}

/// [TC-RT-021]
#[tokio::test]
async fn device_events_default_change_and_loopback_require_new_press() {
    exercise(Scenario::Default).await;
}

/// [TC-RT-022]
#[tokio::test]
async fn device_events_no_default_rejects_start_before_opening_other_mics() {
    reject_missing_default(None).await;
    reject_missing_default(Some(MicSelector::SystemDefault)).await;
}

async fn reject_missing_default(selector: Option<MicSelector>) {
    let mut config = mock_session_config(echo_peer().await, None);
    config.input_source = SessionInputSource::PhysicalMic {
        selector,
        aec_config: AecConfig::default(),
    };
    let hw = Rc::new(Hardware::default());
    let (snap, rx) = mpsc::channel(1);
    snap.send(snapshot("A", "", Some(7)))
        .await
        .expect("local test transport");
    let source = Source { hw: hw.clone(), rx };
    let (cmd, commands) = mpsc::channel(1);
    cmd.send(SessionCommand::Stop)
        .await
        .expect("local test transport");
    let result = run_session_with_devices(config, commands, source, |_| {}).await;
    assert!(matches!(result, Err(RuntimeError::Audio(_))));
    assert!(hw.opened.borrow().is_empty());
}

/// [TC-RT-023]
#[tokio::test]
async fn device_events_observer_closure_mutes_and_flushes_before_error() {
    exercise(Scenario::ObserverClosed).await;
}

/// [TC-RT-024]
#[tokio::test]
async fn device_events_toggle_default_change_requires_quiet_before_restart() {
    exercise(Scenario::Toggle).await;
}

/// [TC-RT-025]
#[tokio::test]
async fn device_events_toggle_offline_press_extends_release_interval() {
    exercise(Scenario::OfflineToggle).await;
}

/// [TC-RT-026]
#[tokio::test]
async fn device_events_queued_down_requires_release() {
    exercise(Scenario::QueuedDown).await;
}

/// [TC-RT-027]
#[tokio::test]
async fn device_events_queued_space_requires_release() {
    exercise(Scenario::QueuedSpace).await;
}

/// [TC-RT-028]
#[tokio::test]
async fn device_events_startup_backlog_skips_obsolete_default() {
    exercise(Scenario::Startup).await;
}

/// [TC-RT-029]
#[tokio::test]
async fn device_events_offline_reason_updates_without_duplicates() {
    exercise(Scenario::Reasons).await;
}

/// [TC-RT-030]
#[tokio::test]
async fn device_events_writer_stream_failure_mutes_capture() {
    exercise(Scenario::WriterError).await;
}
