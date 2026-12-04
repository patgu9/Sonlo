use std::time::Duration;

use sonlo_core::state_machine::{CoreAction, CoreEvent, CoreStateMachine};
use sonlo_core::types::{OutputGateMode, TransportState, WaitReason};

use crate::common::boot_to_ready;

/// [TC-CORE-012] [F2-AC4] [TR21]
#[test]
fn pending_turn_locks_language_and_flushes_once_on_release_during_wait() {
    let mut sm = CoreStateMachine::new();
    let _conn1 = boot_to_ready(&mut sm, Duration::from_secs(0));

    let (ja_ver, ja_prewarm_actions) = sm
        .set_target_language("ja", Duration::from_secs(1))
        .expect("switch to ja");
    assert_eq!(ja_ver, 2);
    assert!(ja_prewarm_actions
        .iter()
        .any(|a| matches!(a, CoreAction::PrewarmStandby { lang_ver, .. } if *lang_ver == ja_ver)));

    let actions = sm.on_ptt_down(Duration::from_secs(1)).unwrap();
    assert_eq!(sm.state(), TransportState::Translating);
    let pending = sm.pending_turn().expect("pending turn created");
    assert_eq!(pending.locked_lang_ver, ja_ver);
    assert_eq!(pending.reason, WaitReason::LanguageSwitch);
    assert!(!actions
        .iter()
        .any(|a| matches!(a, CoreAction::SendAudioToPrimary)));

    // Second switch to "fr" while holding MUST NOT overwrite locked_lang_ver!
    let (fr_ver, _) = sm
        .set_target_language("fr", Duration::from_millis(1200))
        .expect("switch to fr");
    assert_eq!(fr_ver, 3);
    assert_eq!(sm.pending_turn().unwrap().locked_lang_ver, ja_ver);

    let press_id = sm.pending_turn().unwrap().press_id;
    let _ = sm.handle_event(
        CoreEvent::SpeechConfirmed { press_id },
        Duration::from_millis(1300),
    );
    let _ = sm.on_ptt_up(Duration::from_millis(1500));
    assert_eq!(sm.state(), TransportState::Tail);
    assert!(sm.pending_turn().unwrap().released_at.is_some());

    let ja_conn_gen = sm.standby_conn_gen().unwrap();
    let actions = sm.handle_event(
        CoreEvent::StandbySetupComplete {
            conn_gen: ja_conn_gen,
            lang_ver: ja_ver,
        },
        Duration::from_millis(1800),
    );
    assert!(sm.pending_turn().is_none());
    assert_eq!(sm.active_lang_ver(), ja_ver);
    assert!(actions.iter().any(
        |a| matches!(a, CoreAction::FlushPendingTurnAndEnd { conn_gen, .. } if *conn_gen == ja_conn_gen)
    ));
}

/// [TC-CORE-013] [F2-AC4] [TR21]
#[test]
fn pending_turn_unconfirmed_release_discards_and_deadline_timeout_rejects() {
    let mut sm = CoreStateMachine::new();
    let _ = boot_to_ready(&mut sm, Duration::from_secs(0));

    let (ja_ver, _) = sm
        .set_target_language("ja", Duration::from_secs(1))
        .unwrap();
    let _ = sm.on_ptt_down(Duration::from_secs(1)).unwrap();
    assert_eq!(sm.pending_turn().unwrap().locked_lang_ver, ja_ver);

    let _ = sm.on_ptt_up(Duration::from_millis(1100));
    assert!(sm.pending_turn().is_none());
    assert_eq!(sm.state(), TransportState::Ready);

    let _ = sm.on_ptt_down(Duration::from_secs(2)).unwrap();
    let press_id = sm.pending_turn().unwrap().press_id;
    let _ = sm.handle_event(
        CoreEvent::SpeechConfirmed { press_id },
        Duration::from_millis(2200),
    );
    let actions = sm.handle_event(
        CoreEvent::Tick,
        Duration::from_secs(4) + Duration::from_millis(10),
    );
    assert!(sm.pending_turn().is_none());
    assert_eq!(sm.state(), TransportState::Ready);
    assert_eq!(sm.safety_gate().output_mode(), OutputGateMode::Silence);
    assert!(actions
        .iter()
        .any(|a| matches!(a, CoreAction::EmitAlert(e) if e.code == "LANGUAGE_WAIT_TIMEOUT")));
}

