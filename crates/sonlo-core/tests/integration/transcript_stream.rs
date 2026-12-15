use std::time::Duration;

use sonlo_core::state_machine::{CoreEvent, CoreStateMachine};
use sonlo_core::transcript::{
    SequenceGapError, TranscriptConsumerTracker, TranscriptEntryKind, TranscriptStore,
};
use sonlo_core::types::TransportState;

use crate::common::{boot_to_ready, ready_model_config, ready_preflight};

/// [TC-CORE-022]
#[test]
fn clear_gen_watermark_blocks_resurrection_and_passthrough_marker_appends_once() {
    let mut sm = CoreStateMachine::with_offline_voice_policy(
        sonlo_core::OfflineVoicePolicy::AllowOnFreshPress,
    );
    let conn1 = boot_to_ready(&mut sm, Duration::from_secs(0));

    let _ = sm.on_ptt_down(Duration::from_secs(1)).unwrap();
    let turn1 = sm.active_turn_gen();

    let _ = sm.handle_event(
        CoreEvent::TranscriptionFragment {
            conn_gen: conn1,
            turn_gen: turn1,
            audio_offset_ms: Some(400),
            is_input: true,
            text: "你好".into(),
            language_code: Some("zh-CN".into()),
            finished: false,
        },
        Duration::from_millis(1400),
    );
    let _ = sm.handle_event(
        CoreEvent::TranscriptionFragment {
            conn_gen: conn1,
            turn_gen: turn1,
            audio_offset_ms: Some(450),
            is_input: false,
            text: "Hello".into(),
            language_code: Some("en-US".into()),
            finished: false,
        },
        Duration::from_millis(1500),
    );
    assert_eq!(sm.transcript_snapshot().entries.len(), 1);

    let clear_delta = sm.clear_transcript(Some(1000)).unwrap();
    let new_clear_gen = clear_delta.clear_gen;
    assert_eq!(sm.transcript_snapshot().entries.len(), 0);

    let actions = sm.handle_event(
        CoreEvent::TranscriptionFragment {
            conn_gen: conn1,
            turn_gen: turn1,
            audio_offset_ms: Some(800),
            is_input: true,
            text: "旧句残片".into(),
            language_code: Some("zh-CN".into()),
            finished: true,
        },
        Duration::from_millis(1600),
    );
    assert!(actions.is_empty());
    assert_eq!(sm.transcript_snapshot().entries.len(), 0);

    let actions = sm.handle_event(
        CoreEvent::TranscriptionFragment {
            conn_gen: conn1,
            turn_gen: turn1,
            audio_offset_ms: None,
            is_input: true,
            text: "无偏移旧残片".into(),
            language_code: None,
            finished: true,
        },
        Duration::from_millis(1650),
    );
    assert!(actions.is_empty());
    assert_eq!(sm.transcript_snapshot().entries.len(), 0);

    let _ = sm.handle_event(
        CoreEvent::TranscriptionFragment {
            conn_gen: conn1,
            turn_gen: turn1,
            audio_offset_ms: Some(1200),
            is_input: true,
            text: "继续说".into(),
            language_code: Some("zh-CN".into()),
            finished: false,
        },
        Duration::from_millis(1700),
    );
    let snap = sm.transcript_snapshot();
    assert_eq!(snap.entries.len(), 1);
    assert_eq!(snap.entries[0].clear_gen, new_clear_gen);

    let _ = sm.handle_event(
        CoreEvent::ConnectionLost {
            conn_gen: conn1,
            reason: "drop".into(),
        },
        Duration::from_secs(2),
    );
    assert_eq!(sm.state(), TransportState::PassthroughIdle);
    assert!(sm.on_ptt_down(Duration::from_secs(2)).is_err());
    sm.on_ptt_up(Duration::from_secs(2));
    sm.on_ptt_down(Duration::from_secs(2)).unwrap();
    assert_eq!(sm.state(), TransportState::PassthroughLive);
    let _ = sm.handle_event(
        CoreEvent::PassthroughFirstNonZeroSample {
            turn_gen: sm.active_turn_gen(),
        },
        Duration::from_millis(2050),
    );
    let _ = sm.handle_event(
        CoreEvent::PassthroughFirstNonZeroSample {
            turn_gen: sm.active_turn_gen(),
        },
        Duration::from_millis(2060),
    );
    let snap2 = sm.transcript_snapshot();
    assert_eq!(snap2.entries.len(), 2);
    assert!(matches!(
        snap2.entries[1].kind,
        TranscriptEntryKind::PassthroughUntranslated
    ));

    sm.stop_session(Duration::from_secs(3));
    assert_eq!(sm.transcript_snapshot().entries.len(), 2);
    let _ = sm
        .start_session(
            ready_preflight(),
            ready_model_config(),
            Duration::from_secs(4),
        )
        .unwrap();
    assert_eq!(sm.transcript_snapshot().entries.len(), 0);
}

