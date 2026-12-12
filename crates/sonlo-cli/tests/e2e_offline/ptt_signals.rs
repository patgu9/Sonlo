#[cfg(unix)]
use crate::common::{run_ptt_signal_turns, TempDirGuard};

#[cfg(unix)]
fn read_ptt_report_at_idle(command: &mut std::process::Command) -> (serde_json::Value, String) {
    read_ptt_report(command, false)
}

#[cfg(unix)]
fn read_ptt_report(
    command: &mut std::process::Command,
    cycle_language: bool,
) -> (serde_json::Value, String) {
    use std::io::{BufRead, BufReader};
    use std::process::Stdio;
    use std::time::Duration;

    let mut child = command
        .stdin(Stdio::null())
        .stdout(Stdio::piped())
        .stderr(Stdio::piped())
        .spawn()
        .expect("spawn sonlo-cli ptt");
    let stderr = child.stderr.take().expect("stderr pipe");
    let (switched_tx, switched_rx) = std::sync::mpsc::sync_channel(1);
    let (ready_tx, ready_rx) = std::sync::mpsc::sync_channel(1);
    let reader = std::thread::spawn(move || {
        let mut log = String::new();
        for line in BufReader::new(stderr).lines() {
            let line = line.expect("read PTT HUD");
            if line.contains("已就绪（静音） — 等待") {
                let _ = ready_tx.try_send(());
            }
            if line.contains("目标语言 ja 已就绪") {
                let _ = switched_tx.try_send(());
            }
            log.push_str(&line);
            log.push('\n');
        }
        log
    });

    let mut ready = ready_rx.recv_timeout(Duration::from_secs(10)).is_ok();
    if ready && cycle_language {
        // SAFETY: the signal targets the child we just spawned, after it registered its handlers.
        let status = unsafe { libc::kill(child.id() as libc::pid_t, libc::SIGALRM) };
        ready = status == 0 && switched_rx.recv_timeout(Duration::from_secs(10)).is_ok();
    }
    if ready {
        // SAFETY: send SIGTERM to our own child process to get its shutdown report.
        let status = unsafe { libc::kill(child.id() as libc::pid_t, libc::SIGTERM) };
        assert_eq!(status, 0);
    } else {
        let _ = child.kill();
    }
    let out = child.wait_with_output().expect("wait for sonlo-cli ptt");
    let hud = reader.join().expect("read PTT HUD");
    assert!(
        ready && out.status.success(),
        "PTT failed to start or exit: {hud}"
    );
    let report = serde_json::from_slice(&out.stdout).expect("valid JSON report");
    (report, hud)
}

/// [TC-CLI-023] PTT selects the right pipeline, model, and HUD without exposing prompts.
#[cfg(unix)]
#[test]
fn cli_ptt_pipeline_flags_override_env_dotenv_and_defaults() {
    let tmp = TempDirGuard::new("ptt_pipeline");
    let dotenv = tmp.join(".env");
    let command = || {
        let mut cmd = std::process::Command::new(env!("CARGO_BIN_EXE_sonlo-cli"));
        cmd.args(["ptt", "--mock-local", "--provider", "gemini", "--env-file"])
            .arg(&dotenv)
            .env_remove("SONLO_AI_PIPELINE")
            .env_remove("SONLO_AI_MODEL")
            .env_remove("SONLO_AI_SYSTEM_PROMPT");
        cmd
    };
    std::fs::write(&dotenv, "").expect("empty dotenv");
    let (defaults, hud) = read_ptt_report_at_idle(&mut command());
    assert_eq!(defaults["pipeline"], "live-prompt");
    assert_eq!(defaults["model"], "models/gemini-4-live");
    assert!(hud.contains("翻译链路") && hud.contains("live-prompt"));
    std::fs::write(
        &dotenv,
        "SONLO_AI_PIPELINE=live-translate\nSONLO_AI_SYSTEM_PROMPT=file-private\n",
    )
    .expect("dotenv");
    let (from_file, _) = read_ptt_report_at_idle(&mut command());
    assert_eq!(from_file["pipeline"], "live-translate");
    assert_eq!(from_file["model"], "models/gemini-4-live-translate");
    let from_env = || {
        let mut cmd = command();
        cmd.env("SONLO_AI_PIPELINE", "live-prompt")
            .env("SONLO_AI_SYSTEM_PROMPT", "env-private")
            .env("SONLO_AI_MODEL", "env-model");
        cmd
    };
    let (env, hud) = read_ptt_report_at_idle(&mut from_env());
    assert_eq!(env["pipeline"], "live-prompt");
    assert_eq!(env["model"], "env-model");
    assert!(!hud.contains("env-private"));
    let (flags, hud) = read_ptt_report_at_idle(from_env().args([
        "--pipeline",
        "live-translate",
        "--model",
        "cli-model",
        "--system-prompt",
        "flag-private",
    ]));
    assert_eq!(flags["pipeline"], "live-translate");
    assert_eq!(flags["model"], "cli-model");
    assert!(hud.contains("live-translate"));
    assert!(!hud.contains("flag-private") && !flags.to_string().contains("flag-private"));
}

