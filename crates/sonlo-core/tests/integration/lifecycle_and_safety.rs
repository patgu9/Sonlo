use std::time::Duration;

use sonlo_core::state_machine::{CoreAction, CoreEvent, CoreStateMachine};
use sonlo_core::types::{ForceReleaseReason, OutputGateMode, SonloError, TransportState};

use crate::common::{boot_to_ready, ready_model_config, ready_preflight};

/// [TC-CORE-005]
#[test]
fn seven_states_lifecycle_and_billing_notice_visibility() {
    let mut sm = CoreStateMachine::with_offline_voice_policy(
        sonlo_core::OfflineVoicePolicy::AllowOnFreshPress,
    );
    let t0 = Duration::from_secs(0);
    assert_eq!(sm.state(), TransportState::Disconnected);
    assert!(!sm.is_billing_notice_active());

    let conn_gen = boot_to_ready(&mut sm, t0);
    assert!(sm.is_billing_notice_active());

    let t1 = Duration::from_secs(1);
    let _ = sm.on_ptt_down(t1).expect("ptt down in ready");
    assert_eq!(sm.state(), TransportState::Translating);
    assert!(sm.is_billing_notice_active());

    let press_id = sm.active_press_id().expect("active press");
    let _ = sm.handle_event(
        CoreEvent::SpeechConfirmed { press_id },
        t1 + Duration::from_millis(180),
    );
    let _ = sm.on_ptt_up(t1 + Duration::from_millis(600));
    assert_eq!(sm.state(), TransportState::Tail);
    assert!(sm.is_billing_notice_active());

    let turn1_gen = sm.active_turn_gen();
    let ptt2_actions = sm
        .on_ptt_down(t1 + Duration::from_millis(700))
        .expect("non-interrupting next turn");
    assert_eq!(sm.state(), TransportState::Translating);
    assert_eq!(sm.draining_tail_count(), 1);
    assert!(ptt2_actions.iter().any(|a| matches!(
        a,
        CoreAction::DetachTailForDrain {
            conn_gen: c,
            turn_gen: t
        } if *c == conn_gen && *t == turn1_gen
    )));

    let drain_done_actions = sm.handle_event(
        CoreEvent::TailRenderConfirmed {
            turn_gen: turn1_gen,
        },
        t1 + Duration::from_millis(750),
    );
    assert_eq!(sm.draining_tail_count(), 0);
    assert!(drain_done_actions
        .iter()
        .any(|a| matches!(a, CoreAction::CloseConnection { conn_gen: c } if *c == conn_gen)));

    let active_conn2 = sm.active_conn_gen().expect("isolated conn for turn 2");
    let _ = sm.on_ptt_up(t1 + Duration::from_millis(800));
    assert_eq!(sm.state(), TransportState::Ready);

    let _ = sm.handle_event(
        CoreEvent::ConnectionLost {
            conn_gen: active_conn2,
            reason: "network down".into(),
        },
        Duration::from_secs(3),
    );
    assert_eq!(sm.state(), TransportState::PassthroughIdle);
    assert!(!sm.is_billing_notice_active());

    let _ = sm
        .on_ptt_down(Duration::from_secs(4))
        .expect("ptt down in passthrough");
    assert_eq!(sm.state(), TransportState::PassthroughLive);
    assert!(!sm.is_billing_notice_active());
    let _ = sm.on_ptt_up(Duration::from_secs(5));
    assert_eq!(sm.state(), TransportState::PassthroughIdle);

    sm.stop_session(Duration::from_secs(6));
    assert_eq!(sm.state(), TransportState::Disconnected);
    assert!(!sm.is_billing_notice_active());
}

