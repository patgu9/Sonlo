use std::path::Path;

use sonlo_audio::wav::read_pcm16_wav;

use crate::common::evaluators::{
    analyze_downlink_wav, english_word_recall, evaluate_script_purity, normalized_char_lcs_recall,
    verify_semantic_slots, TargetScript,
};
#[cfg(unix)]
use crate::common::run_ptt_signal_turns_live;
use crate::common::{
    require_live_gemini_credentials, rms_i16, run_cli_json_live, tts_fixture, TempDirGuard,
};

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
fn run_ptt_live(
    fixture_name: &str,
    source_lang: Option<&str>,
    target_lang: &str,
    hold_ms_per_turn: &[u64],
    inter_turn_gap_ms: u64,
    dump_dir: &Path,
    env_file: Option<&Path>,
) -> serde_json::Value {
    let wav_in = tts_fixture(fixture_name);
    let turns_str = hold_ms_per_turn.len().to_string();
    let mut args = vec![
        "ptt".to_string(),
        "--provider".to_string(),
        "gemini".to_string(),
        "--target-lang".to_string(),
        target_lang.to_string(),
        "--input-wav".to_string(),
        wav_in.to_string_lossy().into_owned(),
        "--dump-audio-dir".to_string(),
        dump_dir.to_string_lossy().into_owned(),
        "--auto-exit-after-turns".to_string(),
        turns_str,
    ];
    if let Some(src) = source_lang {
        args.push("--source-lang".to_string());
        args.push(src.to_string());
    }
    if let Some(ef) = env_file {
        args.push("--env-file".to_string());
        args.push(ef.to_string_lossy().into_owned());
    }
    let (report, _) = run_ptt_signal_turns_live(&args, hold_ms_per_turn, inter_turn_gap_ms);
    report
}

/// [TC-LIVE-001] [F3-E2] [P0-1] [SC1]
#[test]
#[ignore = "requires live GEMINI_API_KEY (.env or env) and network access"]
fn live_01_zh_to_en_standard_meeting_accuracy_and_endpointing_parity() {
    let env_file = require_live_gemini_credentials();
    let tmp = TempDirGuard::new("live_01_zh_en");
    let wav_out = tmp.join("out_01.wav");

    let report = run_p0_1_live(
        "01_zh_meeting_release.wav",
        "en",
        &wav_out,
        env_file.as_deref(),
    );
    assert_eq!(report["passed"], true, "P0-1 failed: {report}");

    let modes = report["modes"].as_array().expect("modes array");
    assert_eq!(modes.len(), 2);

    let expected_src = "大家好，我们先把发布时间定在周五。";
    let semantic_slots: &[(&str, &[&str])] = &[
        ("greeting", &["hello", "hi", "everyone", "all"]),
        ("release", &["release", "launch", "publish", "rollout"]),
        ("tail_friday", &["friday"]),
    ];

    for m in modes {
        let mode_name = m["mode"].as_str().unwrap_or("unknown");
        let in_tr = m["input_transcript"].as_str().unwrap_or("");
        let out_tr = m["output_transcript"].as_str().unwrap_or("");
        let latency_ms = m["first_audio_latency_ms"].as_u64().unwrap_or(u64::MAX);
        let non_silent_ms = m["non_silent_downlink_ms"].as_u64().unwrap_or(0);

        let asr_recall = normalized_char_lcs_recall(expected_src, in_tr);
        println!("[live_01:{mode_name}] ASR({asr_recall:.2}): {in_tr} -> OUT: {out_tr} (lat={latency_ms}ms, audio={non_silent_ms}ms)");

        assert!(
            asr_recall >= 0.75,
            "[{mode_name}] ASR recall too low: {asr_recall:.2}"
        );
        if let Err(missing) = verify_semantic_slots(out_tr, semantic_slots) {
            panic!("[{mode_name}] translation incomplete '{out_tr}'; missing: {missing:?}");
        }
        let purity = evaluate_script_purity(out_tr, TargetScript::LatinEnglish);
        assert!(purity.purity_ratio >= 0.95 && purity.cjk_chars == 0);
        assert!(non_silent_ms >= 1200);
        assert!(latency_ms <= 6000);
    }

    let audio_q = analyze_downlink_wav(&wav_out);
    assert_eq!(audio_q.sample_rate, 24_000);
    assert!(audio_q.active_ms >= 1000 && audio_q.active_rms >= 0.015);
    assert!(audio_q.trailing_200ms_rms < 0.03);
}

