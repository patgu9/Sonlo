use super::{
    mock_session_config, spawn_controlled_server, SessionCommand, SessionEvent, TranslationPipeline,
};
use serde_json::{json, Value};
use sonlo_runtime::{run_session_with_voice_stage, voice_stage::*, xvc::*};
use std::{
    fs,
    os::unix::fs::{symlink, PermissionsExt},
    path::{Path, PathBuf},
    process::Command,
    sync::atomic::{AtomicU64, Ordering},
    time::{Duration, Instant},
};
use tokio::time::timeout;

struct RuntimeDir(PathBuf);
impl Drop for RuntimeDir {
    fn drop(&mut self) {
        let _ = fs::remove_dir_all(&self.0);
    }
}
impl RuntimeDir {
    fn new() -> Self {
        static NEXT: AtomicU64 = AtomicU64::new(0);
        let root = std::env::temp_dir().join(format!(
            "sonlo-xvc-{}-{}",
            std::process::id(),
            NEXT.fetch_add(1, Ordering::Relaxed)
        ));
        fs::create_dir(&root).expect("exclusive directory");
        let guard = Self(root);
        let base = Path::new(env!("CARGO_MANIFEST_DIR")).join("../..");
        let worker = "tests/fixtures/personal-voice/fake_worker.py";
        for name in [
            worker,
            "workers/xvc/protocol.py",
            "workers/xvc/worker.py",
            "workers/xvc/dsp.py",
            "workers/xvc/model_adapter.py",
        ] {
            let dest = guard.0.join(name);
            fs::create_dir_all(dest.parent().expect("parent")).expect("dirs");
            fs::copy(base.join(name), dest).expect("copy");
        }
        let python = Command::new("python3")
            .args(["-c", "import sys;print(sys.executable)"])
            .output()
            .expect("python");
        let executable = String::from_utf8(python.stdout).expect("python path");
        let launcher = guard.0.join("python");
        fs::copy(executable.trim(), &launcher).expect("copy interpreter");
        fs::set_permissions(launcher, fs::Permissions::from_mode(0o700)).expect("executable");
        fs::write(guard.0.join("weights"), b"123").expect("weights");
        assert!(Command::new("python3")
            .arg(base.join("workers/xvc/build_manifest.py"))
            .arg(&guard.0)
            .args([
                "--model-version",
                "v1",
                "--interpreter",
                "python",
                "--entrypoint",
                worker
            ])
            .status()
            .expect("build")
            .success());
        guard
    }
    async fn ready(&self, args: &[&str]) -> (VoiceStage, WarmupMetrics) {
        let args = args.iter().map(ToString::to_string).collect::<Vec<_>>();
        timeout(
            Duration::from_secs(8),
            prepare_voice(
                Some(&self.0),
                StepTier::default(),
                VoiceSource::Reference(vec![5; 4800]),
                &args,
                &Cancellation::default(),
            ),
        )
        .await
        .expect("bounded")
        .expect("warmup")
    }
}

