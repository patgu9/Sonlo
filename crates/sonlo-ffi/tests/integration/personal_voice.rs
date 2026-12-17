use super::*;
use sonlo_ffi::StartSecrets;
use sonlo_runtime::profile::{model_revision_hash, ProfileKey, ProfileStore};
use std::{
    fs,
    io::{BufRead, BufReader, Write},
    path::{Path, PathBuf},
    process::{Child, Command, Stdio},
    sync::mpsc,
};

const KEY: &str = "AAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAA=";
const ID: &str = "12345678901234567890123456789012";

struct TempDirGuard(PathBuf);
impl Drop for TempDirGuard {
    fn drop(&mut self) {
        let _ = fs::remove_dir_all(&self.0);
    }
}
impl TempDirGuard {
    fn new() -> Self {
        let path = std::env::temp_dir().join(format!(
            "sonlo-ffi-{}",
            sonlo_runtime::profile::ProfileId::generate().expect("voice test fixture")
        ));
        fs::create_dir(&path).expect("voice test fixture");
        Self(path)
    }
    fn runtime(&self, hang: bool) {
        let root = self.0.join("runtime");
        let base = Path::new(env!("CARGO_MANIFEST_DIR")).join("../..");
        let entry = "tests/fixtures/personal-voice/fake_worker.py";
        for file in [
            entry,
            "workers/xvc/protocol.py",
            "workers/xvc/worker.py",
            "workers/xvc/dsp.py",
            "workers/xvc/model_adapter.py",
        ] {
            let dest = root.join(file);
            fs::create_dir_all(dest.parent().expect("voice test fixture"))
                .expect("voice test fixture");
            fs::copy(base.join(file), dest).expect("voice test fixture");
        }
        if hang {
            fs::write(root.join(entry), "import time\ntime.sleep(60)\n")
                .expect("voice test fixture");
        }
        let python = Command::new("python3")
            .args(["-c", "import sys;print(sys.executable)"])
            .output()
            .expect("voice test fixture");
        fs::copy(
            String::from_utf8(python.stdout)
                .expect("voice test fixture")
                .trim(),
            root.join("python"),
        )
        .expect("voice test fixture");
        fs::write(root.join("weights"), b"123").expect("voice test fixture");
        assert!(Command::new("python3")
            .arg(base.join("workers/xvc/build_manifest.py"))
            .arg(root)
            .args([
                "--model-version",
                "v1",
                "--interpreter",
                "python",
                "--entrypoint",
                entry
            ])
            .status()
            .expect("voice test fixture")
            .success());
    }
    fn record(&self, task: &str, n: usize) -> PathBuf {
        let dir = self.0.join("tasks").join(task);
        fs::create_dir_all(&dir).expect("voice test fixture");
        let wav = dir.join("recording.wav");
        let pcm = (0..n)
            .map(|i| if i % 120 < 60 { 3200 } else { -3200 })
            .collect::<Vec<_>>();
        sonlo_audio::wav::write_pcm16_wav(&wav, 24000, &pcm).expect("voice test fixture");
        wav
    }
    fn start(&self) -> Value {
        json!({"cmd":"start","target_lang":"en","api_key":"api-canary","pipeline":"live-prompt","personal_voice":{"profile_id":ID,"profile_version":1,"step_ms":160,"profile_key":KEY,"profile_dir":self.0,"runtime_dir":self.0.join("runtime")}})
    }
    fn extract(&self, task: &str) -> Value {
        json!({"cmd":"personal_voice_extract","task_id":task,"profile_key":KEY,"consent_confirmed":true,"profile_dir":self.0,"runtime_dir":self.0.join("runtime")})
    }
    fn preview(&self, id: &str) -> Value {
        json!({"cmd":"personal_voice_preview","task_id":"preview","profile_id":id,"profile_version":1,"step_ms":200,"sample_id":"en","profile_key":KEY,"profile_dir":self.0,"runtime_dir":self.0.join("runtime"),"sample_dir":self.0})
    }
}
struct Helper {
    child: Child,
    lines: mpsc::Receiver<String>,
    id: u64,
    hello: Value,
}
impl Drop for Helper {
    fn drop(&mut self) {
        let _ = self.child.kill();
        let _ = self.child.wait();
    }
}
impl Helper {
    fn new(root: &TempDirGuard) -> Self {
        let mut child = Command::new(env!("CARGO_BIN_EXE_sonlo-engine"))
            .env("HOME", &root.0)
            .stdin(Stdio::piped())
            .stdout(Stdio::piped())
            .spawn()
            .expect("voice test fixture");
        let (tx, lines) = mpsc::channel();
        let reader = BufReader::new(child.stdout.take().expect("voice test fixture"));
        std::thread::spawn(move || {
            for line in reader.lines() {
                if tx.send(line.expect("voice test fixture")).is_err() {
                    break;
                }
            }
        });
        let mut h = Self {
            child,
            lines,
            id: 0,
            hello: Value::Null,
        };
        let hello = h.request(json!({"cmd":"hello","version":1}));
        assert_eq!(hello["hello"]["version"], 1);
        h.hello = hello;
        h
    }
    fn next(&self) -> Value {
        let line = self
            .lines
            .recv_timeout(Duration::from_secs(6))
            .expect("bounded helper response");
        assert!(!line.contains(KEY) && !line.contains("api-canary") && line.len() < 2048);
        serde_json::from_str(&line).expect("voice test fixture")
    }
    fn send(&mut self, req: Value) {
        self.id += 1;
        let mut wire = json!({"id":self.id});
        wire["req"] = req;
        writeln!(
            self.child.stdin.as_mut().expect("voice test fixture"),
            "{wire}"
        )
        .expect("voice test fixture");
    }
    fn request(&mut self, req: Value) -> Value {
        self.send(req);
        let v = self.next();
        assert_eq!(v["id"], self.id, "{v}");
        v["reply"].clone()
    }
    fn task(&mut self, req: Value) -> Value {
        let id = req["task_id"].clone();
        assert_eq!(self.request(req), json!({"accepted":{"task_id":id}}));
        let event = self.next();
        assert_eq!(event["PersonalVoiceTaskResult"]["task_id"], id);
        event["PersonalVoiceTaskResult"].clone()
    }
}

