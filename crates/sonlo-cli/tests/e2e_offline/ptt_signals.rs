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
