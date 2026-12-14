use std::time::Duration;

use sonlo_core::state_machine::{CoreAction, CoreEvent, CoreStateMachine};
use sonlo_core::types::{ForceReleaseReason, OutputGateMode, TransportState};

use crate::common::{boot_to_ready, ready_preflight};

/// [TC-CORE-020]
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

/// [TC-CORE-021]
#[test]
fn tail_idle_and_absolute_timeouts_and_detached_tail_faults_are_isolated() {
    let mut sm = CoreStateMachine::new();
    let conn1 = boot_to_ready(&mut sm, Duration::from_secs(0));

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
    assert_eq!(sm.state(), TransportState::OfflineMuted);
    assert_eq!(sm.safety_gate().output_mode(), OutputGateMode::Silence);
    assert!(fatal_actions
        .iter()
        .any(|a| matches!(a, CoreAction::EmitAlert(e) if e.code == "TAIL_ABSOLUTE_TIMEOUT")));
}

/// [TC-CORE-093] Losing the primary seals all partial entries and retires the warmed socket.
#[test]
fn offline_primary_loss_finalizes_detached_turns_and_closes_standby() {
    use sonlo_core::transcript::TranscriptDeltaOp;
    let mut sm = CoreStateMachine::new();
    boot_to_ready(&mut sm, Duration::ZERO);
    let mut connections = Vec::new();
    for index in 1..=3 {
        let now = Duration::from_secs(index);
        sm.on_ptt_down(now).unwrap();
        let conn_gen = sm.active_conn_gen().unwrap();
        connections.push(conn_gen);
        if index > 1 {
            sm.handle_event(
                CoreEvent::SetupComplete {
                    conn_gen,
                    lang_ver: sm.active_lang_ver(),
                    preflight_recheck: ready_preflight(),
                },
                now,
            );
        }
        sm.handle_event(
            CoreEvent::SpeechConfirmed {
                press_id: sm.active_press_id().unwrap(),
            },
            now,
        );
        sm.handle_event(
            CoreEvent::TranscriptionFragment {
                conn_gen,
                turn_gen: sm.active_turn_gen(),
                audio_offset_ms: Some(10),
                is_input: true,
                text: format!("partial {index}"),
                language_code: None,
                finished: false,
            },
            now,
        );
        if index < 3 {
            sm.on_ptt_up(now);
        }
    }
    let primary = connections.pop().unwrap();
    let now = Duration::from_secs(4);
    sm.handle_event(
        CoreEvent::GoAway {
            conn_gen: primary,
            time_left: Duration::from_secs(8),
        },
        now,
    );
    let standby = sm.standby_conn_gen().unwrap();
    sm.handle_event(
        CoreEvent::StandbySetupComplete {
            conn_gen: standby,
            lang_ver: sm.active_lang_ver(),
        },
        now,
    );
    assert_eq!(sm.draining_tail_count(), 2);
    assert_eq!(sm.active_conn_gen(), Some(primary));
    let actions = sm.handle_event(
        CoreEvent::ConnectionLost {
            conn_gen: primary,
            reason: "lost".into(),
        },
        now,
    );
    assert_eq!(sm.state(), TransportState::OfflineMuted);
    assert_eq!(sm.draining_tail_count(), 0);
    let entries = sm.transcript_snapshot().entries;
    assert_eq!(entries.len(), 3);
    for entry in entries {
        assert!(entry.finalized);
        assert_eq!(actions.iter().filter(|a| matches!(a, CoreAction::TranscriptDelta(d)
            if matches!(d.op, TranscriptDeltaOp::Finalized { entry_id } if entry_id == entry.entry_id))).count(), 1);
    }
    connections.push(standby);
    for lost in connections {
        assert_eq!(
            actions
                .iter()
                .filter(
                    |a| matches!(a, CoreAction::CloseConnection { conn_gen } if *conn_gen == lost)
                )
                .count(),
            1
        );
    }
    assert_eq!(sm.standby_conn_gen(), None);
    sm.on_ptt_up(now);
    sm.reconnect(now).unwrap();
    let fresh = sm.standby_conn_gen().unwrap();
    assert_ne!(fresh, standby);
    sm.handle_event(
        CoreEvent::StandbySetupComplete {
            conn_gen: fresh,
            lang_ver: sm.requested_lang_ver(),
        },
        now,
    );
    assert_eq!(sm.state(), TransportState::Ready);
    sm.on_ptt_down(now).unwrap();
    assert_eq!(sm.state(), TransportState::Translating);
}

