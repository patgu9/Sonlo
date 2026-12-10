//! AEC diagnostics and reporting helpers shared by CLI and native FFI hosts.

use serde_json::{json, Value};
use sonlo_audio::capture::{AecConfig, CaptureTelemetry, PhysicalMicCapture};

/// Formats a human-readable AEC status line for startup diagnostics.
pub fn format_aec_status_line(
    _aec_config: AecConfig,
    _telemetry: Option<&CaptureTelemetry>,
    _mock_local: bool,
    _has_input_wav: bool,
) -> String {
    String::new()
}

/// Returns an optional speaker-echo advisory when speakers are active without hardware AEC.
pub fn speaker_echo_advisory(
    _telemetry: Option<&CaptureTelemetry>,
    _monitor_speakers: bool,
    _mock_local: bool,
) -> Option<String> {
    None
}

/// Captures structured AEC diagnostics for session completion reports.
pub fn capture_aec_report(_capture: Option<&PhysicalMicCapture>, _config: AecConfig) -> Value {
    json!({})
}
