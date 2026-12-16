use super::{mock_session_config, spawn_mock_ws_server, TranslationPipeline};
use base64::{engine::general_purpose::STANDARD, Engine};
use serde_json::json;
use sonlo_runtime::{
    profile::*, run_session_with_personal_voice_and_prepare, voice_stage::StepTier, xvc::*,
    PersonalVoiceLaunch, SessionCommand, SessionEvent, VoiceError, VoiceLimits, VoiceStage,
};
use std::{collections::VecDeque, fs, path::PathBuf, time::Duration};
use tokio::sync::mpsc;
use zeroize::Zeroizing;

struct TempDirGuard(PathBuf);
impl TempDirGuard {
    fn new() -> Self {
        let dir = std::env::temp_dir().join(format!(
            "sonlo-profile-{}",
            ProfileId::generate().expect("random profile ID")
        ));
        fs::create_dir(&dir).expect("exclusive directory");
        Self(dir)
    }
}
impl Drop for TempDirGuard {
    fn drop(&mut self) {
        let _ = fs::remove_dir_all(&self.0);
    }
}

fn tone(n: usize, period: usize) -> Vec<i16> {
    (0..n)
        .map(|i| if i % period < period / 2 { 3200 } else { -3200 })
        .collect()
}

/// [TC-RT-123] Consent precedes inclusive duration checks.
#[test]
fn recording_consent_and_duration_gate_selection() {
    use RecordingQcRejection::{ConsentRequired, TooLong, TooShort};
    let select = validate_and_select_clean_10s;
    assert_eq!(select(&[], false), Err(ConsentRequired));
    assert_eq!(
        select(&tone(477_600, 120), true),
        Err(TooShort { duration_ms: 19900 })
    );
    assert_eq!(
        select(&tone(722_400, 120), true),
        Err(TooLong { duration_ms: 30100 })
    );
    for n in [480_000, 720_000] {
        let input = tone(n, 120);
        assert_eq!(select(&input, true).unwrap(), input[..240_000]);
    }
    let mut input = tone(480_000, 120);
    input[..120_000].fill(0);
    assert_eq!(select(&input, true).unwrap(), tone(240_000, 120));
}

/// [TC-RT-124] Reject defects with distinct actionable reasons.
#[test]
fn recording_defects_reject_unclean_windows() {
    use RecordingQcRejection::{
        ClippingDetected, ExcessiveNoise, InsufficientSpeech, NoCleanSegment, OverlappingSpeakers,
    };
    let check = |input: &[i16]| validate_and_select_clean_10s(input, true).unwrap_err();
    assert_eq!(check(&vec![i16::MIN; 480_000]), ClippingDetected);
    assert_eq!(check(&vec![0; 480_000]), InsufficientSpeech);
    let mut seed = 11u32;
    let noise: Vec<_> = (0..480_000)
        .map(|_| {
            seed = seed.wrapping_mul(1_664_525).wrapping_add(1_013_904_223);
            (seed >> 18) as i16 - 8192
        })
        .collect();
    assert_eq!(check(&noise), ExcessiveNoise);
    let mut input = tone(480_000, 120);
    input[240_000..].copy_from_slice(&tone(240_000, 12));
    assert_eq!(check(&input), OverlappingSpeakers);
    for block in input.chunks_mut(48000) {
        block.fill(0);
        block[..24000].copy_from_slice(&tone(24000, 120));
    }
    assert_eq!(check(&input), NoCleanSegment);
}

/// [TC-RT-125] Every envelope field and the tag must be protected.
#[test]
fn envelope_fresh_nonce_and_tampering_checks() {
    let key = ProfileKey::from_bytes([37; 32]);
    assert_eq!(format!("{key:?}"), "ProfileKey(<redacted>)");
    let secret = Zeroizing::new(STANDARD.encode([37; 32]));
    let copy = ProfileKey::from_base64(&secret).unwrap();
    assert!(ProfileKey::from_base64(&Zeroizing::new(STANDARD.encode([37; 31]))).is_err());
    let id = ProfileId::generate().expect("random profile ID");
    let hash = model_revision_hash("v1");
    let seal = || seal_profile_envelope(&id, &hash, 1, b"private vector", &key).unwrap();
    let open = |data: &[u8]| open_profile_envelope(data, &id, &hash, &copy);
    let data = seal();
    assert_eq!(data.len(), 84 + 14 + 16);
    assert_eq!(&data[..6], b"SVP1\x01\x00");
    assert_ne!(&data[56..80], &seal()[56..80]);
    assert_eq!(&**open(&data).unwrap().features, b"private vector");
    for offset in [0, 4, 6, 22, 54, 56, 80, 84, data.len() - 1] {
        let mut bad = data.clone();
        bad[offset] ^= 1;
        assert!(open(&bad).is_err(), "{offset}");
    }
    for n in 0..data.len() {
        assert!(open(&data[..n]).is_err());
    }
    assert!(matches!(
        open_profile_envelope(&data, &id, &[0; 32], &key),
        Err(ProfileError::IncompatibleVersion)
    ));
}