/// [TC-CORE-023]
#[test]
fn consumer_detects_sequence_gap_and_self_heals_via_snapshot() {
    let mut store = TranscriptStore::new();
    let d1 = store
        .upsert_translation_fragment(1, 1, Some(100), true, "你好", Some("zh-CN"), false)
        .unwrap();
    let _d2_dropped = store
        .upsert_translation_fragment(1, 1, Some(200), false, "Hello", Some("en-US"), false)
        .unwrap();
    let d3 = store.finalize_turn(1).unwrap();

    let mut consumer = TranscriptConsumerTracker::new();
    consumer.apply_delta(d1).unwrap();
    assert_eq!(
        consumer.apply_delta(d3),
        Err(SequenceGapError {
            expected: 2,
            got: 3
        })
    );

    consumer.apply_snapshot(store.snapshot());
    assert_eq!(consumer.last_seq(), 3);
    assert_eq!(consumer.entries().len(), 1);
    assert!(consumer.entries()[0].finalized);
}

/// [TC-P0B-001]
#[test]
fn transcription_metadata_preserves_language_codes_and_prevents_final_summary_duplication() {
    let mut sm = CoreStateMachine::new();
    let conn1 = boot_to_ready(&mut sm, Duration::from_secs(0));

    let _ = sm.on_ptt_down(Duration::from_secs(1)).unwrap();
    let turn1 = sm.active_turn_gen();

    let ghost = sm.handle_event(
        CoreEvent::TranscriptionFragment {
            conn_gen: conn1,
            turn_gen: turn1,
            audio_offset_ms: None,
            is_input: true,
            text: String::new(),
            language_code: None,
            finished: true,
        },
        Duration::from_millis(1050),
    );
    assert!(ghost.is_empty());
    assert!(sm.transcript_snapshot().entries.is_empty());

    let _ = sm.handle_event(
        CoreEvent::TranscriptionFragment {
            conn_gen: conn1,
            turn_gen: turn1,
            audio_offset_ms: Some(100),
            is_input: true,
            text: "你好".into(),
            language_code: Some("zh-CN".into()),
            finished: false,
        },
        Duration::from_millis(1100),
    );
    let _ = sm.handle_event(
        CoreEvent::TranscriptionFragment {
            conn_gen: conn1,
            turn_gen: turn1,
            audio_offset_ms: Some(200),
            is_input: true,
            text: "世界".into(),
            language_code: None,
            finished: false,
        },
        Duration::from_millis(1200),
    );
    let finish_in = sm.handle_event(
        CoreEvent::TranscriptionFragment {
            conn_gen: conn1,
            turn_gen: turn1,
            audio_offset_ms: Some(300),
            is_input: true,
            text: String::new(),
            language_code: None,
            finished: true,
        },
        Duration::from_millis(1300),
    );
    assert_eq!(finish_in.len(), 1);
    assert!(!sm.transcript_snapshot().entries[0].finalized);

    let _ = sm.handle_event(
        CoreEvent::TranscriptionFragment {
            conn_gen: conn1,
            turn_gen: turn1,
            audio_offset_ms: Some(350),
            is_input: false,
            text: "Hello ".into(),
            language_code: Some("en-US".into()),
            finished: false,
        },
        Duration::from_millis(1350),
    );
    let _ = sm.handle_event(
        CoreEvent::TranscriptionFragment {
            conn_gen: conn1,
            turn_gen: turn1,
            audio_offset_ms: Some(450),
            is_input: false,
            text: "world.".into(),
            language_code: None,
            finished: false,
        },
        Duration::from_millis(1450),
    );
    let finish_out = sm.handle_event(
        CoreEvent::TranscriptionFragment {
            conn_gen: conn1,
            turn_gen: turn1,
            audio_offset_ms: Some(500),
            is_input: false,
            text: "Hello world.".into(),
            language_code: Some("en-US".into()),
            finished: true,
        },
        Duration::from_millis(1500),
    );
    assert_eq!(finish_out.len(), 1);

    let snap = sm.transcript_snapshot();
    assert_eq!(snap.entries.len(), 1);
    assert!(snap.entries[0].finalized);
    assert_eq!(
        snap.entries[0].kind,
        TranscriptEntryKind::Translation {
            source_text: "你好世界".into(),
            target_text: "Hello world.".into(),
            source_language_code: Some("zh-CN".into()),
            target_language_code: Some("en-US".into()),
            source_finished: true,
            target_finished: true,
        }
    );

    let dup = sm.handle_event(
        CoreEvent::TranscriptionFragment {
            conn_gen: conn1,
            turn_gen: turn1,
            audio_offset_ms: Some(550),
            is_input: false,
            text: "Hello world.".into(),
            language_code: Some("en-US".into()),
            finished: true,
        },
        Duration::from_millis(1550),
    );
    assert!(dup.is_empty());
    assert_eq!(sm.transcript_snapshot().entries.len(), 1);

    let _ = sm.on_ptt_up(Duration::from_millis(1600));
    let _ = sm.on_ptt_down(Duration::from_secs(2)).unwrap();
    let conn2 = sm.active_conn_gen().unwrap();
    let turn2 = sm.active_turn_gen();
    let _ = sm.handle_event(
        CoreEvent::TranscriptionFragment {
            conn_gen: conn2,
            turn_gen: turn2,
            audio_offset_ms: Some(100),
            is_input: false,
            text: "Proceeding now.".into(),
            language_code: None,
            finished: true,
        },
        Duration::from_millis(2100),
    );
    let snap2 = sm.transcript_snapshot();
    assert_eq!(snap2.entries.len(), 2);
    assert_eq!(
        snap2.entries[1].kind,
        TranscriptEntryKind::Translation {
            source_text: String::new(),
            target_text: "Proceeding now.".into(),
            source_language_code: None,
            target_language_code: None,
            source_finished: false,
            target_finished: true,
        }
    );
}

