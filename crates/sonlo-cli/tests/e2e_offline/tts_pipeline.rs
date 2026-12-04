use sonlo_audio::wav::read_pcm16_wav;

use crate::common::{rms_i16, run_cli_json, tts_fixture, TempDirGuard};
#[cfg(unix)]
use crate::common::{run_ptt_script_offline, run_ptt_signal_turns, PttAction};

/// [TC-CLI-011] [F2-E7] [F3-E11] [F3-E13]
#[test]
fn p0_1_multilingual_codemix_and_target_echo_wav_roundtrip() {
    let tmp = TempDirGuard::new("p0_1_multilingual");
    let cases = [
        ("01_zh_meeting_release.wav", "en"),
        ("04_zh_en_codemix_api.wav", "en"),
        ("05_en_echo_target_lang.wav", "en"),
        ("06_ja_document_share.wav", "en"),
    ];

    for (fixture_name, target_lang) in cases {
        let wav_in = tts_fixture(fixture_name);
        let (in_sr, in_samples) = read_pcm16_wav(&wav_in).expect("read input TTS wav");
        assert_eq!(in_sr, 16_000);
        let expected_ms = (in_samples.len() as u64 * 1000) / 16_000;

        let wav_out = tmp.join(format!("out_{fixture_name}"));
        let args = vec![
            "p0-1".to_string(),
            "--mock-local".to_string(),
            "--target-lang".to_string(),
            target_lang.to_string(),
            "--wav-in".to_string(),
            wav_in.to_string_lossy().into_owned(),
            "--wav-out".to_string(),
            wav_out.to_string_lossy().into_owned(),
        ];

        let report = run_cli_json(&args);
        assert_eq!(report["probe"], "P0-1");
        assert_eq!(report["passed"], true);
        assert_eq!(report["minimal_setup_omits_speech_config"], true);
        assert_eq!(report["echo_target_language"], true);

        let modes = report["modes"].as_array().expect("modes array");
        assert_eq!(modes.len(), 2);
        for mode in modes {
            assert_eq!(mode["setup_ok"], true);
            assert_eq!(mode["turn_complete"], true);
            let uplink_ms = mode["uplink_pcm_ms"].as_u64().unwrap_or(0);
            assert!(uplink_ms.abs_diff(expected_ms) <= 100);
            assert!(!mode["input_transcript"].as_str().unwrap_or("").is_empty());
            assert!(!mode["output_transcript"].as_str().unwrap_or("").is_empty());
        }

        let (out_sr, out_samples) = read_pcm16_wav(&wav_out).expect("read output 24k wav");
        assert_eq!(out_sr, 24_000);
        assert!(!out_samples.is_empty());
        assert!(rms_i16(&out_samples) > 0.01);
    }
}

/// [TC-CLI-012] [F3-E2]
#[cfg(unix)]
#[test]
fn ptt_single_turn_mandarin_tts_full_chain_and_dumped_wavs() {
    let dump_dir = TempDirGuard::new("ptt_single_zh");
    let wav_in = tts_fixture("01_zh_meeting_release.wav");
    let args = vec![
        "ptt".to_string(),
        "--mock-local".to_string(),
        "--source-lang".to_string(),
        "zh-CN".to_string(),
        "--target-lang".to_string(),
        "en".to_string(),
        "--input-wav".to_string(),
        wav_in.to_string_lossy().into_owned(),
        "--dump-audio-dir".to_string(),
        dump_dir.path().to_string_lossy().into_owned(),
        "--auto-exit-after-turns".to_string(),
        "1".to_string(),
    ];

    let (report, _) = run_ptt_signal_turns(&args, &[850], 0);
    assert_eq!(report["probe"], "P0-PTT-E2E");
    assert_eq!(report["passed"], true);
    assert_eq!(report["turns_completed"], 1);
    assert!(report["prompt_audio_tokens"].as_u64().unwrap_or(0) > 0);
    assert!(report["response_audio_tokens"].as_u64().unwrap_or(0) > 0);

    let (in_sr, dumped_in) =
        read_pcm16_wav(dump_dir.join("turn_1_in_16k.wav")).expect("read dumped 16k input wav");
    assert_eq!(in_sr, 16_000);
    assert!(dumped_in.len() >= 16_000 / 2);
    assert!(rms_i16(&dumped_in) > 0.03);

    let (out_sr, dumped_out) =
        read_pcm16_wav(dump_dir.join("turn_1_out_24k.wav")).expect("read dumped 24k output wav");
    assert_eq!(out_sr, 24_000);
    assert!(!dumped_out.is_empty());
    assert!(rms_i16(&dumped_out) > 0.01);
}

