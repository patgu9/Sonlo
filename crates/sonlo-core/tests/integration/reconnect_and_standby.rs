use std::time::Duration;

use sonlo_core::state_machine::{
    CoreAction, CoreEvent, CoreStateMachine, MAX_STANDBY_RETRIES, STANDBY_TTL,
};
use sonlo_core::types::TransportState;

use crate::common::boot_to_ready;

/// [TC-CORE-016]
#[test]
fn idle_go_away_promotes_seamlessly_while_active_turn_disconnect_requires_fresh_press() {
    let mut sm = CoreStateMachine::with_offline_voice_policy(
        sonlo_core::OfflineVoicePolicy::AllowOnFreshPress,
    );
    let conn1 = boot_to_ready(&mut sm, Duration::from_secs(0));
    let lang_ver = sm.active_lang_ver();

    let actions = sm.handle_event(
        CoreEvent::GoAway {
            conn_gen: conn1,
            time_left: Duration::from_secs(8),
        },
        Duration::from_secs(500),
    );
    assert!(actions
        .iter()
        .any(|a| matches!(a, CoreAction::PrewarmStandby { lang_ver: lv, .. } if *lv == lang_ver)));

    let standby1 = sm.standby_conn_gen().expect("standby started");
    let _ = sm.handle_event(
        CoreEvent::StandbySetupComplete {
            conn_gen: standby1,
            lang_ver,
        },
        Duration::from_secs(501),
    );
    assert_eq!(sm.state(), TransportState::Ready);
    assert_eq!(sm.active_conn_gen(), Some(standby1));

    let _ = sm.on_ptt_down(Duration::from_secs(600)).unwrap();
    let press_id = sm.active_press_id().unwrap();
    let _ = sm.handle_event(
        CoreEvent::SpeechConfirmed { press_id },
        Duration::from_secs(600) + Duration::from_millis(150),
    );
    let _ = sm.handle_event(
        CoreEvent::GoAway {
            conn_gen: standby1,
            time_left: Duration::from_secs(8),
        },
        Duration::from_secs(601),
    );
    let standby2 = sm.standby_conn_gen().expect("standby2 started");
    let _ = sm.handle_event(
        CoreEvent::StandbySetupComplete {
            conn_gen: standby2,
            lang_ver,
        },
        Duration::from_secs(602),
    );
    assert_eq!(sm.active_conn_gen(), Some(standby1));

    let _ = sm.handle_event(
        CoreEvent::ConnectionLost {
            conn_gen: standby1,
            reason: "mid-turn hard drop".into(),
        },
        Duration::from_secs(603),
    );
    assert_eq!(sm.state(), TransportState::PassthroughIdle);
    assert!(!sm.is_billing_notice_active());
    assert!(sm.requires_key_zero_before_rearm());
    assert!(!sm.safety_gate().is_capture_open());

    let _ = sm.handle_event(
        CoreEvent::ConnectionLost {
            conn_gen: standby2,
            reason: "standby dropped too".into(),
        },
        Duration::from_secs(604),
    );
    assert_eq!(sm.state(), TransportState::PassthroughIdle);
    let _ = sm.on_ptt_up(Duration::from_secs(605));
    assert_eq!(sm.state(), TransportState::PassthroughIdle);
}

/// [TC-CORE-017]
#[test]
fn go_away_delayed_prewarm_retry_limits_and_standby_ttl_expiry() {
    let mut sm = CoreStateMachine::new();
    let conn1 = boot_to_ready(&mut sm, Duration::from_secs(0));
    let lang_ver = sm.active_lang_ver();

    let actions = sm.handle_event(
        CoreEvent::GoAway {
            conn_gen: conn1,
            time_left: Duration::from_secs(30),
        },
        Duration::from_secs(100),
    );
    assert!(!actions
        .iter()
        .any(|a| matches!(a, CoreAction::PrewarmStandby { .. })));

    let early = sm.handle_event(CoreEvent::Tick, Duration::from_secs(119));
    assert!(!early
        .iter()
        .any(|a| matches!(a, CoreAction::PrewarmStandby { .. })));

    let due = sm.handle_event(CoreEvent::Tick, Duration::from_secs(120));
    assert!(due
        .iter()
        .any(|a| matches!(a, CoreAction::PrewarmStandby { .. })));

    for attempt in 0..=MAX_STANDBY_RETRIES {
        let s_cg = sm.standby_conn_gen().expect("standby active");
        let res = sm.handle_event(
            CoreEvent::ConnectionLost {
                conn_gen: s_cg,
                reason: format!("prewarm fail #{attempt}"),
            },
            Duration::from_secs(121 + u64::from(attempt)),
        );
        assert_eq!(sm.state(), TransportState::Ready);
        assert_eq!(sm.active_conn_gen(), Some(conn1));
        if attempt < MAX_STANDBY_RETRIES {
            assert!(res
                .iter()
                .any(|a| matches!(a, CoreAction::PrewarmStandby { .. })));
        } else {
            assert!(res.iter().any(
                |a| matches!(a, CoreAction::EmitAlert(e) if e.code == "STANDBY_PREWARM_EXHAUSTED")
            ));
        }
    }
    let post_exhaust_tick = sm.handle_event(CoreEvent::Tick, Duration::from_secs(130));
    assert!(!post_exhaust_tick
        .iter()
        .any(|a| matches!(a, CoreAction::PrewarmStandby { .. })));
    assert!(sm.standby_conn_gen().is_none());

    let mut sm2 = CoreStateMachine::new();
    let c1 = boot_to_ready(&mut sm2, Duration::from_secs(0));
    let _ = sm2.on_ptt_down(Duration::from_secs(1)).unwrap();
    let _ = sm2.handle_event(
        CoreEvent::GoAway {
            conn_gen: c1,
            time_left: Duration::from_secs(8),
        },
        Duration::from_secs(2),
    );
    let s1 = sm2.standby_conn_gen().unwrap();
    let _ = sm2.handle_event(
        CoreEvent::StandbySetupComplete {
            conn_gen: s1,
            lang_ver,
        },
        Duration::from_secs(3),
    );
    let exp_actions = sm2.handle_event(CoreEvent::Tick, Duration::from_secs(3) + STANDBY_TTL);
    assert!(exp_actions
        .iter()
        .any(|a| matches!(a, CoreAction::CloseConnection { conn_gen } if *conn_gen == s1)));
}