/// [TC-LIVE-002] [F3-E11] [F3-AC5]
#[test]
#[ignore = "requires live GEMINI_API_KEY (.env or env) and network access"]
fn live_02_zh_en_codemix_preserves_tech_terms_with_no_source_leak() {
    let env_file = require_live_gemini_credentials();
    let tmp = TempDirGuard::new("live_02_codemix");
    let wav_out = tmp.join("out_04.wav");

    let report = run_p0_1_live(
        "04_zh_en_codemix_api.wav",
        "en",
        &wav_out,
        env_file.as_deref(),
    );
    assert_eq!(report["passed"], true);

    let m = &report["modes"][1];
    let in_tr = m["input_transcript"].as_str().unwrap_or("");
    let out_tr = m["output_transcript"].as_str().unwrap_or("");
    assert!(normalized_char_lcs_recall("这个 API 的 latency 偏高，我们明天排查。", in_tr) >= 0.65);

    let slots: &[(&str, &[&str])] = &[
        ("api_term", &["api"]),
        ("latency_term", &["latency", "delay"]),
        ("high_level", &["high", "elevated", "slow"]),
        ("time_tomorrow", &["tomorrow"]),
        (
            "tail_action",
            &[
                "investigate",
                "check",
                "troubleshoot",
                "look into",
                "debug",
                "diagnose",
                "look at",
            ],
        ),
    ];
    if let Err(missing) = verify_semantic_slots(out_tr, slots) {
        panic!("code-mix translation incomplete '{out_tr}'; missing: {missing:?}");
    }
    let purity = evaluate_script_purity(out_tr, TargetScript::LatinEnglish);
    assert_eq!(purity.cjk_chars, 0);
    assert!(purity.purity_ratio >= 0.95);

    let audio_q = analyze_downlink_wav(&wav_out);
    assert_eq!(audio_q.sample_rate, 24_000);
    assert!(audio_q.active_ms >= 1200 && audio_q.active_rms >= 0.015);
}

/// [TC-LIVE-003] [F3-E13] [F3-AC5]
#[test]
#[ignore = "requires live GEMINI_API_KEY (.env or env) and network access"]
fn live_03_target_lang_echo_en_to_en_complete_output() {
    let env_file = require_live_gemini_credentials();
    let tmp = TempDirGuard::new("live_03_echo");
    let wav_out = tmp.join("out_05.wav");

    let report = run_p0_1_live(
        "05_en_echo_target_lang.wav",
        "en",
        &wav_out,
        env_file.as_deref(),
    );
    assert_eq!(report["passed"], true);

    let m = &report["modes"][1];
    let in_tr = m["input_transcript"].as_str().unwrap_or("");
    let out_tr = m["output_transcript"].as_str().unwrap_or("");
    assert!(english_word_recall("Sounds good, let's proceed with the release.", in_tr) >= 0.65);

    let slots: &[(&str, &[&str])] = &[
        ("affirmative", &["good", "great", "fine"]),
        (
            "action",
            &["proceed", "go ahead", "move forward", "continue"],
        ),
        ("tail_release", &["release", "launch"]),
    ];
    if let Err(missing) = verify_semantic_slots(out_tr, slots) {
        panic!("target-language echo incomplete '{out_tr}'; missing: {missing:?}");
    }

    let audio_q = analyze_downlink_wav(&wav_out);
    assert_eq!(audio_q.sample_rate, 24_000);
    assert!(audio_q.active_ms >= 900 && audio_q.active_rms >= 0.015);
}

