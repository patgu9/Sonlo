use std::path::Path;

#[cfg(unix)]
use crate::common::evaluators::normalized_char_lcs_recall;
use crate::common::evaluators::{
    analyze_downlink_wav, evaluate_script_purity, verify_semantic_slots, TargetScript,
};
use crate::common::{
    require_live_gemini_credentials, run_cli_json_live, tts_fixture, TempDirGuard,
};
#[cfg(unix)]
use crate::common::{run_ptt_script_live, PttAction};

type SlotSpec<'a> = (&'a str, &'a [&'a str]);

fn run_p0_1_live(
    fixture_name: &str,
    target_lang: &str,
    wav_out: &Path,
    env_file: Option<&Path>,
) -> serde_json::Value {
    let wav_in = tts_fixture(fixture_name);
    let mut args = vec![
        "p0-1".to_string(),
        "--provider".to_string(),
        "gemini".to_string(),
        "--target-lang".to_string(),
        target_lang.to_string(),
        "--wav-in".to_string(),
        wav_in.to_string_lossy().into_owned(),
        "--wav-out".to_string(),
        wav_out.to_string_lossy().into_owned(),
    ];
    if let Some(ef) = env_file {
        args.push("--env-file".to_string());
        args.push(ef.to_string_lossy().into_owned());
    }
    run_cli_json_live(&args)
}

#[cfg(unix)]
fn build_ptt_live_args(
    fixtures: &[&str],
    source_lang: Option<&str>,
    target_lang: &str,
    mode: Option<&str>,
    dump_dir: Option<&Path>,
    auto_exit_after_turns: Option<usize>,
    env_file: Option<&Path>,
) -> Vec<String> {
    let mut args = vec![
        "ptt".to_string(),
        "--provider".to_string(),
        "gemini".to_string(),
        "--target-lang".to_string(),
        target_lang.to_string(),
    ];
    if let Some(m) = mode {
        args.push("--mode".to_string());
        args.push(m.to_string());
    }
    if let Some(src) = source_lang {
        args.push("--source-lang".to_string());
        args.push(src.to_string());
    }
    for fixture_name in fixtures {
        let wav_in = tts_fixture(fixture_name);
        args.push("--input-wav".to_string());
        args.push(wav_in.to_string_lossy().into_owned());
    }
    if let Some(dir) = dump_dir {
        args.push("--dump-audio-dir".to_string());
        args.push(dir.to_string_lossy().into_owned());
    }
    if let Some(limit) = auto_exit_after_turns {
        args.push("--auto-exit-after-turns".to_string());
        args.push(limit.to_string());
    }
    if let Some(ef) = env_file {
        args.push("--env-file".to_string());
        args.push(ef.to_string_lossy().into_owned());
    }
    args
}

#[cfg(unix)]
fn assert_turn_audio_valid(dump_dir: &Path, turn_idx_1based: usize, min_active_ms: u64) {
    let wav_path = dump_dir.join(format!("turn_{turn_idx_1based}_out_24k.wav"));
    let q = analyze_downlink_wav(&wav_path);
    assert_eq!(q.sample_rate, 24_000, "turn {turn_idx_1based} sample rate");
    assert!(
        q.active_ms >= min_active_ms && q.active_rms >= 0.015,
        "turn {turn_idx_1based} downlink audio too weak/short: active_ms={} active_rms={:.4}",
        q.active_ms,
        q.active_rms
    );
}

// ============================================================================
// Dimension 1: Intermittent Input & Meeting Turn Cadence (MTG-INT-01 .. 09)
// ============================================================================

/// [TC-MTG-INT-01] [Intermittent Multi-Turn]
#[cfg(unix)]
#[test]
#[ignore = "requires live GEMINI_API_KEY (.env or env) and network access"]
fn mtg_int_01_short_interval_four_varied_turns_isolated() {
    let env_file = require_live_gemini_credentials();
    let tmp = TempDirGuard::new("mtg_int_01");

    let args = build_ptt_live_args(
        &[
            "01_zh_meeting_release.wav",
            "08_zh_48khz_mic_capture.wav",
            "10_zh_stereo_inverted_phase.wav",
            "20_zh_polite_interrupt.wav",
        ],
        Some("zh-CN"),
        "en",
        None,
        Some(tmp.path()),
        Some(4),
        env_file.as_deref(),
    );

    let (report, _) = run_ptt_script_live(
        &args,
        &[
            PttAction::HoldTurn {
                hold_ms: 3350,
                wait_settled: true,
            },
            PttAction::SleepMs(1200),
            PttAction::HoldTurn {
                hold_ms: 1950,
                wait_settled: true,
            },
            PttAction::SleepMs(1800),
            PttAction::HoldTurn {
                hold_ms: 1700,
                wait_settled: true,
            },
            PttAction::SleepMs(1000),
            PttAction::HoldTurn {
                hold_ms: 2350,
                wait_settled: true,
            },
        ],
    );

    assert_eq!(report["passed"], true);
    assert_eq!(report["turns_completed"], 4);

    let out_arr = report["output_transcripts"]
        .as_array()
        .expect("output_transcripts array");
    assert_eq!(out_arr.len(), 4);

    let expected_slots: [&[(&str, &[&str])]; 4] = [
        &[
            ("release", &["release", "launch", "publish", "rollout"]),
            ("friday", &["friday"]),
        ],
        &[
            ("page_two", &["second", "page 2", "page two", "2nd"]),
            (
                "architecture",
                &[
                    "architecture",
                    "architectural",
                    "diagram",
                    "chart",
                    "structure",
                ],
            ),
        ],
        &[
            ("agree", &["agree"]),
            (
                "plan",
                &["plan", "proposal", "solution", "approach", "option"],
            ),
        ],
        &[
            (
                "interrupt",
                &["interrupt", "sorry", "excuse", "pardon", "cut in"],
            ),
            (
                "add_point",
                &["add", "point", "mention", "comment", "supplement"],
            ),
        ],
    ];

    for (idx, slots) in expected_slots.iter().enumerate() {
        let out_t = out_arr[idx].as_str().unwrap_or("");
        if let Err(missing) = verify_semantic_slots(out_t, slots) {
            panic!(
                "turn {} translation incomplete '{out_t}'; missing: {missing:?}",
                idx + 1
            );
        }
        let purity = evaluate_script_purity(out_t, TargetScript::LatinEnglish);
        assert_eq!(purity.cjk_chars, 0, "turn {} leaked CJK: {out_t}", idx + 1);
        assert_turn_audio_valid(tmp.path(), idx + 1, 500);
    }
}

/// [TC-MTG-INT-02] [Rapid Overlapping 4-Turn Pipeline]
#[cfg(unix)]
#[test]
#[ignore = "requires live GEMINI_API_KEY (.env or env) and network access"]
fn mtg_int_02_rapid_overlap_four_turns_pipeline_no_drop() {
    let env_file = require_live_gemini_credentials();
    let tmp = TempDirGuard::new("mtg_int_02");

    let args = build_ptt_live_args(
        &[
            "08_zh_48khz_mic_capture.wav",
            "10_zh_stereo_inverted_phase.wav",
            "20_zh_polite_interrupt.wav",
            "01_zh_meeting_release.wav",
        ],
        Some("zh-CN"),
        "en",
        None,
        Some(tmp.path()),
        Some(4),
        env_file.as_deref(),
    );

    let (report, _) = run_ptt_script_live(
        &args,
        &[
            PttAction::HoldTurn {
                hold_ms: 1950,
                wait_settled: false,
            },
            PttAction::SleepMs(200),
            PttAction::HoldTurn {
                hold_ms: 1700,
                wait_settled: false,
            },
            PttAction::SleepMs(200),
            PttAction::HoldTurn {
                hold_ms: 2350,
                wait_settled: false,
            },
            PttAction::SleepMs(200),
            PttAction::HoldTurn {
                hold_ms: 3350,
                wait_settled: true,
            },
        ],
    );

    assert_eq!(report["passed"], true);
    assert_eq!(report["turns_completed"], 4);
    let out_arr = report["output_transcripts"]
        .as_array()
        .expect("output_transcripts array");
    assert_eq!(out_arr.len(), 4);
    for (idx, item) in out_arr.iter().enumerate() {
        let out_t = item.as_str().unwrap_or("");
        assert!(
            !out_t.trim().is_empty(),
            "turn {} empty transcript",
            idx + 1
        );
        assert_turn_audio_valid(tmp.path(), idx + 1, 450);
    }
}

