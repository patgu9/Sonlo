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
#[derive(Debug, Clone, PartialEq, Eq)]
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
