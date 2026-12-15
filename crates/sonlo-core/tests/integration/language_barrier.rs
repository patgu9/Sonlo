use std::time::Duration;

use sonlo_core::state_machine::{CoreAction, CoreEvent, CoreStateMachine};
use sonlo_core::types::{ForceReleaseReason, OutputGateMode, TransportState, WaitReason};

use crate::common::boot_to_ready;

/// [TC-CORE-012]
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

/// [TC-CORE-013]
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

/// [TC-CORE-014]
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

/// [TC-CORE-015]
#[test]
fn language_change_mid_turn_defers_until_ready_and_candidate_failure_aborts_pending_turn() {
    let mut sm = CoreStateMachine::new();
    let conn1 = boot_to_ready(&mut sm, Duration::from_secs(0));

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

/// [TC-CORE-030]
#[test]
fn pending_turn_timeout_and_candidate_drop_close_capture_gate_synchronously() {
    let mut sm = CoreStateMachine::new();
    let _ = boot_to_ready(&mut sm, Duration::from_secs(0));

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

    assert!(sm.on_ptt_down(Duration::from_secs(4)).is_err());
    sm.on_ptt_up(Duration::from_secs(4));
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

/// [TC-CORE-034]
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

    let lost_actions = sm.handle_event(
        CoreEvent::ConnectionLost {
            conn_gen: conn1,
            reason: "tail drop".into(),
        },
        Duration::from_millis(1500),
    );
    assert_eq!(sm.state(), TransportState::OfflineMuted);
    assert!(sm.pending_turn().is_none());
    assert!(lost_actions
        .iter()
        .any(|a| matches!(a, CoreAction::DiscardPendingAudio)));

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

/// [TC-CORE-091]
#[test]
fn offline_setup_at_deadline_before_tick_discards_pending_speech() {
    for released in [false, true] {
        let mut sm = CoreStateMachine::new();
        boot_to_ready(&mut sm, Duration::ZERO);
        let (lang_ver, _) = sm.set_target_language("ja", Duration::ZERO).unwrap();
        sm.on_ptt_down(Duration::ZERO).unwrap();
        let conn_gen = sm.standby_conn_gen().unwrap();
        let press_id = sm.active_press_id().unwrap();
        sm.handle_event(CoreEvent::SpeechConfirmed { press_id }, Duration::ZERO);
        if released {
            sm.on_ptt_up(Duration::from_secs(1));
        }
        let actions = sm.handle_event(
            CoreEvent::StandbySetupComplete { conn_gen, lang_ver },
            Duration::from_secs(2),
        );
        assert!(actions.contains(&CoreAction::DiscardPendingAudio));
        assert!(!actions.iter().any(|a| matches!(
            a,
            CoreAction::FlushPendingTurnAndContinue { .. }
                | CoreAction::FlushPendingTurnAndEnd { .. }
        )));
        assert!(!sm.safety_gate().is_capture_open());
        assert_eq!(sm.requires_key_zero_before_rearm(), !released);
    }
}

fn failed_idle_switch(sm: &mut CoreStateMachine) -> (u64, u64) {
    let primary = boot_to_ready(sm, Duration::ZERO);
    let (lang_ver, _) = sm
        .set_target_language("ja", Duration::from_secs(1))
        .expect("idle session should accept a switch to Japanese");
    let failed = sm.standby_conn_gen().expect("Japanese candidate");
    let actions = sm.handle_event(
        CoreEvent::ConnectionLost {
            conn_gen: failed,
            reason: "setup rejected".into(),
        },
        Duration::from_secs(2),
    );
    let retry = sm
        .standby_conn_gen()
        .expect("idle switch needs a retry generation");
    assert_ne!(retry, failed);
    assert!(actions.iter().any(|action| matches!(
        action,
        CoreAction::PrewarmStandby { conn_gen, lang_ver: version, target_language }
            if *conn_gen == retry && *version == lang_ver && target_language == "ja"
    )));
    sm.handle_event(
        CoreEvent::StandbySetupComplete {
            conn_gen: failed,
            lang_ver,
        },
        Duration::from_secs(3),
    );
    assert_eq!(sm.state(), TransportState::Ready);
    assert_eq!(sm.active_conn_gen(), Some(primary));
    assert_eq!(sm.active_lang_ver(), 1);
    assert_eq!(sm.standby_conn_gen(), Some(retry));
    (retry, lang_ver)
}

/// [TC-CORE-015]
#[test]
fn idle_switch_failed_setup_promotes_only_the_retry_generation() {
    let mut sm = CoreStateMachine::new();
    let (conn_gen, lang_ver) = failed_idle_switch(&mut sm);
    sm.handle_event(
        CoreEvent::StandbySetupComplete { conn_gen, lang_ver },
        Duration::from_secs(4),
    );
    assert_eq!(sm.active_conn_gen(), Some(conn_gen));
    assert_eq!(sm.active_lang_ver(), lang_ver);
    assert_eq!(sm.standby_conn_gen(), None);
}

/// [TC-CORE-015]
#[test]
fn idle_switch_superseded_retry_keeps_the_new_candidate() {
    let mut sm = CoreStateMachine::new();
    let (conn_gen, lang_ver) = failed_idle_switch(&mut sm);
    let primary = sm.active_conn_gen();
    sm.set_target_language("fr", Duration::from_secs(4))
        .unwrap();
    let fr = sm.standby_conn_gen().expect("French candidate");
    sm.handle_event(
        CoreEvent::StandbySetupComplete { conn_gen, lang_ver },
        Duration::from_secs(5),
    );
    assert_eq!(sm.active_conn_gen(), primary);
    assert_eq!(sm.active_lang_ver(), 1);
    assert_eq!(sm.standby_conn_gen(), Some(fr));
}

/// [TC-CORE-015]
#[test]
fn idle_switch_screen_lock_and_stop_keep_late_retry_muted() {
    let mut sm = CoreStateMachine::new();
    let (conn_gen, lang_ver) = failed_idle_switch(&mut sm);
    sm.force_release_ptt(ForceReleaseReason::ScreenLock, Duration::from_secs(4));
    assert!(!sm.safety_gate().is_capture_open());
    assert_eq!(sm.safety_gate().output_mode(), OutputGateMode::Silence);
    sm.stop_session(Duration::from_secs(7));
    sm.handle_event(
        CoreEvent::StandbySetupComplete { conn_gen, lang_ver },
        Duration::from_secs(8),
    );
    assert_eq!(sm.state(), TransportState::Disconnected);
    assert_eq!(sm.active_conn_gen(), None);
    assert_eq!(sm.active_lang_ver(), 1);
    assert!(!sm.safety_gate().is_capture_open());
    assert_eq!(sm.safety_gate().output_mode(), OutputGateMode::Silence);
}
