use std::time::Duration;

use sonlo_core::state_machine::{CoreAction, CoreEvent, CoreStateMachine};
use sonlo_core::types::{ForceReleaseReason, OutputGateMode, TransportState};

use crate::common::{boot_to_ready, ready_preflight};

/// [TC-CORE-020] [F3-AC4] [F3-E5] [TR20]
#[test]
fn non_interrupting_pipelined_turns_preserve_turn1_and_respect_safety_override() {
    let mut sm = CoreStateMachine::new();
    let conn1 = boot_to_ready(&mut sm, Duration::from_secs(0));

    let _ = sm.on_ptt_down(Duration::from_secs(1)).unwrap();
    let turn1 = sm.active_turn_gen();
    let p1 = sm.active_press_id().unwrap();
    let _ = sm.handle_event(
        CoreEvent::SpeechConfirmed { press_id: p1 },
        Duration::from_millis(1200),
    );
    let _ = sm.handle_event(
        CoreEvent::TranscriptionFragment {
            conn_gen: conn1,
            turn_gen: turn1,
            audio_offset_ms: Some(100),
            is_input: true,
            text: "第一段".into(),
            language_code: Some("zh-CN".into()),
            finished: false,
        },
        Duration::from_millis(1300),
    );
    let _ = sm.on_ptt_up(Duration::from_millis(1500));
    assert_eq!(sm.state(), TransportState::Tail);
    assert_eq!(sm.safety_gate().output_mode(), OutputGateMode::Translated);

    let actions = sm.on_ptt_down(Duration::from_millis(1600)).unwrap();
    let turn2 = sm.active_turn_gen();
    let conn2 = sm.active_conn_gen().expect("fresh isolated conn2");
    assert_ne!(conn2, conn1);
    assert_eq!(sm.state(), TransportState::Translating);
    assert_eq!(sm.draining_tail_count(), 1);
    assert_eq!(sm.safety_gate().output_mode(), OutputGateMode::Translated);
    assert!(actions.iter().any(
        |a| matches!(a, CoreAction::DetachTailForDrain { conn_gen, turn_gen } if *conn_gen == conn1 && *turn_gen == turn1)
    ));
    assert!(actions
        .iter()
        .any(|a| matches!(a, CoreAction::ConnectPrimary { conn_gen, .. } if *conn_gen == conn2)));
    assert!(!actions.iter().any(|a| matches!(
        a,
        CoreAction::AbortDownlinkTurn { .. } | CoreAction::InvalidateTranslatorTurn { .. }
    )));

    // SetupComplete arriving for pipelined fresh conn2 during Translating MUST NOT self-destruct!
    let setup2_actions = sm.handle_event(
        CoreEvent::SetupComplete {
            conn_gen: conn2,
            lang_ver: sm.active_lang_ver(),
            preflight_recheck: ready_preflight(),
        },
        Duration::from_millis(1650),
    );
    assert!(!setup2_actions
        .iter()
        .any(|a| matches!(a, CoreAction::CloseConnection { conn_gen } if *conn_gen == conn2)));
    assert_eq!(sm.active_conn_gen(), Some(conn2));

    // Late Turn 1 transcript stays on Turn 1; Turn 2 transcript opens its own entry.
    let _ = sm.handle_event(
        CoreEvent::TranscriptionFragment {
            conn_gen: conn1,
            turn_gen: turn1,
            audio_offset_ms: Some(400),
            is_input: false,
            text: "First segment.".into(),
            language_code: Some("en-US".into()),
            finished: true,
        },
        Duration::from_millis(1700),
    );
    let _ = sm.handle_event(
        CoreEvent::TranscriptionFragment {
            conn_gen: conn2,
            turn_gen: turn2,
            audio_offset_ms: Some(100),
            is_input: true,
            text: "第二段".into(),
            language_code: Some("zh-CN".into()),
            finished: false,
        },
        Duration::from_millis(1750),
    );
    let snap = sm.transcript_snapshot();
    assert_eq!(snap.entries.len(), 2);
    assert_eq!(snap.entries[0].turn_gen, turn1);
    assert_eq!(snap.entries[1].turn_gen, turn2);

    // Silent release of Turn 2 while Turn 1 is still draining -> stays in Tail!
    let _ = sm.on_ptt_up(Duration::from_millis(1800));
    assert_eq!(sm.state(), TransportState::Tail);
    assert_eq!(sm.safety_gate().output_mode(), OutputGateMode::Translated);

    let finish_actions = sm.handle_event(
        CoreEvent::TailRenderConfirmed { turn_gen: turn1 },
        Duration::from_millis(2200),
    );
    assert_eq!(sm.state(), TransportState::Ready);
    assert_eq!(sm.draining_tail_count(), 0);
    assert_eq!(sm.safety_gate().output_mode(), OutputGateMode::Silence);
    assert!(finish_actions
        .iter()
        .any(|a| matches!(a, CoreAction::CloseConnection { conn_gen } if *conn_gen == conn1)));

    // Safety override (TR19): lock screen aborts all draining and active turns synchronously!
    let _ = sm.on_ptt_down(Duration::from_secs(3)).unwrap();
    let p3 = sm.active_press_id().unwrap();
    let _ = sm.handle_event(
        CoreEvent::SpeechConfirmed { press_id: p3 },
        Duration::from_millis(3100),
    );
    let _ = sm.on_ptt_up(Duration::from_millis(3200));
    let _ = sm.on_ptt_down(Duration::from_millis(3300)).unwrap();
    assert_eq!(sm.draining_tail_count(), 1);
    let lock_actions =
        sm.force_release_ptt(ForceReleaseReason::ScreenLock, Duration::from_millis(3400));
    assert_eq!(sm.draining_tail_count(), 0);
    assert_eq!(sm.safety_gate().output_mode(), OutputGateMode::Silence);
    assert!(lock_actions
        .iter()
        .any(|a| matches!(a, CoreAction::CloseConnection { conn_gen } if *conn_gen == conn2)));
}