/// [TC-MTG-INT-03] [105s Proactive Idle Refresh]
#[cfg(unix)]
#[test]
#[ignore = "requires live GEMINI_API_KEY (.env or env), network access, and ~2 min runtime"]
fn mtg_int_03_idle_gap_across_105s_proactive_refresh_succeeds() {
    let env_file = require_live_gemini_credentials();
    let tmp = TempDirGuard::new("mtg_int_03");

    let args = build_ptt_live_args(
        &["01_zh_meeting_release.wav", "20_zh_polite_interrupt.wav"],
        Some("zh-CN"),
        "en",
        None,
        Some(tmp.path()),
        Some(2),
        env_file.as_deref(),
    );

    let (report, stderr_log) = run_ptt_script_live(
        &args,
        &[
            PttAction::HoldTurn {
                hold_ms: 3350,
                wait_settled: true,
            },
            // Listen silently past the 105 s proactive idle-refresh threshold.
            PttAction::SleepMs(112_000),
            PttAction::HoldTurn {
                hold_ms: 2350,
                wait_settled: true,
            },
        ],
    );

    assert_eq!(report["passed"], true);
    assert_eq!(report["turns_completed"], 2);
    assert!(
        stderr_log.contains("105s 零成本预防性后台换连启动"),
        "expected 105s proactive idle refresh log in stderr:\n{stderr_log}"
    );
    let out_arr = report["output_transcripts"].as_array().unwrap();
    assert_eq!(out_arr.len(), 2);
    assert!(verify_semantic_slots(
        out_arr[1].as_str().unwrap_or(""),
        &[
            ("interrupt", &["interrupt", "sorry", "excuse", "pardon"]),
            ("add", &["add", "point", "mention", "comment", "supplement"]),
        ]
    )
    .is_ok());
    assert_turn_audio_valid(tmp.path(), 1, 800);
    assert_turn_audio_valid(tmp.path(), 2, 500);
}

/// [TC-MTG-INT-05] [Single-Hold Multi-Pause Thinking]
#[cfg(unix)]
#[test]
#[ignore = "requires live GEMINI_API_KEY (.env or env) and network access"]
fn mtg_int_05_single_hold_multi_pause_thinking_no_truncation() {
    let env_file = require_live_gemini_credentials();
    let tmp = TempDirGuard::new("mtg_int_05");

    let args = build_ptt_live_args(
        &["13_zh_multi_pause_thinking.wav"],
        Some("zh-CN"),
        "en",
        None,
        Some(tmp.path()),
        Some(1),
        env_file.as_deref(),
    );

    let (report, _) = run_ptt_script_live(
        &args,
        &[PttAction::HoldTurn {
            hold_ms: 10_400,
            wait_settled: true,
        }],
    );

    assert_eq!(report["passed"], true);
    assert_eq!(report["turns_completed"], 1);
    let out_tr = report["output_transcripts"][0].as_str().unwrap_or("");
    let slots: &[(&str, &[&str])] = &[
        ("part1_first", &["first", "requirement", "feature"]),
        ("part2_tuesday", &["tuesday"]),
        (
            "part2_api",
            &["api", "interface", "endpoint", "integration"],
        ),
        ("part3_wednesday", &["wednesday"]),
        ("part3_deploy", &["deploy", "deployment", "test", "testing"]),
    ];
    if let Err(missing) = verify_semantic_slots(out_tr, slots) {
        panic!("multi-pause thinking truncated '{out_tr}'; missing: {missing:?}");
    }
    let purity = evaluate_script_purity(out_tr, TargetScript::LatinEnglish);
    assert_eq!(purity.cjk_chars, 0);
    assert!(purity.purity_ratio >= 0.95);
    assert_turn_audio_valid(tmp.path(), 1, 2500);
}

/// [TC-MTG-INT-06] [Pre-Press 3s Silence Before Full Sentence]
#[cfg(unix)]
#[test]
#[ignore = "requires live GEMINI_API_KEY (.env or env) and network access"]
fn mtg_int_06_pre_press_3s_silence_then_sentence_preserves_onset() {
    let env_file = require_live_gemini_credentials();
    let tmp = TempDirGuard::new("mtg_int_06");

    let args = build_ptt_live_args(
        &["14_zh_delayed_start_after_3s_silence.wav"],
        Some("zh-CN"),
        "en",
        None,
        Some(tmp.path()),
        Some(1),
        env_file.as_deref(),
    );

    let (report, _) = run_ptt_script_live(
        &args,
        &[PttAction::HoldTurn {
            hold_ms: 5500,
            wait_settled: true,
        }],
    );

    assert_eq!(report["passed"], true);
    assert_eq!(report["turns_completed"], 1);
    let out_tr = report["output_transcripts"][0].as_str().unwrap_or("");
    let slots: &[(&str, &[&str])] = &[
        ("agree", &["agree", "agreed", "sounds good"]),
        (
            "schedule",
            &["schedule", "timeline", "plan", "proceed", "move forward"],
        ),
    ];
    if let Err(missing) = verify_semantic_slots(out_tr, slots) {
        panic!("delayed start sentence incomplete '{out_tr}'; missing: {missing:?}");
    }
    assert_eq!(
        evaluate_script_purity(out_tr, TargetScript::LatinEnglish).cjk_chars,
        0
    );
    assert_turn_audio_valid(tmp.path(), 1, 700);
}

/// [TC-MTG-INT-07] [Late Release 3s Trailing Silence No Hallucination]
#[cfg(unix)]
#[test]
#[ignore = "requires live GEMINI_API_KEY (.env or env) and network access"]
fn mtg_int_07_late_release_3s_trailing_silence_no_hallucination() {
    let env_file = require_live_gemini_credentials();
    let tmp = TempDirGuard::new("mtg_int_07");

    let args = build_ptt_live_args(
        &["15_zh_trailing_3s_silence_late_release.wav"],
        Some("zh-CN"),
        "en",
        None,
        Some(tmp.path()),
        Some(1),
        env_file.as_deref(),
    );

    let (report, _) = run_ptt_script_live(
        &args,
        &[PttAction::HoldTurn {
            hold_ms: 6000,
            wait_settled: true,
        }],
    );

    assert_eq!(report["passed"], true);
    assert_eq!(report["turns_completed"], 1);
    let out_tr = report["output_transcripts"][0].as_str().unwrap_or("");
    let slots: &[(&str, &[&str])] = &[
        (
            "today_wrap",
            &[
                "today",
                "conclusion",
                "wrap",
                "that's",
                "stop here",
                "for now",
            ],
        ),
        (
            "thanks",
            &["thank", "thanks", "hard work", "everyone", "all"],
        ),
    ];
    if let Err(missing) = verify_semantic_slots(out_tr, slots) {
        panic!("late release wrap-up incomplete '{out_tr}'; missing: {missing:?}");
    }
    let lower = out_tr.to_ascii_lowercase();
    for bad in ["subscribe", "watching", "like and", "bye bye bye"] {
        assert!(
            !lower.contains(bad),
            "trailing silence triggered hallucination '{bad}' in '{out_tr}'"
        );
    }
    assert_eq!(
        evaluate_script_purity(out_tr, TargetScript::LatinEnglish).cjk_chars,
        0
    );
    let q = analyze_downlink_wav(&tmp.join("turn_1_out_24k.wav"));
    assert_eq!(q.sample_rate, 24_000);
    assert!(q.active_ms >= 700 && q.active_rms >= 0.015);
    assert!(q.trailing_200ms_rms < 0.03);
}