/// [TC-FFI-050] Discovery works with an empty home and no installed runtime.
#[test]
fn personal_voice_hello_advertises_without_runtime() {
    let root = TempDirGuard::new();
    let mut h = Helper::new(&root);
    let hello = h.hello.clone();
    assert_eq!(
        h.request(json!({"cmd":"personal_voice_list"})),
        json!({"personal_voices":[]})
    );
    assert!(!root.0.join("Library").exists());
    assert_eq!(hello["hello"]["capabilities"][5], "personal_voice");
    let status = h.request(json!({"cmd":"personal_voice_check"}));
    assert_eq!(status["personal_voice_runtime"]["ready"], false);
}

/// [TC-FFI-051] Invalid combinations fail before reserving a session.
#[test]
fn personal_voice_start_rejects_conflicts_and_reports_missing_runtime() {
    let root = TempDirGuard::new();
    let mut h = Helper::new(&root);
    for (k, v) in [
        ("voice_name", "Kore"),
        ("pipeline", "live-translate"),
        ("backup_pipeline", "live-translate"),
    ] {
        let mut req = root.start();
        req[k] = json!(v);
        assert_eq!(h.request(req), json!({"failure":"invalid_config"}));
    }
    for (k, v) in [
        ("profile_id", json!("..")),
        ("step_ms", json!(180)),
        ("profile_key", json!("bad")),
    ] {
        let mut req = root.start();
        req["personal_voice"][k] = v;
        assert_eq!(h.request(req), json!({"failure":"invalid_config"}));
    }
    assert_eq!(h.request(root.start()), json!({"started":{}}));
    assert_eq!(h.next(), json!({"PreparingVoice":{"step_ms":160}}));
    let event = h.next();
    assert_eq!(
        event["VoicePreparationFailed"]["code"],
        "runtime_unavailable"
    );
    assert!(!event
        .to_string()
        .contains(root.0.to_str().expect("voice test fixture")));
}

