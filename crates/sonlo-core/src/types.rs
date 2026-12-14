use serde::{Deserialize, Serialize};
use std::time::Duration;
use thiserror::Error;

#[derive(Debug, Default, Clone, Copy, PartialEq, Eq)]
pub enum OfflineVoicePolicy {
    #[default]
    Mute,
    AllowOnFreshPress,
}

/// Transport states for translation and microphone passthrough.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Serialize, Deserialize)]
pub enum TransportState {
    /// 未连接
    Disconnected,
    /// 连接中
    Connecting,
    /// 已就绪（静音）
    Ready,
    /// 拾音与翻译中
    Translating,
    /// 尾音播报中
    Tail,
    /// 已静音（重新按键可发原声）
    PassthroughIdle,
    OfflineMuted,
    /// 原声直通（未翻译）
    PassthroughLive,
}

impl TransportState {
    /// Returns the canonical Chinese display label for this state.
    pub fn canonical_label(self) -> &'static str {
        match self {
            Self::Disconnected => "未连接",
            Self::Connecting => "连接中",
            Self::Ready => "已就绪（静音）",
            Self::Translating => "拾音与翻译中",
            Self::Tail => "尾音播报中",
            Self::OfflineMuted => "连接中断（已静音）",
            Self::PassthroughIdle => "已静音（重新按键可发原声）",
            Self::PassthroughLive => "原声直通（未翻译）",
        }
    }

    /// Returns true when the UI should show the billing notice for a live connection.
    pub fn is_billing_notice_active(self) -> bool {
        matches!(self, Self::Ready | Self::Translating | Self::Tail)
    }

    /// Returns true when the virtual microphone may emit nonzero audio.
    pub fn allows_audio_output(self) -> bool {
        matches!(self, Self::Translating | Self::Tail | Self::PassthroughLive)
    }
}

/// Output routing gate enforced in `sonlo-audio` callbacks.
#[repr(u8)]
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
pub enum OutputGateMode {
    Silence = 0,
    Translated = 1,
    Passthrough = 2,
}

impl OutputGateMode {
    pub fn from_u8(v: u8) -> Self {
        match v {
            1 => Self::Translated,
            2 => Self::Passthrough,
            _ => Self::Silence,
        }
    }
}

/// Reason a safety-priority forced PTT release was triggered.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
pub enum ForceReleaseReason {
    ScreenLock,
    SystemSleep,
    SessionResigned,
    PermissionRevoked,
    SecureInput,
    MicDisconnected,
    VirtualMicFailed,
    TapDisabled,
    LostKeyUp,
    StopSession,
}

/// Reason a turn entered the bounded `PendingTurn` waiting substate.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
pub enum WaitReason {
    LanguageSwitch,
    BargeInIsolation,
}

/// Internal per-turn waiting barrier preventing audio leakage to stale language sessions.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct PendingTurn {
    pub press_id: u64,
    pub turn_gen: u64,
    pub locked_lang_ver: u64,
    pub speech_confirmed: bool,
    pub released_at: Option<Duration>,
    pub wait_deadline: Duration,
    pub reason: WaitReason,
}

/// Command acknowledgement contract aligned with `sonlo-ffi`.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
pub enum CommandAck {
    Applied,
    Enqueued { cmd_id: u64 },
}

impl CommandAck {
    pub fn is_applied_or_enqueued(&self) -> bool {
        matches!(self, Self::Applied | Self::Enqueued { .. })
    }
}

/// Issues reported by the five system and device checks.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub enum SystemPreflightIssue {
    MicPermissionMissing,
    InputMonitoringNotReady,
    VirtualMicNotReady,
    NoValidPhysicalMic,
    DefaultMicLoopback,
    HotkeyUnbound,
}

/// Issues reported by the two model configuration checks.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub enum ModelConfigIssue {
    ApiKeyMissing,
    TargetLanguageMissingOrUnsupported(Option<String>),
}

/// Session readiness with separate system and model configuration results.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct ReadinessReport {
    pub system_missing: Vec<SystemPreflightIssue>,
    pub model_missing: Vec<ModelConfigIssue>,
}

impl ReadinessReport {
    pub fn is_ready(&self) -> bool {
        self.system_missing.is_empty() && self.model_missing.is_empty()
    }
}

/// User-facing alert severity.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
pub enum AlertSeverity {
    Info,
    Warning,
    Error,
}

/// Alert event emitted by the core state machine.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct AlertEvent {
    pub code: String,
    pub severity: AlertSeverity,
    pub message: String,
}