/// [TC-RT-126] Failed reads preserve ciphertext and delete revokes access.
#[test]
fn store_failed_load_preserves_private_files() {
    let root = TempDirGuard::new();
    let path = root.0.join("profiles");
    let store = ProfileStore::new(path.clone());
    assert!(store.list().unwrap().is_empty());
    let key = ProfileKey::from_bytes([8; 32]);
    let hash = model_revision_hash("v1");
    let profile = store.save(&hash, 1, b"biometric-secret", &key).unwrap();
    let id = profile.id.to_string();
    assert_eq!(id.len(), 32);
    assert_eq!(id.parse::<ProfileId>().unwrap(), profile.id);
    for bad in ["../file", "FFFFFFFFFFFFFFFFFFFFFFFFFFFFFFFF", "a", "0/"] {
        assert!(bad.parse::<ProfileId>().is_err());
    }
    let file = path.join(format!("{id}.svp"));
    let before = fs::read(&file).unwrap();
    assert!(!before.windows(16).any(|w| w == b"biometric-secret"));
    let index = path.join("index.json");
    let rows: serde_json::Value = serde_json::from_slice(&fs::read(&index).unwrap()).unwrap();
    assert_eq!(
        rows,
        json!([{"id":id,"format_version":1,"created_at_unix":store.list().unwrap()[0].created_at_unix}])
    );
    #[cfg(unix)]
    {
        use std::os::unix::fs::PermissionsExt;
        for (p, mode) in [(&path, 0o700), (&file, 0o600), (&index, 0o600)] {
            assert_eq!(fs::metadata(p).unwrap().permissions().mode() & 0o777, mode);
        }
    }
    assert!(matches!(
        store.load(&profile, &hash, &ProfileKey::from_bytes([9; 32])),
        Err(ProfileError::AuthenticationFailed)
    ));
    assert!(matches!(
        store.load(&profile, &[0; 32], &key),
        Err(ProfileError::IncompatibleVersion)
    ));
    assert_eq!(fs::read(&file).unwrap(), before);
    assert_eq!(
        &**store.load(&profile, &hash, &key).unwrap().features,
        b"biometric-secret"
    );
    store.delete(profile.id).unwrap();
    assert!(!file.exists());
    assert!(store.list().unwrap().is_empty());
    assert!(matches!(
        store.load(&profile, &hash, &key),
        Err(ProfileError::Missing)
    ));
}

/// [TC-RT-127] Guard cleanup covers drop, immediate unlink, unwind and cancelled futures.
#[tokio::test]
async fn recording_managed_cleanup_survives_cancellation() {
    let root = TempDirGuard::new();
    for bad in ["", "..", "/tmp/file", "a/b", "a.b", &"x".repeat(65)] {
        assert!(managed_task_wav_path(&root.0, bad).is_err());
    }
    for mode in 0..4 {
        let mut guard = TempRecordingGuard::new(&root.0, "abc-1_2").unwrap();
        let path = managed_task_wav_path(&root.0, "abc-1_2").unwrap();
        fs::write(&path, b"wav").unwrap();
        match mode {
            0 => {
                let file = guard.open_and_unlink().unwrap();
                assert!(!path.exists());
                assert_eq!(file.metadata().unwrap().len(), 3);
            }
            1 => drop(guard),
            2 => {
                assert!(std::panic::catch_unwind(move || {
                    let _owned = guard;
                    panic!("extraction failed")
                })
                .is_err());
            }
            _ => {
                let task = tokio::spawn(async move {
                    let _owned = guard;
                    std::future::pending::<()>().await;
                });
                task.abort();
                assert!(task.await.unwrap_err().is_cancelled());
            }
        }
        assert!(!path.exists());
    }
    let guard = TempRecordingGuard::new(&root.0, "orphan").unwrap();
    fs::write(guard.path(), b"audio").unwrap();
    sweep_stale_tasks(&root.0).unwrap();
    assert!(guard.path().exists());
    #[cfg(unix)]
    {
        use std::os::unix::fs::symlink;
        let outside = TempDirGuard::new();
        symlink(&outside.0, root.0.join("evil")).unwrap();
        assert!(TempRecordingGuard::new(&root.0, "evil").is_err());
    }
}

/// [TC-RT-128] Independent helpers enforce symmetric session and delete exclusion.
#[test]
fn leases_across_processes_protect_active_profile() {
    if let Ok(root) = std::env::var("SONLO_TEST_LEASE_ROOT") {
        let active = std::env::var("SONLO_TEST_ACTIVE_ID")
            .unwrap()
            .parse()
            .unwrap();
        let root = PathBuf::from(root);
        assert!(matches!(
            OperationLease::acquire_local_task(&root),
            Err(LeaseError::BusyActiveSession)
        ));
        assert!(matches!(
            OperationLease::acquire_session(&root, None),
            Err(LeaseError::Busy)
        ));
        assert!(matches!(
            OperationLease::acquire_delete(&root, active),
            Err(LeaseError::BusyActiveSession)
        ));
        let _inactive = OperationLease::acquire_delete(
            &root,
            ProfileId::generate().expect("random profile ID"),
        )
        .unwrap();
        return;
    }
    let root = TempDirGuard::new();
    let active = ProfileId::generate().expect("random profile ID");
    let session = OperationLease::acquire_session(&root.0, Some(active)).unwrap();
    let status = std::process::Command::new(std::env::current_exe().unwrap())
        .args([
            "--exact",
            "profile::leases_across_processes_protect_active_profile",
        ])
        .env("SONLO_TEST_LEASE_ROOT", &root.0)
        .env("SONLO_TEST_ACTIVE_ID", active.to_string())
        .status()
        .unwrap();
    assert!(status.success());
    drop(session);
    let delete = OperationLease::acquire_delete(&root.0, active).unwrap();
    assert!(matches!(
        OperationLease::acquire_session(&root.0, Some(active)),
        Err(LeaseError::Busy)
    ));
    drop(delete);
    let _task = OperationLease::acquire_local_task(&root.0).unwrap();
    assert!(matches!(
        OperationLease::acquire_session(&root.0, None),
        Err(LeaseError::Busy)
    ));
    assert!(matches!(
        OperationLease::acquire_delete(&root.0, active),
        Err(LeaseError::BusyActiveSession)
    ));
}