/// [TC-LIVE-004] [F2-E7] [F2-AC2]
#[test]
#[ignore = "requires live GEMINI_API_KEY (.env or env) and network access"]
fn live_04_multilingual_auto_detect_japanese_and_korean_to_en() {
    let env_file = require_live_gemini_credentials();
    let tmp = TempDirGuard::new("live_04_multilingual");

    let wav_ja = tmp.join("out_ja.wav");
    let rep_ja = run_p0_1_live(
        "06_ja_document_share.wav",
        "en",
        &wav_ja,
        env_file.as_deref(),
    );
    assert_eq!(rep_ja["passed"], true);
    let m_ja = &rep_ja["modes"][1];
    let in_ja = m_ja["input_transcript"].as_str().unwrap_or("");
    let out_ja = m_ja["output_transcript"].as_str().unwrap_or("");
    assert!(normalized_char_lcs_recall("資料を共有します。", in_ja) >= 0.55);
    let ja_slots: &[(&str, &[&str])] = &[
        ("share", &["share", "sharing"]),
        (
            "document",
            &[
                "document",
                "documents",
                "material",
                "materials",
                "file",
                "files",
                "slides",
                "data",
            ],
        ),
    ];
    if let Err(missing) = verify_semantic_slots(out_ja, ja_slots) {
        panic!("JA->EN inaccurate '{out_ja}'; missing: {missing:?}");
    }
    let purity_ja = evaluate_script_purity(out_ja, TargetScript::LatinEnglish);
    assert_eq!(purity_ja.kana_chars, 0);
    assert_eq!(purity_ja.cjk_chars, 0);
    assert!(analyze_downlink_wav(&wav_ja).active_ms >= 500);

    let wav_ko = tmp.join("out_ko.wav");
    let rep_ko = run_p0_1_live(
        "07_ko_schedule_confirm.wav",
        "en",
        &wav_ko,
        env_file.as_deref(),
    );
    assert_eq!(rep_ko["passed"], true);
    let m_ko = &rep_ko["modes"][1];
    let in_ko = m_ko["input_transcript"].as_str().unwrap_or("");
    let out_ko = m_ko["output_transcript"].as_str().unwrap_or("");
    assert!(normalized_char_lcs_recall("내일 오전 열 시에 회의하겠습니다.", in_ko) >= 0.50);
    let ko_slots: &[(&str, &[&str])] = &[
        ("tomorrow", &["tomorrow"]),
        ("time_10", &["10", "ten"]),
        ("meeting", &["meeting", "meet"]),
    ];
    if let Err(missing) = verify_semantic_slots(out_ko, ko_slots) {
        panic!("KO->EN inaccurate '{out_ko}'; missing: {missing:?}");
    }
    let purity_ko = evaluate_script_purity(out_ko, TargetScript::LatinEnglish);
    assert_eq!(purity_ko.hangul_chars, 0);
    assert!(analyze_downlink_wav(&wav_ko).active_ms >= 800);
}