/// Monotonically sequenced snapshot of observable transport state.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct StateSnapshot {
    pub state_seq: u64,
    pub state: TransportState,
    pub is_billing_notice_active: bool,
    pub active_target_language: Option<String>,
    pub pending_target_language: Option<String>,
    pub can_edit_api_key: bool,
    pub can_rebind_hotkey: bool,
}

fn deserialize_duplex_fallback_disabled<'de, D>(deserializer: D) -> Result<bool, D::Error>
where
    D: serde::Deserializer<'de>,
{
    let allowed = bool::deserialize(deserializer)?;
    if allowed {
        return Err(serde::de::Error::custom(
            "duplex fallback is forbidden by TR24",
        ));
    }
    Ok(false)
}

/// Build-time device identity manifest produced by `drivers/macos-blackhole`.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct DeviceManifest {
    pub schema_version: u32,
    pub license: String,
    pub upstream_repo: String,
    pub upstream_commit: String,
    pub driver_version: String,
    pub plugin_bundle_id: String,
    pub driver_name: String,
    pub visible_device_name: String,
    pub hidden_writer_name: String,
    pub main_device_uid: String,
    pub mirror_device_uid: String,
    pub box_uid: String,
    pub model_uid: String,
    pub expected_visible_count: usize,
    pub channels: u16,
    pub isolation_mode: String,
    #[serde(deserialize_with = "deserialize_duplex_fallback_disabled")]
    pub duplex_fallback_allowed: bool,
    pub binary_sha256: String,
}

/// Per-modality token breakdown from Sonlo AI `LiveUsageMetadata`.
#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
pub struct ModalityTokenCount {
    pub modality: String,
    pub token_count: u64,
}

/// Audio and token usage for a single connection.
#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
pub struct SessionUsageMetrics {
    pub conn_gen: u64,
    pub uplink_pcm_ms: u64,
    pub downlink_pcm_ms: u64,
    pub replay_pcm_ms: u64,
    pub deferred_reconnect_ms: u64,
    pub prompt_audio_tokens: u64,
    pub response_audio_tokens: u64,
    pub prompt_text_tokens: u64,
    pub response_text_tokens: u64,
    pub total_tokens: u64,
    /// Sum of all `LiveUsageMetadata` reports for models that send per-second deltas.
    pub incremental_prompt_audio_tokens: u64,
    pub incremental_response_audio_tokens: u64,
    pub incremental_prompt_text_tokens: u64,
    pub incremental_response_text_tokens: u64,
    pub incremental_total_tokens: u64,
    pub usage_reports_received: u64,
    pub duplicate_reports_ignored: u64,
    last_reported_total_tokens: u64,
}

impl SessionUsageMetrics {
    pub fn new(conn_gen: u64) -> Self {
        Self {
            conn_gen,
            ..Self::default()
        }
    }

    /// Record a `LiveUsageMetadata` report.
    ///
    /// Tracks both:
    /// 1. Deduplicated high-water fields (`prompt_audio_tokens`, etc.) for cumulative reporters.
    /// 2. Exact additive sums (`incremental_*`) for delta-per-second live translation models.
    pub fn record_usage_report(
        &mut self,
        prompt_details: &[ModalityTokenCount],
        response_details: &[ModalityTokenCount],
        total_tokens: u64,
    ) {
        self.usage_reports_received += 1;

        let mut prompt_audio = 0u64;
        let mut prompt_text = 0u64;
        for d in prompt_details {
            match d.modality.to_ascii_uppercase().as_str() {
                "AUDIO" => prompt_audio += d.token_count,
                "TEXT" => prompt_text += d.token_count,
                _ => {}
            }
        }
        let mut resp_audio = 0u64;
        let mut resp_text = 0u64;
        for d in response_details {
            match d.modality.to_ascii_uppercase().as_str() {
                "AUDIO" => resp_audio += d.token_count,
                "TEXT" => resp_text += d.token_count,
                _ => {}
            }
        }

        self.incremental_prompt_audio_tokens += prompt_audio;
        self.incremental_prompt_text_tokens += prompt_text;
        self.incremental_response_audio_tokens += resp_audio;
        self.incremental_response_text_tokens += resp_text;
        self.incremental_total_tokens += total_tokens;

        if total_tokens > 0 && total_tokens == self.last_reported_total_tokens {
            self.duplicate_reports_ignored += 1;
            return;
        }
        self.last_reported_total_tokens = total_tokens;
        self.total_tokens = total_tokens.max(self.total_tokens);
        self.prompt_audio_tokens = self.prompt_audio_tokens.max(prompt_audio);
        self.prompt_text_tokens = self.prompt_text_tokens.max(prompt_text);
        self.response_audio_tokens = self.response_audio_tokens.max(resp_audio);
        self.response_text_tokens = self.response_text_tokens.max(resp_text);
    }

