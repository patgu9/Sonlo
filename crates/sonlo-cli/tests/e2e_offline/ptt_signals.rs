#[cfg(unix)]
use crate::common::{run_ptt_signal_turns, TempDirGuard};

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
