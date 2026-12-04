use std::time::Duration;

use sonlo_core::state_machine::{
    CoreAction, CoreEvent, CoreStateMachine, MAX_STANDBY_RETRIES, STANDBY_TTL,
};
use sonlo_core::types::TransportState;

use crate::common::boot_to_ready;

/// [TC-CORE-016] [F2-AC5] [F2-E12] [F2-E15] [TR22]
#[test]
fn idle_go_away_promotes_seamlessly_while_active_turn_disconnect_degrades_to_passthrough() {
    let mut sm = CoreStateMachine::new();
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

    // Active turn with ready standby -> MUST stay on primary; if primary drops, MUST NOT promote clean standby!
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
    assert_eq!(sm.state(), TransportState::PassthroughLive);
    assert!(!sm.is_billing_notice_active());

    // ReadyDeferred standby2 also drops -> releasing PTT must land in PassthroughIdle, NOT Ready!
    let _ = sm.handle_event(
        CoreEvent::ConnectionLost {
            conn_gen: standby2,
            reason: "standby dropped too".into(),
        },
        Duration::from_secs(604),
    );
    assert_eq!(sm.state(), TransportState::PassthroughLive);
    let _ = sm.on_ptt_up(Duration::from_secs(605));
    assert_eq!(sm.state(), TransportState::PassthroughIdle);
}

/// [TC-CORE-017] [F2-AC5] [TR6] [TR22]
#[test]
fn go_away_delayed_prewarm_retry_limits_and_standby_ttl_expiry() {
    let mut sm = CoreStateMachine::new();
    let conn1 = boot_to_ready(&mut sm, Duration::from_secs(0));
    let lang_ver = sm.active_lang_ver();

    // GoAway with time_left = 30s schedules prewarm for now + 20s (not immediately).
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

    // Fail standby MAX_STANDBY_RETRIES + 1 times -> keeps healthy primary in Ready and warns.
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
    // Subsequent ticks MUST NOT spawn an infinite standby reconnect storm once retries are exhausted.
    let post_exhaust_tick = sm.handle_event(CoreEvent::Tick, Duration::from_secs(130));
    assert!(!post_exhaust_tick
        .iter()
        .any(|a| matches!(a, CoreAction::PrewarmStandby { .. })));
    assert!(sm.standby_conn_gen().is_none());

    // Standby TTL expiration (4 min) closes stale standby cleanly.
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

/// [TC-CORE-018] [F4-AC4] [F4-E4] [F4-E5] [F4-E9]
#[test]
fn manual_reconnect_recovers_immediately_when_idle_or_defers_until_ptt_up_when_live() {
    let mut sm = CoreStateMachine::new();
    let conn1 = boot_to_ready(&mut sm, Duration::from_secs(0));

    // Drop into PassthroughIdle
    let _ = sm.handle_event(
        CoreEvent::ConnectionLost {
            conn_gen: conn1,
            reason: "offline".into(),
        },
        Duration::from_secs(1),
    );
    assert_eq!(sm.state(), TransportState::PassthroughIdle);

    // Reconnect attempt fails -> stays in PassthroughIdle with RECONNECT_FAILED alert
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

    // Reconnect succeeds while idle -> immediately clears alerts and returns Ready (F4-E4)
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

    // Drop again, start speaking in PassthroughLive, reconnect completes mid-speech -> defers until PTT Up (F4-E9)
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
    // Must remain PassthroughLive while key is still held!
    assert_eq!(sm.state(), TransportState::PassthroughLive);

    // Release key -> promotes rec3 and returns Ready cleanly!
    let up_actions = sm.on_ptt_up(Duration::from_secs(10));
    assert_eq!(sm.state(), TransportState::Ready);
    assert_eq!(sm.active_conn_gen(), Some(rec3));
    assert!(up_actions
        .iter()
        .any(|a| matches!(a, CoreAction::ClearAlerts)));
}