/// [TC-MTG-INT-08] [MTG-DOM-05] [Tight Tail Release Inverted Word Order]
#[cfg(unix)]
#[test]
#[ignore = "requires live GEMINI_API_KEY (.env or env) and network access"]
fn mtg_int_08_tight_tail_release_inverted_word_order_complete() {
    let env_file = require_live_gemini_credentials();
    let tmp = TempDirGuard::new("mtg_int_08");

    let args = build_ptt_live_args(
        &["16_zh_tight_tail_release_inverted.wav"],
        Some("zh-CN"),
        "en",
        None,
        Some(tmp.path()),
        Some(1),
        env_file.as_deref(),
    );

    // Fixture duration is 5250 ms; release right at 5300 ms to test tight tail flush.
    let (report, _) = run_ptt_script_live(
        &args,
        &[PttAction::HoldTurn {
            hold_ms: 5300,
            wait_settled: true,
        }],
    );

    assert_eq!(report["passed"], true);
    assert_eq!(report["turns_completed"], 1);
    let out_tr = report["output_transcripts"][0].as_str().unwrap_or("");
    let slots: &[(&str, &[&str])] = &[
        (
            "customer_ticket",
            &["customer", "client", "ticket", "yesterday"],
        ),
        (
            "login_timeout",
            &["login", "log in", "sign in", "timeout", "time out"],
        ),
        (
            "tail_priority_fix",
            &[
                "fix",
                "resolve",
                "address",
                "prioritize",
                "priority",
                "first",
            ],
        ),
    ];
    if let Err(missing) = verify_semantic_slots(out_tr, slots) {
        panic!("tight tail release dropped inverted clause '{out_tr}'; missing: {missing:?}");
    }
    let q = analyze_downlink_wav(&tmp.join("turn_1_out_24k.wav"));
    assert_eq!(q.sample_rate, 24_000);
    assert!(q.active_ms >= 1500 && q.active_rms >= 0.015);
    assert!(q.trailing_200ms_rms < 0.03);
}

/// [TC-MTG-INT-09] [Toggle Mode Long Monologue Report]
#[cfg(unix)]
#[test]
#[ignore = "requires live GEMINI_API_KEY (.env or env) and network access"]
fn mtg_int_09_toggle_mode_long_monologue_report_complete() {
    let env_file = require_live_gemini_credentials();
    let tmp = TempDirGuard::new("mtg_int_09");

    let args = build_ptt_live_args(
        &["17_zh_long_monologue_report.wav"],
        Some("zh-CN"),
        "en",
        Some("toggle"),
        Some(tmp.path()),
        Some(1),
        env_file.as_deref(),
    );

    // ~37.3 s structured monologue.
    let (report, _) = run_ptt_script_live(
        &args,
        &[PttAction::HoldTurn {
            hold_ms: 37_800,
            wait_settled: true,
        }],
    );

    assert_eq!(report["passed"], true);
    assert_eq!(report["turns_completed"], 1);
    let out_tr = report["output_transcripts"][0].as_str().unwrap_or("");
    let slots: &[(&str, &[&str])] = &[
        (
            "sec1_gateway",
            &["gateway", "performance", "latency", "120"],
        ),
        (
            "sec2_security",
            &["security", "audit", "permission", "vulnerabilit"],
        ),
        (
            "sec3_rollback",
            &["rollback", "roll back", "revert", "alert"],
        ),
        (
            "sec4_launch",
            &["monday", "north america", "launch", "release", "rollout"],
        ),
    ];
    if let Err(missing) = verify_semantic_slots(out_tr, slots) {
        panic!("long monologue truncated '{out_tr}'; missing: {missing:?}");
    }
    let purity = evaluate_script_purity(out_tr, TargetScript::LatinEnglish);
    assert_eq!(purity.cjk_chars, 0);
    assert!(purity.purity_ratio >= 0.95);
    assert_turn_audio_valid(tmp.path(), 1, 12_000);
}

// ============================================================================
// Dimension 2: Meeting Micro-Utterances & Turn-Taking (MTG-MIC-01 .. 06)
// ============================================================================

/// [TC-MTG-MIC-01] [Rapid Short Confirmations Series]
#[cfg(unix)]
#[test]
#[ignore = "requires live GEMINI_API_KEY (.env or env) and network access"]
fn mtg_mic_01_rapid_short_confirmations_no_discard_or_misdetect() {
    let env_file = require_live_gemini_credentials();
    let tmp = TempDirGuard::new("mtg_mic_01");

    let args = build_ptt_live_args(
        &[
            "02_zh_short_confirm_hao.wav",
            "18_zh_short_confirm_mingbai.wav",
            "19_zh_short_confirm_duide.wav",
        ],
        Some("zh-CN"),
        "en",
        None,
        Some(tmp.path()),
        Some(3),
        env_file.as_deref(),
    );

    let (report, _) = run_ptt_script_live(
        &args,
        &[
            PttAction::HoldTurn {
                hold_ms: 650,
                wait_settled: true,
            },
            PttAction::SleepMs(900),
            PttAction::HoldTurn {
                hold_ms: 1450,
                wait_settled: true,
            },
            PttAction::SleepMs(900),
            PttAction::HoldTurn {
                hold_ms: 700,
                wait_settled: true,
            },
        ],
    );

    assert_eq!(report["passed"], true);
    assert_eq!(report["turns_completed"], 3);
    let out_arr = report["output_transcripts"].as_array().unwrap();
    assert_eq!(out_arr.len(), 3);

    let confirm_words = &[
        "ok",
        "okay",
        "sure",
        "alright",
        "all right",
        "good",
        "yes",
        "got it",
        "understood",
        "no problem",
        "right",
        "correct",
        "that's right",
        "fine",
    ];
    for (idx, item) in out_arr.iter().enumerate() {
        let out_t = item.as_str().unwrap_or("");
        assert!(
            verify_semantic_slots(out_t, &[("confirm", confirm_words)]).is_ok(),
            "short confirmation turn {} unexpected '{out_t}'",
            idx + 1
        );
        let purity = evaluate_script_purity(out_t, TargetScript::LatinEnglish);
        assert_eq!(purity.cjk_chars, 0);
        assert_eq!(purity.hangul_chars, 0);
        assert_turn_audio_valid(tmp.path(), idx + 1, 160);
    }
}

/// [TC-MTG-MIC-02] [Polite Meeting Interrupt Low Latency]
#[test]
#[ignore = "requires live GEMINI_API_KEY (.env or env) and network access"]
fn mtg_mic_02_polite_interrupt_low_latency_and_intent() {
    let env_file = require_live_gemini_credentials();
    let tmp = TempDirGuard::new("mtg_mic_02");
    let wav_out = tmp.join("out_20.wav");

    let report = run_p0_1_live(
        "20_zh_polite_interrupt.wav",
        "en",
        &wav_out,
        env_file.as_deref(),
    );
    assert_eq!(report["passed"], true);

    let m = &report["modes"][1];
    let out_tr = m["output_transcript"].as_str().unwrap_or("");
    let latency_ms = m["first_audio_latency_ms"].as_u64().unwrap_or(u64::MAX);
    assert!(
        latency_ms <= 6000,
        "interrupt latency too high: {latency_ms}ms"
    );

    let slots: &[(&str, &[&str])] = &[
        (
            "interrupt",
            &["interrupt", "sorry", "excuse", "pardon", "cut in"],
        ),
        ("add", &["add", "point", "mention", "comment", "supplement"]),
    ];
    if let Err(missing) = verify_semantic_slots(out_tr, slots) {
        panic!("polite interrupt incomplete '{out_tr}'; missing: {missing:?}");
    }
    let q = analyze_downlink_wav(&wav_out);
    assert_eq!(q.sample_rate, 24_000);
    assert!(q.active_ms >= 600 && q.active_rms >= 0.015);
}