/// [TC-CORE-021] [TR20]
#[test]
fn tail_idle_and_absolute_timeouts_and_detached_tail_faults_are_isolated() {
    let mut sm = CoreStateMachine::new();
    let conn1 = boot_to_ready(&mut sm, Duration::from_secs(0));

    // 1. Normal TailIdleTimeout cleanly finishes Tail -> Ready
    let _ = sm.on_ptt_down(Duration::from_secs(1)).unwrap();
    let p1 = sm.active_press_id().unwrap();
    let t1 = sm.active_turn_gen();
    let _ = sm.handle_event(
        CoreEvent::SpeechConfirmed { press_id: p1 },
        Duration::from_millis(1100),
    );
    let _ = sm.on_ptt_up(Duration::from_millis(1200));
    assert_eq!(sm.state(), TransportState::Tail);
    let _ = sm.handle_event(
        CoreEvent::TailIdleTimeout { turn_gen: t1 },
        Duration::from_secs(5),
    );
    assert_eq!(sm.state(), TransportState::Ready);
    assert_eq!(sm.safety_gate().output_mode(), OutputGateMode::Silence);

    // 2. Detached draining tail disconnect / timeout warns locally without disrupting active Turn 2!
    let _ = sm.on_ptt_down(Duration::from_secs(6)).unwrap();
    let p2 = sm.active_press_id().unwrap();
    let t2 = sm.active_turn_gen();
    let _ = sm.handle_event(
        CoreEvent::SpeechConfirmed { press_id: p2 },
        Duration::from_millis(6100),
    );
    let _ = sm.on_ptt_up(Duration::from_millis(6200));
    let _ = sm.on_ptt_down(Duration::from_millis(6300)).unwrap();
    let conn2 = sm.active_conn_gen().unwrap();
    assert_eq!(sm.draining_tail_count(), 1);

    let warn_actions = sm.handle_event(
        CoreEvent::TailAbsoluteTimeout {
            conn_gen: conn1,
            turn_gen: t2,
        },
        Duration::from_secs(22),
    );
    assert_eq!(sm.state(), TransportState::Translating);
    assert_eq!(sm.draining_tail_count(), 0);
    assert_eq!(sm.active_conn_gen(), Some(conn2));
    assert!(warn_actions
        .iter()
        .any(|a| matches!(a, CoreAction::EmitAlert(e) if e.code == "DETACHED_TAIL_TIMEOUT")));

    // 3. Primary active turn TailAbsoluteTimeout -> forces silence and PassthroughIdle
    let p3 = sm.active_press_id().unwrap();
    let t3 = sm.active_turn_gen();
    let _ = sm.handle_event(
        CoreEvent::SpeechConfirmed { press_id: p3 },
        Duration::from_millis(22_100),
    );
    let _ = sm.on_ptt_up(Duration::from_millis(22_200));
    let fatal_actions = sm.handle_event(
        CoreEvent::TailAbsoluteTimeout {
            conn_gen: conn2,
            turn_gen: t3,
        },
        Duration::from_secs(38),
    );
    assert_eq!(sm.state(), TransportState::PassthroughIdle);
    assert_eq!(sm.safety_gate().output_mode(), OutputGateMode::Silence);
    assert!(fatal_actions
        .iter()
        .any(|a| matches!(a, CoreAction::EmitAlert(e) if e.code == "TAIL_ABSOLUTE_TIMEOUT")));
}