/// [TC-CLI-013] [TR11] [Anti-Aliasing Resampler]
#[cfg(unix)]
#[test]
fn ptt_48khz_44k1_and_inverted_stereo_tts_auto_resampled() {
    let cases = [
        ("resamp_48k", "08_zh_48khz_mic_capture.wav", "zh-CN", "en"),
        (
            "resamp_44k1",
            "09_en_44k1_mic_capture.wav",
            "en-US",
            "zh-CN",
        ),
        (
            "stereo_inv",
            "10_zh_stereo_inverted_phase.wav",
            "zh-CN",
            "en",
        ),
    ];

    for (tag, fixture_name, src_lang, dst_lang) in cases {
        let dump_dir = TempDirGuard::new(tag);
        let wav_in = tts_fixture(fixture_name);
        let args = vec![
            "ptt".to_string(),
            "--mock-local".to_string(),
            "--source-lang".to_string(),
            src_lang.to_string(),
            "--target-lang".to_string(),
            dst_lang.to_string(),
            "--input-wav".to_string(),
            wav_in.to_string_lossy().into_owned(),
            "--dump-audio-dir".to_string(),
            dump_dir.path().to_string_lossy().into_owned(),
            "--auto-exit-after-turns".to_string(),
            "1".to_string(),
        ];

        let (report, _) = run_ptt_signal_turns(&args, &[800], 0);
        assert_eq!(report["passed"], true);
        assert_eq!(report["turns_completed"], 1);

        let (sr, dumped_in) =
            read_pcm16_wav(dump_dir.join("turn_1_in_16k.wav")).expect("read resampled dump");
        assert_eq!(sr, 16_000);
        assert!(rms_i16(&dumped_in) > 0.02);
    }
}

/// [TC-CLI-014] [F3-E4] [TR23]
#[cfg(unix)]
#[test]
fn ptt_keyclick_negative_fixture_discarded_with_zero_billing() {
    use std::io::{BufRead, BufReader};
    use std::process::{Command, Stdio};
    use std::time::Duration;

    let wav_in = tts_fixture("12_edge_keyclick_and_quiet_tap.wav");
    let bin = env!("CARGO_BIN_EXE_sonlo-cli");
    let mut child = Command::new(bin)
        .args([
            "ptt",
            "--mock-local",
            "--target-lang",
            "en",
            "--input-wav",
            wav_in.to_str().unwrap(),
        ])
        .stdin(Stdio::null())
        .stdout(Stdio::piped())
        .stderr(Stdio::piped())
        .spawn()
        .expect("spawn sonlo-cli ptt");

    let pid = child.id() as libc::pid_t;
    let stderr = child.stderr.take().expect("stderr pipe");
    let stderr_handle = std::thread::spawn(move || {
        let mut reader = BufReader::new(stderr);
        let mut line = String::new();
        let mut pressed = false;
        let mut quit_sent = false;
        let mut log_all = String::new();
        while reader.read_line(&mut line).unwrap_or(0) > 0 {
            log_all.push_str(&line);
            if !pressed && line.contains("已就绪（静音）") {
                pressed = true;
                // SAFETY: `pid` is the live child process spawned above; sending `SIGUSR1` simulates PTT press.
                unsafe {
                    libc::kill(pid, libc::SIGUSR1);
                }
                std::thread::sleep(Duration::from_millis(450));
                // SAFETY: `pid` is the live child process spawned above; sending `SIGUSR2` simulates PTT release.
                unsafe {
                    libc::kill(pid, libc::SIGUSR2);
                }
            } else if pressed && !quit_sent && line.contains("未检测到有效人声") {
                quit_sent = true;
                // SAFETY: `pid` is the live child process spawned above; sending `SIGTERM` stops the session cleanly.
                unsafe {
                    libc::kill(pid, libc::SIGTERM);
                }
            }
            line.clear();
        }
        log_all
    });

    let out = child.wait_with_output().expect("wait for sonlo-cli ptt");
    let stderr_log = stderr_handle.join().unwrap_or_default();
    assert!(
        out.status.success(),
        "keyclick discard test failed:\nstdout: {}\nstderr: {}",
        String::from_utf8_lossy(&out.stdout),
        stderr_log
    );

    let report: serde_json::Value = serde_json::from_slice(&out.stdout).expect("valid JSON report");
    assert_eq!(report["turns_completed"], 0);
    assert_eq!(report["prompt_audio_tokens"], 0);
    assert_eq!(report["response_audio_tokens"], 0);
    assert_eq!(
        report["estimated_audio_cost_usd"].as_f64().unwrap_or(1.0),
        0.0
    );

    let transitions: Vec<&str> = report["state_transitions"]
        .as_array()
        .unwrap()
        .iter()
        .filter_map(|v| v.as_str())
        .collect();
    assert!(!transitions.contains(&"尾音播报中"));
    assert_eq!(transitions.last().copied(), Some("未连接"));
}