/// [TC-RT-107] Verification rejects incompatible, incomplete, unsafe and modified runtime trees.
#[test]
fn manifest_invalid_tree_blocks_launch() {
    let dir = RuntimeDir::new();
    let path = dir.0.join("manifest.json");
    let verify = || verify_runtime_dir(&dir.0);
    verify().expect("valid");
    assert!(verify_runtime_dir(&dir.0.join("absent")).is_err());
    let original: Value =
        serde_json::from_slice(&fs::read(&path).expect("manifest")).expect("json");
    for (key, val) in [
        ("schema_version", json!(2)),
        ("protocol_version", json!(2)),
        ("model_version", json!("v2")),
        ("interpreter", json!("missing")),
        ("entrypoint", json!("unknown")),
        ("extra", json!(1)),
    ] {
        let mut bad = original.clone();
        bad[key] = val;
        fs::write(&path, bad.to_string()).expect("write");
        assert!(verify().is_err(), "{key}");
    }
    for name in ["../escape", "/etc/passwd", "weights"] {
        let mut bad = original.clone();
        bad["files"][0]["path"] = json!(name);
        fs::write(&path, bad.to_string()).expect("write");
        assert!(verify().is_err());
    }
    fs::write(&path, vec![32; 262_145]).expect("large");
    assert!(verify().is_err());
    fs::rename(&path, dir.0.join("old")).expect("move");
    assert!(verify().is_err());
    fs::write(&path, original.to_string()).expect("restore");
    let launcher = dir.0.join("python");
    fs::set_permissions(&launcher, fs::Permissions::from_mode(0o600)).expect("chmod");
    assert!(verify().is_err());
    fs::set_permissions(launcher, fs::Permissions::from_mode(0o700)).expect("chmod");
    let weights = dir.0.join("weights");
    fs::write(&weights, b"124").expect("tamper");
    assert!(matches!(verify(), Err(SetupError::Checksum)));
    fs::rename(&weights, dir.0.join("saved")).expect("move");
    symlink("/etc/passwd", weights).expect("symlink");
    assert!(matches!(verify(), Err(SetupError::Path)));
}

/// [TC-RT-108] Invalid headers fail before waiting for a body.
#[tokio::test]
async fn codec_header_bounds_reject_corruption() {
    let mut frame = Frame::new(FrameKind::Step, 7, 9);
    frame.real_samples = 1;
    frame.payload = vec![1, 2];
    let bytes = frame.encode().expect("frame");
    assert_eq!(&bytes[..8], b"SXVC\x01\0\x06\0");
    assert_eq!(bytes.len(), 54);
    assert_eq!(
        FrameCodec::read(&mut &bytes[..]).await.expect("read"),
        frame
    );
    for (offset, value) in [(0, 0), (8, 3), (10, 2)] {
        let mut bad = bytes.clone();
        bad[offset] = value;
        assert!(matches!(
            FrameCodec::read(&mut &bad[..52]).await,
            Err(WorkerFault::Protocol)
        ));
    }
    let mut reply = frame.reply(FrameKind::StepDone);
    reply.session_epoch += 1;
    assert!(frame.check_reply(&reply).is_err());
    for cfg in [
        json!({"step_ms":180,"sample_rate":24000}),
        json!({"step_ms":160,"sample_rate":16000}),
        json!({"sample_rate":24000}),
    ] {
        assert!(validate_model(&cfg, StepTier::default()).is_err());
    }
    assert!(features_payload(0, VoiceSource::Features(vec![1])).is_err());
}

/// [TC-RT-109] Isolated interpreter drains stderr while receiving clean frames.
#[tokio::test]
async fn subprocess_environment_and_pipes_are_isolated() {
    let dir = RuntimeDir::new();
    let metrics = {
        let (mut stage, m) = dir
            .ready(&["--env-audit", "--stderr-flood", "--stray-print"])
            .await;
        stage.invalidate_all_sync().shutdown().await;
        m
    };
    assert!(metrics.env_keys.iter().any(|k| k == "PATH"));
    assert!(metrics.env_keys.iter().all(|k| matches!(
        k.as_str(),
        "PATH"
            | "TMPDIR"
            | "PYTHONNOUSERSITE"
            | "PYTHONDONTWRITEBYTECODE"
            | "PYTHONUTF8"
            | "PYTORCH_ENABLE_MPS_FALLBACK"
            | "OMP_NUM_THREADS"
            | "LC_CTYPE"
            | "__CF_USER_TEXT_ENCODING"
    )));
    assert!(metrics.steps >= 3);
}

async fn event(stage: &mut VoiceStage) -> VoiceStageEvent {
    timeout(Duration::from_secs(3), stage.recv_event())
        .await
        .expect("event")
}

