use sonlo_audio::preroll::{PreRollConfig, RollingPreRollEngine, SpeechDecision};

use crate::common::{ambient_noise, keyclick_impulse, silence_samples, voiced_tone, SR_16K};

/// [TC-AUD-006] [F3-AC2] [F3-E4] [P0-5] [TR23]
#[test]
fn quiet_100ms_false_tap_produces_zero_uplink() {
    let mut engine = RollingPreRollEngine::new(PreRollConfig::default_16k());
    engine.begin_press(1);

    let frames = ambient_noise(SR_16K, 100, 0.0015);
    let emitted = engine.push_samples(&frames);
    assert!(
        emitted.is_empty(),
        "quiet 100ms must not emit before release"
    );

    let release_seq = engine.current_cap_seq();
    let result = engine.finish_press(release_seq);
    assert_eq!(result.decision, SpeechDecision::SilentDiscard);
    assert!(result.trailing_chunks.is_empty());
    assert_eq!(result.total_uplink_samples, 0);
}

/// [TC-AUD-006] [P0-5] [TR23]
#[test]
fn three_seconds_pure_silence_produces_zero_uplink() {
    let mut engine = RollingPreRollEngine::new(PreRollConfig::default_16k());
    engine.begin_press(2);

    let mut total_emitted = 0usize;
    for _ in 0..150 {
        let block = silence_samples(SR_16K, 20);
        total_emitted += engine
            .push_samples(&block)
            .into_iter()
            .map(|c| c.len())
            .sum::<usize>();
    }
    assert_eq!(total_emitted, 0);

    let result = engine.finish_press(engine.current_cap_seq());
    assert_eq!(result.decision, SpeechDecision::SilentDiscard);
    assert_eq!(result.total_uplink_samples, 0);
}

/// [TC-AUD-007] [P0-5] [TR23]
#[test]
fn two_seconds_silence_then_soft_55ms_short_word_preserved_without_stale_silence() {
    let mut engine = RollingPreRollEngine::new(PreRollConfig::default_16k());
    engine.begin_press(3);

    let mut streamed = Vec::<i16>::new();
    for _ in 0..100 {
        let s = ambient_noise(SR_16K, 20, 0.001);
        for chunk in engine.push_samples(&s) {
            streamed.extend(chunk);
        }
    }
    assert!(
        streamed.is_empty(),
        "must still be buffering during 2s silence"
    );

    let mut word = voiced_tone(SR_16K, 20, 2200.0, 0.012);
    word.extend(voiced_tone(SR_16K, 55, 220.0, 0.055));
    word.extend(ambient_noise(SR_16K, 15, 0.001));

    for chunk in engine.push_samples(&word) {
        streamed.extend(chunk);
    }
    let finish = engine.finish_press(engine.current_cap_seq());
    for chunk in finish.trailing_chunks {
        streamed.extend(chunk);
    }

    assert_eq!(finish.decision, SpeechDecision::ConfirmedSpeech);
    assert!(
        streamed.len() >= (SR_16K as usize * 75 / 1000),
        "must include the full short word + onset"
    );
    assert!(
        streamed.len() <= (SR_16K as usize * 450 / 1000),
        "rolling pre-roll must overwrite stale 2s silence, got {} samples",
        streamed.len()
    );
}

/// [TC-AUD-008] [P0-5] [TR23]
#[test]
fn single_frame_mechanical_keyclick_rejected() {
    let mut engine = RollingPreRollEngine::new(PreRollConfig::default_16k());
    engine.begin_press(4);

    let click_audio = keyclick_impulse(SR_16K, 400, 120);
    let mut emitted_count = 0usize;
    for block in click_audio.chunks(320) {
        emitted_count += engine.push_samples(block).len();
    }
    let finish = engine.finish_press(engine.current_cap_seq());
    assert_eq!(emitted_count, 0);
    assert_eq!(finish.decision, SpeechDecision::SilentDiscard);
    assert_eq!(finish.total_uplink_samples, 0);
}

/// [TC-AUD-009] [TR7] [TR23]
#[test]
fn trailing_partial_chunk_flushed_and_pre_press_isolated() {
    let cfg = PreRollConfig::default_16k();
    assert_eq!(cfg.chunk_ms, 40);
    assert_eq!(cfg.chunk_samples(), 640);
    let mut engine = RollingPreRollEngine::new(cfg);

    let pre_press = voiced_tone(SR_16K, 200, 300.0, 0.25);
    assert!(engine.push_samples(&pre_press).is_empty());

    engine.begin_press(5);
    let speech = voiced_tone(SR_16K, 220, 260.0, 0.15);
    let mut chunks = Vec::new();
    for block in speech.chunks(320) {
        chunks.extend(engine.push_samples(block));
    }
    assert!(!chunks.is_empty());
    assert!(
        chunks.iter().all(|c| c.len() == 640),
        "in-flight chunks must be exact 40 ms (640 samples)"
    );
    let finish = engine.finish_press(engine.current_cap_seq());
    assert_eq!(finish.decision, SpeechDecision::ConfirmedSpeech);
    assert_eq!(finish.trailing_chunks.len(), 1);
    assert_eq!(finish.trailing_chunks[0].len(), 320);
    let total_samples: usize = chunks.iter().map(Vec::len).sum::<usize>()
        + finish.trailing_chunks.iter().map(Vec::len).sum::<usize>();
    assert_eq!(total_samples, speech.len());
}

/// [TC-AUD-021] [P0-5] [TR23]
#[test]
fn preroll_zero_chunk_ms_and_zero_preroll_ms_terminate_without_leak() {
    let mut cfg = PreRollConfig::default_16k();
    cfg.chunk_ms = 0;
    cfg.preroll_ms = 0;
    cfg.frame_ms = 0;
    assert_eq!(cfg.chunk_samples(), 1);
    assert_eq!(cfg.preroll_capacity_samples(), 0);
    assert_eq!(cfg.frame_samples(), 1);

    let mut engine = RollingPreRollEngine::new(cfg);
    engine.begin_press(99);

    // Push 1s of silence: preroll_ms == 0 must not accumulate unboundedly
    let silence = silence_samples(SR_16K, 1000);
    assert!(engine.push_samples(&silence).is_empty());

    // Followed by short speech: must confirm and terminate cleanly without infinite loop
    let speech = voiced_tone(SR_16K, 40, 300.0, 0.25);
    let emitted = engine.push_samples(&speech);
    assert!(!emitted.is_empty());
    let finish = engine.finish_press(engine.current_cap_seq());
    assert_eq!(finish.decision, SpeechDecision::ConfirmedSpeech);
    // Must not have leaked the 16_000 silent samples into uplink
    assert!(finish.total_uplink_samples <= speech.len());
}