/// [TC-CLI-015] [F3-E10] [TR19]
#[cfg(unix)]
#[test]
fn ptt_screen_lock_sighup_mid_tts_speech_aborts_immediately() {
    use std::io::{BufRead, BufReader};
    use std::process::{Command, Stdio};
    use std::time::Duration;

    let wav_in = tts_fixture("11_zh_long_with_pause.wav");
    let bin = env!("CARGO_BIN_EXE_sonlo-cli");
    let mut child = Command::new(bin)
        .args([
            "ptt",
            "--mock-local",
            "--source-lang",
            "zh-CN",
            "--target-lang",
            "en",
            "--input-wav",
            wav_in.to_str().unwrap(),
        ])
        .stdin(Stdio::null())
        .stdout(Stdio::piped())
        .stderr(Stdio::piped())
        .spawn()
        .expect("spawn sonlo-cli ptt");

    let pid = child.id() as libc::pid_t;
    let stderr = child.stderr.take().expect("stderr pipe");
    let stderr_handle = std::thread::spawn(move || {
        let mut reader = BufReader::new(stderr);
        let mut line = String::new();
        let mut pressed = false;
        let mut quit_sent = false;
        let mut log_all = String::new();
        while reader.read_line(&mut line).unwrap_or(0) > 0 {
            log_all.push_str(&line);
            if !pressed && line.contains("已就绪（静音）") {
                pressed = true;
                // SAFETY: `pid` is the live child process spawned above; sending `SIGUSR1` simulates PTT press.
                unsafe {
                    libc::kill(pid, libc::SIGUSR1);
                }
                std::thread::sleep(Duration::from_millis(400));
                // SAFETY: `pid` is the live child process spawned above; sending `SIGHUP` simulates screen-lock abort.
                unsafe {
                    libc::kill(pid, libc::SIGHUP);
                }
            } else if pressed && !quit_sent && line.contains("模拟锁屏强制松键") {
                quit_sent = true;
                // SAFETY: `pid` is the live child process spawned above; sending `SIGTERM` stops the session cleanly.
                unsafe {
                    libc::kill(pid, libc::SIGTERM);
                }
            }
            line.clear();
        }
        log_all
    });

    let out = child.wait_with_output().expect("wait for sonlo-cli ptt");
    let stderr_log = stderr_handle.join().unwrap_or_default();
    assert!(
        out.status.success(),
        "screen lock test failed:\nstdout: {}\nstderr: {}",
        String::from_utf8_lossy(&out.stdout),
        stderr_log
    );

    let report: serde_json::Value = serde_json::from_slice(&out.stdout).expect("valid JSON report");
    assert_eq!(report["turns_completed"], 0);
    let transitions: Vec<&str> = report["state_transitions"]
        .as_array()
        .unwrap()
        .iter()
        .filter_map(|v| v.as_str())
        .collect();
    assert!(transitions.contains(&"拾音与翻译中"));
    assert!(!transitions.contains(&"尾音播报中"));
    assert_eq!(transitions.last().copied(), Some("未连接"));
}