/// [TC-RT-110] Crash and sample drift invalidate dependent turns, including buffered late frames.
#[tokio::test]
async fn worker_failure_discards_dependent_audio() {
    let dir = RuntimeDir::new();
    for flag in ["--crash", "--sample-drift", "--hang"] {
        let (mut stage, _) = dir.ready(&[flag]).await;
        for id in 1..=2 {
            stage.submit(id, vec![1; 6000]).expect("audio");
            stage.finish(id);
        }
        loop {
            match event(&mut stage).await {
                VoiceStageEvent::WorkerFailed(reason) => {
                    if flag == "--hang" {
                        assert_eq!(reason, WorkerFault::Unresponsive);
                    }
                    if flag == "--sample-drift" {
                        assert_eq!(reason, WorkerFault::SampleCountMismatch);
                    }
                    break;
                }
                VoiceStageEvent::Audio(1, _) | VoiceStageEvent::TurnFaulted(1, _) => (),
                _ => panic!("invalid completion"),
            }
        }
        assert!(stage.submit(3, vec![1]).is_err());
        assert!(timeout(Duration::from_millis(20), stage.recv_event())
            .await
            .is_err());
        stage.invalidate_all_sync().shutdown().await;
    }
}

/// [TC-RT-111] Tagged playback retains the previous tail and following audio after a partial turn faults.
#[tokio::test]
async fn tagged_overload_preserves_neighbor_audio() {
    use ringbuf::traits::Split;
    use sonlo_audio::playback::{
        push_tagged_slice, PlaybackCancelTable, PushOutcome, TaggedPlaybackConsumer,
    };
    let dir = RuntimeDir::new();
    let (mut stage, _) = dir.ready(&[]).await;
    let (mut producer, consumer) = ringbuf::HeapRb::new(64).split();
    let table = std::sync::Arc::new(PlaybackCancelTable::new());
    let mut ring = TaggedPlaybackConsumer::new(consumer, table.clone());
    for id in 0..3 {
        let tag = table.allocate_slot(id);
        stage
            .submit(id, vec![101 + id as i16; 5760])
            .expect("submit");
        let VoiceStageEvent::Audio(tg, pcm) = event(&mut stage).await else {
            panic!("audio")
        };
        assert_eq!(tg, id);
        assert_eq!(
            push_tagged_slice(
                &mut producer,
                &table,
                tag,
                &pcm.into_iter().map(f32::from).collect::<Vec<_>>()
            )
            .1,
            PushOutcome::Accepted
        );
        if id == 1 {
            assert_eq!(
                stage.submit(id, vec![1; 84240]),
                Err(TurnFault::BufferCapExceeded)
            );
            assert!(matches!(
                event(&mut stage).await,
                VoiceStageEvent::TurnFaulted(1, _)
            ));
            table.cancel_tag(tag);
        } else {
            stage.finish(id);
            assert!(matches!(event(&mut stage).await,VoiceStageEvent::Drained(t) if t==id));
        }
    }
    assert_eq!(
        std::iter::from_fn(|| ring.try_pop_live_sample()).collect::<Vec<_>>(),
        [vec![101.; 5760], vec![103.; 5760]].concat()
    );
    stage.invalidate_all_sync().shutdown().await;
}

/// [TC-RT-112] A lock releases the session before waiting for a stuck process to exit.
#[tokio::test]
async fn screen_lock_releases_before_worker_reap() {
    let dir = RuntimeDir::new();
    let (stage, metrics) = dir.ready(&["--hang"]).await;
    stage.submit(99, vec![2; 5760]).expect("wedge");
    assert!(timeout(Duration::from_millis(100), stage.recv_event())
        .await
        .is_err());
    let (tx, rx) = tokio::sync::mpsc::channel(8);
    let url = spawn_controlled_server(None, true, true, None, None).await;
    let mut cfg = mock_session_config(url, None);
    cfg.pipeline = TranslationPipeline::LivePrompt;
    let mut locked = false;
    let alive = || {
        std::path::Path::new(&format!("/proc/{}", metrics.pid)).exists()
            || Command::new("ps")
                .args(["-p", &metrics.pid.to_string(), "-o", "pid="])
                .output()
                .expect("ps")
                .status
                .success()
    };
    let mut start = None;
    let report = timeout(
        Duration::from_secs(5),
        run_session_with_voice_stage(
            cfg,
            rx,
            |e| match e {
                SessionEvent::StartupReady(_) => {
                    tx.try_send(SessionCommand::PttDown).expect("press");
                }
                SessionEvent::StateChanged { .. } if start.is_none() => {
                    start = Some(Instant::now());
                    tx.try_send(SessionCommand::ScreenLock).expect("lock");
                }
                SessionEvent::ScreenLockForcedRelease { .. } => {
                    assert!(start.expect("start").elapsed() < Duration::from_millis(250));
                    assert!(alive());
                    locked = true;
                    tx.try_send(SessionCommand::Stop).expect("stop");
                }
                _ => (),
            },
            stage,
        ),
    )
    .await
    .expect("bound")
    .expect("session");
    assert!(locked);
    assert_eq!(report.audio_pipeline.pushed_output_samples, 0);
    assert!(!alive());
}