struct FakeWorkerTransport {
    replies: VecDeque<Frame>,
    score: f32,
    drift: bool,
}
impl VoiceWorkerTransport for FakeWorkerTransport {
    fn send(&mut self, f: &Frame) -> impl std::future::Future<Output = Result<(), WorkerFault>> {
        use FrameKind as K;
        let mut reply = f.reply(K::Ready);
        reply.payload = match f.kind {
            K::Hello => {
                json!({"model_id":"xvc","protocol_version":1,"capabilities":["streaming_vc"]})
                    .to_string()
                    .into_bytes()
            }
            K::LoadModel => f.payload.clone(),
            K::Extract => {
                assert_eq!(&f.payload[4..25], br#"{"sample_rate":24000}"#);
                assert_eq!(&f.payload[25..29], &[0x80, 0x0c, 0x80, 0x0c]);
                reply.kind = K::Features;
                let meta =
                    json!({"feature_version":1,"speaker_consistency":self.score}).to_string();
                [
                    (meta.len() as u32).to_le_bytes().as_slice(),
                    meta.as_bytes(),
                    b"embedding",
                ]
                .concat()
            }
            K::LoadFeatures => {
                assert!(f.payload.ends_with(b"embedding"));
                br#"{"profile_version":1}"#.to_vec()
            }
            K::BeginTurn => vec![],
            K::Step | K::Drain => {
                if f.real_samples > 0 && !self.drift {
                    let mut audio = f.reply(K::Audio);
                    audio.real_samples = f.real_samples;
                    audio.payload.clone_from(&f.payload);
                    self.replies.push_back(audio);
                }
                reply.kind = if f.kind == K::Step {
                    K::StepDone
                } else {
                    K::Drained
                };
                vec![]
            }
            _ => panic!("unexpected frame"),
        };
        self.replies.push_back(reply);
        std::future::ready(Ok(()))
    }
    fn recv(&mut self) -> impl std::future::Future<Output = Result<Frame, WorkerFault>> {
        std::future::ready(self.replies.pop_front().ok_or(WorkerFault::Exited))
    }
    async fn kill(&mut self) {}
}

/// [TC-RT-129] Extraction checks speaker consistency and preview checks exact output length.
#[tokio::test]
async fn worker_extract_and_preview_validate_replies() {
    let worker = |score, drift| FakeWorkerTransport {
        score,
        drift,
        replies: VecDeque::new(),
    };
    let input = tone(240_000, 120);
    let tier = StepTier::default();
    let root = std::path::Path::new("/verified");
    let extracted = extract_features_with_transport(&mut worker(1.0, false), root, tier, &input)
        .await
        .unwrap();
    assert_eq!(&**extracted.bytes, b"embedding");
    assert_eq!(extracted.feature_version, 1);
    assert!(matches!(
        extract_features_with_transport(&mut worker(0.1, false), root, tier, &input).await,
        Err(PreparationError::Quality(
            RecordingQcRejection::OverlappingSpeakers
        ))
    ));
    for n in [1, 4320, 5760, 13001] {
        let pcm = &input[..n];
        assert_eq!(
            render_preview_with_transport(
                &mut worker(1.0, false),
                root,
                tier,
                VoiceSource::Features(extracted.bytes.to_vec()),
                pcm
            )
            .await
            .unwrap(),
            pcm
        );
        assert!(matches!(
            render_preview_with_transport(
                &mut worker(1.0, true),
                root,
                tier,
                VoiceSource::Features(extracted.bytes.to_vec()),
                pcm
            )
            .await,
            Err(PreparationError::Worker(WorkerFault::SampleCountMismatch))
        ));
    }
    for bad in [b"".as_slice(), &[255; 8], &[2, 0, 0, 0, 123, 125]] {
        assert!(decode_features_payload(bad).is_err());
    }
    let dir = TempDirGuard::new();
    let key = ProfileKey::from_bytes([9; 32]);
    let store = ProfileStore::new(dir.0.clone());
    let profile_ref = store
        .save(&model_revision_hash("v1"), 1, &extracted.bytes, &key)
        .unwrap();
    let source = VoiceStageSource::EncryptedProfile {
        profile_ref,
        profile_key: key,
        profile_store_root: dir.0.clone(),
    };
    assert_eq!(
        render_preview_with_transport(&mut worker(1.0, false), root, tier, source, &input[..4320])
            .await
            .unwrap(),
        input[..4320]
    );
}

fn launch() -> PersonalVoiceLaunch {
    PersonalVoiceLaunch {
        runtime_dir: None,
        tier: StepTier::default(),
        profile_ref: ProfileRef {
            id: ProfileId::generate().expect("random profile ID"),
            format_version: 1,
        },
        profile_key: ProfileKey::from_bytes([37; 32]),
        profile_store_root: "secret-path".into(),
    }
}
fn stage() -> VoiceStage {
    VoiceStage::new(|| Err(VoiceError), VoiceLimits::default())
}

/// [TC-RT-130] No network setup or events for invalid configurations.
#[tokio::test]
async fn preparation_invalid_configuration_rejects_before_events() {
    let debug = format!("{:?}", launch());
    assert!(debug.contains("<redacted>"));
    assert!(!debug.contains("37, 37"));
    assert!(!debug.contains("secret-path"));
    for mode in 0..3 {
        let mut config = mock_session_config(String::new(), None);
        if mode != 0 {
            config.pipeline = TranslationPipeline::LivePrompt;
        }
        if mode == 1 {
            config.voice_name = sonlo_ai::GeminiVoice::new("Kore");
        }
        if mode == 2 {
            config.backup_pipeline = Some(TranslationPipeline::LiveTranslate);
        }
        let (_tx, rx) = mpsc::channel(4);
        assert!(matches!(
            run_session_with_personal_voice_and_prepare(
                config,
                launch(),
                rx,
                |_| panic!("unexpected event"),
                |_, _| async { panic!("unexpected warmup") }
            )
            .await,
            Err(sonlo_runtime::RuntimeError::Config(_))
        ));
    }
}

/// [TC-RT-131] A wedged worker cannot delay lock or stop.
#[tokio::test]
async fn preparation_lock_or_stop_cancels_immediately() {
    for cmd in [SessionCommand::ScreenLock, SessionCommand::Stop] {
        let mut config = mock_session_config(String::new(), None);
        config.pipeline = TranslationPipeline::LivePrompt;
        let (tx, rx) = mpsc::channel(4);
        let mut events = Vec::new();
        let mut token = None;
        let session = run_session_with_personal_voice_and_prepare(
            config,
            launch(),
            rx,
            |e| events.push(e),
            |_, cancel| {
                token = Some(cancel);
                async move {
                    tx.send(cmd).await.unwrap();
                    std::future::pending().await
                }
            },
        );
        tokio::time::timeout(Duration::from_millis(500), session)
            .await
            .unwrap()
            .unwrap();
        assert!(token.unwrap().is_cancelled());
        assert!(matches!(
            events.as_slice(),
            [
                SessionEvent::PreparingVoice { step_ms: 160 },
                SessionEvent::SessionStopped {
                    turns_completed: 0,
                    ..
                }
            ]
        ));
    }
}

/// [TC-RT-132] Timeout wins a simultaneous warmup and no connection is attempted.
#[tokio::test(start_paused = true)]
async fn preparation_deadline_and_worker_failure_stop_cleanly() {
    for fail in [false, true] {
        let mut config = mock_session_config(String::new(), None);
        config.pipeline = TranslationPipeline::LivePrompt;
        let (_tx, rx) = mpsc::channel(4);
        let mut events = Vec::new();
        run_session_with_personal_voice_and_prepare(
            config,
            launch(),
            rx,
            |e| events.push(e),
            |_, _| async move {
                if fail {
                    return Err(PreparationError::Worker(WorkerFault::Exited));
                }
                tokio::time::sleep(Duration::from_secs(30)).await;
                Ok(stage())
            },
        )
        .await
        .unwrap();
        assert!(
            matches!(events.as_slice(),[SessionEvent::PreparingVoice{..},SessionEvent::VoicePreparationFailed{code,..},SessionEvent::SessionStopped{..}] if code==if fail{"worker_failed"}else{"timeout"})
        );
    }
}

/// [TC-RT-133] The actor reaches ready without replaying a preparation press.
#[tokio::test(start_paused = true)]
async fn preparation_fast_warmup_discards_early_press() {
    let mut config = mock_session_config(spawn_mock_ws_server().await, None);
    config.pipeline = TranslationPipeline::LivePrompt;
    let (tx, rx) = mpsc::channel(4);
    let mut states = Vec::new();
    let session = run_session_with_personal_voice_and_prepare(
        config,
        launch(),
        rx,
        |e| match e {
            SessionEvent::PreparingVoice { .. } => {
                states.push("preparing");
                tx.try_send(SessionCommand::PttDown).unwrap();
            }
            SessionEvent::StartupReady(_) => {
                states.push("ready");
                tx.try_send(SessionCommand::Stop).unwrap();
            }
            SessionEvent::StateChanged {
                turn_gen: Some(_), ..
            } => panic!("replayed press"),
            _ => {}
        },
        |_, _| async {
            tokio::time::sleep(Duration::from_millis(29900)).await;
            tokio::time::resume();
            Ok(stage())
        },
    );
    tokio::time::timeout(Duration::from_secs(40), session)
        .await
        .unwrap()
        .unwrap();
    assert_eq!(states, ["preparing", "ready"]);
}

/// [TC-RT-134] A managed recording cannot redirect a writer through a symlink.
#[cfg(unix)]
#[test]
fn recording_symlink_rejects_redirected_wav() {
    let root = TempDirGuard::new();
    let path = managed_task_wav_path(&root.0, "redirect").unwrap();
    fs::create_dir(root.0.join("redirect")).unwrap();
    let target = root.0.join("not-a-recording");
    fs::write(&target, b"intact").unwrap();
    std::os::unix::fs::symlink(&target, &path).unwrap();
    assert!(managed_task_wav_path(&root.0, "redirect").is_err());
    assert!(TempRecordingGuard::new(&root.0, "redirect").is_err());
    assert_eq!(fs::read(target).unwrap(), b"intact");
}

/// [TC-RT-135] A dead process leaves recoverable leases and managed audio.
#[cfg(unix)]
#[test]
fn crashed_helper_releases_stale_artifacts() {
    let root = TempDirGuard::new();
    let mut process = std::process::Command::new("/usr/bin/true").spawn().unwrap();
    let pid = process.id();
    assert!(process.wait().unwrap().success());
    fs::write(
        root.0.join("session.lease"),
        json!({"pid":pid,"profile_id":null}).to_string(),
    )
    .unwrap();
    let _lease = OperationLease::acquire_local_task(&root.0).unwrap();
    assert!(!root.0.join("session.lease").exists());
    let path = managed_task_wav_path(&root.0, "orphan").unwrap();
    fs::create_dir(root.0.join("orphan")).unwrap();
    fs::write(&path, b"audio").unwrap();
    sweep_stale_tasks(&root.0).unwrap();
    assert!(!root.0.join("orphan").exists());
}

/// [TC-RT-136] The preparation phase lasts through Live setup until `StartupReady`.
#[tokio::test]
async fn preparation_press_during_live_setup_is_discarded() {
    use futures_util::StreamExt;
    let listener = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
    let mut config =
        mock_session_config(format!("ws://{}/ws", listener.local_addr().unwrap()), None);
    config.pipeline = TranslationPipeline::LivePrompt;
    let (tx, rx) = mpsc::channel(4);
    let mut ready = false;
    let session = run_session_with_personal_voice_and_prepare(
        config,
        launch(),
        rx,
        |event| match event {
            SessionEvent::StartupReady(_) => {
                ready = true;
                tx.try_send(SessionCommand::Stop).unwrap();
            }
            SessionEvent::StateChanged {
                turn_gen: Some(_), ..
            } => panic!("replayed pre-ready press"),
            _ => {}
        },
        |_, _| async { Ok(stage()) },
    );
    let peer = async {
        let (socket, _) = listener.accept().await.unwrap();
        let mut ws = tokio_tungstenite::accept_async(socket).await.unwrap();
        let setup = ws.next().await.unwrap().unwrap();
        let payload: serde_json::Value = serde_json::from_str(setup.to_text().unwrap()).unwrap();
        assert!(payload["setup"]["generationConfig"]
            .get("speechConfig")
            .is_none());
        tx.send(SessionCommand::PttDown).await.unwrap();
        super::send_json(&mut ws, json!({"setupComplete":{}})).await;
        ws
    };
    let (result, _socket) = tokio::time::timeout(Duration::from_secs(5), async {
        tokio::join!(session, peer)
    })
    .await
    .unwrap();
    result.unwrap();
    assert!(ready);
}

/// [TC-RT-201] Migration authenticates legacy data and preserves exact Unicode.
#[test]
fn catalog_legacy_migration_preserves_identity() {
    let root = TempDirGuard::new();
    let store = ProfileStore::new(root.0.clone());
    let key = ProfileKey::from_bytes([3; 32]);
    let bad = ProfileKey::from_bytes([4; 32]);
    assert!(store.probe().unwrap().can_create_key);
    let a = store.save(&[8; 32], 1, b"a", &key).unwrap();
    let b = store.save(&[7; 32], 1, b"b", &key).unwrap();
    let names = root.0.join("names.svpn");
    let marker = root.0.join("names.initialized");
    assert!(matches!(store.probe(), Err(ProfileError::KeyRequired)));
    assert!(store.catalog(&bad).is_err());
    assert!(!names.exists() && !marker.exists());
    let before = fs::read(root.0.join(format!("{}.svp", a.id))).unwrap();
    let first = store.catalog(&key).unwrap();
    assert_eq!(first.rows[0].display_name.as_str(), "我的音色 1");
    assert_eq!(first.rows[1].display_name.as_str(), "我的音色 2");
    assert_eq!(fs::read(&marker).unwrap(), b"SVN1");
    let lease = OperationLease::acquire_session(&root.0.join("leases"), Some(a.id)).unwrap();
    assert!(matches!(
        store.delete_named(a.id, first.revision, &key),
        Err(ProfileError::SessionActive)
    ));
    assert!(matches!(
        store.rename(a.id, first.revision, "　\n", &key),
        Err(ProfileError::NameEmpty)
    ));
    let name = "测试唯一名 é";
    store
        .rename(a.id, first.revision, &format!(" {name}　"), &key)
        .unwrap();
    drop(lease);
    assert!(matches!(
        store.rename(b.id, first.revision, "other", &key),
        Err(ProfileError::CatalogChanged)
    ));
    let rev = store.catalog(&key).unwrap().revision;
    assert!(matches!(
        store.rename(b.id, rev, name, &key),
        Err(ProfileError::NameDuplicate)
    ));
    store
        .rename(b.id, rev, "测试唯一名 e\u{301}", &key)
        .unwrap();
    assert_eq!(
        before,
        fs::read(root.0.join(format!("{}.svp", a.id))).unwrap()
    );
    assert!(store.delete(a.id).is_err());
    for entry in fs::read_dir(&root.0)
        .unwrap()
        .flatten()
        .filter(|e| e.path().is_file())
    {
        assert!(!fs::read(entry.path())
            .unwrap()
            .windows(name.len())
            .any(|w| w == name.as_bytes()));
    }
    let data = fs::read(&names).unwrap();
    assert!(data.starts_with(b"SVN1"));
    fs::remove_file(&marker).unwrap();
    assert!(store.catalog(&bad).is_err());
    assert!(!marker.exists());
    assert!(store
        .catalog(&key)
        .unwrap()
        .rows
        .iter()
        .any(|r| r.display_name.as_str() == name));
    assert_eq!(fs::read(&names).unwrap(), data);
    fs::remove_file(&names).unwrap();
    assert!(store.catalog(&key).is_err());
    assert!(!names.exists());
    fs::write(&names, b"SVN1").unwrap();
    assert!(store.catalog(&key).is_err());
    assert_eq!(fs::read(&names).unwrap(), b"SVN1");
    fs::write(&names, data).unwrap();
    fs::write(&marker, b"oops").unwrap();
    assert!(store.probe().is_err());
    fs::write(&marker, b"SVN1").unwrap();
    fs::remove_file(root.0.join("index.json")).unwrap();
    assert!(store.catalog(&key).is_err());
    assert!(store.probe().is_err());
}

/// [TC-RT-202] Index publication arbitrates cancellation, deletion and recovery.
#[test]
fn catalog_interrupted_delete_revokes_access() {
    let root = TempDirGuard::new();
    let store = ProfileStore::new(root.0.clone());
    let key = ProfileKey::from_bytes([3; 32]);
    let cancelled = CommitGate::default();
    assert!(cancelled.cancel());
    assert!(matches!(
        store.save_named(&[0; 32], 1, b"x", &key, &cancelled),
        Err(ProfileError::Cancelled)
    ));
    assert!(store.list().unwrap().is_empty());
    let gate = CommitGate::default();
    let row = store.save_named(&[0; 32], 1, b"x", &key, &gate).unwrap();
    assert!(!gate.cancel());
    assert_eq!(row.display_name.as_str(), "我的音色 1");
    let id = row.summary.id.parse().unwrap();
    let profile = ProfileRef {
        id,
        format_version: 1,
    };
    let dir = root.0.join("tasks/test");
    fs::create_dir_all(dir.join("preview.wav")).unwrap();
    fs::write(dir.join(format!(".preview-{id}")), []).unwrap();
    let rev = store.catalog(&key).unwrap().revision;
    assert!(matches!(
        store.delete_named(id, rev, &key),
        Err(ProfileError::CleanupPending)
    ));
    assert!(store.list().unwrap().is_empty());
    assert!(matches!(
        store.load(&profile, &[0; 32], &key),
        Err(ProfileError::Missing)
    ));
    fs::remove_dir(dir.join("preview.wav")).unwrap();
    for _ in 0..2 {
        let reopened = ProfileStore::new(root.0.clone());
        assert!(reopened.catalog(&key).unwrap().rows.is_empty());
        assert!(!reopened.probe().unwrap().can_create_key);
        assert!(reopened.catalog(&ProfileKey::from_bytes([5; 32])).is_err());
    }
    assert!(!root.0.join(format!("{id}.svp")).exists());
}

/// [TC-RT-203] Independent writers serialize allocation and reject stale writes.
#[test]
fn catalog_concurrent_writers_preserve_unique_names() {
    let root = TempDirGuard::new();
    let key = ProfileKey::from_bytes([2; 32]);
    let store = ProfileStore::new(root.0.clone());
    std::thread::scope(|s| {
        for _ in 0..2 {
            s.spawn(|| {
                ProfileStore::new(root.0.clone())
                    .save_named(&[0; 32], 1, b"x", &key, &CommitGate::default())
                    .unwrap()
            });
        }
    });
    let page = store.catalog(&key).unwrap();
    assert_eq!(page.rows.len(), 2);
    assert_ne!(
        page.rows[0].display_name.as_str(),
        page.rows[1].display_name.as_str()
    );
    let results = std::thread::scope(|s| {
        let jobs = [&page.rows[0], &page.rows[1]].map(|row| {
            s.spawn(|| {
                ProfileStore::new(root.0.clone()).rename(
                    row.summary.id.parse().unwrap(),
                    page.revision,
                    "same",
                    &key,
                )
            })
        });
        jobs.map(|j| j.join().unwrap())
    });
    assert_eq!(results.iter().filter(|r| r.is_ok()).count(), 1);
    assert!(results
        .iter()
        .any(|r| matches!(r, Err(ProfileError::CatalogChanged))));
}

/// [TC-RT-204] Residual features do not grant access after index publication.
#[test]
fn profile_unindexed_feature_blocks_load() {
    let root = TempDirGuard::new();
    let key = ProfileKey::from_bytes([1; 32]);
    let store = ProfileStore::new(root.0.clone());
    let p = store.save(&[0; 32], 1, b"x", &key).unwrap();
    fs::write(root.0.join("index.json"), b"[]").unwrap();
    assert!(matches!(
        store.load(&p, &[0; 32], &key),
        Err(ProfileError::Missing)
    ));
    #[cfg(unix)]
    {
        let lock = root.0.join(".index.lock");
        fs::remove_file(&lock).unwrap();
        std::os::unix::fs::symlink(root.0.join("index.json"), lock).unwrap();
        assert!(store.list().is_err());
    }
}

/// [TC-RT-205] Reopen actual files at each create and delete publication boundary.
#[test]
fn catalog_crash_images_recover_twice() {
    for (op, indexed, feature, named) in [
        ("create", false, false, false),
        ("create", false, true, false),
        ("create", false, true, true),
        ("create", true, true, true),
        ("delete", true, true, true),
        ("delete", false, true, true),
        ("delete", false, false, true),
        ("delete", false, false, false),
    ] {
        let root = TempDirGuard::new();
        let store = ProfileStore::new(root.0.clone());
        let key = ProfileKey::from_bytes([1; 32]);
        let save = || {
            store
                .save_named(&[1; 32], 1, b"x", &key, &CommitGate::default())
                .unwrap()
                .summary
                .id
        };
        let other = save();
        let index = root.0.join("index.json");
        let names = root.0.join("names.svpn");
        let old_index = fs::read(&index).unwrap();
        let old_names = fs::read(&names).unwrap();
        let id = save();
        let path = root.0.join(format!("{id}.svp"));
        if !indexed {
            fs::write(&index, old_index).unwrap();
        }
        if !feature {
            fs::remove_file(&path).unwrap();
        }
        if !named {
            fs::write(&names, old_names).unwrap();
        }
        let intent = root.0.join(".intent");
        fs::write(&intent, json!({"op":op,"id":id}).to_string()).unwrap();
        assert!(store.catalog(&ProfileKey::from_bytes([0; 32])).is_err());
        assert!(intent.exists());
        for _ in 0..2 {
            let page = ProfileStore::new(root.0.clone()).catalog(&key).unwrap();
            assert_eq!(page.rows.len(), 1 + usize::from(indexed));
            assert!(page.rows.iter().any(|r| r.summary.id == other));
            assert_eq!(path.exists(), indexed);
            assert!(!intent.exists());
        }
    }
}

/// [TC-RT-206] A recording and a past ordinary session are not profile artifacts.
#[test]
fn catalog_first_recording_distinguishes_prior_storage() {
    let root = TempDirGuard::new();
    let store = ProfileStore::new(root.0.clone());
    drop(OperationLease::acquire_session(&root.0.join("leases"), None).unwrap());
    let guard = TempRecordingGuard::new(&root.0.join("tasks"), "record").unwrap();
    fs::write(guard.path(), b"wav").unwrap();
    assert!(store.probe().unwrap().can_create_key);
    fs::write(root.0.join("index.json"), b"[]").unwrap();
    assert!(!store.probe().unwrap().can_create_key);
    let orphan = root
        .0
        .join(format!("{}.svp", ProfileId::generate().unwrap()));
    fs::write(&orphan, b"SVP1").unwrap();
    let key = ProfileKey::from_bytes([3; 32]);
    assert!(store.probe().is_err());
    assert!(store
        .save_named(&[0; 32], 1, b"x", &key, &CommitGate::default())
        .is_err());
    assert_eq!(fs::read(&orphan).unwrap(), b"SVP1");
    assert!(!root.0.join("names.svpn").exists());
}

/// [TC-RT-207] Plaintext is not available through a name's debug output.
#[test]
fn catalog_name_debug_redacts_value() {
    let root = TempDirGuard::new();
    let store = ProfileStore::new(root.0.clone());
    let key = ProfileKey::from_bytes([3; 32]);
    let row = store
        .save_named(&[0; 32], 1, b"x", &key, &CommitGate::default())
        .unwrap();
    let revision = store.catalog(&key).unwrap().revision;
    let name = store
        .rename(row.summary.id.parse().unwrap(), revision, "隐私测试", &key)
        .unwrap()
        .display_name;
    assert_eq!(name.as_str(), "隐私测试");
    assert!(!format!("{name:?}").contains("隐私测试"));
}

/// [TC-RT-208] Legacy deletion also uses the session lease and cannot follow redirected leases.
#[test]
fn profile_legacy_delete_protects_active_identity() {
    let root = TempDirGuard::new();
    let store = ProfileStore::new(root.0.clone());
    let key = ProfileKey::from_bytes([3; 32]);
    let p = store.save(&[0; 32], 1, b"x", &key).unwrap();
    let leases = root.0.join("leases");
    let session = OperationLease::acquire_session(&leases, Some(p.id)).unwrap();
    assert!(matches!(
        store.delete(p.id),
        Err(ProfileError::SessionActive)
    ));
    drop(session);
    #[cfg(unix)]
    {
        let marker = leases.join("session.lease");
        let outside = root.0.join("outside");
        fs::write(&outside, br#"{"pid":2147483647,"profile_id":null}"#).unwrap();
        std::os::unix::fs::symlink(&outside, &marker).unwrap();
        assert!(store.delete(p.id).is_err());
        assert!(marker.is_symlink());
        fs::remove_file(marker).unwrap();
    }
    store.delete(p.id).unwrap();
    assert!(store.list().unwrap().is_empty());
}

/// [TC-RT-209] A damaged legacy store cannot be initialized under a replacement key.
#[test]
fn catalog_orphan_feature_prevents_initialization() {
    let root = TempDirGuard::new();
    let store = ProfileStore::new(root.0.clone());
    let key = ProfileKey::from_bytes([9; 32]);
    store.save(&[0; 32], 1, b"x", &key).unwrap();
    fs::write(root.0.join("index.json"), b"[]").unwrap();
    assert!(store
        .save_named(
            &[0; 32],
            1,
            b"x",
            &ProfileKey::from_bytes([0; 32]),
            &CommitGate::default()
        )
        .is_err());
    assert!(!root.0.join("names.svpn").exists());
}

/// [TC-RT-210] Redirected lease files cannot be mistaken for dead owners.
#[cfg(unix)]
#[test]
fn profile_lease_symlink_blocks_delete() {
    let root = TempDirGuard::new();
    let leases = root.0.join("leases");
    fs::create_dir(&leases).unwrap();
    let outside = root.0.join("outside");
    fs::write(&outside, br#"{"pid":2147483647,"profile_id":null}"#).unwrap();
    std::os::unix::fs::symlink(&outside, leases.join("session.lease")).unwrap();
    assert!(OperationLease::acquire_delete(&leases, ProfileId::generate().unwrap()).is_err());
}

/// [TC-RT-214] An old preview proves that the directory is not a fresh recording store.
#[test]
fn catalog_preview_artifact_blocks_key_creation() {
    let root = TempDirGuard::new();
    let store = ProfileStore::new(root.0.clone());
    let task = root.0.join("tasks/interrupted");
    fs::create_dir_all(&task).unwrap();
    fs::write(
        task.join(format!(".preview-{}", ProfileId::generate().unwrap())),
        [],
    )
    .unwrap();
    fs::write(task.join("preview.wav"), b"audio").unwrap();
    assert!(!store.probe().unwrap().can_create_key);
}

fn check_index_omission(case: &str) {
    let root = TempDirGuard::new();
    let store = ProfileStore::new(root.0.clone());
    let key = ProfileKey::from_bytes([3; 32]);
    let a = store.save(&[1; 32], 1, b"a", &key).expect("save A");
    let b = store.save(&[1; 32], 1, b"b", &key).expect("save B");
    let rev = store.catalog(&key).expect("initial catalog").revision;
    store.rename(a.id, rev, "work", &key).expect("rename A");
    let index = root.0.join("index.json");
    let full = fs::read(&index).expect("read index");
    let marker = root.0.join("names.initialized");
    let intent = root.0.join(".intent");
    let partial = serde_json::to_vec(&store.list().expect("list profiles")[1..])
        .expect("encode partial index");
    if case == "partial" {
        fs::write(&index, partial).expect("omit A");
    } else {
        fs::write(&index, b"[]").expect("empty index");
    }
    if case == "unmarked" {
        fs::remove_file(&marker).expect("remove marker");
    }
    if matches!(case, "create" | "delete" | "unmarked") {
        let op = if case == "create" { "create" } else { "delete" };
        fs::write(&intent, json!({"op":op,"id":b.id.to_string()}).to_string())
            .expect("write intent");
    }
    fs::write(root.0.join(".profile-stage"), b"pending").expect("stage write");
    let snapshot = || {
        fs::read_dir(&root.0)
            .expect("list files")
            .map(|entry| entry.expect("directory entry"))
            .filter(|entry| entry.path().is_file())
            .map(|entry| {
                (
                    entry.file_name(),
                    fs::read(entry.path()).expect("read file"),
                )
            })
            .collect::<std::collections::BTreeMap<_, _>>()
    };
    let before = snapshot();
    assert!(
        matches!(store.catalog(&key), Err(ProfileError::CatalogUnreadable)),
        "{case}"
    );
    assert!(before == snapshot(), "{case}");
    fs::write(&index, full).expect("restore index");
    let page = ProfileStore::new(root.0.clone())
        .catalog(&key)
        .expect("recover catalog");
    assert_eq!(page.rows.len(), 2);
    assert!(page
        .rows
        .iter()
        .any(|r| r.summary.id == a.id.to_string() && r.display_name.as_str() == "work"));
    assert!(!intent.exists());
    assert!(marker.exists());
}

/// [TC-RT-216] A completed legacy deletion releases the name only after migration.
#[test]
fn catalog_legacy_deletion_requires_initialized_table() {
    let root = TempDirGuard::new();
    let store = ProfileStore::new(root.0.clone());
    let key = ProfileKey::from_bytes([3; 32]);
    let a = store.save(&[1; 32], 1, b"a", &key).unwrap();
    store.catalog(&key).unwrap();
    fs::remove_file(root.0.join(format!("{}.svp", a.id))).unwrap();
    fs::write(root.0.join("index.json"), b"[]").unwrap();
    let names = root.0.join("names.svpn");
    let original = fs::read(&names).unwrap();
    let marker = root.0.join("names.initialized");
    fs::remove_file(&marker).unwrap();
    assert!(matches!(
        store.catalog(&key),
        Err(ProfileError::CatalogUnreadable)
    ));
    assert_eq!(original, fs::read(&names).unwrap());
    fs::write(marker, b"SVN1").unwrap();
    assert!(store.catalog(&key).unwrap().rows.is_empty());
    assert_ne!(original, fs::read(names).unwrap());
    let next = store
        .save_named(&[1; 32], 1, b"b", &key, &CommitGate::default())
        .unwrap();
    assert_eq!(next.display_name.as_str(), "我的音色 1");
}

/// [TC-RT-218] Preserve ciphertext and pending files until the full index is restored.
#[test]
fn catalog_partial_omission_preserves_recovery_files() {
    check_index_omission("partial");
}

/// [TC-RT-219] Preserve ciphertext and pending files until the full index is restored.
#[test]
fn catalog_empty_omission_preserves_recovery_files() {
    check_index_omission("empty");
}

/// [TC-RT-220] Preserve ciphertext and pending files until the full index is restored.
#[test]
fn catalog_create_omission_preserves_recovery_files() {
    check_index_omission("create");
}

/// [TC-RT-221] Preserve ciphertext and pending files until the full index is restored.
#[test]
fn catalog_delete_omission_preserves_recovery_files() {
    check_index_omission("delete");
}

/// [TC-RT-222] Preserve ciphertext and pending files until the full index is restored.
#[test]
fn catalog_unmarked_omission_preserves_recovery_files() {
    check_index_omission("unmarked");
}
