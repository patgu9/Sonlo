//! Core capability traits owned by `sonlo-core` (unidirectional dependency boundary, tech-design.md §3.2).
//!
//! Platform audio (`sonlo-audio`) and model adapters (`sonlo-ai`) implement these traits
//! and inject themselves into `sonlo-core`, preventing circular dependencies.

use std::sync::Arc;
use std::time::Duration;

use serde::{Deserialize, Serialize};

use crate::safety::SafetyGate;
use crate::types::{ModalityTokenCount, SonloError};

/// Summary of an audio input device exposed to `sonlo-core`.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct CoreAudioDevice {
    pub uid: String,
    pub name: String,
    pub is_default: bool,
}

/// Snapshot of qualified audio devices & virtual microphone health.
#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
pub struct AudioDeviceSnapshot {
    pub physical_mics: Vec<CoreAudioDevice>,
    pub virtual_mic_ready: bool,
    pub default_mic_loopback: bool,
}

/// Endpointing strategy evaluated in Phase 0 `P0-1` (TR2).
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
pub enum EndpointingMode {
    /// `automaticActivityDetection.disabled = true` + explicit `activityStart` / `activityEnd`.
    ManualActivity,
    /// Server VAD enabled + explicit `audioStreamEnd: true` on PTT release.
    AutomaticWithStreamEnd,
}

/// Events emitted by a `RealtimeTranslator` adapter toward `sonlo-core`.
#[derive(Clone, PartialEq, Eq)]
pub enum TranslatorEvent {
    SetupComplete {
        conn_gen: u64,
        lang_ver: u64,
    },
    ModelAudioPcm24k {
        conn_gen: u64,
        turn_gen: u64,
        pcm_samples: Vec<i16>,
    },
    InputTranscription {
        conn_gen: u64,
        turn_gen: u64,
        audio_offset_ms: Option<u64>,
        text: String,
        language_code: Option<String>,
        finished: bool,
    },
    OutputTranscription {
        conn_gen: u64,
        turn_gen: u64,
        audio_offset_ms: Option<u64>,
        text: String,
        language_code: Option<String>,
        finished: bool,
    },
    TurnComplete {
        conn_gen: u64,
        turn_gen: u64,
    },
    GoAway {
        conn_gen: u64,
        time_left: Duration,
    },
    SessionResumptionUpdate {
        conn_gen: u64,
        new_handle: String,
        resumable: bool,
    },
    UsageMetadata {
        conn_gen: u64,
        prompt_details: Vec<ModalityTokenCount>,
        response_details: Vec<ModalityTokenCount>,
        total_tokens: u64,
    },
    Disconnected {
        conn_gen: u64,
        reason: String,
    },
}

impl std::fmt::Debug for TranslatorEvent {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        match self {
            Self::SetupComplete { conn_gen, lang_ver } => f
                .debug_struct("SetupComplete")
                .field("conn_gen", conn_gen)
                .field("lang_ver", lang_ver)
                .finish(),
            Self::ModelAudioPcm24k {
                conn_gen,
                turn_gen,
                pcm_samples,
            } => f
                .debug_struct("ModelAudioPcm24k")
                .field("conn_gen", conn_gen)
                .field("turn_gen", turn_gen)
                .field("pcm_samples_len", &pcm_samples.len())
                .finish(),
            Self::InputTranscription {
                conn_gen,
                turn_gen,
                audio_offset_ms,
                text,
                language_code,
                finished,
            } => f
                .debug_struct("InputTranscription")
                .field("conn_gen", conn_gen)
                .field("turn_gen", turn_gen)
                .field("audio_offset_ms", audio_offset_ms)
                .field("text", &format_args!("<redacted len={}>", text.len()))
                .field("language_code", language_code)
                .field("finished", finished)
                .finish(),
            Self::OutputTranscription {
                conn_gen,
                turn_gen,
                audio_offset_ms,
                text,
                language_code,
                finished,
            } => f
                .debug_struct("OutputTranscription")
                .field("conn_gen", conn_gen)
                .field("turn_gen", turn_gen)
                .field("audio_offset_ms", audio_offset_ms)
                .field("text", &format_args!("<redacted len={}>", text.len()))
                .field("language_code", language_code)
                .field("finished", finished)
                .finish(),
            Self::TurnComplete { conn_gen, turn_gen } => f
                .debug_struct("TurnComplete")
                .field("conn_gen", conn_gen)
                .field("turn_gen", turn_gen)
                .finish(),
            Self::GoAway {
                conn_gen,
                time_left,
            } => f
                .debug_struct("GoAway")
                .field("conn_gen", conn_gen)
                .field("time_left", time_left)
                .finish(),
            Self::SessionResumptionUpdate {
                conn_gen,
                new_handle,
                resumable,
            } => f
                .debug_struct("SessionResumptionUpdate")
                .field("conn_gen", conn_gen)
                .field(
                    "new_handle",
                    &format_args!("<redacted len={}>", new_handle.len()),
                )
                .field("resumable", resumable)
                .finish(),
            Self::UsageMetadata {
                conn_gen,
                prompt_details,
                response_details,
                total_tokens,
            } => f
                .debug_struct("UsageMetadata")
                .field("conn_gen", conn_gen)
                .field("prompt_details", prompt_details)
                .field("response_details", response_details)
                .field("total_tokens", total_tokens)
                .finish(),
            Self::Disconnected { conn_gen, reason } => f
                .debug_struct("Disconnected")
                .field("conn_gen", conn_gen)
                .field("reason", reason)
                .finish(),
        }
    }
}

