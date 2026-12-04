#![allow(dead_code)]

use std::time::Duration;

use sonlo_core::state_machine::{
    CoreAction, CoreEvent, CoreStateMachine, ModelConfigInput, PreflightInput,
};
use sonlo_core::types::TransportState;

pub fn ready_preflight() -> PreflightInput {
    PreflightInput {
        mic_permission_granted: true,
        input_monitoring_ready: true,
        virtual_mic_ready: true,
        physical_mic_valid: true,
        physical_mic_count: 1,
        default_mic_loopback: false,
        hotkey_bound: true,
    }
}

pub fn ready_model_config() -> ModelConfigInput {
    ModelConfigInput {
        has_api_key: true,
        target_language: Some("en".to_string()),
    }
}

pub fn boot_to_ready(sm: &mut CoreStateMachine, now: Duration) -> u64 {
    let ack = sm
        .start_session(ready_preflight(), ready_model_config(), now)
        .expect("start_session should succeed");
    assert!(ack.is_applied_or_enqueued());
    assert_eq!(sm.state(), TransportState::Connecting);
    assert!(!sm.is_billing_notice_active());

    let conn_gen = sm.active_conn_gen().expect("connecting conn_gen");
    let actions = sm.handle_event(
        CoreEvent::SetupComplete {
            conn_gen,
            lang_ver: sm.requested_lang_ver(),
            preflight_recheck: ready_preflight(),
        },
        now + Duration::from_millis(120),
    );
    assert_eq!(sm.state(), TransportState::Ready);
    assert!(sm.is_billing_notice_active());
    assert!(actions
        .iter()
        .any(|a| matches!(a, CoreAction::StateChanged(s) if s.state == TransportState::Ready)));
    conn_gen
}