/// [TC-RT-113] The actual actor waits for a short converted turn before finishing.
#[tokio::test]
async fn session_short_turn_renders_tagged_audio() {
    let dir = RuntimeDir::new();
    let (stage, _) = dir.ready(&[]).await;
    let (tx, rx) = tokio::sync::mpsc::channel(8);
    let url = spawn_controlled_server(Some(tx.clone()), true, true, None, None).await;
    let mut cfg = mock_session_config(url, Some(1));
    cfg.pipeline = TranslationPipeline::LivePrompt;
    let report = timeout(
        Duration::from_secs(6),
        run_session_with_voice_stage(
            cfg,
            rx,
            |e| {
                if matches!(e, SessionEvent::StartupReady(_)) {
                    tx.try_send(SessionCommand::PttDown).expect("press");
                }
            },
            stage,
        ),
    )
    .await
    .expect("bounded")
    .expect("session");
    assert_eq!(report.turns_completed, 1);
    assert!(report.audio_pipeline.pushed_output_samples > 0);
}

/// [TC-RT-117] A late step followed by Cancelled within grace leaves the next turn usable.
#[tokio::test]
async fn watchdog_late_reply_preserves_next_turn() {
    let dir = RuntimeDir::new();
    let (mut stage, _) = dir.ready(&["--delay-ms", "740,0"]).await;
    for id in 1..=2 {
        stage.submit(id, vec![id as i16; 5760]).expect("input");
        stage.finish(id);
    }
    assert!(matches!(
        event(&mut stage).await,
        VoiceStageEvent::TurnFaulted(1, TurnFault::StepWatchdogTimeout)
    ));
    let VoiceStageEvent::Audio(2, pcm) = event(&mut stage).await else {
        panic!("neighbor")
    };
    assert_eq!(pcm, vec![2; 5760]);
    assert!(matches!(
        event(&mut stage).await,
        VoiceStageEvent::Drained(2)
    ));
    stage.invalidate_all_sync().shutdown().await;
}

/// [TC-RT-118] Pre-cancelled preparation exits before spawning an interpreter.
#[tokio::test]
async fn preparation_cancelled_before_verification_returns_immediately() {
    let signal = Cancellation::default();
    signal.cancel();
    let result = prepare_voice(
        Some(Path::new("absent")),
        StepTier::default(),
        VoiceSource::Features(vec![1]),
        &[],
        &signal,
    )
    .await;
    assert!(matches!(result, Err(PreparationError::Cancelled)));
}