/// [TC-MTG-MIC-03] [Six-Turn Alternating Q&A Cadence]
#[cfg(unix)]
#[test]
#[ignore = "requires live GEMINI_API_KEY (.env or env) and network access"]
fn mtg_mic_03_qa_six_turn_alternating_cadence_isolated() {
    let env_file = require_live_gemini_credentials();
    let tmp = TempDirGuard::new("mtg_mic_03");

    let args = build_ptt_live_args(
        &[
            "20_zh_polite_interrupt.wav",
            "18_zh_short_confirm_mingbai.wav",
            "08_zh_48khz_mic_capture.wav",
            "19_zh_short_confirm_duide.wav",
            "10_zh_stereo_inverted_phase.wav",
            "02_zh_short_confirm_hao.wav",
        ],
        Some("zh-CN"),
        "en",
        None,
        Some(tmp.path()),
        Some(6),
        env_file.as_deref(),
    );

    let (report, _) = run_ptt_script_live(
        &args,
        &[
            PttAction::HoldTurn {
                hold_ms: 2350,
                wait_settled: true,
            },
            PttAction::SleepMs(1500),
            PttAction::HoldTurn {
                hold_ms: 1450,
                wait_settled: true,
            },
            PttAction::SleepMs(2000),
            PttAction::HoldTurn {
                hold_ms: 1950,
                wait_settled: true,
            },
            PttAction::SleepMs(1200),
            PttAction::HoldTurn {
                hold_ms: 700,
                wait_settled: true,
            },
            PttAction::SleepMs(1500),
            PttAction::HoldTurn {
                hold_ms: 1700,
                wait_settled: true,
            },
            PttAction::SleepMs(1000),
            PttAction::HoldTurn {
                hold_ms: 650,
                wait_settled: true,
            },
        ],
    );

    assert_eq!(report["passed"], true);
    assert_eq!(report["turns_completed"], 6);
    let out_arr = report["output_transcripts"].as_array().unwrap();
    assert_eq!(out_arr.len(), 6);
    for (idx, item) in out_arr.iter().enumerate() {
        let out_t = item.as_str().unwrap_or("");
        assert!(!out_t.trim().is_empty(), "Q&A turn {} empty", idx + 1);
        assert_eq!(
            evaluate_script_purity(out_t, TargetScript::LatinEnglish).cjk_chars,
            0
        );
        assert_turn_audio_valid(tmp.path(), idx + 1, 160);
    }
}

/// [TC-MTG-MIC-04] [Disfluency Filler And Self-Correction]
#[test]
#[ignore = "requires live GEMINI_API_KEY (.env or env) and network access"]
fn mtg_mic_04_filler_and_self_correction_outputs_final_decision() {
    let env_file = require_live_gemini_credentials();
    let tmp = TempDirGuard::new("mtg_mic_04");
    let wav_out = tmp.join("out_21.wav");

    let report = run_p0_1_live(
        "21_zh_filler_self_correction.wav",
        "en",
        &wav_out,
        env_file.as_deref(),
    );
    assert_eq!(report["passed"], true);

    let out_tr = report["modes"][1]["output_transcript"]
        .as_str()
        .unwrap_or("");
    let slots: &[(&str, &[&str])] = &[
        (
            "launch",
            &[
                "launch", "release", "go-live", "go live", "time", "schedule",
            ],
        ),
        ("final_thursday", &["thursday"]),
        ("final_3pm", &["3", "three"]),
    ];
    if let Err(missing) = verify_semantic_slots(out_tr, slots) {
        panic!("self-correction decision incomplete '{out_tr}'; missing: {missing:?}");
    }
    assert_eq!(
        evaluate_script_purity(out_tr, TargetScript::LatinEnglish).cjk_chars,
        0
    );
    assert!(analyze_downlink_wav(&wav_out).active_ms >= 1000);
}

/// [TC-MTG-MIC-05] [Negation And Polarity Preservation]
#[test]
#[ignore = "requires live GEMINI_API_KEY (.env or env) and network access"]
fn mtg_mic_05_negation_and_nuance_preserves_polarity() {
    let env_file = require_live_gemini_credentials();
    let tmp = TempDirGuard::new("mtg_mic_05");
    let wav_out = tmp.join("out_22.wav");

    let report = run_p0_1_live(
        "22_zh_negation_nuance.wav",
        "en",
        &wav_out,
        env_file.as_deref(),
    );
    assert_eq!(report["passed"], true);

    let out_tr = report["modes"][1]["output_transcript"]
        .as_str()
        .unwrap_or("");
    let slots: &[(&str, &[&str])] = &[
        ("negation", &["not", "don't", "do not", "isn't", "aren't"]),
        (
            "oppose_launch",
            &["against", "oppose", "opposed", "launch", "release"],
        ),
        ("five_percent", &["5%", "five percent", "5 percent"]),
    ];
    if let Err(missing) = verify_semantic_slots(out_tr, slots) {
        panic!("negation nuance inverted or incomplete '{out_tr}'; missing: {missing:?}");
    }
    assert!(analyze_downlink_wav(&wav_out).active_ms >= 1200);
}

/// [TC-MTG-MIC-06] [Fast-Pace Speaking Summary]
#[test]
#[ignore = "requires live GEMINI_API_KEY (.env or env) and network access"]
fn mtg_mic_06_fast_pace_summary_complete_without_tail_drop() {
    let env_file = require_live_gemini_credentials();
    let tmp = TempDirGuard::new("mtg_mic_06");
    let wav_out = tmp.join("out_23.wav");

    let report = run_p0_1_live(
        "23_zh_fast_pace_summary.wav",
        "en",
        &wav_out,
        env_file.as_deref(),
    );
    assert_eq!(report["passed"], true);

    let out_tr = report["modes"][1]["output_transcript"]
        .as_str()
        .unwrap_or("");
    let slots: &[(&str, &[&str])] = &[
        ("backend", &["backend", "back-end", "back end"]),
        (
            "timeout",
            &["timeout", "time out", "bug", "issue", "defect"],
        ),
        ("frontend", &["frontend", "front-end", "front end"]),
        (
            "tail_release",
            &["3", "three", "release", "launch", "rollout"],
        ),
    ];
    if let Err(missing) = verify_semantic_slots(out_tr, slots) {
        panic!("fast-pace summary dropped clause '{out_tr}'; missing: {missing:?}");
    }
    assert!(analyze_downlink_wav(&wav_out).active_ms >= 1500);
}

// ============================================================================
// Dimension 3: Domain Content & Information Fidelity (MTG-DOM-01 .. 04)
// ============================================================================

/// [TC-MTG-DOM-01] [Numbers Currency Percent And Date/Time Fidelity]
#[test]
#[ignore = "requires live GEMINI_API_KEY (.env or env) and network access"]
fn mtg_dom_01_numbers_currency_percent_and_datetime_accurate() {
    let env_file = require_live_gemini_credentials();
    let tmp = TempDirGuard::new("mtg_dom_01");
    let wav_out = tmp.join("out_24.wav");

    let report = run_p0_1_live(
        "24_zh_numbers_currency_time.wav",
        "en",
        &wav_out,
        env_file.as_deref(),
    );
    assert_eq!(report["passed"], true);

    let out_tr = report["modes"][1]["output_transcript"]
        .as_str()
        .unwrap_or("");
    let slots: &[(&str, &[&str])] = &[
        ("q3", &["q3", "third quarter", "3rd quarter"]),
        ("pct_12_5", &["12.5", "twelve point five"]),
        ("usd_3_8m", &["3.8", "3,800", "three point eight"]),
        (
            "oct_15",
            &["october 15", "oct 15", "october fifteenth", "15th"],
        ),
        ("time_230", &["2:30", "two thirty", "half past two"]),
    ];
    if let Err(missing) = verify_semantic_slots(out_tr, slots) {
        panic!("numbers/date fidelity failed '{out_tr}'; missing: {missing:?}");
    }
    assert!(analyze_downlink_wav(&wav_out).active_ms >= 2000);
}