    /// Estimate paid-tier USD cost using published live audio translation pricing:
    /// Input audio $3.50 / 1M tokens, Output audio $21.00 / 1M tokens.
    pub fn estimated_audio_cost_usd(&self) -> f64 {
        let input_cost = (self.prompt_audio_tokens as f64 / 1_000_000.0) * 3.50;
        let output_cost = (self.response_audio_tokens as f64 / 1_000_000.0) * 21.00;
        input_cost + output_cost
    }

    /// Estimate paid-tier USD cost from summed incremental per-second deltas.
    pub fn estimated_incremental_audio_cost_usd(&self) -> f64 {
        let input_cost = (self.incremental_prompt_audio_tokens as f64 / 1_000_000.0) * 3.50;
        let output_cost = (self.incremental_response_audio_tokens as f64 / 1_000_000.0) * 21.00;
        input_cost + output_cost
    }
}

/// Domain error type for `sonlo-core` operations.
#[derive(Debug, Error, Clone, PartialEq, Eq)]
pub enum SonloError {
    #[error("preflight or model configuration checks failed")]
    PreflightFailed(ReadinessReport),
    #[error("session is already active")]
    SessionAlreadyActive,
    #[error("session is not ready for push-to-talk")]
    SessionNotReady,
    #[error("cannot edit API key while session is active; stop session first")]
    ApiKeyEditBlockedWhileActive,
    #[error("cannot start session while API key edit transaction is in progress")]
    ApiKeyEditInProgress,
    #[error("unsupported target language code: {0}")]
    UnsupportedTargetLanguage(String),
    #[error("physical hotkey must return to released state before re-arming")]
    KeyZeroRequiredBeforeRearm,
    #[error("no valid physical microphone available")]
    NoValidPhysicalMic,
    #[error("safety gate open rejected due to concurrent safety event or release")]
    SafetyGateRejected,
    #[error("command queue is full")]
    QueueFull,
    #[error("audio backend error: {0}")]
    Audio(String),
    #[error("translator error: {0}")]
    Translator(String),
}

#[cfg(test)]
mod tests {
    use super::*;

    /// [TC-CORE-028]
    #[test]
    fn transport_state_labels_billing_audio_gates_and_output_mode_fallback() {
        let cases = [
            (TransportState::Disconnected, "未连接", false, false),
            (TransportState::Connecting, "连接中", false, false),
            (TransportState::Ready, "已就绪（静音）", true, false),
            (TransportState::Translating, "拾音与翻译中", true, true),
            (TransportState::Tail, "尾音播报中", true, true),
            (
                TransportState::OfflineMuted,
                "连接中断（已静音）",
                false,
                false,
            ),
            (
                TransportState::PassthroughIdle,
                "已静音（重新按键可发原声）",
                false,
                false,
            ),
            (
                TransportState::PassthroughLive,
                "原声直通（未翻译）",
                false,
                true,
            ),
        ];

        for (state, label, billing, allows_audio) in cases {
            assert_eq!(state.canonical_label(), label);
            assert_eq!(state.is_billing_notice_active(), billing);
            assert_eq!(state.allows_audio_output(), allows_audio);
        }

        assert_eq!(OutputGateMode::from_u8(0), OutputGateMode::Silence);
        assert_eq!(OutputGateMode::from_u8(1), OutputGateMode::Translated);
        assert_eq!(OutputGateMode::from_u8(2), OutputGateMode::Passthrough);
        assert_eq!(OutputGateMode::from_u8(99), OutputGateMode::Silence);
    }

    /// [TC-CORE-029]
    #[test]
    fn usage_metrics_deduplicates_cumulative_reports_and_tracks_incremental_deltas() {
        let mut metrics = SessionUsageMetrics::new(1);
        let p = vec![ModalityTokenCount {
            modality: "AUDIO".into(),
            token_count: 250,
        }];
        let r = vec![ModalityTokenCount {
            modality: "AUDIO".into(),
            token_count: 250,
        }];
        metrics.record_usage_report(&p, &r, 500);
        metrics.record_usage_report(&p, &r, 500);

        assert_eq!(metrics.usage_reports_received, 2);
        assert_eq!(metrics.duplicate_reports_ignored, 1);
        assert_eq!(metrics.prompt_audio_tokens, 250);
        assert_eq!(metrics.response_audio_tokens, 250);
        assert!((metrics.estimated_audio_cost_usd() - 0.006_125).abs() < 1e-9);

        assert_eq!(metrics.incremental_prompt_audio_tokens, 500);
        assert_eq!(metrics.incremental_response_audio_tokens, 500);
        assert!((metrics.estimated_incremental_audio_cost_usd() - 0.01225).abs() < 1e-9);
    }
}
