use sonlo_audio::wav::write_pcm16_wav;

use crate::common::evaluators::{
    analyze_downlink_wav, english_word_recall, evaluate_script_purity, normalized_char_lcs_recall,
    verify_semantic_slots, TargetScript,
};
use crate::common::TempDirGuard;

/// [TC-CLI-017] [Evaluator Self-Test]
#[test]
fn cjk_asr_accuracy_normalizes_traditional_and_simplified_chinese() {
    let reference = "大家好，我们先把发布时间定在周五。";
    let trad_hypothesis = "大家好,我們先把發布時間定在週五。";
    let score = normalized_char_lcs_recall(reference, trad_hypothesis);
    assert!((score - 1.0).abs() < 1e-5);

    let truncated = "大家好，我们先把";
    assert!(normalized_char_lcs_recall(reference, truncated) < 0.60);

    let en_score = english_word_recall(
        "Sounds good, let's proceed with the release.",
        "Sounds good, let's proceed with the release!",
    );
    assert!((en_score - 1.0).abs() < 1e-5);
}

/// [TC-CLI-017] [Evaluator Self-Test]
#[test]
fn semantic_concept_slots_catch_missing_final_clause_truncation() {
    let slots: &[(&str, &[&str])] = &[
        ("greeting", &["hello", "hi", "everyone"]),
        ("release", &["release", "launch"]),
        ("tail_friday", &["friday"]),
    ];

    assert!(verify_semantic_slots(
        "Hello everyone, let's first set the release date for Friday.",
        slots
    )
    .is_ok());

    let err = verify_semantic_slots("Hello everyone, let's first set the release date.", slots)
        .expect_err("truncated translation missing 'Friday' must fail");
    assert_eq!(err.len(), 1);
    assert!(err[0].contains("tail_friday"));
}

/// [TC-CLI-017] [Evaluator Self-Test]
#[test]
fn script_purity_catches_untranslated_source_language_leak() {
    let clean_en = evaluate_script_purity(
        "The latency of this API is a bit high; let's investigate it tomorrow.",
        TargetScript::LatinEnglish,
    );
    assert!((clean_en.purity_ratio - 1.0).abs() < 1e-5);
    assert_eq!(clean_en.cjk_chars, 0);

    let leaked_en = evaluate_script_purity(
        "这个 API 的 latency is high, 明天排查。",
        TargetScript::LatinEnglish,
    );
    assert!(leaked_en.cjk_chars > 0);
    assert!(leaked_en.purity_ratio < 0.80);

    let clean_zh = evaluate_script_purity("是的。", TargetScript::ChineseCjk);
    assert!((clean_zh.purity_ratio - 1.0).abs() < 1e-5);
    assert!(clean_zh.target_chars >= 2);
}

/// [TC-CLI-017] [Evaluator Self-Test]
#[test]
fn downlink_wav_analyzer_distinguishes_complete_speech_from_silence_or_clip() {
    let tmp = TempDirGuard::new("eval_wav");

    let mut clean_pcm = Vec::with_capacity(24_000 * 3 / 2);
    for i in 0..24_000 {
        let t = i as f32 / 24_000.0;
        let s = (0.25 * (2.0 * std::f32::consts::PI * 300.0 * t).sin() * 32767.0) as i16;
        clean_pcm.push(s);
    }
    clean_pcm.extend(std::iter::repeat_n(0i16, 12_000));

    let clean_path = tmp.join("clean.wav");
    write_pcm16_wav(&clean_path, 24_000, &clean_pcm).unwrap();
    let q = analyze_downlink_wav(&clean_path);
    assert_eq!(q.sample_rate, 24_000);
    assert_eq!(q.total_ms, 1500);
    assert!(q.active_ms >= 900);
    assert!(q.active_rms > 0.10);
    assert!(q.peak < 0.99);
    assert!(q.trailing_200ms_rms < 0.005);
}