/// [TC-MTG-DOM-02] [Proper Nouns People And Project Codename]
#[test]
#[ignore = "requires live GEMINI_API_KEY (.env or env) and network access"]
fn mtg_dom_02_proper_nouns_names_and_projects_preserved() {
    let env_file = require_live_gemini_credentials();
    let tmp = TempDirGuard::new("mtg_dom_02");
    let wav_out = tmp.join("out_25.wav");

    let report = run_p0_1_live(
        "25_zh_proper_nouns_project.wav",
        "en",
        &wav_out,
        env_file.as_deref(),
    );
    assert_eq!(report["passed"], true);

    let out_tr = report["modes"][1]["output_transcript"]
        .as_str()
        .unwrap_or("");
    let slots: &[(&str, &[&str])] = &[
        ("alex", &["alex"]),
        ("apollo", &["apollo"]),
        ("aws", &["aws"]),
        ("tokyo", &["tokyo"]),
    ];
    if let Err(missing) = verify_semantic_slots(out_tr, slots) {
        panic!("proper nouns lost '{out_tr}'; missing: {missing:?}");
    }
    assert_eq!(
        evaluate_script_purity(out_tr, TargetScript::LatinEnglish).cjk_chars,
        0
    );
    assert!(analyze_downlink_wav(&wav_out).active_ms >= 1500);
}

/// [TC-MTG-DOM-03] [High-Density Technical Code-Mix]
#[test]
#[ignore = "requires live GEMINI_API_KEY (.env or env) and network access"]
fn mtg_dom_03_dense_tech_codemix_preserves_acronyms_zero_cjk() {
    let env_file = require_live_gemini_credentials();
    let tmp = TempDirGuard::new("mtg_dom_03");
    let wav_out = tmp.join("out_26.wav");

    let report = run_p0_1_live(
        "26_zh_dense_tech_codemix.wav",
        "en",
        &wav_out,
        env_file.as_deref(),
    );
    assert_eq!(report["passed"], true);

    let out_tr = report["modes"][1]["output_transcript"]
        .as_str()
        .unwrap_or("");
    let slots: &[(&str, &[&str])] = &[
        ("k8s", &["k8s", "kubernetes"]),
        ("pod_oom", &["pod", "oom"]),
        ("jira", &["jira", "ticket"]),
        ("pr_main", &["pr", "pull request", "main"]),
        ("regression", &["regression"]),
    ];
    if let Err(missing) = verify_semantic_slots(out_tr, slots) {
        panic!("dense code-mix incomplete '{out_tr}'; missing: {missing:?}");
    }
    let purity = evaluate_script_purity(out_tr, TargetScript::LatinEnglish);
    assert_eq!(purity.cjk_chars, 0);
    assert!(purity.purity_ratio >= 0.95);
    assert!(analyze_downlink_wav(&wav_out).active_ms >= 1800);
}

/// [TC-MTG-DOM-04] [Numbered Three Action Items All Preserved]
#[test]
#[ignore = "requires live GEMINI_API_KEY (.env or env) and network access"]
fn mtg_dom_04_numbered_three_action_items_all_preserved() {
    let env_file = require_live_gemini_credentials();
    let tmp = TempDirGuard::new("mtg_dom_04");
    let wav_out = tmp.join("out_27.wav");

    let report = run_p0_1_live(
        "27_zh_numbered_action_items.wav",
        "en",
        &wav_out,
        env_file.as_deref(),
    );
    assert_eq!(report["passed"], true);

    let out_tr = report["modes"][1]["output_transcript"]
        .as_str()
        .unwrap_or("");
    let slots: &[(&str, &[&str])] = &[
        ("item1_stress", &["stress", "load", "report"]),
        (
            "item2_monitor",
            &["monitor", "monitoring", "alert", "alerts", "alarm"],
        ),
        ("item3_friday", &["friday"]),
        (
            "item3_email_customer",
            &["email", "mail", "customer", "client"],
        ),
    ];
    if let Err(missing) = verify_semantic_slots(out_tr, slots) {
        panic!("action items list dropped item '{out_tr}'; missing: {missing:?}");
    }
    assert!(analyze_downlink_wav(&wav_out).active_ms >= 2200);
}

// ============================================================================
// Dimension 4: Multilingual, Language Switch & Accents (MTG-LNG-01 .. 06)
// ============================================================================

/// [TC-MTG-LNG-01] [Full English Meeting Sentence To Chinese]
#[test]
#[ignore = "requires live GEMINI_API_KEY (.env or env) and network access"]
fn mtg_lng_01_full_english_meeting_sentence_to_chinese_accurate() {
    let env_file = require_live_gemini_credentials();
    let tmp = TempDirGuard::new("mtg_lng_01");
    let wav_out = tmp.join("out_28.wav");

    let report = run_p0_1_live(
        "28_en_full_meeting_to_zh.wav",
        "zh-CN",
        &wav_out,
        env_file.as_deref(),
    );
    assert_eq!(report["passed"], true);

    let out_tr = report["modes"][1]["output_transcript"]
        .as_str()
        .unwrap_or("");
    let slots: &[(&str, &[&str])] = &[
        ("thursday", &["周四", "星期四", "礼拜四"]),
        ("security", &["安全"]),
        ("monday", &["周一", "星期一", "礼拜一"]),
    ];
    if let Err(missing) = verify_semantic_slots(out_tr, slots) {
        panic!("EN->ZH full sentence incomplete '{out_tr}'; missing: {missing:?}");
    }
    let purity = evaluate_script_purity(out_tr, TargetScript::ChineseCjk);
    assert!(
        purity.target_chars >= 10 && purity.purity_ratio >= 0.70,
        "expected primarily Chinese output, got '{out_tr}' (ratio={:.2})",
        purity.purity_ratio
    );
    assert!(analyze_downlink_wav(&wav_out).active_ms >= 1500);
}

/// [TC-MTG-LNG-02] [Dynamic Mid-Session Target Language Switch EN -> JA]
#[cfg(unix)]
#[test]
#[ignore = "requires live GEMINI_API_KEY (.env or env) and network access"]
fn mtg_lng_02_dynamic_mid_session_target_language_switch_en_to_ja() {
    let env_file = require_live_gemini_credentials();
    let tmp = TempDirGuard::new("mtg_lng_02");

    let args = build_ptt_live_args(
        &[
            "01_zh_meeting_release.wav",
            "10_zh_stereo_inverted_phase.wav",
        ],
        Some("zh-CN"),
        "en",
        None,
        Some(tmp.path()),
        Some(2),
        env_file.as_deref(),
    );

    // lang_cycle in ptt.rs cycles "en" -> "ja" on SIGALRM.
    let (report, _) = run_ptt_script_live(
        &args,
        &[
            PttAction::HoldTurn {
                hold_ms: 3350,
                wait_settled: true,
            },
            PttAction::CycleLanguage,
            PttAction::HoldTurn {
                hold_ms: 1700,
                wait_settled: true,
            },
        ],
    );

    assert_eq!(report["passed"], true);
    assert_eq!(report["turns_completed"], 2);
    let out_arr = report["output_transcripts"].as_array().unwrap();
    assert_eq!(out_arr.len(), 2);

    // Turn 1: English
    let out_en = out_arr[0].as_str().unwrap_or("");
    let purity_en = evaluate_script_purity(out_en, TargetScript::LatinEnglish);
    assert!(purity_en.purity_ratio >= 0.90 && purity_en.cjk_chars == 0);

    // Turn 2: Japanese after live language switch
    let out_ja = out_arr[1].as_str().unwrap_or("");
    let purity_ja = evaluate_script_purity(out_ja, TargetScript::Japanese);
    assert!(
        purity_ja.kana_chars >= 1 && purity_ja.purity_ratio >= 0.70,
        "expected Japanese output after language switch, got '{out_ja}'"
    );
    assert_turn_audio_valid(tmp.path(), 1, 800);
    assert_turn_audio_valid(tmp.path(), 2, 450);
}