/// [TC-CORE-035]
#[test]
fn transcript_clear_fail_closed_and_core_event_debug_redacts_text() {
    let ev = CoreEvent::TranscriptionFragment {
        conn_gen: 1,
        turn_gen: 1,
        audio_offset_ms: Some(100),
        is_input: true,
        text: "TOP_SECRET_UTTERANCE".into(),
        language_code: Some("en-US".into()),
        finished: false,
    };
    let dbg = format!("{ev:?}");
    assert!(!dbg.contains("TOP_SECRET_UTTERANCE"));
    assert!(dbg.contains("<redacted len="));

    let mut sm = CoreStateMachine::new();
    let conn1 = boot_to_ready(&mut sm, Duration::from_secs(0));
    let _ = sm.on_ptt_down(Duration::from_secs(1)).unwrap();
    let turn1 = sm.active_turn_gen();
    let _ = sm.handle_event(
        CoreEvent::TranscriptionFragment {
            conn_gen: conn1,
            turn_gen: turn1,
            audio_offset_ms: Some(100),
            is_input: true,
            text: "before clear".into(),
            language_code: Some("en-US".into()),
            finished: false,
        },
        Duration::from_millis(1100),
    );
    let _ = sm.clear_transcript(None).unwrap();
    let resurrected = sm.handle_event(
        CoreEvent::TranscriptionFragment {
            conn_gen: conn1,
            turn_gen: turn1,
            audio_offset_ms: Some(900),
            is_input: true,
            text: "must not resurrect".into(),
            language_code: Some("en-US".into()),
            finished: false,
        },
        Duration::from_millis(1200),
    );
    assert!(resurrected.is_empty());
    assert!(sm.transcript_snapshot().entries.is_empty());
}