/// [TC-RT-119] Real worker conditioning and drain preserve all samples in each fixture.
#[tokio::test]
async fn production_worker_bursts_preserve_exact_samples() {
    let dir = RuntimeDir::new();
    let path = dir.0.join("manifest.json");
    let mut manifest: Value =
        serde_json::from_slice(&fs::read(&path).expect("read")).expect("json");
    manifest["entrypoint"] = json!("workers/xvc/worker.py");
    fs::write(path, manifest.to_string()).expect("manifest");
    let traces: Vec<Value> = serde_json::from_str(include_str!(
        "../../../../tests/fixtures/personal-voice/bursts.json"
    ))
    .expect("traces");
    assert_eq!(traces.len(), 9);
    for tier in [StepTier::LowLatency160, StepTier::Steady200] {
        let (mut stage, _) = prepare_voice(
            Some(&dir.0),
            tier,
            VoiceSource::Reference(vec![1; 2400]),
            &["--adapter".into(), "identity".into()],
            &Cancellation::default(),
        )
        .await
        .expect("worker");
        let mut id = 0;
        for trace in &traces {
            for turn in trace["turns"].as_array().expect("turns") {
                id += 1;
                let mut emitted = 0;
                let mut submitted = 0;
                for packet in turn["packets"].as_array().expect("packets") {
                    let n = packet["samples"].as_u64().expect("size") as usize;
                    while submitted + n > emitted + 60000 {
                        let VoiceStageEvent::Audio(t, pcm) = event(&mut stage).await else {
                            panic!("audio")
                        };
                        assert_eq!(t, id);
                        emitted += pcm.len();
                    }
                    stage.submit(id, vec![300; n]).expect("submit");
                    submitted += n;
                }
                stage.finish(id);
                loop {
                    match event(&mut stage).await {
                        VoiceStageEvent::Audio(t, pcm) if t == id => emitted += pcm.len(),
                        VoiceStageEvent::Drained(t) if t == id => break,
                        _ => panic!("conversion failed"),
                    }
                }
                assert_eq!(turn["input_samples"], emitted);
            }
        }
        stage.invalidate_all_sync().shutdown().await;
    }
}

/// [TC-RT-120] A worker that corrupts a short turn never unlocks raw passthrough.
#[tokio::test]
async fn session_bad_drain_fails_closed() {
    let dir = RuntimeDir::new();
    let (stage, _) = dir.ready(&["--sample-drift"]).await;
    let (tx, rx) = tokio::sync::mpsc::channel(8);
    let url = spawn_controlled_server(Some(tx.clone()), true, true, None, None).await;
    let mut cfg = mock_session_config(url, Some(1));
    cfg.pipeline = TranslationPipeline::LivePrompt;
    cfg.offline_voice_policy = sonlo_core::OfflineVoicePolicy::AllowOnFreshPress;
    let mut failed = false;
    let report = timeout(
        Duration::from_secs(6),
        run_session_with_voice_stage(
            cfg,
            rx,
            |e| match e {
                SessionEvent::StartupReady(_) => {
                    tx.try_send(SessionCommand::PttDown).expect("press");
                }
                SessionEvent::VoiceWorkerFailed { reason } => {
                    assert_eq!(reason, WorkerFault::SampleCountMismatch);
                    failed = true;
                }
                _ => (),
            },
            stage,
        ),
    )
    .await
    .expect("bounded")
    .expect("session");
    assert!(failed);
    assert_eq!(report.audio_pipeline.pushed_output_samples, 0);
}

/// [TC-RT-121] Invalidated epochs remain silent even when a completed response is still queued.
#[tokio::test]
async fn stage_invalidation_drops_buffered_events() {
    let dir = RuntimeDir::new();
    let (mut stage, _) = dir.ready(&[]).await;
    stage.submit(1, vec![1; 5760]).expect("submit");
    stage.finish(1);
    assert!(matches!(
        event(&mut stage).await,
        VoiceStageEvent::Audio(1, _)
    ));
    let teardown = stage.invalidate_all_sync();
    assert_eq!(stage.submit(2, vec![1]), Err(TurnFault::Closed));
    teardown.shutdown().await;
    assert!(timeout(Duration::from_millis(30), stage.recv_event())
        .await
        .is_err());
}