/// [TC-MTG-LNG-03] [Alternating Translate And Target-Language Echo]
#[cfg(unix)]
#[test]
#[ignore = "requires live GEMINI_API_KEY (.env or env) and network access"]
fn mtg_lng_03_mixed_translate_and_echo_alternating_turns() {
    let env_file = require_live_gemini_credentials();
    let tmp = TempDirGuard::new("mtg_lng_03");

    let args = build_ptt_live_args(
        &[
            "01_zh_meeting_release.wav",
            "05_en_echo_target_lang.wav",
            "10_zh_stereo_inverted_phase.wav",
        ],
        None,
        "en",
        None,
        Some(tmp.path()),
        Some(3),
        env_file.as_deref(),
    );

    let (report, _) = run_ptt_script_live(
        &args,
        &[
            PttAction::HoldTurn {
                hold_ms: 3350,
                wait_settled: true,
            },
            PttAction::SleepMs(800),
            PttAction::HoldTurn {
                hold_ms: 2700,
                wait_settled: true,
            },
            PttAction::SleepMs(800),
            PttAction::HoldTurn {
                hold_ms: 1700,
                wait_settled: true,
            },
        ],
    );

    assert_eq!(report["passed"], true);
    assert_eq!(report["turns_completed"], 3);
    let out_arr = report["output_transcripts"].as_array().unwrap();
    assert_eq!(out_arr.len(), 3);
    assert!(verify_semantic_slots(
        out_arr[0].as_str().unwrap_or(""),
        &[("friday", &["friday"])]
    )
    .is_ok());
    assert!(verify_semantic_slots(
        out_arr[1].as_str().unwrap_or(""),
        &[("release", &["release", "launch"])]
    )
    .is_ok());
    assert!(
        verify_semantic_slots(out_arr[2].as_str().unwrap_or(""), &[("agree", &["agree"])]).is_ok()
    );
    for i in 1..=3 {
        assert_turn_audio_valid(tmp.path(), i, 500);
    }
}

