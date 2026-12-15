//! AEC diagnostics and reporting helpers shared by CLI and native FFI hosts.

use serde_json::{json, Value};

use sonlo_audio::capture::{AecConfig, CaptureRuntimeStats, CaptureTelemetry, PhysicalMicCapture};
use sonlo_audio::devices::{inspect_default_output_device, OutputRouteKind};

/// Formats a human-readable AEC status line for startup diagnostics.
pub fn format_aec_status_line(
    aec_config: AecConfig,
    telemetry: Option<&CaptureTelemetry>,
    mock_local: bool,
    has_input_wav: bool,
) -> String {
    let Some(telemetry) = telemetry else {
        let source = if has_input_wav {
            "（WAV）"
        } else if mock_local {
            "（mock）"
        } else {
            ""
        };
        return format!(
            "mode={}, ducking={}，未打开物理麦克风{source}",
            aec_config.mode.as_str(),
            aec_config.ducking_level.as_str(),
        );
    };

    if telemetry.aec_enabled {
        let agc = if telemetry.agc_enabled { "on" } else { "off" };
        let ducking = if telemetry.ducking_configured {
            let style = if telemetry.advanced_ducking {
                "advanced"
            } else {
                "standard"
            };
            format!("Ducking {} ({style})", telemetry.ducking_level.as_str())
        } else {
            "Ducking unavailable".into()
        };
        format!("Apple VoiceProcessingIO 硬件 AEC 已开启，AGC {agc}，{ducking}，支持外放免耳机")
    } else if let Some(reason) = &telemetry.fallback_reason {
        format!(
            "VoiceProcessingIO 已回退到 {}：{reason}",
            telemetry.active_backend.as_str()
        )
    } else {
        format!(
            "{}（{}）",
            telemetry.active_backend.as_str(),
            telemetry.plan_reason
        )
    }
}

/// Returns an optional speaker-echo advisory when speakers are active without hardware AEC.
pub fn speaker_echo_advisory(
    telemetry: Option<&CaptureTelemetry>,
    monitor_speakers: bool,
    mock_local: bool,
) -> Option<String> {
    if mock_local || telemetry.is_some_and(|t| t.aec_enabled) {
        return None;
    }
    (monitor_speakers || telemetry.is_some_and(|t| t.output_route.is_speaker_output())).then(|| {
        "⚠️ 扬声器输出时 VoiceProcessingIO AEC 未启用。建议使用 --aec auto 或 --aec on，或佩戴耳机。".into()
    })
}

/// Captures structured AEC diagnostics for session completion reports.
pub fn capture_aec_report(capture: Option<&PhysicalMicCapture>, config: AecConfig) -> Value {
    capture_report(capture.map(|c| (c.telemetry(), c.stats())), config)
}

pub(crate) fn capture_report(
    capture: Option<(&CaptureTelemetry, CaptureRuntimeStats)>,
    config: AecConfig,
) -> Value {
    if let Some((telemetry, stats)) = capture {
        return json!({
            "requested_mode": telemetry.requested_mode,
            "active_backend": telemetry.active_backend,
            "aec_enabled": telemetry.aec_enabled,
            "agc_enabled": telemetry.agc_enabled,
            "ducking_configured": telemetry.ducking_configured,
            "advanced_ducking": telemetry.advanced_ducking,
            "ducking_level": telemetry.ducking_level,
            "output_device_name": telemetry.output_device_name,
            "output_route": telemetry.output_route,
            "plan_reason": telemetry.plan_reason,
            "fallback_reason": telemetry.fallback_reason,
            "runtime_stats": stats,
        });
    }

    let output = inspect_default_output_device();
    let output_route = output
        .as_ref()
        .map_or(OutputRouteKind::Unknown, |device| device.route_kind);
    json!({
        "requested_mode": config.mode,
        "active_backend": "none",
        "aec_enabled": false,
        "agc_enabled": config.agc_enabled,
        "ducking_configured": false,
        "advanced_ducking": config.advanced_ducking,
        "ducking_level": config.ducking_level,
        "output_device_name": output.map(|device| device.name),
        "output_route": output_route,
        "plan_reason": "no physical mic opened (mock/WAV input)",
        "fallback_reason": null,
        "runtime_stats": null,
    })
}

#[cfg(test)]
mod tests {
    use super::*;
    use sonlo_audio::capture::{AecDuckingLevel, AecMode, CaptureBackendKind};

    fn vpio_telemetry(output_route: OutputRouteKind) -> CaptureTelemetry {
        CaptureTelemetry {
            requested_mode: AecMode::Auto,
            active_backend: CaptureBackendKind::VoiceProcessingIo,
            device_name: "Test mic".into(),
            device_uid: "test-mic".into(),
            sample_rate: 48_000,
            aec_enabled: true,
            agc_enabled: true,
            ducking_configured: true,
            advanced_ducking: true,
            ducking_level: AecDuckingLevel::Mid,
            output_device_name: Some("Test output".into()),
            output_route,
            plan_reason: "AEC enabled".into(),
            fallback_reason: None,
            bluetooth_mic_warning: false,
        }
    }