/// [TC-LIVE-005] [P0-5] [TR23]
#[cfg(unix)]
#[test]
#[ignore = "requires live GEMINI_API_KEY (.env or env) and network access"]
fn live_05_short_utterances_zh_confirm_and_soft_en_yes_after_2s_silence() {
    let env_file = require_live_gemini_credentials();
    let tmp = TempDirGuard::new("live_05_short");

    let wav_hao = tmp.join("out_hao.wav");
    let rep_hao = run_p0_1_live(
        "02_zh_short_confirm_hao.wav",
        "en",
        &wav_hao,
        env_file.as_deref(),
    );
    assert_eq!(rep_hao["passed"], true);
    let out_hao = rep_hao["modes"][1]["output_transcript"]
        .as_str()
        .unwrap_or("");
    assert!(verify_semantic_slots(
        out_hao,
        &[(
            "confirm",
            &[
                "ok",
                "okay",
                "sure",
                "alright",
                "all right",
                "good",
                "yes",
                "got it",
                "fine"
            ]
        )]
    )
    .is_ok());
    let q_hao = analyze_downlink_wav(&wav_hao);
    assert!(q_hao.active_ms >= 200 && q_hao.active_rms >= 0.015);

    let dump_yes = tmp.join("dump_yes");
    std::fs::create_dir_all(&dump_yes).unwrap();
    let rep_yes = run_ptt_live(
        "03_en_short_yes_after_2s_silence.wav",
        Some("en-US"),
        "zh-CN",
        &[2750],
        0,
        &dump_yes,
        env_file.as_deref(),
    );
    assert_eq!(rep_yes["passed"], true);
    assert_eq!(rep_yes["turns_completed"], 1);
    let out_zh = rep_yes["output_transcripts"][0].as_str().unwrap_or("");
    assert!(verify_semantic_slots(
        out_zh,
        &[("yes_zh", &["是", "好", "对", "嗯", "没错", "可以", "行"])]
    )
    .is_ok());
    assert!(evaluate_script_purity(out_zh, TargetScript::ChineseCjk).target_chars >= 1);
    let q_yes = analyze_downlink_wav(&dump_yes.join("turn_1_out_24k.wav"));
    assert_eq!(q_yes.sample_rate, 24_000);
    assert!(q_yes.active_ms >= 160 && q_yes.active_rms >= 0.015);
}

/// [TC-LIVE-006] [F3-E6] [TR7] [TR20]
#[cfg(unix)]
#[test]
#[ignore = "requires live GEMINI_API_KEY (.env or env) and network access"]
fn live_06_long_multi_clause_with_mid_pause_complete_without_tail_truncation() {
    let env_file = require_live_gemini_credentials();
    let tmp = TempDirGuard::new("live_06_long_pause");

    let report = run_ptt_live(
        "11_zh_long_with_pause.wav",
        Some("zh-CN"),
        "en",
        &[5850],
        0,
        tmp.path(),
        env_file.as_deref(),
    );
    assert_eq!(report["passed"], true);
    assert_eq!(report["turns_completed"], 1);

    let in_tr = report["input_transcripts"][0].as_str().unwrap_or("");
    let out_tr = report["output_transcripts"][0].as_str().unwrap_or("");
    assert!(
        normalized_char_lcs_recall(
            "今天发布风险最大的是哪块？我们需要再核对一次回滚方案。",
            in_tr
        ) >= 0.65
    );

    let slots: &[(&str, &[&str])] = &[
        ("clause1_release", &["release", "launch", "today"]),
        ("clause1_risk", &["risk", "risky", "riskiest"]),
        (
            "clause2_verify",
            &[
                "check",
                "double-check",
                "verify",
                "confirm",
                "review",
                "go over",
            ],
        ),
        (
            "clause2_tail_rollback",
            &["rollback", "roll back", "revert", "fallback"],
        ),
        (
            "clause2_tail_plan",
            &["plan", "procedure", "strategy", "process", "scheme"],
        ),
    ];
    if let Err(missing) = verify_semantic_slots(out_tr, slots) {
        panic!("multi-clause translation truncated '{out_tr}'; missing: {missing:?}");
    }
    let purity = evaluate_script_purity(out_tr, TargetScript::LatinEnglish);
    assert_eq!(purity.cjk_chars, 0);
    assert!(purity.purity_ratio >= 0.95);

    let audio_q = analyze_downlink_wav(&tmp.join("turn_1_out_24k.wav"));
    assert_eq!(audio_q.sample_rate, 24_000);
    assert!(audio_q.active_ms >= 2200 && audio_q.active_rms >= 0.015);
}