/// [TC-FFI-052] The preparing session holds a lease across helper processes.
#[test]
fn personal_voice_preparing_blocks_mutation_until_lock_or_stop() {
    let root = TempDirGuard::new();
    root.runtime(true);
    let mut other = Helper::new(&root);
    for cmd in ["lock", "stop"] {
        let mut h = Helper::new(&root);
        let now = Instant::now();
        assert_eq!(h.request(root.start()), json!({"started":{}}));
        assert_eq!(h.next(), json!({"PreparingVoice":{"step_ms":160}}));
        assert!(now.elapsed() < Duration::from_secs(2));
        let delete = json!({"cmd":"personal_voice_delete","profile_id":ID,"profile_dir":root.0});
        assert_eq!(
            other.request(delete.clone()),
            json!({"failure":"session_active"})
        );
        assert_eq!(other.task(root.preview(ID))["error_code"], "session_active");
        let wav = root.record("busy", 24);
        assert_eq!(
            other.task(root.extract("busy"))["error_code"],
            "session_active"
        );
        assert!(!wav.exists());
        let now = Instant::now();
        h.send(json!({"cmd":cmd}));
        loop {
            let line = h.next();
            assert!(line.get("VoicePreparationFailed").is_none());
            if line.get("id").is_some() {
                assert_eq!(line["reply"], json!({"ok":{}}));
                break;
            }
        }
        assert!(now.elapsed() < Duration::from_secs(2));
        assert_eq!(other.request(delete), json!({"ok":{}}));
    }
}

/// [TC-FFI-053] The helper unlinks rejected recordings and never reads traversal paths.
#[test]
fn personal_voice_extract_enforces_consent_quality_and_paths() {
    let root = TempDirGuard::new();
    let mut h = Helper::new(&root);
    assert_eq!(
        h.request(root.extract("..")),
        json!({"failure":"invalid_config"})
    );
    for (consent, code) in [(false, "consent_required"), (true, "too_short")] {
        let wav = root.record("short", 2400);
        let mut req = root.extract("short");
        req["consent_confirmed"] = json!(consent);
        assert_eq!(h.task(req)["error_code"], code);
        assert!(!wav.exists());
    }
}

/// [TC-FFI-054] Extraction, conversion, enumeration and deletion use managed artifacts.
#[test]
fn personal_voice_extract_encrypts_and_preview_returns_only_metadata() {
    let root = TempDirGuard::new();
    root.runtime(false);
    let mut h = Helper::new(&root);
    let check = json!({"cmd":"personal_voice_check","runtime_dir":root.0.join("runtime")});
    assert_eq!(
        h.request(check.clone())["personal_voice_runtime"]["ready"],
        true
    );
    let wav = root.record("valid", 600_000);
    let result = h.task(root.extract("valid"));
    assert_eq!(result["ok"], true, "{result}");
    assert!(!wav.exists());
    let profile = &result["profile"];
    let id = profile["id"].as_str().expect("voice test fixture");
    let file = root.0.join(format!("{id}.svp"));
    let bytes = fs::read(&file).expect("voice test fixture");
    assert!(bytes.starts_with(b"SVP1"));
    assert!(!String::from_utf8_lossy(&bytes).contains("fake-features-v1"));
    let list = json!({"cmd":"personal_voice_list","profile_dir":root.0});
    assert_eq!(
        h.request(list.clone()),
        json!({"personal_voices":[profile]})
    );
    sonlo_audio::wav::write_pcm16_wav(root.0.join("en.wav"), 24000, &vec![345; 12000])
        .expect("voice test fixture");
    let preview = h.task(root.preview(id));
    assert_eq!(
        preview,
        json!({"task_id":"preview","ok":true,"error_code":null,"profile":null,"preview_artifact_id":"preview","duration_ms":500})
    );
    assert_eq!(
        sonlo_audio::wav::read_pcm16_wav(root.0.join("tasks/preview/preview.wav"))
            .expect("voice test fixture"),
        (24000, vec![345; 12000])
    );
    assert_eq!(
        h.request(json!({"cmd":"personal_voice_delete","profile_id":id,"profile_dir":root.0})),
        json!({"failure":"profile_key_required"})
    );
    assert!(file.exists() && root.0.join("tasks/preview/preview.wav").exists());
    assert!(profile.get("display_name").is_none());
    let page =
        h.request(json!({"cmd":"personal_voice_catalog","profile_dir":root.0,"profile_key":KEY}));
    let page = &page["personal_voice_catalog"];
    assert_eq!(page["rows"][0]["id"], id);
    assert_eq!(page["rows"][0]["display_name"], "我的音色 1");
    assert_eq!(h.request(json!({"cmd":"personal_voice_delete_named","profile_id":id,"profile_dir":root.0,"profile_key":KEY,"expected_revision":page["revision"]})),json!({"ok":{}}));
    assert!(!file.exists());
    assert!(!root.0.join("tasks/preview/preview.wav").exists());
    assert_eq!(h.request(list), json!({"personal_voices":[]}));
    fs::write(root.0.join("runtime/weights"), b"124").expect("voice test fixture");
    assert_eq!(
        h.request(check)["personal_voice_runtime"]["error_code"],
        "checksum_mismatch"
    );
}