/// [TC-CORE-014] [F2-AC4] [F2-E5] [TR21]
#[test]
fn pending_turn_promotes_and_continues_streaming_when_candidate_ready_while_held() {
    let mut sm = CoreStateMachine::new();
    let conn1 = boot_to_ready(&mut sm, Duration::from_secs(0));

    let (ja_ver, _) = sm
        .set_target_language("ja", Duration::from_secs(1))
        .unwrap();
    let _ = sm.on_ptt_down(Duration::from_secs(1)).unwrap();
    let ja_conn = sm.standby_conn_gen().unwrap();

    let actions = sm.handle_event(
        CoreEvent::StandbySetupComplete {
            conn_gen: ja_conn,
            lang_ver: ja_ver,
        },
        Duration::from_millis(1500),
    );
    assert!(sm.pending_turn().is_none());
    assert_eq!(sm.state(), TransportState::Translating);
    assert_eq!(sm.active_conn_gen(), Some(ja_conn));
    assert_eq!(sm.active_lang_ver(), ja_ver);
    assert_eq!(sm.safety_gate().output_mode(), OutputGateMode::Translated);
    assert!(actions
        .iter()
        .any(|a| matches!(a, CoreAction::CloseConnection { conn_gen } if *conn_gen == conn1)));
    assert!(actions.iter().any(
        |a| matches!(a, CoreAction::FlushPendingTurnAndContinue { conn_gen, .. } if *conn_gen == ja_conn)
    ));
}

/// [TC-CORE-015] [F2-AC4] [F2-E10] [TR21]
#[test]
fn language_change_mid_turn_defers_until_ready_and_candidate_failure_aborts_pending_turn() {
    let mut sm = CoreStateMachine::new();
    let conn1 = boot_to_ready(&mut sm, Duration::from_secs(0));

    // Switch language during active Translating -> current turn stays on conn1 (en)!
    let _ = sm.on_ptt_down(Duration::from_secs(1)).unwrap();
    let press_id = sm.active_press_id().unwrap();
    let _ = sm.handle_event(
        CoreEvent::SpeechConfirmed { press_id },
        Duration::from_millis(1100),
    );
    let (fr_ver, _) = sm
        .set_target_language("fr", Duration::from_millis(1200))
        .unwrap();
    let fr_conn = sm.standby_conn_gen().unwrap();
    let _ = sm.handle_event(
        CoreEvent::StandbySetupComplete {
            conn_gen: fr_conn,
            lang_ver: fr_ver,
        },
        Duration::from_millis(1300),
    );
    assert_eq!(sm.active_conn_gen(), Some(conn1));
    assert_eq!(sm.active_lang_ver(), 1);

    // Release -> Tail -> TailRenderConfirmed -> Ready auto-promotes fr_conn!
    let turn1 = sm.active_turn_gen();
    let _ = sm.on_ptt_up(Duration::from_millis(1500));
    assert_eq!(sm.state(), TransportState::Tail);
    let _ = sm.handle_event(
        CoreEvent::TailRenderConfirmed { turn_gen: turn1 },
        Duration::from_millis(2000),
    );
    assert_eq!(sm.state(), TransportState::Ready);
    assert_eq!(sm.active_conn_gen(), Some(fr_conn));
    assert_eq!(sm.active_lang_ver(), fr_ver);

    // Candidate connection failure while PendingTurn is waiting -> emits alert & returns Ready.
    let (_de_ver, _) = sm
        .set_target_language("de", Duration::from_secs(3))
        .unwrap();
    let _ = sm.on_ptt_down(Duration::from_secs(3)).unwrap();
    let de_conn = sm.standby_conn_gen().unwrap();
    let fail_actions = sm.handle_event(
        CoreEvent::ConnectionLost {
            conn_gen: de_conn,
            reason: "candidate tls error".into(),
        },
        Duration::from_millis(3200),
    );
    assert!(sm.pending_turn().is_none());
    assert_eq!(sm.state(), TransportState::Ready);
    assert_eq!(sm.safety_gate().output_mode(), OutputGateMode::Silence);
    assert!(!sm.safety_gate().is_capture_open());
    assert!(fail_actions
        .iter()
        .any(|a| matches!(a, CoreAction::EmitAlert(e) if e.code == "LANGUAGE_CANDIDATE_FAILED")));
}