fn offline_tail_failure(timeout: bool, detached: bool) {
    let mut sm = CoreStateMachine::new();
    let old = boot_to_ready(&mut sm, Duration::ZERO);
    let now = Duration::from_secs(1);
    sm.on_ptt_down(now).expect("first press");
    let turn_gen = sm.active_turn_gen();
    sm.handle_event(
        CoreEvent::SpeechConfirmed {
            press_id: sm.active_press_id().expect("active press"),
        },
        now,
    );
    if detached {
        sm.on_ptt_up(now);
        sm.on_ptt_down(now).expect("overlapping press");
        sm.handle_event(
            CoreEvent::SetupComplete {
                conn_gen: sm.active_conn_gen().expect("new primary"),
                lang_ver: sm.active_lang_ver(),
                preflight_recheck: ready_preflight(),
            },
            now,
        );
    }
    let primary = sm.active_conn_gen().expect("active primary");
    sm.handle_event(
        CoreEvent::GoAway {
            conn_gen: primary,
            time_left: Duration::from_secs(8),
        },
        now,
    );
    let standby = sm.standby_conn_gen().expect("prewarmed standby");
    let lang_ver = sm.active_lang_ver();
    sm.handle_event(
        CoreEvent::StandbySetupComplete {
            conn_gen: standby,
            lang_ver,
        },
        now,
    );
    if !detached {
        sm.on_ptt_up(now);
        assert_eq!(sm.state(), TransportState::Tail);
    }
    assert_eq!(sm.standby_conn_gen(), Some(standby));
    let failure = if timeout {
        CoreEvent::TailAbsoluteTimeout {
            conn_gen: old,
            turn_gen,
        }
    } else {
        CoreEvent::ConnectionLost {
            conn_gen: old,
            reason: "lost".into(),
        }
    };
    let actions = sm.handle_event(failure, now);
    let closed = actions
        .iter()
        .filter_map(|action| match action {
            CoreAction::CloseConnection { conn_gen } => Some(*conn_gen),
            _ => None,
        })
        .collect::<Vec<_>>();
    if detached {
        assert_eq!(sm.state(), TransportState::Translating);
        assert_eq!(sm.active_conn_gen(), Some(primary));
        assert_eq!(sm.standby_conn_gen(), Some(standby));
        assert!(!closed.contains(&primary) && !closed.contains(&standby));
    } else {
        assert_eq!(sm.state(), TransportState::OfflineMuted);
        assert_eq!(closed.iter().filter(|&&cg| cg == standby).count(), 1);
        assert_eq!(sm.standby_conn_gen(), None);
        sm.handle_event(
            CoreEvent::StandbySetupComplete {
                conn_gen: standby,
                lang_ver,
            },
            now,
        );
        assert_eq!(sm.state(), TransportState::OfflineMuted);
        assert_eq!(sm.active_conn_gen(), None);
        assert_eq!(sm.standby_conn_gen(), None);
    }
}

/// [TC-CORE-094] Only a primary tail disconnect retires the warm standby.
#[test]
fn offline_tail_disconnect_closes_only_primary_standby() {
    offline_tail_failure(false, true);
    offline_tail_failure(false, false);
}

/// [TC-CORE-095] The absolute deadline has the same ownership boundary.
#[test]
fn offline_tail_timeout_closes_only_primary_standby() {
    offline_tail_failure(true, true);
    offline_tail_failure(true, false);
}