/// [TC-MTG-LNG-04] [Multilingual Auto-Detect FR DE ES To EN]
#[test]
#[ignore = "requires live GEMINI_API_KEY (.env or env) and network access"]
fn mtg_lng_04_multilingual_auto_detect_fr_de_es_to_en() {
    let env_file = require_live_gemini_credentials();
    let tmp = TempDirGuard::new("mtg_lng_04");

    let cases: &[(&str, &[SlotSpec<'_>])] = &[
        (
            "29_fr_meeting_update.wav",
            &[("budget", &["budget"]), ("friday", &["friday"])],
        ),
        (
            "30_de_meeting_update.wav",
            &[
                ("meeting", &["meeting", "meet"]),
                ("tomorrow", &["tomorrow"]),
                ("ten", &["10", "ten"]),
            ],
        ),
        (
            "31_es_meeting_update.wav",
            &[
                ("launch_plan", &["plan", "launch", "release"]),
                ("today", &["today"]),
            ],
        ),
    ];

    for (idx, &(fixture, slots)) in cases.iter().enumerate() {
        let wav_out = tmp.join(format!("out_eu_{idx}.wav"));
        let rep = run_p0_1_live(fixture, "en", &wav_out, env_file.as_deref());
        assert_eq!(rep["passed"], true, "{fixture} failed: {rep}");
        let out_tr = rep["modes"][1]["output_transcript"].as_str().unwrap_or("");
        if let Err(missing) = verify_semantic_slots(out_tr, slots) {
            panic!("{fixture} translation inaccurate '{out_tr}'; missing: {missing:?}");
        }
        assert!(analyze_downlink_wav(&wav_out).active_ms >= 700);
    }
}

/// [TC-MTG-LNG-05] [Indian English Accent To Chinese]
#[test]
#[ignore = "requires live GEMINI_API_KEY (.env or env) and network access"]
fn mtg_lng_05_indian_english_accent_to_chinese_accurate() {
    let env_file = require_live_gemini_credentials();
    let tmp = TempDirGuard::new("mtg_lng_05");
    let wav_out = tmp.join("out_32.wav");

    let report = run_p0_1_live(
        "32_en_in_accent_meeting.wav",
        "zh-CN",
        &wav_out,
        env_file.as_deref(),
    );
    assert_eq!(report["passed"], true);

    let out_tr = report["modes"][1]["output_transcript"]
        .as_str()
        .unwrap_or("");
    let slots: &[(&str, &[&str])] = &[
        ("deploy_fix", &["部署", "发布", "修复", "补丁", "热修"]),
        ("latency", &["延迟", "时延", "指标", "数据"]),
    ];
    if let Err(missing) = verify_semantic_slots(out_tr, slots) {
        panic!("en-IN -> zh-CN incomplete '{out_tr}'; missing: {missing:?}");
    }
    assert!(evaluate_script_purity(out_tr, TargetScript::ChineseCjk).target_chars >= 6);
    assert!(analyze_downlink_wav(&wav_out).active_ms >= 1000);
}

/// [TC-MTG-LNG-06] [Taiwan Mandarin And Cantonese To EN]
#[test]
#[ignore = "requires live GEMINI_API_KEY (.env or env) and network access"]
fn mtg_lng_06_taiwan_mandarin_and_cantonese_to_en() {
    let env_file = require_live_gemini_credentials();
    let tmp = TempDirGuard::new("mtg_lng_06");

    let wav_tw = tmp.join("out_33_tw.wav");
    let rep_tw = run_p0_1_live(
        "33_zh_tw_meeting_brief.wav",
        "en",
        &wav_tw,
        env_file.as_deref(),
    );
    assert_eq!(rep_tw["passed"], true);
    let out_tw = rep_tw["modes"][1]["output_transcript"]
        .as_str()
        .unwrap_or("");
    if let Err(missing) = verify_semantic_slots(
        out_tw,
        &[
            (
                "project_brief",
                &["project", "presentation", "slides", "deck", "progress"],
            ),
            ("tomorrow", &["tomorrow"]),
            (
                "confirm_client",
                &["confirm", "check", "client", "customer"],
            ),
        ],
    ) {
        panic!("zh-TW -> EN inaccurate '{out_tw}'; missing: {missing:?}");
    }
    assert!(analyze_downlink_wav(&wav_tw).active_ms >= 900);

    let wav_yue = tmp.join("out_34_yue.wav");
    let rep_yue = run_p0_1_live(
        "34_yue_cantonese_meeting.wav",
        "en",
        &wav_yue,
        env_file.as_deref(),
    );
    assert_eq!(rep_yue["passed"], true);
    let out_yue = rep_yue["modes"][1]["output_transcript"]
        .as_str()
        .unwrap_or("");
    if let Err(missing) = verify_semantic_slots(
        out_yue,
        &[
            ("tomorrow", &["tomorrow"]),
            ("ten", &["10", "ten"]),
            ("meeting", &["meeting", "meet", "follow up", "follow-up"]),
        ],
    ) {
        panic!("Cantonese -> EN inaccurate '{out_yue}'; missing: {missing:?}");
    }
    assert!(analyze_downlink_wav(&wav_yue).active_ms >= 900);
}

// ============================================================================
// Dimension 5: Acoustic Environment & Hardware Perturbations (MTG-ACO-01 .. 07)
// ============================================================================

/// [TC-MTG-ACO-01] [Mechanical Keyboard Typing Overlay]
#[test]
#[ignore = "requires live GEMINI_API_KEY (.env or env) and network access"]
fn mtg_aco_01_keyboard_typing_overlay_preserves_speech_translation() {
    let env_file = require_live_gemini_credentials();
    let tmp = TempDirGuard::new("mtg_aco_01");
    let wav_out = tmp.join("out_35.wav");

    let report = run_p0_1_live(
        "35_zh_keyboard_typing_overlay.wav",
        "en",
        &wav_out,
        env_file.as_deref(),
    );
    assert_eq!(report["passed"], true);

    let out_tr = report["modes"][1]["output_transcript"]
        .as_str()
        .unwrap_or("");
    let slots: &[(&str, &[&str])] = &[
        (
            "doc_link",
            &[
                "doc",
                "document",
                "documentation",
                "link",
                "api",
                "interface",
            ],
        ),
        ("chat", &["chat", "chatbox", "box", "message"]),
    ];
    if let Err(missing) = verify_semantic_slots(out_tr, slots) {
        panic!("keyboard overlay degraded translation '{out_tr}'; missing: {missing:?}");
    }
    assert!(analyze_downlink_wav(&wav_out).active_ms >= 1000);
}

/// [TC-MTG-ACO-02] [Negative Keyclicks Zero Billing Live]
#[cfg(unix)]
#[test]
#[ignore = "requires live GEMINI_API_KEY (.env or env) and network access"]
fn mtg_aco_02_negative_keyclicks_and_quiet_tap_zero_billing_live() {
    let env_file = require_live_gemini_credentials();

    let args = build_ptt_live_args(
        &[
            "12_edge_keyclick_and_quiet_tap.wav",
            "39_edge_multi_keyclicks_no_speech.wav",
        ],
        Some("zh-CN"),
        "en",
        None,
        None,
        None,
        env_file.as_deref(),
    );

    let (report, _) = run_ptt_script_live(
        &args,
        &[
            PttAction::HoldExpectDiscard { hold_ms: 450 },
            PttAction::SleepMs(500),
            PttAction::HoldExpectDiscard { hold_ms: 1250 },
            PttAction::Quit,
        ],
    );

    assert_eq!(report["turns_completed"], 0);
    assert_eq!(report["prompt_audio_tokens"], 0);
    assert_eq!(report["response_audio_tokens"], 0);
    assert!(
        report["estimated_audio_cost_usd"].as_f64().unwrap_or(1.0) <= 0.000_001,
        "negative fixtures must incur zero billing: {report}"
    );
}

/// [TC-MTG-ACO-03] [Low-Gain Far-Field Voice]
#[cfg(unix)]
#[test]
#[ignore = "requires live GEMINI_API_KEY (.env or env) and network access"]
fn mtg_aco_03_low_gain_far_field_voice_confirms_and_translates() {
    let env_file = require_live_gemini_credentials();
    let tmp = TempDirGuard::new("mtg_aco_03");

    let args = build_ptt_live_args(
        &["36_zh_low_gain_far_field.wav"],
        Some("zh-CN"),
        "en",
        None,
        Some(tmp.path()),
        Some(1),
        env_file.as_deref(),
    );

    let (report, _) = run_ptt_script_live(
        &args,
        &[PttAction::HoldTurn {
            hold_ms: 2500,
            wait_settled: true,
        }],
    );

    assert_eq!(report["passed"], true);
    assert_eq!(report["turns_completed"], 1);
    let out_tr = report["output_transcripts"][0].as_str().unwrap_or("");
    if let Err(missing) = verify_semantic_slots(
        out_tr,
        &[
            ("hear", &["hear", "listen"]),
            ("clearly", &["clear", "clearly"]),
        ],
    ) {
        panic!("low-gain far-field translation failed '{out_tr}'; missing: {missing:?}");
    }
    assert_turn_audio_valid(tmp.path(), 1, 500);
}

/// [TC-MTG-ACO-04] [Near-Field Clipped Loud Speech]
#[cfg(unix)]
#[test]
#[ignore = "requires live GEMINI_API_KEY (.env or env) and network access"]
fn mtg_aco_04_near_field_hot_clipping_survives_and_translates() {
    let env_file = require_live_gemini_credentials();
    let tmp = TempDirGuard::new("mtg_aco_04");

    let args = build_ptt_live_args(
        &["37_zh_near_field_hot_clipping.wav"],
        Some("zh-CN"),
        "en",
        None,
        Some(tmp.path()),
        Some(1),
        env_file.as_deref(),
    );

    let (report, _) = run_ptt_script_live(
        &args,
        &[PttAction::HoldTurn {
            hold_ms: 2750,
            wait_settled: true,
        }],
    );

    assert_eq!(report["passed"], true);
    assert_eq!(report["turns_completed"], 1);
    let out_tr = report["output_transcripts"][0].as_str().unwrap_or("");
    if let Err(missing) = verify_semantic_slots(
        out_tr,
        &[
            (
                "incident",
                &[
                    "issue",
                    "outage",
                    "incident",
                    "failure",
                    "fault",
                    "problem",
                    "production",
                    "online",
                ],
            ),
            ("rollback", &["rollback", "roll back", "revert"]),
        ],
    ) {
        panic!("near-field clipped speech failed '{out_tr}'; missing: {missing:?}");
    }
    assert_turn_audio_valid(tmp.path(), 1, 500);
}

/// [TC-MTG-ACO-05] [Steady HVAC Background Noise]
#[cfg(unix)]
#[test]
#[ignore = "requires live GEMINI_API_KEY (.env or env) and network access"]
fn mtg_aco_05_steady_hvac_background_noise_speech_translates() {
    let env_file = require_live_gemini_credentials();
    let tmp = TempDirGuard::new("mtg_aco_05");

    let args = build_ptt_live_args(
        &["38_zh_steady_ac_hvac_noise.wav"],
        Some("zh-CN"),
        "en",
        None,
        Some(tmp.path()),
        Some(1),
        env_file.as_deref(),
    );

    let (report, _) = run_ptt_script_live(
        &args,
        &[PttAction::HoldTurn {
            hold_ms: 4300,
            wait_settled: true,
        }],
    );

    assert_eq!(report["passed"], true);
    assert_eq!(report["turns_completed"], 1);
    let out_tr = report["output_transcripts"][0].as_str().unwrap_or("");
    if let Err(missing) = verify_semantic_slots(
        out_tr,
        &[
            (
                "backend_scale",
                &[
                    "backend",
                    "back-end",
                    "scaling",
                    "scale",
                    "capacity",
                    "expansion",
                ],
            ),
            ("stable_load", &["stable", "steady", "smooth", "load"]),
        ],
    ) {
        panic!("HVAC noise degraded translation '{out_tr}'; missing: {missing:?}");
    }
    assert_turn_audio_valid(tmp.path(), 1, 700);
}

/// [TC-MTG-ACO-07] [44.1kHz Non-Integer Resampling To Chinese Live]
#[cfg(unix)]
#[test]
#[ignore = "requires live GEMINI_API_KEY (.env or env) and network access"]
fn mtg_aco_07_44k1_non_integer_resampling_to_zh_live() {
    let env_file = require_live_gemini_credentials();
    let tmp = TempDirGuard::new("mtg_aco_07");

    let args = build_ptt_live_args(
        &["09_en_44k1_mic_capture.wav"],
        Some("en-US"),
        "zh-CN",
        None,
        Some(tmp.path()),
        Some(1),
        env_file.as_deref(),
    );

    let (report, _) = run_ptt_script_live(
        &args,
        &[PttAction::HoldTurn {
            hold_ms: 1900,
            wait_settled: true,
        }],
    );

    assert_eq!(report["passed"], true);
    assert_eq!(report["turns_completed"], 1);
    let out_tr = report["output_transcripts"][0].as_str().unwrap_or("");
    if let Err(missing) =
        verify_semantic_slots(out_tr, &[("hear", &["听"]), ("clear", &["清", "楚", "到"])])
    {
        panic!("44.1 kHz resampled EN->ZH failed '{out_tr}'; missing: {missing:?}");
    }
    assert!(evaluate_script_purity(out_tr, TargetScript::ChineseCjk).target_chars >= 4);
    assert_turn_audio_valid(tmp.path(), 1, 500);
}

// ============================================================================
// Dimension 6: Safety, Interruption & Mis-press (MTG-SAF-01, MTG-SAF-04)
// ============================================================================

/// [TC-MTG-SAF-01] [Screen Lock SIGHUP Mid-Speech Aborts Live]
#[cfg(unix)]
#[test]
#[ignore = "requires live GEMINI_API_KEY (.env or env) and network access"]
fn mtg_saf_01_screen_lock_sighup_mid_speech_aborts_live() {
    let env_file = require_live_gemini_credentials();

    let args = build_ptt_live_args(
        &["11_zh_long_with_pause.wav"],
        Some("zh-CN"),
        "en",
        None,
        None,
        None,
        env_file.as_deref(),
    );

    let (report, _) = run_ptt_script_live(
        &args,
        &[
            PttAction::HoldThenScreenLock { hold_ms: 450 },
            PttAction::SleepMs(300),
            PttAction::Quit,
        ],
    );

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

/// [TC-MTG-SAF-04] [Accidental Short Tap And Silent Hold Zero Billing Live]
#[cfg(unix)]
#[test]
#[ignore = "requires live GEMINI_API_KEY (.env or env) and network access"]
fn mtg_saf_04_accidental_short_tap_and_silent_hold_zero_billing_live() {
    let env_file = require_live_gemini_credentials();

    let args = build_ptt_live_args(
        &[
            "12_edge_keyclick_and_quiet_tap.wav",
            "39_edge_multi_keyclicks_no_speech.wav",
        ],
        Some("zh-CN"),
        "en",
        None,
        None,
        None,
        env_file.as_deref(),
    );

    let (report, _) = run_ptt_script_live(
        &args,
        &[
            // Accidental 60 ms spacebar tap
            PttAction::HoldExpectDiscard { hold_ms: 60 },
            PttAction::SleepMs(400),
            // Hold without speaking for 1.1 s
            PttAction::HoldExpectDiscard { hold_ms: 1100 },
            PttAction::Quit,
        ],
    );

    assert_eq!(report["turns_completed"], 0);
    assert_eq!(report["prompt_audio_tokens"], 0);
    assert_eq!(report["response_audio_tokens"], 0);
    assert!(
        report["estimated_audio_cost_usd"].as_f64().unwrap_or(1.0) <= 0.000_001,
        "accidental tap / silent hold must incur zero billing: {report}"
    );
}

// ============================================================================
// Dimension 7: Long-Session 10-Min Marathon, Billing & Voiceprint (MTG-OPS-01 .. 04)
// ============================================================================

/// [TC-MTG-OPS-01] [10-Minute Real-Cadence Meeting Marathon]
#[cfg(unix)]
#[test]
#[ignore = "requires live GEMINI_API_KEY (.env or env), network access, and ~10 min runtime"]
fn mtg_ops_01_ten_minute_real_cadence_meeting_marathon() {
    let env_file = require_live_gemini_credentials();
    let tmp = TempDirGuard::new("mtg_ops_01_10m");

    let fixtures = [
        "01_zh_meeting_release.wav",
        "20_zh_polite_interrupt.wav",
        "04_zh_en_codemix_api.wav",
        "18_zh_short_confirm_mingbai.wav",
        "24_zh_numbers_currency_time.wav",
        "10_zh_stereo_inverted_phase.wav",
        "27_zh_numbered_action_items.wav",
        "15_zh_trailing_3s_silence_late_release.wav",
    ];
    let hold_ms = [3350, 2350, 3900, 1450, 7700, 1700, 8200, 6000];
    // Irregular realistic meeting listening gaps totaling 560 s (~9.3 min idle + ~0.7 min active ≈ 10 min),
    // deliberately crossing the 105 s proactive idle-refresh boundary twice.
    let gaps_ms = [45_000, 75_000, 115_000, 60_000, 115_000, 55_000, 95_000];

    let args = build_ptt_live_args(
        &fixtures,
        Some("zh-CN"),
        "en",
        None,
        Some(tmp.path()),
        Some(fixtures.len()),
        env_file.as_deref(),
    );

    let mut actions = Vec::with_capacity(fixtures.len() * 2);
    for (idx, &hold) in hold_ms.iter().enumerate() {
        actions.push(PttAction::HoldTurn {
            hold_ms: hold,
            wait_settled: true,
        });
        if let Some(&gap) = gaps_ms.get(idx) {
            actions.push(PttAction::SleepMs(gap));
        }
    }

    let (report, stderr_log) = run_ptt_script_live(&args, &actions);

    assert_eq!(report["passed"], true);
    assert_eq!(report["turns_completed"], fixtures.len());
    assert!(
        stderr_log.contains("105s 零成本预防性后台换连启动"),
        "expected >= 1 proactive 105s idle refresh during 10-minute meeting marathon"
    );

    let out_arr = report["output_transcripts"].as_array().unwrap();
    assert_eq!(out_arr.len(), fixtures.len());
    for (idx, item) in out_arr.iter().enumerate() {
        let out_t = item.as_str().unwrap_or("");
        assert!(!out_t.trim().is_empty(), "marathon turn {} empty", idx + 1);
        assert_eq!(
            evaluate_script_purity(out_t, TargetScript::LatinEnglish).cjk_chars,
            0,
            "marathon turn {} leaked CJK: {out_t}",
            idx + 1
        );
        assert_turn_audio_valid(tmp.path(), idx + 1, 250);
    }
}

/// [TC-MTG-OPS-02] [P0-3 Live Billing And 5-Min Idle Zero Cost Baseline]
#[test]
#[ignore = "requires live GEMINI_API_KEY (.env or env), network access, and ~7 min runtime"]
fn mtg_ops_02_p0_3_live_billing_and_idle_zero_cost_baseline() {
    let env_file = require_live_gemini_credentials();
    let mut args = vec![
        "p0-3".to_string(),
        "--provider".to_string(),
        "gemini".to_string(),
        "--target-lang".to_string(),
        "en".to_string(),
    ];
    if let Some(ef) = env_file.as_deref() {
        args.push("--env-file".to_string());
        args.push(ef.to_string_lossy().into_owned());
    }
    let report = run_cli_json_live(&args);
    assert_eq!(report["probe"], "P0-3");
    assert_eq!(report["passed"], true, "P0-3 live billing failed: {report}");
    assert_eq!(report["idle_within_0_001_usd_threshold"], true);
}

/// [TC-MTG-OPS-03] [Voiceprint Gender Pair And Clean Tail Quality]
#[cfg(unix)]
#[test]
#[ignore = "requires live GEMINI_API_KEY (.env or env) and network access"]
fn mtg_ops_03_voiceprint_gender_pair_clean_tail_quality() {
    let env_file = require_live_gemini_credentials();
    let tmp = TempDirGuard::new("mtg_ops_03");

    let args = build_ptt_live_args(
        &[
            "01_zh_meeting_release.wav",   // female speaker
            "08_zh_48khz_mic_capture.wav", // male speaker
        ],
        Some("zh-CN"),
        "en",
        None,
        Some(tmp.path()),
        Some(2),
        env_file.as_deref(),
    );

    let (report, _) = run_ptt_script_live(
        &args,
        &[
            PttAction::HoldTurn {
                hold_ms: 3350,
                wait_settled: true,
            },
            PttAction::SleepMs(800),
            PttAction::HoldTurn {
                hold_ms: 1950,
                wait_settled: true,
            },
        ],
    );

    assert_eq!(report["passed"], true);
    assert_eq!(report["turns_completed"], 2);
    let in_arr = report["input_transcripts"].as_array().unwrap();
    assert!(
        normalized_char_lcs_recall(
            "大家好，我们先把发布时间定在周五。",
            in_arr[0].as_str().unwrap_or("")
        ) >= 0.70
    );
    assert!(
        normalized_char_lcs_recall("请看第二页的架构图。", in_arr[1].as_str().unwrap_or(""))
            >= 0.60
    );
    for idx in 1..=2 {
        let q = analyze_downlink_wav(&tmp.join(format!("turn_{idx}_out_24k.wav")));
        assert_eq!(q.sample_rate, 24_000);
        assert!(q.active_ms >= 700 && q.active_rms >= 0.015);
        assert!(
            q.trailing_200ms_rms < 0.03,
            "turn {idx} tail audio did not end cleanly: trailing_200ms_rms={:.4}",
            q.trailing_200ms_rms
        );
    }
}

/// [TC-MTG-OPS-04] [P0-2 10-Minute Live Reconnect And Fault Probe]
#[test]
#[ignore = "requires live GEMINI_API_KEY (.env or env), network access, and ~10 min runtime"]
fn mtg_ops_04_p0_2_ten_minute_live_reconnect_probe() {
    let env_file = require_live_gemini_credentials();
    let mut args = vec![
        "p0-2".to_string(),
        "--provider".to_string(),
        "gemini".to_string(),
        "--target-lang".to_string(),
        "en".to_string(),
        "--duration-secs".to_string(),
        "600".to_string(),
    ];
    if let Some(ef) = env_file.as_deref() {
        args.push("--env-file".to_string());
        args.push(ef.to_string_lossy().into_owned());
    }
    let report = run_cli_json_live(&args);
    assert_eq!(report["probe"], "P0-2");
    assert_eq!(
        report["passed"], true,
        "P0-2 10-min live reconnect failed: {report}"
    );
    assert_eq!(report["mid_turn_hard_drop_passthrough"], true);
}
