use super::capture_health::*;
use super::*;
use ringbuf::traits::{Producer, Split};
use sonlo_audio::capture::{CaptureBackendKind, CaptureControl, CaptureProgress, CaptureTelemetry};
use sonlo_audio::devices::OutputRouteKind;

pub(super) struct Fixture {
    pub initial: Option<Opened>,
    pub requests: std::sync::mpsc::Sender<Reply>,
    pub ticks: mpsc::Receiver<(Duration, CaptureProgress)>,
    pub observed: mpsc::UnboundedSender<(TransportState, bool, usize)>,
}

fn microphone(rate: u32) -> (Opened, ringbuf::HeapProd<f32>) {
    let (producer, consumer) = ringbuf::HeapRb::new(32000).split();
    let telemetry = CaptureTelemetry {
        requested_mode: sonlo_audio::capture::AecMode::default(),
        active_backend: CaptureBackendKind::Cpal,
        device_name: "Fixture".into(),
        device_uid: "fixture-uid".into(),
        sample_rate: rate,
        aec_enabled: false,
        agc_enabled: false,
        ducking_configured: false,
        advanced_ducking: false,
        ducking_level: sonlo_audio::capture::AecDuckingLevel::default(),
        output_device_name: None,
        output_route: OutputRouteKind::Unknown,
        plan_reason: String::new(),
        fallback_reason: None,
        bluetooth_mic_warning: false,
    };
    (
        Opened {
            #[cfg(target_os = "macos")]
            format: None,
            control: CaptureControl::default(),
            telemetry,
            consumer,
        },
        producer,
    )
}

fn progress(sequence: u64, consecutive_errors: u16) -> CaptureProgress {
    CaptureProgress {
        sequence,
        consecutive_errors,
    }
}

const MS: fn(u64) -> Duration = Duration::from_millis;

/// [TC-RT-060] A disabled watch stays idle. Silence counts for the full press.
#[test]
fn capture_health_disabled_and_silent_streams_do_not_timeout() {
    let mut watch = CaptureWatch::default();
    assert_eq!(watch.poll(MS(5000), progress(0, 7)), None);
    watch.arm(MS(5000), progress(0, 0));
    for i in 1..=250 {
        assert_eq!(watch.poll(MS(5000 + i * 20), progress(i, 0)), None);
    }
    assert_eq!(watch.poll(MS(10999), progress(250, 2)), None);
    assert_eq!(
        watch.poll(MS(11000), progress(250, 2)),
        Some(CaptureFault::Stalled)
    );
}

/// [TC-RT-061] A fresh gate gets the longer deadline, even on a reused stream.
#[test]
fn capture_health_first_frame_and_error_thresholds_are_inclusive() {
    for (errors, fault) in [(2, CaptureFault::NoFirstFrame), (3, CaptureFault::Render)] {
        let mut watch = CaptureWatch::default();
        watch.arm(MS(100), progress(11, 0));
        assert_eq!(watch.poll(MS(1599), progress(11, errors)), None);
        assert_eq!(watch.poll(MS(1600), progress(11, errors)), Some(fault));
    }
}

/// [TC-RT-062] The last success clears earlier errors, including within one poll.
#[test]
fn capture_health_success_followed_by_errors_preserves_new_streak() {
    for (errors, fault) in [(0, CaptureFault::Stalled), (3, CaptureFault::Render)] {
        let mut watch = CaptureWatch::default();
        watch.arm(Duration::ZERO, progress(0, 0));
        assert_eq!(watch.poll(MS(1200), progress(0, 4)), None);
        assert_eq!(watch.poll(MS(1499), progress(1, errors)), None);
        assert_eq!(watch.poll(MS(2498), progress(1, errors)), None);
        assert_eq!(watch.poll(MS(2499), progress(1, errors)), Some(fault));
    }
}

/// [TC-RT-063] Automatic opens never start speech. A retry needs a live new press.
#[test]
fn capture_health_retry_requires_release_and_current_request() {
    let mut r = Recovery::default();
    let auto = r.fault().expect("automatic");
    assert_eq!(r.press(), None);
    assert_eq!(r.complete(auto, false), Some(false));
    assert_eq!(r.press(), None);
    r.release();
    let manual = r.press().expect("fresh press");
    assert_eq!(r.press(), None);
    r.release();
    let newer = r.press().expect("retry");
    assert_eq!(r.complete(manual, true), None);
    assert_eq!(r.complete(newer, true), Some(true));
    assert_eq!(r.complete(newer, true), None);
    let auto = r.fault().expect("new fault");
    assert_eq!(r.complete(auto, true), Some(false));
    assert_eq!(r.press(), None);
    r.release();
    let auto = r.fault().expect("automatic");
    r.invalidate();
    assert_eq!(r.complete(auto, true), None);
}

