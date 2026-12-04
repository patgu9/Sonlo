use std::time::Duration;

use sonlo_core::state_machine::{CoreStateMachine, ModelConfigInput, PreflightInput};
use sonlo_core::types::{ModelConfigIssue, SonloError, SystemPreflightIssue, TransportState};

use crate::common::{boot_to_ready, ready_model_config, ready_preflight};

/// [TC-CORE-001] [F1-AC3] [F2-AC1] [F2-AC2] [TR18]
#[test]
fn preflight_separates_five_system_checks_and_two_model_configs() {
    let sm = CoreStateMachine::new();
    let report = sm.evaluate_readiness(
        &PreflightInput {
            mic_permission_granted: false,
            input_monitoring_ready: false,
            virtual_mic_ready: true,
            physical_mic_valid: false,
            physical_mic_count: 0,
            default_mic_loopback: true,
            hotkey_bound: false,
        },
        &ModelConfigInput {
            has_api_key: false,
            target_language: Some("invalid-xx".to_string()),
        },
    );

    assert!(!report.is_ready());
    assert_eq!(report.system_missing.len(), 4);
    assert_eq!(report.model_missing.len(), 2);
}

/// [TC-CORE-002] [F1-AC2] [F1-E7] [F1-E8]
#[test]
fn start_session_blocks_default_mic_loopback_and_lists_all_missing_items() {
    let mut sm = CoreStateMachine::new();
    let mut pf = ready_preflight();
    pf.default_mic_loopback = true;
    pf.hotkey_bound = false;

    let err = sm
        .start_session(pf, ready_model_config(), Duration::from_secs(0))
        .expect_err("loopback default mic and unbound hotkey must block start");
    assert_eq!(sm.state(), TransportState::Disconnected);
    match err {
        SonloError::PreflightFailed(report) => {
            assert!(report
                .system_missing
                .contains(&SystemPreflightIssue::DefaultMicLoopback));
            assert!(report
                .system_missing
                .contains(&SystemPreflightIssue::HotkeyUnbound));
            assert!(report.model_missing.is_empty());
        }
        other => panic!("expected PreflightFailed, got {other:?}"),
    }
}

/// [TC-CORE-003] [F1-E4] [F2-AC3]
#[test]
fn start_session_normalizes_language_and_enters_connecting() {
    let mut sm = CoreStateMachine::new();
    let cfg = ModelConfigInput {
        has_api_key: true,
        target_language: Some("ZH-cn".into()),
    };
    let ack = sm
        .start_session(ready_preflight(), cfg, Duration::from_secs(0))
        .expect("all 5+2 checks satisfied");
    assert!(ack.is_applied_or_enqueued());
    assert_eq!(sm.state(), TransportState::Connecting);
    assert!(!sm.is_billing_notice_active());
    assert_eq!(
        sm.state_snapshot().active_target_language.as_deref(),
        Some("zh-CN")
    );
}

/// [TC-CORE-004] [F2-AC1] [F2-E1] [F2-E3]
#[test]
fn start_session_rejects_missing_api_key_or_unset_target_language() {
    let mut sm = CoreStateMachine::new();

    let err_key = sm
        .start_session(
            ready_preflight(),
            ModelConfigInput {
                has_api_key: false,
                target_language: Some("en".into()),
            },
            Duration::from_secs(0),
        )
        .expect_err("empty api key must fail");
    assert!(matches!(
        err_key,
        SonloError::PreflightFailed(r) if r.model_missing == vec![ModelConfigIssue::ApiKeyMissing]
    ));
    assert_eq!(sm.state(), TransportState::Disconnected);

    let err_lang = sm
        .start_session(
            ready_preflight(),
            ModelConfigInput {
                has_api_key: true,
                target_language: None,
            },
            Duration::from_secs(0),
        )
        .expect_err("missing target language must fail");
    assert!(matches!(
        err_lang,
        SonloError::PreflightFailed(r)
            if r.model_missing == vec![ModelConfigIssue::TargetLanguageMissingOrUnsupported(None)]
    ));
    assert_eq!(sm.state(), TransportState::Disconnected);
}

/// [TC-CORE-019] [F2-AC1] [F2-E11] [F3-AC1] [F3-E12] [TR13]
#[test]
fn api_key_edit_and_hotkey_rebind_enforce_serialization_guards() {
    let mut sm = CoreStateMachine::new();
    assert!(sm.begin_api_key_edit().is_ok());
    assert_eq!(
        sm.start_session(
            ready_preflight(),
            ready_model_config(),
            Duration::from_secs(0)
        ),
        Err(SonloError::ApiKeyEditInProgress)
    );
    assert!(sm.end_api_key_edit().is_ok());

    let _ = boot_to_ready(&mut sm, Duration::from_secs(1));
    assert_eq!(
        sm.begin_api_key_edit(),
        Err(SonloError::ApiKeyEditBlockedWhileActive)
    );
    assert!(!sm.state_snapshot().can_edit_api_key);

    assert!(sm.state_snapshot().can_rebind_hotkey);
    sm.set_physical_hotkey_pressed(true);
    assert!(!sm.state_snapshot().can_rebind_hotkey);
    sm.set_physical_hotkey_pressed(false);
    assert!(sm.state_snapshot().can_rebind_hotkey);
}