/// [TC-FFI-055] Cancellation interrupts a stalled worker and releases storage.
#[test]
fn personal_voice_cancel_removes_recording_and_finishes_promptly() {
    let root = TempDirGuard::new();
    root.runtime(true);
    let mut h = Helper::new(&root);
    let wav = root.record("cancel", 480_000);
    assert_eq!(
        h.request(root.extract("cancel")),
        json!({"accepted":{"task_id":"cancel"}})
    );
    let second = root.record("second", 24);
    assert_eq!(
        h.request(root.extract("second")),
        json!({"failure":"session_active"})
    );
    assert!(!second.exists());
    assert_eq!(
        h.request(json!({"cmd":"personal_voice_cancel","task_id":"cancel"})),
        json!({"ok":{}})
    );
    assert_eq!(
        h.next()["PersonalVoiceTaskResult"]["error_code"],
        "cancelled"
    );
    assert!(!wav.exists());
    assert!(!root.0.join("index.json").exists());
}

/// [TC-FFI-056] A prepared `LivePrompt` session omits speechConfig on the actual wire.
#[tokio::test]
async fn personal_voice_live_prompt_omits_speech_config() {
    let root = TempDirGuard::new();
    root.runtime(false);
    let key = ProfileKey::from_bytes([0; 32]);
    let profile = ProfileStore::new(root.0.clone())
        .save(&model_revision_hash("v1"), 1, b"fake-features-v1", &key)
        .expect("voice test fixture");
    let listener = TcpListener::bind("127.0.0.1:0")
        .await
        .expect("voice test fixture");
    let mut cfg = mock_ffi_config(format!(
        "ws://{}/ws",
        listener.local_addr().expect("voice test fixture")
    ));
    cfg.pipeline = Some("live-prompt".into());
    cfg.personal_voice = Some(sonlo_ffi::FfiPersonalVoiceConfig {
        profile_id: profile.id.to_string(),
        profile_version: 1,
        step_ms: 160,
        runtime_dir: Some(root.0.join("runtime").display().to_string()),
        profile_dir: Some(root.0.display().to_string()),
    });
    let secrets = StartSecrets {
        api_key: Zeroizing::new("api-canary".into()),
        profile_key: Some(key),
    };
    let rendered = format!("{secrets:?}{cfg:?}");
    assert!(
        !rendered.contains("api-canary")
            && !rendered.contains(KEY)
            && !rendered.contains(&profile.id.to_string())
    );
    assert!(rendered.contains("has_personal_voice: true"));
    let engine = NativeAppEngine::new().expect("voice test fixture");
    let sink = Arc::new(RecordingSink::new());
    assert!(matches!(
        engine.start_session(cfg.clone(), Zeroizing::new("mock".into()), sink.clone()),
        Err(FfiError::InvalidConfig(_))
    ));
    engine
        .start_session_with_secrets(cfg, secrets, sink.clone())
        .expect("voice test fixture");
    let (_socket, setup) = accept_ffi_setup(&listener).await;
    assert!(!setup.to_string().contains("speechConfig"));
    assert!(sink.wait_for(Duration::from_secs(5), |events| events
        .iter()
        .any(|e| matches!(e, FfiAppEvent::SessionReady { .. }))));
    let confirmed = serde_json::to_value(engine.state_snapshot()).expect("voice test fixture");
    assert_eq!(
        confirmed["confirmed"]["personal_voice_id"],
        profile.id.to_string()
    );
    assert_eq!(confirmed["confirmed"]["personal_voice_step_ms"], 160);
    engine.stop_session().expect("voice test fixture");
}