    /// [TC-RT-L0-060]
    #[test]
    fn capture_uid_diagnostics_report_actual_backend() {
        let mut telemetry = vpio_telemetry(OutputRouteKind::Headphones);
        telemetry.active_backend = CaptureBackendKind::AuHal;
        telemetry.aec_enabled = false;
        for reason in [None, Some("missing".into())] {
            telemetry.fallback_reason = reason;
            let line = format_aec_status_line(AecConfig::default(), Some(&telemetry), false, false);
            assert!(line.contains("au_hal") && !line.contains("cpal"));
        }
    }

    /// [TC-RT-L0-002]
    #[test]
    fn speaker_echo_advisory_lifts_headphone_warning_when_vpio_aec_is_active() {
        for route in [
            OutputRouteKind::BuiltInSpeaker,
            OutputRouteKind::ExternalSpeaker,
        ] {
            let active = vpio_telemetry(route);
            assert!(speaker_echo_advisory(Some(&active), true, false).is_none());
            assert!(speaker_echo_advisory(Some(&active), false, false).is_none());

            let fallback = CaptureTelemetry {
                active_backend: CaptureBackendKind::Cpal,
                aec_enabled: false,
                fallback_reason: Some("unit unavailable".into()),
                ..active
            };
            assert!(speaker_echo_advisory(Some(&fallback), true, false).is_some());
        }
    }

    /// [TC-RT-L0-003]
    #[test]
    fn speaker_echo_advisory_warns_when_speakers_used_without_aec() {
        let mut inactive = CaptureTelemetry {
            active_backend: CaptureBackendKind::Cpal,
            aec_enabled: false,
            ..vpio_telemetry(OutputRouteKind::BuiltInSpeaker)
        };
        let advisory = speaker_echo_advisory(Some(&inactive), false, false)
            .expect("built-in speaker without AEC requires an advisory");
        for term in ["VoiceProcessingIO", "--aec auto", "--aec on", "耳机"] {
            assert!(advisory.contains(term), "{advisory}");
        }

        inactive.output_route = OutputRouteKind::Headphones;
        assert!(speaker_echo_advisory(Some(&inactive), false, false).is_none());
        assert!(speaker_echo_advisory(Some(&inactive), true, false).is_some());
        assert!(speaker_echo_advisory(None, true, false).is_some());
        assert!(speaker_echo_advisory(Some(&inactive), true, true).is_none());
    }

    /// [TC-RT-L0-004]
    #[test]
    fn aec_status_line_formats_vpio_fallback_bypass_and_mock_states() {
        let config = AecConfig {
            mode: AecMode::On,
            ducking_level: AecDuckingLevel::Max,
            ..AecConfig::default()
        };
        let mut telemetry = vpio_telemetry(OutputRouteKind::ExternalSpeaker);
        let active = format_aec_status_line(config, Some(&telemetry), false, false);
        for term in [
            "Apple VoiceProcessingIO",
            "AEC",
            "AGC on",
            "mid",
            "advanced",
            "外放免耳机",
        ] {
            assert!(active.contains(term), "{active} is missing {term}");
        }
        telemetry.agc_enabled = false;
        telemetry.advanced_ducking = false;
        let standard = format_aec_status_line(config, Some(&telemetry), false, false);
        assert!(standard.contains("AGC off"), "{standard}");
        assert!(
            standard.contains("mid") && standard.contains("standard"),
            "{standard}"
        );
        telemetry.ducking_configured = false;
        let unavailable = format_aec_status_line(config, Some(&telemetry), false, false);
        assert!(unavailable.contains("Ducking unavailable"), "{unavailable}");

        telemetry.active_backend = CaptureBackendKind::Cpal;
        telemetry.aec_enabled = false;
        telemetry.fallback_reason = Some("unit unavailable".into());
        let fallback = format_aec_status_line(config, Some(&telemetry), false, false);
        assert!(
            fallback.contains("cpal") && fallback.contains("unit unavailable"),
            "{fallback}"
        );
        assert!(!fallback.contains("外放免耳机"), "{fallback}");

        telemetry.fallback_reason = None;
        telemetry.plan_reason = "AEC bypassed for headphones output".into();
        let bypass = format_aec_status_line(config, Some(&telemetry), false, false);
        assert!(
            bypass.contains("cpal") && bypass.contains(&telemetry.plan_reason),
            "{bypass}"
        );

        for (mock_local, has_input_wav, source) in [(true, false, "mock"), (false, true, "WAV")] {
            let no_mic = format_aec_status_line(config, None, mock_local, has_input_wav);
            for term in ["mode=on", "ducking=max", source, "未打开物理麦克风"] {
                assert!(no_mic.contains(term), "{no_mic} is missing {term}");
            }
        }
    }
}