/// [TC-CORE-018]
#[test]
fn manual_reconnect_recovers_immediately_when_idle_or_defers_until_ptt_up_when_live() {
    let mut sm = CoreStateMachine::with_offline_voice_policy(
        sonlo_core::OfflineVoicePolicy::AllowOnFreshPress,
    );
    let conn1 = boot_to_ready(&mut sm, Duration::from_secs(0));

    let _ = sm.handle_event(
        CoreEvent::ConnectionLost {
            conn_gen: conn1,
            reason: "offline".into(),
        },
        Duration::from_secs(1),
    );
    assert_eq!(sm.state(), TransportState::PassthroughIdle);

    let _ = sm.reconnect(Duration::from_secs(2)).unwrap();
    let rec1 = sm.standby_conn_gen().unwrap();
    let fail_actions = sm.handle_event(
        CoreEvent::ConnectionLost {
            conn_gen: rec1,
            reason: "still offline".into(),
        },
        Duration::from_secs(3),
    );
    assert_eq!(sm.state(), TransportState::PassthroughIdle);
    assert!(fail_actions
        .iter()
        .any(|a| matches!(a, CoreAction::EmitAlert(e) if e.code == "RECONNECT_FAILED")));

    let _ = sm.reconnect(Duration::from_secs(4)).unwrap();
    let rec2 = sm.standby_conn_gen().unwrap();
    let ok_actions = sm.handle_event(
        CoreEvent::StandbySetupComplete {
            conn_gen: rec2,
            lang_ver: sm.requested_lang_ver(),
        },
        Duration::from_secs(5),
    );
    assert_eq!(sm.state(), TransportState::Ready);
    assert!(ok_actions
        .iter()
        .any(|a| matches!(a, CoreAction::ClearAlerts)));

    let _ = sm.handle_event(
        CoreEvent::ConnectionLost {
            conn_gen: rec2,
            reason: "drop2".into(),
        },
        Duration::from_secs(6),
    );
    let _ = sm.on_ptt_down(Duration::from_secs(7)).unwrap();
    assert_eq!(sm.state(), TransportState::PassthroughLive);
    let _ = sm.reconnect(Duration::from_secs(8)).unwrap();
    let rec3 = sm.standby_conn_gen().unwrap();
    let _ = sm.handle_event(
        CoreEvent::StandbySetupComplete {
            conn_gen: rec3,
            lang_ver: sm.requested_lang_ver(),
        },
        Duration::from_secs(9),
    );
    assert_eq!(sm.state(), TransportState::PassthroughLive);

    let up_actions = sm.on_ptt_up(Duration::from_secs(10));
    assert_eq!(sm.state(), TransportState::Ready);
    assert_eq!(sm.active_conn_gen(), Some(rec3));
    assert!(up_actions
        .iter()
        .any(|a| matches!(a, CoreAction::ClearAlerts)));
}

/// [TC-CORE-090]
#[test]
fn offline_denied_or_interrupted_press_requires_up_after_reconnect() {
    for held in [false, true] {
        let mut sm = CoreStateMachine::new();
        let now = Duration::ZERO;
        let conn_gen = boot_to_ready(&mut sm, now);
        if held {
            sm.on_ptt_down(now).unwrap();
        }
        sm.handle_event(
            CoreEvent::ConnectionLost {
                conn_gen,
                reason: "offline".into(),
            },
            now,
        );
        assert_eq!(sm.state(), TransportState::OfflineMuted);
        assert!(sm.on_ptt_down(now).is_err());
        assert!(!sm.safety_gate().is_capture_open());
        assert!(sm.requires_key_zero_before_rearm());
        sm.reconnect(now).unwrap();
        sm.handle_event(
            CoreEvent::StandbySetupComplete {
                conn_gen: sm.standby_conn_gen().unwrap(),
                lang_ver: sm.requested_lang_ver(),
            },
            now,
        );
        assert_eq!(sm.state(), TransportState::Ready);
        assert!(sm.on_ptt_down(now).is_err());
        assert!(!sm.safety_gate().is_capture_open());
        sm.on_ptt_up(now);
        sm.on_ptt_down(now).unwrap();
        assert_eq!(sm.state(), TransportState::Translating);
    }
}

/// [TC-CORE-092]
#[test]
fn offline_marker_after_synchronous_cutoff_does_not_claim_output() {
    let mut sm = CoreStateMachine::with_offline_voice_policy(
        sonlo_core::OfflineVoicePolicy::AllowOnFreshPress,
    );
    let conn_gen = boot_to_ready(&mut sm, Duration::ZERO);
    sm.handle_event(
        CoreEvent::ConnectionLost {
            conn_gen,
            reason: "drop".into(),
        },
        Duration::ZERO,
    );
    sm.on_ptt_down(Duration::ZERO).unwrap();
    sm.safety_gate().sync_force_close_all();
    sm.handle_event(
        CoreEvent::PassthroughFirstNonZeroSample {
            turn_gen: sm.active_turn_gen(),
        },
        Duration::ZERO,
    );
    assert!(sm.transcript_snapshot().entries.is_empty());
}