/// [TC-CORE-030] [F3-AC3] [TR19] [TR21]
#[test]
fn pending_turn_timeout_and_candidate_drop_close_capture_gate_synchronously() {
    let mut sm = CoreStateMachine::new();
    let _ = boot_to_ready(&mut sm, Duration::from_secs(0));

    // 1. PendingTurn deadline timeout closes capture_open & silence gate
    let _ = sm
        .set_target_language("ja", Duration::from_secs(1))
        .unwrap();
    let _ = sm.on_ptt_down(Duration::from_secs(1)).unwrap();
    assert!(sm.safety_gate().is_capture_open());
    let press_id = sm.pending_turn().unwrap().press_id;
    let _ = sm.handle_event(
        CoreEvent::SpeechConfirmed { press_id },
        Duration::from_millis(1200),
    );
    let _ = sm.handle_event(CoreEvent::Tick, Duration::from_secs(4));
    assert_eq!(sm.state(), TransportState::Ready);
    assert_eq!(sm.safety_gate().output_mode(), OutputGateMode::Silence);
    assert!(!sm.safety_gate().is_capture_open());

    // 2. Standby candidate drop during PendingTurn closes capture_open & silence gate
    let _ = sm
        .set_target_language("de", Duration::from_secs(5))
        .unwrap();
    let _ = sm.on_ptt_down(Duration::from_secs(5)).unwrap();
    assert!(sm.safety_gate().is_capture_open());
    let de_conn = sm.standby_conn_gen().unwrap();
    let _ = sm.handle_event(
        CoreEvent::ConnectionLost {
            conn_gen: de_conn,
            reason: "candidate drop".into(),
        },
        Duration::from_millis(5200),
    );
    assert_eq!(sm.state(), TransportState::Ready);
    assert_eq!(sm.safety_gate().output_mode(), OutputGateMode::Silence);
    assert!(!sm.safety_gate().is_capture_open());
}

/// [TC-CORE-034] [F3-AC3] [TR19] [TR21]
#[test]
fn tail_disconnect_with_pending_turn_clears_pending_and_blocks_illegal_reopen() {
    let mut sm = CoreStateMachine::new();
    let conn1 = boot_to_ready(&mut sm, Duration::from_secs(0));

    let (ja_ver, prewarm) = sm
        .set_target_language("ja", Duration::from_secs(1))
        .unwrap();
    assert!(prewarm
        .iter()
        .any(|a| matches!(a, CoreAction::PrewarmStandby { lang_ver, .. } if *lang_ver == ja_ver)));

    let _ = sm.on_ptt_down(Duration::from_secs(1)).unwrap();
    let press_id = sm.pending_turn().unwrap().press_id;
    let _ = sm.handle_event(
        CoreEvent::SpeechConfirmed { press_id },
        Duration::from_millis(1200),
    );
    let _ = sm.on_ptt_up(Duration::from_millis(1400));
    assert_eq!(sm.state(), TransportState::Tail);
    let ja_conn = sm.standby_conn_gen().unwrap();

    // Primary drops during Tail -> must clear pending_turn & emit DiscardPendingAudio.
    let lost_actions = sm.handle_event(
        CoreEvent::ConnectionLost {
            conn_gen: conn1,
            reason: "tail drop".into(),
        },
        Duration::from_millis(1500),
    );
    assert_eq!(sm.state(), TransportState::PassthroughIdle);
    assert!(sm.pending_turn().is_none());
    assert!(lost_actions
        .iter()
        .any(|a| matches!(a, CoreAction::DiscardPendingAudio)));

    // Late StandbySetupComplete must NOT illegally open Translated output in PassthroughIdle.
    let late = sm.handle_event(
        CoreEvent::StandbySetupComplete {
            conn_gen: ja_conn,
            lang_ver: ja_ver,
        },
        Duration::from_millis(1600),
    );
    assert!(!late.iter().any(|a| matches!(
        a,
        CoreAction::FlushPendingTurnAndEnd { .. } | CoreAction::FlushPendingTurnAndContinue { .. }
    )));
    assert_eq!(sm.safety_gate().output_mode(), OutputGateMode::Silence);
}