/// Capability trait implemented by `sonlo-audio`.
pub trait AudioBackend: Send + Sync {
    fn safety_gate(&self) -> Arc<SafetyGate>;
    fn refresh_devices(&self) -> AudioDeviceSnapshot;
    fn start_capture_turn(
        &self,
        press_id: u64,
        safety_gen: u64,
        capture_gen: u64,
    ) -> Result<(), SonloError>;
    fn abort_downlink_turn(&self, old_turn_gen: u64, new_turn_gen: u64);
    fn switch_to_passthrough(
        &self,
        safety_gen: u64,
        capture_gen: u64,
        anti_reread_watermark_ms: u64,
    ) -> Result<(), SonloError>;
    fn stop_all_audio(&self);
}

/// Capability trait implemented by `sonlo-ai`.
pub trait RealtimeTranslator: Send + Sync {
    fn endpointing_mode(&self) -> EndpointingMode;
    fn invalidate_turn(&self, conn_gen: u64, old_turn_gen: u64);
    fn close_connection(&self, conn_gen: u64);
}

#[cfg(test)]
mod tests {
    use super::*;

    /// [TC-CORE-031] [TR26]
    #[test]
    fn translator_event_debug_redacts_transcripts_handles_and_pcm_samples() {
        let in_ev = TranslatorEvent::InputTranscription {
            conn_gen: 1,
            turn_gen: 2,
            audio_offset_ms: Some(100),
            text: "SECRET_INPUT_TEXT_99".into(),
            language_code: Some("zh".into()),
            finished: true,
        };
        let out_ev = TranslatorEvent::OutputTranscription {
            conn_gen: 1,
            turn_gen: 2,
            audio_offset_ms: Some(200),
            text: "SECRET_OUTPUT_TEXT_88".into(),
            language_code: Some("en".into()),
            finished: true,
        };
        let pcm_ev = TranslatorEvent::ModelAudioPcm24k {
            conn_gen: 1,
            turn_gen: 2,
            pcm_samples: vec![19876, -24321, 5432],
        };
        let handle_ev = TranslatorEvent::SessionResumptionUpdate {
            conn_gen: 1,
            new_handle: "SECRET_SESSION_HANDLE_77".into(),
            resumable: true,
        };

        let d_in = format!("{in_ev:?}");
        let d_out = format!("{out_ev:?}");
        let d_pcm = format!("{pcm_ev:?}");
        let d_handle = format!("{handle_ev:?}");

        assert!(!d_in.contains("SECRET_INPUT_TEXT_99") && d_in.contains("<redacted len="));
        assert!(!d_out.contains("SECRET_OUTPUT_TEXT_88") && d_out.contains("<redacted len="));
        assert!(
            !d_pcm.contains("19876")
                && !d_pcm.contains("-24321")
                && d_pcm.contains("pcm_samples_len: 3")
        );
        assert!(
            !d_handle.contains("SECRET_SESSION_HANDLE_77") && d_handle.contains("<redacted len=")
        );
    }
}