/// [TC-FFI-058] A preview cannot claim an unrelated pending recording.
#[test]
fn personal_voice_preview_collision_preserves_pending_recording() {
    let root = TempDirGuard::new();
    let mut h = Helper::new(&root);
    let wav = root.record("preview", 24);
    assert_eq!(h.task(root.preview(ID))["ok"], false);
    assert!(wav.exists());
}

/// [TC-FFI-059] A default session cannot bypass a running local task.
#[test]
fn personal_voice_local_lease_blocks_default_start() {
    let root = TempDirGuard::new();
    let mut h = Helper::new(&root);
    let leases = root
        .0
        .join("Library/Application Support/Sonlo/voice-profiles/leases");
    let _task =
        sonlo_runtime::profile::OperationLease::acquire_local_task(&leases).expect("local lease");
    assert_eq!(
        h.request(json!({"cmd":"start","api_key":"api-canary","target_lang":"en"})),
        json!({"failure":"already_running"})
    );
}

/// [TC-FFI-101] Shared v1 messages operate on real encrypted data without a runtime.
#[test]
fn personal_voice_fixture_round_trips_names() {
    let fixture: Value =
        serde_json::from_str(include_str!("fixtures/personal_voice_names_v1.json")).expect("wire");
    let root = TempDirGuard::new();
    let mut h = Helper::new(&root);
    assert_eq!(h.hello, fixture["hello"]["response"]["reply"]);
    let req = |name: &str| {
        let mut r = fixture[name]["request"]["req"].clone();
        r["profile_dir"] = json!(root.0);
        r
    };
    let probe = h.request(req("catalog_probe"));
    assert_eq!(probe["personal_voice_catalog"]["can_create_key"], true);
    let store = ProfileStore::new(root.0.clone());
    let key = ProfileKey::from_bytes([0; 32]);
    for _ in 0..2 {
        store.save(&[0; 32], 1, b"features", &key).expect("legacy");
    }
    assert_eq!(
        h.request(req("catalog_probe")),
        fixture["catalog_probe"]["response"]["reply"]
    );
    let page = h.request(req("catalog_page"))["personal_voice_catalog"].clone();
    let id = &page["rows"][0]["id"];
    let mut rename = req("rename");
    rename["profile_id"] = id.clone();
    rename["expected_revision"] = page["revision"].clone();
    let mut duplicate = req("rename_duplicate");
    duplicate["profile_id"] = id.clone();
    duplicate["expected_revision"] = page["revision"].clone();
    duplicate["display_name"] = page["rows"][1]["display_name"].clone();
    assert_eq!(
        h.request(duplicate),
        fixture["rename_duplicate"]["response"]["reply"]
    );
    let mut blank = rename.clone();
    blank["display_name"] = json!("　");
    assert_eq!(h.request(blank), json!({"failure":"name_empty"}));
    assert_eq!(
        h.request(rename.clone()),
        fixture["rename"]["response"]["reply"]
    );
    assert_eq!(
        h.request(req("catalog_changed")),
        fixture["catalog_changed"]["response"]["reply"]
    );
    let updated = h.request(req("catalog_page"))["personal_voice_catalog"].clone();
    assert_eq!(updated["rows"][0]["display_name"], "午后");
    let mut last = req("catalog_last");
    last["cursor"]["revision"] = updated["revision"].clone();
    let tail = h.request(last);
    assert_eq!(
        tail["personal_voice_catalog"]["rows"][0],
        updated["rows"][1]
    );
    assert!(tail["personal_voice_catalog"]["next_cursor"].is_null());
    let mut delete = req("delete_named");
    delete["profile_id"] = id.clone();
    delete["expected_revision"] = page["revision"].clone();
    assert_eq!(
        h.request(delete.clone()),
        json!({"failure":"catalog_changed"})
    );
    delete["expected_revision"] = updated["revision"].clone();
    assert_eq!(
        h.request(delete),
        fixture["delete_named"]["response"]["reply"]
    );
    fs::remove_file(root.0.join("names.svpn")).expect("remove names");
    assert_eq!(
        h.request(req("catalog_probe")),
        json!({"failure":"catalog_unreadable"})
    );
}