/// [TC-CLI-016] [F3-AC4]
#[cfg(unix)]
#[test]
fn ptt_two_overlapping_turns_with_tts_speech_complete_sequentially() {
    let dump_dir = TempDirGuard::new("ptt_two_turns_tts");
    let wav_in = tts_fixture("01_zh_meeting_release.wav");
    let args = vec![
        "ptt".to_string(),
        "--mock-local".to_string(),
        "--source-lang".to_string(),
        "zh-CN".to_string(),
        "--target-lang".to_string(),
        "en".to_string(),
        "--input-wav".to_string(),
        wav_in.to_string_lossy().into_owned(),
        "--dump-audio-dir".to_string(),
        dump_dir.path().to_string_lossy().into_owned(),
        "--auto-exit-after-turns".to_string(),
        "2".to_string(),
    ];

    let (report, _) = run_ptt_signal_turns(&args, &[550, 550], 40);
    assert_eq!(report["passed"], true);
    assert_eq!(report["turns_completed"], 2);
    assert_eq!(report["input_transcripts"].as_array().unwrap().len(), 2);
    assert_eq!(report["output_transcripts"].as_array().unwrap().len(), 2);

    for turn in [1, 2] {
        let (in_sr, in_pcm) = read_pcm16_wav(dump_dir.join(format!("turn_{turn}_in_16k.wav")))
            .expect("read dumped turn input");
        assert_eq!(in_sr, 16_000);
        assert!(rms_i16(&in_pcm) > 0.02);

        let (out_sr, out_pcm) = read_pcm16_wav(dump_dir.join(format!("turn_{turn}_out_24k.wav")))
            .expect("read dumped turn output");
        assert_eq!(out_sr, 24_000);
        assert!(rms_i16(&out_pcm) > 0.01);
    }
}

/// [TC-CLI-017] [Meeting Playlist & SIGALRM Language Switch]
#[cfg(unix)]
#[test]
fn ptt_multi_wav_playlist_and_sigalrm_language_cycle_succeed_offline() {
    let dump_dir = TempDirGuard::new("ptt_playlist_lang_cycle");
    let wav1 = tts_fixture("14_zh_delayed_start_after_3s_silence.wav");
    let wav2 = tts_fixture("20_zh_polite_interrupt.wav");
    let args = vec![
        "ptt".to_string(),
        "--mock-local".to_string(),
        "--source-lang".to_string(),
        "zh-CN".to_string(),
        "--target-lang".to_string(),
        "en".to_string(),
        "--input-wav".to_string(),
        wav1.to_string_lossy().into_owned(),
        "--input-wav".to_string(),
        wav2.to_string_lossy().into_owned(),
        "--dump-audio-dir".to_string(),
        dump_dir.path().to_string_lossy().into_owned(),
        "--auto-exit-after-turns".to_string(),
        "2".to_string(),
    ];

    let (report, stderr_log) = run_ptt_script_offline(
        &args,
        &[
            PttAction::HoldTurn {
                hold_ms: 3800,
                wait_settled: true,
            },
            PttAction::CycleLanguage,
            PttAction::HoldTurn {
                hold_ms: 900,
                wait_settled: true,
            },
        ],
    );
    assert_eq!(report["passed"], true);
    assert_eq!(report["turns_completed"], 2);
    assert!(
        stderr_log.contains("目标语言 ja 已就绪"),
        "expected SIGALRM language cycle to ja in stderr:\n{stderr_log}"
    );
    for turn in [1, 2] {
        let (in_sr, in_pcm) = read_pcm16_wav(dump_dir.join(format!("turn_{turn}_in_16k.wav")))
            .expect("read playlist turn input");
        assert_eq!(in_sr, 16_000);
        assert!(rms_i16(&in_pcm) > 0.01);
    }
}