/// [TC-CORE-006]
#[test]
fn translating_lock_and_disconnect_races_always_land_in_passthrough_idle() {
    let mut sm = CoreStateMachine::with_offline_voice_policy(
        sonlo_core::OfflineVoicePolicy::AllowOnFreshPress,
    );
    let conn_gen = boot_to_ready(&mut sm, Duration::from_secs(0));

    let _ = sm.on_ptt_down(Duration::from_secs(1)).unwrap();
    let _ = sm.force_release_ptt(ForceReleaseReason::ScreenLock, Duration::from_secs(2));
    let _ = sm.handle_event(
        CoreEvent::ConnectionLost {
            conn_gen,
            reason: "concurrent disconnect".into(),
        },
        Duration::from_secs(2) + Duration::from_millis(1),
    );

    assert_eq!(sm.state(), TransportState::PassthroughIdle);
    assert!(!sm.safety_gate().is_capture_open());
    assert_eq!(sm.safety_gate().output_mode(), OutputGateMode::Silence);
    assert!(sm.requires_key_zero_before_rearm());

    assert_eq!(
        sm.on_ptt_down(Duration::from_secs(3)),
        Err(SonloError::KeyZeroRequiredBeforeRearm)
    );
    sm.set_physical_hotkey_pressed(false);
    assert!(!sm.requires_key_zero_before_rearm());
    assert!(sm.on_ptt_down(Duration::from_secs(4)).is_ok());
    assert_eq!(sm.state(), TransportState::PassthroughLive);

    let mut sm2 = CoreStateMachine::with_offline_voice_policy(
        sonlo_core::OfflineVoicePolicy::AllowOnFreshPress,
    );
    let conn2 = boot_to_ready(&mut sm2, Duration::from_secs(0));
    let _ = sm2.on_ptt_down(Duration::from_secs(1)).unwrap();
    sm2.safety_gate().sync_force_close_all();

    let _ = sm2.handle_event(
        CoreEvent::ConnectionLost {
            conn_gen: conn2,
            reason: "drop right after concurrent lock".into(),
        },
        Duration::from_millis(1050),
    );
    assert_eq!(sm2.state(), TransportState::PassthroughIdle);
    assert!(!sm2.safety_gate().is_capture_open());
    assert_eq!(sm2.safety_gate().output_mode(), OutputGateMode::Silence);
}

/// [TC-CORE-007]
#[test]
fn ptt_blocked_before_ready_and_recheck_or_release_races_enforce_silence() {
    let mut sm = CoreStateMachine::new();
    assert_eq!(
        sm.on_ptt_down(Duration::from_secs(0)),
        Err(SonloError::SessionNotReady)
    );

    let _ = sm
        .start_session(
            ready_preflight(),
            ready_model_config(),
            Duration::from_secs(0),
        )
        .unwrap();
    assert_eq!(
        sm.on_ptt_down(Duration::from_millis(50)),
        Err(SonloError::SessionNotReady)
    );
    assert_eq!(sm.safety_gate().output_mode(), OutputGateMode::Silence);

    let conn_gen = sm.active_conn_gen().unwrap();
    let mut bad_preflight = ready_preflight();
    bad_preflight.mic_permission_granted = false;
    let _ = sm.handle_event(
        CoreEvent::SetupComplete {
            conn_gen,
            lang_ver: sm.requested_lang_ver(),
            preflight_recheck: bad_preflight,
        },
        Duration::from_millis(200),
    );
    assert_eq!(sm.state(), TransportState::Disconnected);

    let _ = sm
        .start_session(
            ready_preflight(),
            ready_model_config(),
            Duration::from_secs(1),
        )
        .unwrap();
    let conn_gen2 = sm.active_conn_gen().unwrap();
    sm.stop_session(Duration::from_millis(1100));
    let late_actions = sm.handle_event(
        CoreEvent::SetupComplete {
            conn_gen: conn_gen2,
            lang_ver: sm.requested_lang_ver(),
            preflight_recheck: ready_preflight(),
        },
        Duration::from_millis(1200),
    );
    assert_eq!(sm.state(), TransportState::Disconnected);
    assert!(late_actions
        .iter()
        .any(|a| matches!(a, CoreAction::CloseConnection { conn_gen: c } if *c == conn_gen2)));

    let conn3 = boot_to_ready(&mut sm, Duration::from_secs(2));
    let _ = sm.on_ptt_down(Duration::from_secs(3)).unwrap();
    let press_id = sm.active_press_id().unwrap();
    let _ = sm.handle_event(
        CoreEvent::SpeechConfirmed { press_id },
        Duration::from_millis(3100),
    );
    let _ = sm.on_ptt_up(Duration::from_millis(3500));
    assert_eq!(sm.state(), TransportState::Tail);
    let _ = sm.handle_event(
        CoreEvent::ConnectionLost {
            conn_gen: conn3,
            reason: "drop after release".into(),
        },
        Duration::from_millis(3505),
    );
    assert_eq!(sm.state(), TransportState::OfflineMuted);
    assert_eq!(sm.safety_gate().output_mode(), OutputGateMode::Silence);
}

/// [TC-CORE-008]
#[test]
fn initial_connect_failure_returns_disconnected_and_stop_session_silences_active_turns() {
    let mut sm = CoreStateMachine::new();
    let _ = sm
        .start_session(
            ready_preflight(),
            ready_model_config(),
            Duration::from_secs(0),
        )
        .unwrap();
    let conn1 = sm.active_conn_gen().unwrap();

    let actions = sm.handle_event(
        CoreEvent::ConnectionLost {
            conn_gen: conn1,
            reason: "network timeout".into(),
        },
        Duration::from_secs(1),
    );
    assert_eq!(sm.state(), TransportState::Disconnected);
    assert!(actions
        .iter()
        .any(|a| matches!(a, CoreAction::EmitAlert(e) if e.code == "INITIAL_CONNECT_FAILED")));

    let _ = boot_to_ready(&mut sm, Duration::from_secs(2));
    let _ = sm.on_ptt_down(Duration::from_secs(3)).unwrap();
    let stop_actions = sm.stop_session(Duration::from_secs(4));
    assert_eq!(sm.state(), TransportState::Disconnected);
    assert!(!sm.is_billing_notice_active());
    assert_eq!(sm.safety_gate().output_mode(), OutputGateMode::Silence);
    assert!(stop_actions
        .iter()
        .any(|a| matches!(a, CoreAction::StopAllAudio)));
    assert!(stop_actions
        .iter()
        .any(|a| matches!(a, CoreAction::ClearAlerts)));
}