/// [TC-CLI-028] SIGALRM renders the next language on a new socket without logging the prompt.
#[cfg(unix)]
#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn cli_live_prompt_sigalrm_cycles_language_and_keeps_terms_private() {
    use futures_util::{SinkExt, StreamExt};
    use serde_json::{json, Value};
    use tokio_tungstenite::tungstenite::Message;

    let listener = tokio::net::TcpListener::bind("127.0.0.1:0")
        .await
        .expect("bind");
    let url = format!("ws://{}/ws", listener.local_addr().expect("address"));
    let peer = tokio::spawn(async move {
        let mut setups = Vec::new();
        let mut sockets = Vec::new();
        for _ in 0..2 {
            let (stream, _) = listener.accept().await.expect("connect");
            let mut ws = tokio_tungstenite::accept_async(stream)
                .await
                .expect("upgrade");
            let frame = ws.next().await.expect("setup").expect("frame");
            let payload: Value =
                serde_json::from_str(frame.to_text().expect("text")).expect("json");
            setups.push(payload["setup"]["systemInstruction"]["parts"][0]["text"].clone());
            ws.send(Message::Text(
                json!({"setupComplete":{}}).to_string().into(),
            ))
            .await
            .expect("ready");
            sockets.push(ws);
        }
        (setups, sockets)
    });

    // Use a fixture instead of the microphone. The peer only acknowledges setup, with no playback.
    let mut cmd = std::process::Command::new(env!("CARGO_BIN_EXE_sonlo-cli"));
    cmd.args([
        "ptt",
        "--provider",
        "custom",
        "--endpoint-url",
        &url,
        "--pipeline",
        "live-prompt",
        "--target-lang",
        "en",
        "--system-prompt",
        "private-template {{to}} / {{terms_prompt}}",
        "--terms-prompt",
        "private-terms",
        "--monitor-speakers",
        "--input-wav",
    ])
    .arg(crate::common::tts_fixture("02_zh_short_confirm_hao.wav"))
    .env("SONLO_CUSTOM_API_KEY", "mock");
    let (report, hud) = read_ptt_report(&mut cmd, true);
    let (setups, _sockets) = tokio::time::timeout(std::time::Duration::from_secs(5), peer)
        .await
        .expect("setup deadline")
        .expect("peer");
    assert_eq!(
        setups,
        [
            "private-template English (en) / private-terms",
            "private-template Japanese (ja) / private-terms",
        ]
    );
    assert_eq!(report["target_lang"], "ja");
    assert!(hud.contains("kill -ALRM ") && hud.contains("(切换语言)"));
    for secret in ["private-template", "private-terms"] {
        assert!(!hud.contains(secret) && !report.to_string().contains(secret));
    }
}

/// [TC-CLI-024] Unknown pipeline names fail before PTT startup.
#[test]
fn cli_ptt_pipeline_invalid_value_is_rejected() {
    let out = std::process::Command::new(env!("CARGO_BIN_EXE_sonlo-cli"))
        .args([
            "ptt",
            "--mock-local",
            "--pipeline",
            "unknown",
            "--auto-exit-after-turns",
            "0",
        ])
        .output()
        .expect("ptt");
    assert!(!out.status.success());
    assert!(out.stdout.is_empty());
}