/// [TC-FFI-102] Reply size includes the envelope, cursor and escaped strings.
#[test]
fn personal_voice_catalog_paginates_encoded_lines() {
    let root = TempDirGuard::new();
    let mut h = Helper::new(&root);
    let store = ProfileStore::new(root.0.clone());
    let key = ProfileKey::from_bytes([0; 32]);
    for _ in 0..18 {
        store.save(&[0; 32], 1, b"x", &key).expect("seed");
    }
    let page = store.catalog(&key).expect("migrate");
    let mut rev = page.revision;
    for (i, row) in page.rows.iter().enumerate() {
        store
            .rename(
                row.summary.id.parse().expect("id"),
                rev,
                &format!("{i}{}", "\"".repeat(30000)),
                &key,
            )
            .expect("rename");
        rev = store.catalog(&key).expect("revision").revision;
    }
    let mut cmd = json!({"cmd":"personal_voice_catalog","profile_key":KEY,"profile_dir":root.0});
    let mut count = 0;
    for expected in [17, 1] {
        h.send(cmd.clone());
        let line = h
            .lines
            .recv_timeout(Duration::from_secs(6))
            .expect("bounded");
        assert!(line.len() <= 1_048_576 && !line.contains(KEY));
        let frame: Value = serde_json::from_str(&line).expect("json");
        let page = &frame["reply"]["personal_voice_catalog"];
        assert_eq!(page["rows"].as_array().expect("rows").len(), expected);
        count += expected;
        cmd["cursor"] = page["next_cursor"].clone();
        if count < 18 {
            assert_eq!(cmd["cursor"]["offset"], count);
        } else {
            assert!(cmd["cursor"].is_null());
        }
    }
}

/// [TC-FFI-103] Oversized rename is drained before the next request.
#[test]
fn personal_voice_rename_counts_whole_frame() {
    let root = TempDirGuard::new();
    let mut h = Helper::new(&root);
    let store = ProfileStore::new(root.0.clone());
    let key = ProfileKey::from_bytes([0; 32]);
    let p = store.save(&[0; 32], 1, b"x", &key).expect("legacy");
    let page =
        h.request(json!({"cmd":"personal_voice_catalog","profile_dir":root.0,"profile_key":KEY}));
    let mut req = json!({"cmd":"personal_voice_rename","profile_id":p.id.to_string(),"expected_revision":page["personal_voice_catalog"]["revision"],"profile_dir":root.0,"profile_key":KEY,"display_name":""});
    let len = json!({"id":3,"req":req}).to_string().len();
    req["display_name"] = json!("x".repeat(65537 - len));
    h.send(req.clone());
    assert_eq!(h.next(), json!({"failure":"invalid_command"}));
    req["display_name"] = json!("x".repeat(65536 - len));
    assert_eq!(h.request(req), json!({"ok":{}}));
    assert_eq!(
        store.catalog(&key).expect("read").rows[0]
            .display_name
            .len(),
        65536 - len
    );
}