/// [TC-CORE-009]
#[test]
fn physical_mic_disconnect_mid_speech_silences_and_returns_ready() {
    let mut sm = CoreStateMachine::new();
    let _ = boot_to_ready(&mut sm, Duration::from_secs(0));
    let _ = sm.on_ptt_down(Duration::from_secs(1)).unwrap();
    assert_eq!(sm.state(), TransportState::Translating);

    let mut disconnected = ready_preflight();
    disconnected.physical_mic_valid = false;
    let _ = sm.handle_event(
        CoreEvent::DeviceStatusUpdated(disconnected),
        Duration::from_millis(1200),
    );
    assert_eq!(sm.state(), TransportState::Ready);
    assert!(!sm.safety_gate().is_capture_open());
    assert_eq!(sm.safety_gate().output_mode(), OutputGateMode::Silence);
    assert!(sm.requires_key_zero_before_rearm());
}

/// [TC-CORE-010]
#[test]
fn zero_physical_mics_blocks_ptt_until_device_reconnects() {
    let mut sm = CoreStateMachine::new();
    let _ = boot_to_ready(&mut sm, Duration::from_secs(0));

    let mut no_mic = ready_preflight();
    no_mic.physical_mic_valid = false;
    no_mic.physical_mic_count = 0;
    let _ = sm.handle_event(
        CoreEvent::DeviceStatusUpdated(no_mic),
        Duration::from_secs(1),
    );
    sm.set_physical_hotkey_pressed(false);

    assert_eq!(
        sm.on_ptt_down(Duration::from_secs(2)),
        Err(SonloError::NoValidPhysicalMic)
    );
    assert_eq!(sm.safety_gate().output_mode(), OutputGateMode::Silence);

    let _ = sm.handle_event(
        CoreEvent::DeviceStatusUpdated(ready_preflight()),
        Duration::from_secs(3),
    );
    assert!(sm.on_ptt_down(Duration::from_secs(4)).is_err());
    sm.on_ptt_up(Duration::from_secs(4));
    assert!(sm.on_ptt_down(Duration::from_secs(4)).is_ok());
    assert_eq!(sm.state(), TransportState::Translating);
}

/// [TC-CORE-011]
#[test]
fn mic_or_virtual_mic_loss_during_passthrough_live_never_recovers_to_ready() {
    let mut sm = CoreStateMachine::with_offline_voice_policy(
        sonlo_core::OfflineVoicePolicy::AllowOnFreshPress,
    );
    let conn1 = boot_to_ready(&mut sm, Duration::from_secs(0));

    let _ = sm.on_ptt_down(Duration::from_secs(1)).unwrap();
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

    let _ = sm.reconnect(Duration::from_secs(3)).unwrap();
    let standby = sm.standby_conn_gen().unwrap();
    let _ = sm.handle_event(
        CoreEvent::StandbySetupComplete {
            conn_gen: standby,
            lang_ver: sm.requested_lang_ver(),
        },
        Duration::from_secs(4),
    );

    let mut bad_vmic = ready_preflight();
    bad_vmic.virtual_mic_ready = false;
    let _ = sm.handle_event(
        CoreEvent::DeviceStatusUpdated(bad_vmic),
        Duration::from_secs(5),
    );
    assert_eq!(sm.state(), TransportState::PassthroughIdle);
    assert_eq!(sm.safety_gate().output_mode(), OutputGateMode::Silence);
}

/// [TC-CORE-059]
#[test]
fn device_events_loopback_with_other_mics_mutes_active_press() {
    let mut sm = CoreStateMachine::new();
    boot_to_ready(&mut sm, Duration::ZERO);
    sm.on_ptt_down(Duration::from_secs(1)).expect("press");
    let mut pf = ready_preflight();
    pf.default_mic_loopback = true;
    sm.handle_event(CoreEvent::DeviceStatusUpdated(pf), Duration::from_secs(2));
    assert!(!sm.safety_gate().is_capture_open());
    assert_eq!(sm.safety_gate().output_mode(), OutputGateMode::Silence);
    assert!(sm.requires_key_zero_before_rearm());
}