/// [TC-CLI-020] [AEC configuration]
#[cfg(unix)]
#[test]
fn cli_ptt_aec_flags_and_env_propagate_and_reject_invalid_values() {
    use std::process::Command;

    let tmp = TempDirGuard::new("ptt_aec");
    let dotenv = tmp.join(".env");
    let command = || {
        let mut child = Command::new(env!("CARGO_BIN_EXE_sonlo-cli"));
        child
            .args(["ptt", "--mock-local", "--provider", "gemini", "--env-file"])
            .arg(&dotenv)
            .env_remove("SONLO_AEC_MODE")
            .env_remove("SONLO_AEC_DUCKING");
        child
    };

    std::fs::write(&dotenv, "").expect("write empty .env file");
    let (defaults, _) = read_ptt_report_at_idle(&mut command());
    assert_eq!(defaults["aec"]["requested_mode"], "auto");
    assert_eq!(defaults["aec"]["ducking_level"], "default");
    assert_eq!(defaults["aec"]["agc_enabled"], true);
    assert_eq!(defaults["aec"]["advanced_ducking"], true);

    std::fs::write(&dotenv, "SONLO_AEC_MODE=off\nSONLO_AEC_DUCKING=min\n")
        .expect("write AEC settings to .env file");
    let (from_dotenv, _) = read_ptt_report_at_idle(&mut command());
    assert_eq!(from_dotenv["aec"]["requested_mode"], "off");
    assert_eq!(from_dotenv["aec"]["ducking_level"], "min");

    let (from_env, _) = read_ptt_report_at_idle(
        command()
            .env("SONLO_AEC_MODE", "auto")
            .env("SONLO_AEC_DUCKING", "mid"),
    );
    assert_eq!(from_env["aec"]["requested_mode"], "auto");
    assert_eq!(from_env["aec"]["ducking_level"], "mid");

    let (from_flags, hud) = read_ptt_report_at_idle(command().args([
        "--aec",
        "on",
        "--aec-ducking",
        "max",
        "--no-aec-agc",
        "--no-advanced-ducking",
    ]));
    let aec = &from_flags["aec"];
    assert_eq!(aec["requested_mode"], "on");
    assert_eq!(aec["ducking_level"], "max");
    assert_eq!(aec["agc_enabled"], false);
    assert_eq!(aec["advanced_ducking"], false);
    assert_eq!(aec["active_backend"], "none");
    assert_eq!(aec["aec_enabled"], false);
    assert_eq!(aec["ducking_configured"], false);
    assert_eq!(aec.get("fallback_reason"), Some(&serde_json::Value::Null));
    assert_eq!(aec.get("runtime_stats"), Some(&serde_json::Value::Null));
    assert!(aec.get("output_device_name").is_some());
    assert!(aec["output_route"].is_string());
    assert_eq!(
        aec["plan_reason"],
        "no physical mic opened (mock/WAV input)"
    );
    assert!(
        hud.contains("回声消除(AEC) :") && hud.contains("mode=on") && hud.contains("ducking=max"),
        "{hud}"
    );
    assert!(!hud.contains("回声提示"), "{hud}");

    for (flag, expected_values) in [
        ("--aec", "auto, on, or off"),
        ("--aec-ducking", "default, min, mid, or max"),
    ] {
        let rejected = command()
            .args([flag, "invalid-test-value"])
            .output()
            .expect("run sonlo-cli ptt");
        assert!(
            !rejected.status.success(),
            "{flag} accepted an invalid value"
        );
        let stderr = String::from_utf8_lossy(&rejected.stderr);
        assert!(
            stderr.contains("invalid-test-value") && stderr.contains(expected_values),
            "{stderr}"
        );
    }
}

/// [TC-CLI-009] [F3-E2] [F4-AC2]
#[cfg(unix)]
#[test]
fn cli_ptt_signal_driven_single_turn_completes_and_dumps_wavs() {
    let dump_dir = TempDirGuard::new("ptt_signal_1turn");
    let args = vec![
        "ptt".to_string(),
        "--mock-local".to_string(),
        "--source-lang".to_string(),
        "zh-CN".to_string(),
        "--target-lang".to_string(),
        "en".to_string(),
        "--dump-audio-dir".to_string(),
        dump_dir.path().to_string_lossy().into_owned(),
        "--auto-exit-after-turns".to_string(),
        "1".to_string(),
    ];

    let (report, _) = run_ptt_signal_turns(&args, &[450], 0);
    assert_eq!(report["probe"], "P0-PTT-E2E");
    assert_eq!(report["passed"], true);
    assert_eq!(report["turns_completed"], 1);
    assert_eq!(report["source_lang"], "zh-CN");
    assert!(dump_dir.join("turn_1_in_16k.wav").exists());
    assert!(dump_dir.join("turn_1_out_24k.wav").exists());

    let transitions: Vec<&str> = report["state_transitions"]
        .as_array()
        .unwrap()
        .iter()
        .filter_map(|v| v.as_str())
        .collect();
    assert!(transitions.contains(&"已就绪（静音）"));
    assert!(transitions.contains(&"拾音与翻译中"));
    assert!(transitions.contains(&"尾音播报中"));
    assert_eq!(transitions.last().copied(), Some("未连接"));
}