async fn loopback(disconnect: bool) -> (String, mpsc::UnboundedReceiver<Vec<i16>>) {
    use base64::Engine;
    use futures_util::{SinkExt, StreamExt};
    use tokio_tungstenite::tungstenite::Message;
    let listener = tokio::net::TcpListener::bind("127.0.0.1:0")
        .await
        .expect("listen");
    let url = format!("ws://{}/ws", listener.local_addr().expect("address"));
    let (tx, rx) = mpsc::unbounded_channel();
    tokio::spawn(async move {
        let mut first = true;
        while let Ok((stream, _)) = listener.accept().await {
            if disconnect && !first {
                std::future::pending::<()>().await;
            }
            first = false;
            let tx = tx.clone();
            tokio::spawn(async move {
                let mut socket = tokio_tungstenite::accept_async(stream)
                    .await
                    .expect("socket");
                if socket.next().await.is_none() {
                    return;
                }
                if socket
                    .send(Message::Text(r#"{"setupComplete":{}}"#.into()))
                    .await
                    .is_err()
                {
                    return;
                }
                while let Some(Ok(Message::Text(text))) = socket.next().await {
                    let msg: Value = serde_json::from_str(&text).expect("json");
                    if let Some(data) = msg["realtimeInput"]["audio"]["data"].as_str() {
                        let bytes = base64::engine::general_purpose::STANDARD
                            .decode(data)
                            .expect("pcm");
                        let _ = tx.send(
                            bytes
                                .chunks_exact(2)
                                .map(|s| i16::from_le_bytes([s[0], s[1]]))
                                .collect(),
                        );
                        if disconnect {
                            let _ = socket.close(None).await;
                            break;
                        }
                    }
                }
            });
        }
    });
    (url, rx)
}

async fn command(tx: &mpsc::Sender<SessionCommand>, cmd: SessionCommand) {
    tx.send(cmd).await.expect("actor");
    drop(tx.reserve().await.expect("command consumed"));
}

#[derive(Clone, Copy, PartialEq, Eq)]
enum Scenario {
    Lock,
    TerminalLock,
    Automatic,
    Repress,
    ReleaseAgain,
    LockDuringRepress,
    Passthrough,
    Toggle,
    Retry,
    Terminal,
}

async fn exercise_session(scenario: Scenario) {
    let passthrough = scenario == Scenario::Passthrough;
    let toggle = scenario == Scenario::Toggle;
    let terminal = matches!(scenario, Scenario::Terminal | Scenario::TerminalLock);
    let (endpoint_url, mut pcm) = loopback(passthrough).await;
    let config = SessionConfig {
        backup_pipeline: None,
        voice_name: None,
        offline_voice_policy: if passthrough {
            sonlo_core::OfflineVoicePolicy::AllowOnFreshPress
        } else {
            sonlo_core::OfflineVoicePolicy::Mute
        },
        provider: AiProviderKind::CustomLiveWs,
        pipeline: TranslationPipeline::LiveTranslate,
        system_prompt: None,
        terms_prompt: None,
        model_id: "offline".into(),
        endpoint_url,
        api_key: Zeroizing::new("offline".into()),
        credential_source: "fixture".into(),
        target_lang: "en".into(),
        source_lang: None,
        input_source: SessionInputSource::PhysicalMic {
            selector: None,
            aec_config: AecConfig::default(),
        },
        aec_config: AecConfig::default(),
        dump_audio_dir: None,
        mock_local: true,
        monitor_speakers: false,
        mode: if toggle {
            PttInputMode::Toggle
        } else {
            PttInputMode::Hold
        },
        hold_timeout_ms: 550,
        auto_exit_after_turns: None,
    };
    let (initial, mut old) = microphone(16000);
    let (tx, rx) = mpsc::channel(1);
    let (requests, opens) = std::sync::mpsc::channel();
    let (clock, ticks) = mpsc::channel(1);
    let (observed, mut states) = mpsc::unbounded_channel();
    let fixture = Fixture {
        initial: Some(initial),
        requests,
        ticks,
        observed,
    };
    let (notify, mut events) = mpsc::unbounded_channel();
    let actor = Box::pin(run_actor(
        config,
        rx,
        |e| {
            let _ = notify.send(e);
        },
        SystemDevices::new(load_device_manifest().unwrap()),
        AiLiveClient::connect_ready,
        None,
        (Some(fixture), tests::Recording::default()),
    ));
    let drive = Box::pin(async move {
        assert!(matches!(
            events.recv().await.expect("startup"),
            SessionEvent::StartupReady(_)
        ));
        let down = if toggle || terminal {
            SessionCommand::SpaceKeyEvent
        } else {
            SessionCommand::PttDown
        };
        command(&tx, down.clone()).await;
        assert_eq!(old.push_slice(&[0.25; 640]), 640);
        clock.send((MS(20), progress(1, 0))).await.expect("tick");
        assert_eq!(
            states.recv().await.expect("state").0,
            TransportState::Translating
        );
        assert!(pcm
            .recv()
            .await
            .expect("first audio")
            .iter()
            .all(|s| *s > 7000));
        if scenario == Scenario::Lock {
            command(&tx, SessionCommand::ScreenLock).await;
            old.push_slice(&[0.75; 640]);
            clock.send((MS(3000), progress(2, 0))).await.expect("idle");
            assert!(!states.recv().await.expect("locked").1);
            assert!(pcm.try_recv().is_err());
            assert!(opens.try_recv().is_err());
            command(&tx, SessionCommand::PttDown).await;
            command(&tx, SessionCommand::CycleLanguage).await;
            old.push_slice(&[-0.5; 640]);
            clock.send((MS(3020), progress(3, 0))).await.expect("fresh");
            assert!(states.recv().await.expect("new press").1);
            let samples = pcm.recv().await.expect("new audio");
            assert_eq!(samples.len(), 640);
            assert!(samples.iter().all(|s| *s < -15000));
            tx.send(SessionCommand::Stop).await.expect("stop");
            return;
        }
        let mut pushed = 0;
        if passthrough {
            while !matches!(
                events.recv().await.expect("event"),
                SessionEvent::ConnectionDegraded { .. }
            ) {}
            assert_eq!(old.push_slice(&[0.75; 640]), 640);
            clock.send((MS(30), progress(1, 0))).await.expect("muted");
            assert_eq!(states.recv().await.expect("muted").2, 0);
            command(&tx, SessionCommand::PttUp).await;
            command(&tx, SessionCommand::PttDown).await;
            old.push_slice(&[0.25; 640]);
            clock.send((MS(40), progress(2, 0))).await.expect("tick");
            let state = states.recv().await.expect("state");
            assert_eq!(state.0, TransportState::PassthroughLive);
            pushed = state.2;
            assert!(pushed > 0);
        }
        old.push_slice(&[0.75; 640]);
        clock
            .send((MS(1040), progress(if passthrough { 2 } else { 1 }, 0)))
            .await
            .expect("fault");
        let state = states.recv().await.expect("state");
        assert!(
            !state.1,
            "fault must release the live press before sending queued PCM"
        );
        assert_eq!(state.2, pushed);
        assert!(std::iter::from_fn(|| events.try_recv().ok())
            .any(|e| matches!(e, SessionEvent::PttStartRejected { .. })));
        let auto = opens.try_recv().expect("one reopen");
        if passthrough {
            tx.send(SessionCommand::Stop).await.expect("stop");
            tx.closed().await;
            assert!(auto.send(Some(microphone(16000).0)).is_err());
            return;
        }
        let (fresh, mut new) = microphone(16000);
        if scenario == Scenario::TerminalLock {
            command(&tx, SessionCommand::ScreenLock).await;
            assert!(auto.send(Some(fresh)).is_err());
            command(&tx, down.clone()).await;
            assert!(opens.try_recv().is_err());
            clock
                .send((MS(1500), progress(0, 0)))
                .await
                .expect("repeat");
            assert!(!states.recv().await.expect("idle").1);
            command(&tx, down.clone()).await;
            clock.send((MS(1600), progress(0, 0))).await.expect("held");
            assert!(!states.recv().await.expect("idle").1);
            command(&tx, down.clone()).await;
            assert!(opens.try_recv().is_err());
            clock.send((MS(2150), progress(0, 0))).await.expect("quiet");
            assert!(!states.recv().await.expect("idle").1);
            command(&tx, down).await;
            let _retry = opens.try_recv().expect("fresh retry");
            tx.send(SessionCommand::Stop).await.expect("stop");
            return;
        }
        if matches!(
            scenario,
            Scenario::Repress | Scenario::ReleaseAgain | Scenario::LockDuringRepress
        ) {
            command(&tx, SessionCommand::PttUp).await;
            command(&tx, down.clone()).await;
            command(&tx, down).await;
            assert!(opens.try_recv().is_err());
            assert!(auto.send(Some(fresh)).is_ok());
            if scenario == Scenario::ReleaseAgain {
                command(&tx, SessionCommand::PttUp).await;
            } else if scenario == Scenario::LockDuringRepress {
                command(&tx, SessionCommand::ScreenLock).await;
            }
            clock.send((MS(1060), progress(0, 0))).await.expect("open");
            states.recv().await.expect("state");
            let held = scenario == Scenario::Repress;
            if held {
                assert_eq!(new.push_slice(&[-0.5; 640]), 640);
            }
            clock.send((MS(1080), progress(1, 0))).await.expect("audio");
            assert_eq!(states.recv().await.expect("state").1, held);
            assert!(opens.try_recv().is_err());
            if held {
                let samples = pcm.recv().await.expect("new audio");
                assert_eq!(samples.len(), 640);
                assert!(samples.iter().all(|s| *s < -15000));
            } else {
                assert!(pcm.try_recv().is_err());
            }
            tx.send(SessionCommand::Stop).await.expect("stop");
            return;
        }
        if toggle {
            assert!(auto.send(None).is_ok());
            clock
                .send((MS(1060), progress(0, 0)))
                .await
                .expect("failed");
            assert!(!states.recv().await.expect("state").1);
            command(&tx, down.clone()).await;
            let retry = opens.try_recv().expect("explicit retry");
            command(&tx, SessionCommand::ScreenLock).await;
            assert!(retry.send(Some(fresh)).is_err());
            clock
                .send((MS(1080), progress(0, 0)))
                .await
                .expect("locked");
            assert!(!states.recv().await.expect("state").1);
            assert!(opens.try_recv().is_err());
            tx.send(SessionCommand::Stop).await.expect("stop");
            return;
        }
        if scenario == Scenario::Retry {
            assert!(auto.send(None).is_ok());
            clock
                .send((MS(1060), progress(0, 0)))
                .await
                .expect("failed");
            assert!(!states.recv().await.expect("state").1);
            command(&tx, down.clone()).await;
            assert!(opens.try_recv().is_err());
            command(&tx, SessionCommand::PttUp).await;
            command(&tx, down.clone()).await;
            let cancelled = opens.try_recv().expect("first retry");
            command(&tx, SessionCommand::PttUp).await;
            command(&tx, down.clone()).await;
            assert!(cancelled.send(Some(microphone(16000).0)).is_err());
            let retry = opens.try_recv().expect("new retry");
            command(&tx, down.clone()).await;
            assert!(opens.try_recv().is_err());
            assert!(retry.send(Some(fresh)).is_ok());
            clock
                .send((MS(1080), progress(0, 0)))
                .await
                .expect("opened");
            states.recv().await.expect("state");
            new.push_slice(&[-0.5; 640]);
            clock.send((MS(1100), progress(1, 0))).await.expect("audio");
            assert!(
                states.recv().await.expect("state").1,
                "valid retry must start speech"
            );
            assert!(pcm
                .recv()
                .await
                .expect("retry audio")
                .iter()
                .all(|s| *s < -15000));
            tx.send(SessionCommand::Stop).await.expect("stop");
            return;
        }
        assert!(auto.send(Some(fresh)).is_ok());
        command(&tx, down.clone()).await;
        clock.send((MS(1060), progress(0, 0))).await.expect("held");
        assert!(!states.recv().await.expect("state").1);
        command(&tx, down.clone()).await;
        command(&tx, SessionCommand::CycleLanguage).await;
        new.push_slice(&[0.75; 640]);
        clock.send((MS(1100), progress(0, 0))).await.expect("held");
        assert!(!states.recv().await.expect("state").1);
        assert!(opens.try_recv().is_err());
        if terminal {
            clock
                .send((MS(1700), progress(0, 0)))
                .await
                .expect("inactivity");
            assert!(!states.recv().await.expect("state").1);
        } else {
            command(&tx, SessionCommand::PttUp).await;
        }
        command(&tx, down).await;
        new.push_slice(&[-0.5; 640]);
        clock
            .send((MS(if terminal { 1720 } else { 1120 }), progress(1, 0)))
            .await
            .expect("fresh audio");
        assert!(states.recv().await.expect("state").1);
        let samples = pcm.recv().await.expect("new audio");
        assert_eq!(samples.len(), 640);
        assert!(samples.iter().all(|s| *s < -15000));
        tx.send(SessionCommand::Stop).await.expect("stop");
    });
    let (report, ()) =
        tokio::time::timeout(Duration::from_secs(5), async { tokio::join!(actor, drive) })
            .await
            .expect("actor deadline");
    assert_eq!(report.expect("report").target_lang, "en");
}

/// [TC-RT-064] A held key cannot send again until release and a new press.
#[tokio::test]
async fn capture_health_session_rearm_sends_only_new_pcm() {
    exercise_session(Scenario::Automatic).await;
}

/// [TC-RT-065] Passthrough must stop before pushing queued input.
#[tokio::test]
async fn capture_health_passthrough_stop_discards_pending_reopen() {
    exercise_session(Scenario::Passthrough).await;
}

/// [TC-RT-066] Toggle can retry once, but a lock cancels the request.
#[tokio::test]
async fn capture_health_toggle_lock_rejects_retry_completion() {
    exercise_session(Scenario::Toggle).await;
}

/// [TC-RT-067] A released retry is stale. Only a still-held request may start.
#[tokio::test]
async fn capture_health_manual_retry_starts_only_for_current_press() {
    exercise_session(Scenario::Retry).await;
}

/// [TC-RT-068] Raw key repeats cannot resume until a full inactivity interval.
#[tokio::test]
async fn capture_health_terminal_repeat_waits_for_inactivity() {
    exercise_session(Scenario::Terminal).await;
}

/// [TC-RT-069] Only a live new press may start when the automatic open completes.
#[tokio::test]
async fn capture_health_pending_reopen_honors_current_press() {
    exercise_session(Scenario::ReleaseAgain).await;
    exercise_session(Scenario::LockDuringRepress).await;
    exercise_session(Scenario::Repress).await;
}

/// [TC-RT-070] Screen lock ends a physical press even if its key-up is lost.
#[tokio::test]
async fn capture_health_lock_without_up_accepts_fresh_down() {
    exercise_session(Scenario::Lock).await;
}

/// [TC-RT-071] A second lock must preserve the terminal inactivity interval.
#[tokio::test]
async fn capture_health_terminal_lock_during_deadline_ignores_repeats() {
    exercise_session(Scenario::TerminalLock).await;
}

/// [TC-RT-072] Release cancels speech intent even when the automatic reply is queued.
#[test]
fn capture_health_short_press_keeps_automatic_stream_muted_and_reusable() {
    for queued in [false, true] {
        let (requests, opens) = std::sync::mpsc::channel();
        let (initial, _) = microphone(16000);
        let mut mic = Microphone::new(
            initial.control,
            initial.telemetry,
            Owner::new(requests, None),
        );
        mic.fault();
        let auto = opens.try_recv().expect("automatic");
        mic.release();
        assert!(!mic.can_start());
        if !queued {
            mic.release();
        }
        assert!(auto.send(Some(microphone(16000).0)).is_ok());
        if queued {
            mic.release();
        }
        let (_, start) = mic.poll_open().expect("kept reply").expect("opened");
        assert!(!start);
        assert!(mic.can_start());
        assert!(opens.try_recv().is_err());
    }
}

/// [TC-RT-073] The next session may acquire the device as soon as its owner returns.
#[test]
fn capture_health_owner_exit_releases_resource_before_restart() {
    use std::sync::{mpsc, Arc};
    let device = Arc::new(());
    let lease = device.clone();
    let (requests, inbox) = mpsc::channel::<Reply>();
    let (ready, started) = mpsc::sync_channel(0);
    let worker = std::thread::spawn(move || {
        ready.send(()).expect("ready");
        assert!(inbox.recv().is_err());
        drop(lease);
    });
    let owner = Owner::new(requests, Some(worker));
    started.recv_timeout(MS(2000)).expect("capture active");
    drop(owner);
    assert!(Arc::try_unwrap(device).is_ok(), "device still in use");
}

/// [TC-RT-074] A previous writer can finish on the same tick as terminal Hold expiry.
#[test]
fn capture_health_deferred_gate_at_hold_expiry_stays_closed() {
    let timeout = MS(550);
    assert!(can_retry_capture_gate(false, None, timeout));
    assert!(!can_retry_capture_gate(true, Some(MS(549)), timeout));
    assert!(can_retry_capture_gate(false, Some(MS(549)), timeout));
    assert!(!can_retry_capture_gate(false, Some(MS(550)), timeout));
    assert!(!can_retry_capture_gate(false, Some(MS(551)), timeout));
}