async fn turn_server(tx: tokio::sync::mpsc::Sender<SessionCommand>, lengths: Vec<usize>) -> String {
    use base64::Engine;
    use futures_util::{SinkExt, StreamExt};
    use tokio_tungstenite::tungstenite::Message;
    let listener = tokio::net::TcpListener::bind("127.0.0.1:0")
        .await
        .expect("bind");
    let url = format!("ws://{}/ws", listener.local_addr().expect("addr"));
    let lengths = std::sync::Arc::new(std::sync::Mutex::new(lengths.into_iter().enumerate()));
    tokio::spawn(async move {
        while let Ok((stream, _)) = listener.accept().await {
            let tx = tx.clone();
            let lengths = lengths.clone();
            tokio::spawn(async move {
                let mut ws = tokio_tungstenite::accept_async(stream)
                    .await
                    .expect("accept");
                let Some(Ok(_)) = ws.next().await else {
                    return;
                };
                ws.send(Message::Text(
                    json!({"setupComplete":{}}).to_string().into(),
                ))
                .await
                .expect("ready");
                let mut packets = 0;
                while let Some(Ok(Message::Text(text))) = ws.next().await {
                    let frame: Value = serde_json::from_str(&text).expect("input");
                    let input = &frame["realtimeInput"];
                    if input.get("audio").is_some() {
                        packets += 1;
                        if packets == 5 {
                            tx.try_send(SessionCommand::PttUp).expect("release");
                        }
                    }
                    if input.get("activityEnd").is_none() && input["audioStreamEnd"] != true {
                        continue;
                    }
                    let (i, n) = lengths
                        .lock()
                        .expect("turns")
                        .next()
                        .expect("expected turn");
                    let data =
                        base64::engine::general_purpose::STANDARD.encode(vec![i as u8 + 1; 2 * n]);
                    let frame = json!({"serverContent":{"modelTurn":{"parts":[{"inlineData":{"mimeType":"audio/pcm;rate=24000","data":data}}]},"turnComplete":true}});
                    ws.send(Message::Text(frame.to_string().into()))
                        .await
                        .expect("send");
                }
            });
        }
    });
    url
}

/// [TC-RT-122] Actor cancels a partially rendered middle turn and keeps both translated neighbors.
#[tokio::test]
async fn session_step_timeout_preserves_neighbor_turns() {
    let dir = RuntimeDir::new();
    let (stage, _) = dir.ready(&["--delay-ms", "0,740,0"]).await;
    let (tx, rx) = tokio::sync::mpsc::channel(16);
    let url = turn_server(tx.clone(), vec![2400, 9600, 2400]).await;
    let mut cfg = mock_session_config(url, Some(3));
    cfg.pipeline = TranslationPipeline::LivePrompt;
    cfg.offline_voice_policy = sonlo_core::OfflineVoicePolicy::AllowOnFreshPress;
    let dumps = dir.0.join("dumps");
    cfg.dump_audio_dir = Some(dumps.clone());
    let mut ids = Vec::new();
    let mut faults = Vec::new();
    let report = timeout(
        Duration::from_secs(10),
        run_session_with_voice_stage(
            cfg,
            rx,
            |e| match e {
                SessionEvent::StartupReady(_)
                | SessionEvent::TurnCompleted {
                    turns_completed: 1 | 2,
                    ..
                } => {
                    tx.try_send(SessionCommand::PttDown).expect("press");
                }
                SessionEvent::TurnDraining { turn_gen, .. } => ids.push(turn_gen),
                SessionEvent::VoiceTurnFaulted { turn_gen, reason } => {
                    faults.push((turn_gen, reason));
                }
                SessionEvent::VoiceWorkerFailed { .. } => panic!("worker failed"),
                _ => (),
            },
            stage,
        ),
    )
    .await
    .expect("bounded")
    .expect("session");
    assert_eq!(report.turns_completed, 3);
    assert_eq!(ids.len(), 3);
    assert_eq!(faults, [(ids[1], TurnFault::StepWatchdogTimeout)]);
    assert_eq!(fs::read_dir(&dumps).expect("files").count(), 2);
    for i in [0, 2] {
        let path = dumps.join(format!("turn_{}_out_24k.wav", ids[i]));
        assert_eq!(
            sonlo_audio::wav::read_pcm16_wav(path).expect("neighbor"),
            (24000, vec![(i as i16 + 1) * 257; 2400])
        );
    }
}