/// [TC-CLI-010] [F3-AC4] [F3-E5]
#[cfg(unix)]
#[test]
fn cli_ptt_two_overlapping_turns_complete_sequentially_without_interruption() {
    let args = vec![
        "ptt".to_string(),
        "--mock-local".to_string(),
        "--target-lang".to_string(),
        "en".to_string(),
        "--auto-exit-after-turns".to_string(),
        "2".to_string(),
    ];

    let (report, _) = run_ptt_signal_turns(&args, &[350, 350], 40);
    assert_eq!(report["passed"], true);
    assert_eq!(report["turns_completed"], 2);
    assert_eq!(report["input_transcripts"].as_array().unwrap().len(), 2);
    assert_eq!(report["output_transcripts"].as_array().unwrap().len(), 2);
}

/// [TC-CLI-018] [TR19] [`ScreenLock`]
#[cfg(unix)]
#[test]
fn cli_ptt_screen_lock_sighup_rearms_cleanly_for_subsequent_turn() {
    use std::io::{BufRead, BufReader};
    use std::process::{Command, Stdio};
    use std::time::{Duration, Instant};

    let bin = env!("CARGO_BIN_EXE_sonlo-cli");
    let mut child = Command::new(bin)
        .args([
            "ptt",
            "--mock-local",
            "--target-lang",
            "en",
            "--auto-exit-after-turns",
            "1",
        ])
        .stdin(Stdio::null())
        .stdout(Stdio::piped())
        .stderr(Stdio::piped())
        .spawn()
        .expect("spawn sonlo-cli ptt");

    let pid = child.id() as libc::pid_t;
    let stderr = child.stderr.take().expect("stderr");
    let (ready_tx, ready_rx) = std::sync::mpsc::channel();
    let reader_handle = std::thread::spawn(move || {
        let mut signaled = false;
        let mut lines = Vec::new();
        for line in BufReader::new(stderr).lines().map_while(Result::ok) {
            if !signaled && line.contains("已就绪（静音）") {
                signaled = true;
                let _ = ready_tx.send(());
            }
            lines.push(line);
        }
        lines
    });

    ready_rx
        .recv_timeout(Duration::from_secs(10))
        .expect("ptt ready banner");

    // 1. Start speech, then inject SIGHUP (screen lock) mid-speech.
    // SAFETY: sending POSIX test signals to our own spawned child process.
    unsafe {
        libc::kill(pid, libc::SIGUSR1);
    }
    std::thread::sleep(Duration::from_millis(220));
    // SAFETY: sending SIGHUP to simulate screen lock on child process.
    unsafe {
        libc::kill(pid, libc::SIGHUP);
    }
    std::thread::sleep(Duration::from_millis(180));

    // 2. Subsequent PTT press + release MUST NOT be permanently bricked by KeyZeroRequiredBeforeRearm!
    // SAFETY: sending SIGUSR1/SIGUSR2 to our own child process.
    unsafe {
        libc::kill(pid, libc::SIGUSR1);
    }
    std::thread::sleep(Duration::from_millis(400));
    // SAFETY: sending SIGUSR2 to release PTT.
    unsafe {
        libc::kill(pid, libc::SIGUSR2);
    }

    let deadline = Instant::now() + Duration::from_secs(15);
    loop {
        if child.try_wait().expect("try_wait").is_some() {
            break;
        }
        assert!(
            Instant::now() < deadline,
            "ptt child timed out after SIGHUP re-arm"
        );
        std::thread::sleep(Duration::from_millis(40));
    }

    let out = child.wait_with_output().expect("wait child");
    let _ = reader_handle.join();
    assert!(out.status.success(), "ptt failed after SIGHUP re-arm");
    let report: serde_json::Value = serde_json::from_slice(&out.stdout).expect("valid JSON report");
    assert_eq!(report["passed"], true);
    assert_eq!(report["turns_completed"], 1);
}