/// [TC-LIVE-007] [TR11] [F3-AC4]
#[cfg(unix)]
#[test]
#[ignore = "requires live GEMINI_API_KEY (.env or env) and network access"]
fn live_07_ptt_48khz_inverted_stereo_and_two_overlapping_turns_complete() {
    let env_file = require_live_gemini_credentials();
    let tmp = TempDirGuard::new("live_07_stereo_and_2turn");

    let dump_stereo = tmp.join("stereo");
    std::fs::create_dir_all(&dump_stereo).unwrap();
    let rep_stereo = run_ptt_live(
        "10_zh_stereo_inverted_phase.wav",
        Some("zh-CN"),
        "en",
        &[1700],
        0,
        &dump_stereo,
        env_file.as_deref(),
    );
    assert_eq!(rep_stereo["passed"], true);
    let in_s = rep_stereo["input_transcripts"][0].as_str().unwrap_or("");
    let out_s = rep_stereo["output_transcripts"][0].as_str().unwrap_or("");
    assert!(normalized_char_lcs_recall("我同意这个方案。", in_s) >= 0.65);
    if let Err(missing) = verify_semantic_slots(
        out_s,
        &[
            ("agree", &["agree"]),
            (
                "plan",
                &["plan", "proposal", "solution", "approach", "option"],
            ),
        ],
    ) {
        panic!("48kHz inverted stereo translation inaccurate '{out_s}'; missing: {missing:?}");
    }
    assert!(analyze_downlink_wav(&dump_stereo.join("turn_1_out_24k.wav")).active_ms >= 500);

    let dump_two = tmp.join("two_turns");
    std::fs::create_dir_all(&dump_two).unwrap();
    let rep_two = run_ptt_live(
        "08_zh_48khz_mic_capture.wav",
        Some("zh-CN"),
        "en",
        &[1950, 1950],
        150,
        &dump_two,
        env_file.as_deref(),
    );
    assert_eq!(rep_two["passed"], true);
    assert_eq!(rep_two["turns_completed"], 2);

    let in_arr = rep_two["input_transcripts"].as_array().unwrap();
    let out_arr = rep_two["output_transcripts"].as_array().unwrap();
    assert_eq!(in_arr.len(), 2);
    assert_eq!(out_arr.len(), 2);

    let slots_arch: &[(&str, &[&str])] = &[
        ("page_two", &["second", "page 2", "page two", "2nd"]),
        (
            "architecture",
            &[
                "architecture",
                "architectural",
                "structure",
                "diagram",
                "chart",
            ],
        ),
    ];
    for idx in 0..2 {
        let in_t = in_arr[idx].as_str().unwrap_or("");
        let out_t = out_arr[idx].as_str().unwrap_or("");
        assert!(normalized_char_lcs_recall("请看第二页的架构图。", in_t) >= 0.60);
        if let Err(missing) = verify_semantic_slots(out_t, slots_arch) {
            panic!(
                "turn {} translation incomplete '{out_t}'; missing: {missing:?}",
                idx + 1
            );
        }
        let q = analyze_downlink_wav(&dump_two.join(format!("turn_{}_out_24k.wav", idx + 1)));
        assert_eq!(q.sample_rate, 24_000);
        assert!(q.active_ms >= 800 && q.active_rms >= 0.015);
    }
}

/// [TC-LIVE-008] [P0-1 Smoke]
#[test]
#[ignore = "requires live GEMINI_API_KEY (.env or env) and network access"]
fn live_08_p0_1_quick_smoke_zh_and_target_echo() {
    let env_file = require_live_gemini_credentials();
    let tmp = TempDirGuard::new("live_08_smoke");

    for fixture_name in ["01_zh_meeting_release.wav", "05_en_echo_target_lang.wav"] {
        let wav_out = tmp.join(format!("live_out_{fixture_name}"));
        let report = run_p0_1_live(fixture_name, "en", &wav_out, env_file.as_deref());
        assert_eq!(
            report["passed"], true,
            "live P0-1 failed for {fixture_name}: {report}"
        );
        let (out_sr, out_pcm) = read_pcm16_wav(&wav_out).expect("read live translated WAV");
        assert_eq!(out_sr, 24_000);
        assert!(rms_i16(&out_pcm) > 0.01);
    }
}