/// [TC-CLI-021] [PTT Report Schema Pin]
#[cfg(unix)]
#[test]
fn cli_ptt_mock_local_single_turn_pins_complete_json_report_schema() {
    let tmp = TempDirGuard::new("ptt_report_schema_pin");
    let empty_env = tmp.join(".env");
    std::fs::write(&empty_env, "").expect("write empty .env file");

    let args = vec![
        "ptt".to_string(),
        "--mock-local".to_string(),
        "--env-file".to_string(),
        empty_env.to_string_lossy().into_owned(),
        "--auto-exit-after-turns".to_string(),
        "1".to_string(),
    ];

    let (report, _) = run_ptt_signal_turns(&args, &[450], 0);
    let obj = report
        .as_object()
        .expect("PTT report must be a JSON object");

    let mut actual_keys: Vec<&str> = obj.keys().map(String::as_str).collect();
    actual_keys.sort_unstable();
    let mut expected_keys = vec![
        "probe",
        "mock_local",
        "provider",
        "pipeline",
        "credential_source",
        "model",
        "source_lang",
        "source_lang_mode",
        "target_lang",
        "input_source",
        "turns_completed",
        "state_transitions",
        "input_transcripts",
        "output_transcripts",
        "prompt_audio_tokens",
        "response_audio_tokens",
        "estimated_audio_cost_usd",
        "driver_tr24_isolation_passed",
        "audio_pipeline",
        "aec",
        "passed",
    ];
    expected_keys.sort_unstable();
    assert_eq!(actual_keys, expected_keys);

    assert_eq!(report["probe"], "P0-PTT-E2E");
    assert_eq!(report["mock_local"], true);
    assert_eq!(report["provider"], "local-mock");
    assert!(report["credential_source"].is_string());
    assert!(report["pipeline"].is_string());
    assert!(report["model"].is_string());
    assert!(report["source_lang"].is_null());
    assert!(report["source_lang_mode"].is_string());
    assert_eq!(report["target_lang"], "en");
    assert_eq!(report["input_source"], "mock synthetic voice (16 kHz)");
    assert_eq!(report["turns_completed"], 1);
    assert_eq!(report["passed"], true);
    assert_eq!(
        report["input_transcripts"]
            .as_array()
            .expect("input_transcripts array")
            .len(),
        1
    );
    assert_eq!(
        report["output_transcripts"]
            .as_array()
            .expect("output_transcripts array")
            .len(),
        1
    );
    assert!(report["prompt_audio_tokens"].is_u64());
    assert!(report["response_audio_tokens"].is_u64());
    assert!(report["estimated_audio_cost_usd"].is_number());
    assert!(report["driver_tr24_isolation_passed"].is_boolean());

    let audio_pipeline = &report["audio_pipeline"];
    assert_eq!(audio_pipeline["route"], "sink_only (offline mock)");
    assert_eq!(audio_pipeline["output_sample_rate"], 48_000);
    assert!(
        audio_pipeline["pushed_output_samples"]
            .as_u64()
            .expect("pushed_output_samples u64")
            > 0
    );
    assert_eq!(audio_pipeline["output_underruns"], 0);
    assert_eq!(audio_pipeline["loopback_captured_samples"], 0);
    assert!(audio_pipeline["loopback_peak"].is_number());

    let aec = &report["aec"];
    assert!(aec.is_object());
    assert_eq!(aec["active_backend"], "none");
    assert_eq!(aec["aec_enabled"], false);

    let transitions: Vec<&str> = report["state_transitions"]
        .as_array()
        .expect("state_transitions array")
        .iter()
        .filter_map(|v| v.as_str())
        .collect();
    assert_eq!(transitions.first().copied(), Some("未连接"));
    assert_eq!(transitions.last().copied(), Some("未连接"));
    assert!(transitions.contains(&"已就绪（静音）"));
    assert!(transitions.contains(&"拾音与翻译中"));
    assert!(transitions.contains(&"尾音播报中"));
}
